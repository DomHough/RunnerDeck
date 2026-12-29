#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod github;
mod identity;
mod jobs;
use identity::{generation, identity, verify};
mod platform;
mod updates;
mod workflows;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    thread,
    time::Duration,
};

const META: &str = ".runnerdeck.json";
const OUTPUT: &str = "runnerdeck.log";
const RELEASE_REPO: &str = "DomHough/RunnerDeck";
static LOCK: Mutex<()> = Mutex::new(());
/// Setting up a runner takes minutes, so it runs outside `LOCK`, one at a time under this.
static SETUP: Mutex<()> = Mutex::new(());
/// Folders being set up. Nothing else may read or change them until they are ready.
static SETTING_UP: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Default, Deserialize, Serialize)]
struct LogCount {
    inode: u64,
    offset: u64,
    pending: String,
    jobs: u64,
}
#[derive(Clone, Default, Deserialize, Serialize)]
struct Runner {
    #[serde(default)]
    generation: String,
    repo: String,
    name: String,
    #[serde(default)]
    labels: String,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    counts: BTreeMap<String, LogCount>,
    #[serde(default)]
    history: Option<jobs::History>,
}
#[derive(Serialize)]
struct RunnerView {
    identity: String,
    id: String,
    repo: String,
    name: String,
    labels: String,
    path: String,
    service: bool,
    running: bool,
    jobs: u64,
    current_job: Option<String>,
    current_started: Option<String>,
    current_link: Option<activity::Link>,
    recent: Vec<jobs::Finished>,
    registered: bool,
}
#[derive(Deserialize)]
struct Registration {
    repo: String,
    name: String,
    labels: String,
    service: bool,
    /// Another copy follows, so the downloaded package is worth keeping.
    #[serde(default)]
    more_copies: bool,
}
#[derive(Serialize)]
struct LogChunk {
    source: String,
    offset: u64,
    data: String,
}
#[derive(Serialize)]
struct Snapshot {
    root: String,
    runners: Vec<RunnerView>,
}
#[derive(Serialize, Deserialize)]
struct Settings {
    dev_releases: bool,
}
fn home() -> Result<PathBuf> {
    dirs::home_dir().ok_or("User home directory is unavailable".into())
}
fn root() -> Result<PathBuf> {
    Ok(home()?.join("runners"))
}
fn state_dir() -> Result<PathBuf> {
    Ok(dirs::data_dir()
        .ok_or("User data directory is unavailable")?
        .join("dev.runnerdeck.app"))
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn safe_part(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value.len() <= 100
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}
fn repo_parts(repo: &str) -> Result<(&str, &str)> {
    let (owner, name) = repo
        .split_once('/')
        .ok_or("Enter a repository as owner/repository")?;
    if safe_part(owner) && safe_part(name) {
        Ok((owner, name))
    } else {
        Err("Invalid repository name".into())
    }
}
fn location(repo: &str, name: &str) -> Result<PathBuf> {
    let (owner, repository) = repo_parts(repo)?;
    if !safe_part(name) {
        return Err(
            "Use letters, numbers, periods, dashes or underscores for the runner name".into(),
        );
    }
    Ok(root()?.join(owner).join(repository).join(name))
}
fn safe_location(dir: &Path) -> Result<()> {
    let base = root()?;
    let relative = dir.strip_prefix(&base).map_err(|_| "Invalid runner path")?;
    if relative.components().count() != 3 {
        return Err("Invalid runner path".into());
    }
    let mut current = base;
    for component in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(part) = component {
            current.push(part);
        }
        if fs::symlink_metadata(&current).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!(
                "Runner path contains a symbolic link: {}",
                current.display()
            ));
        }
    }
    Ok(())
}
fn read_json<T: serde::de::DeserializeOwned>(p: &Path) -> Result<T> {
    let bytes = fs::read(p).map_err(err)?;
    // GitHub's runner starts its own configuration files with a byte order mark.
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)).map_err(err)
}
fn write_json<T: Serialize>(p: &Path, value: &T) -> Result<()> {
    fs::create_dir_all(p.parent().ok_or("Invalid data path")?).map_err(err)?;
    let temporary = p.with_extension("tmp");
    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&temporary)
        .map_err(err)?;
    platform::restrict(&temporary, 0o600)?;
    file.write_all(&serde_json::to_vec_pretty(value).map_err(err)?)
        .map_err(err)?;
    file.sync_all().map_err(err)?;
    fs::rename(temporary, p).map_err(err)
}
fn command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "macos")]
    {
        let old = env::var("PATH").unwrap_or_default();
        let user_bin = home().unwrap_or_default().join(".local/bin");
        cmd.env(
            "PATH",
            format!(
                "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:{}:{old}",
                user_bin.display()
            ),
        );
    }
    platform::configure_command(&mut cmd);
    cmd
}
fn checked(cmd: &mut Command, label: &str) -> Result<String> {
    let output = cmd.output().map_err(|e| format!("{label}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
fn token(repo: &str, kind: &str) -> Result<String> {
    github::api(
        Method::POST,
        &format!("repos/{repo}/actions/runners/{kind}-token"),
    )?["token"]
        .as_str()
        .map(str::to_owned)
        .ok_or("GitHub did not return a runner registration token".into())
}
fn script(dir: &Path, name: &str, args: &[&str], secret: Option<&str>) -> Result<String> {
    let output = platform::script_command(dir, name)
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(err)?;
    let mut message = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if let Some(secret) = secret {
        if !secret.is_empty() {
            message = message.replace(secret, "[redacted]");
        }
    }
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(OUTPUT))
    {
        let _ = file.write_all(message.as_bytes());
    }
    if output.status.success() {
        Ok(message)
    } else {
        Err(format!("{name} failed: {}", message.trim()))
    }
}
use platform::{pid_matches, service_label, service_running};
fn foreground_running(dir: &Path, runner: &Runner) -> bool {
    runner.pid.is_some_and(|pid| pid_matches(dir, pid))
}
fn log_paths(dir: &Path) -> BTreeMap<String, PathBuf> {
    let mut paths = BTreeMap::from([("runner".into(), dir.join(OUTPUT))]);
    #[cfg(target_os = "macos")]
    {
        let labels = fs::read_to_string(dir.join(".runnerdeck-services")).unwrap_or_default();
        let current = service_label(dir).unwrap_or_default();
        if let Ok(home) = home() {
            for label in labels.lines().chain(std::iter::once(current.as_str())) {
                if !label.starts_with("actions.runner.") || !safe_part(label) {
                    continue;
                }
                for stream in ["stdout", "stderr"] {
                    paths.insert(
                        format!("{label}/{stream}"),
                        home.join("Library/Logs")
                            .join(label)
                            .join(format!("{stream}.log")),
                    );
                }
            }
        }
    }
    #[cfg(any(target_os = "linux", windows))]
    {
        paths.insert("service".into(), dir.join("runnerdeck-service.log"));
    }
    #[cfg(any(target_os = "linux", windows))]
    {
        // The per-runner listener diagnostics include job completion events and service activity.
        if let Ok(entries) = fs::read_dir(dir.join("_diag")) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("Runner_") && name.ends_with(".log") {
                    paths.insert(format!("diag/{name}"), entry.path());
                }
            }
        }
    }
    paths
}
#[cfg(not(windows))]
fn remember_service(dir: &Path) -> Result<()> {
    if let Some(label) = service_label(dir) {
        let path = dir.join(".runnerdeck-services");
        let old = fs::read_to_string(&path).unwrap_or_default();
        if !old.lines().any(|v| v == label) {
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(err)?
                .write_all(format!("{label}\n").as_bytes())
                .map_err(err)?;
        }
    }
    Ok(())
}
fn diagnostics(key: &str) -> bool {
    key.starts_with("diag/")
}
/// Job events are read from one kind of log per platform, so none is counted twice.
fn job_events(key: &str, text: &str) -> Vec<(String, jobs::Event)> {
    if cfg!(any(windows, target_os = "linux")) != diagnostics(key) {
        return Vec::new();
    }
    text.lines()
        .filter_map(|line| jobs::parse(line, diagnostics(key)))
        .collect()
}
/// Results already counted before RunnerDeck kept them, from what is left of the logs.
fn past_events(dir: &Path, runner: &Runner) -> Vec<(String, jobs::Event)> {
    const TAIL: u64 = 4 * 1024 * 1024;
    let mut events = Vec::new();
    for (key, path) in log_paths(dir) {
        let Some(count) = runner.counts.get(&key).filter(|count| count.offset > 0) else {
            continue;
        };
        let Ok(mut file) = fs::File::open(path) else {
            continue;
        };
        if !file
            .metadata()
            .is_ok_and(|m| platform::file_identity(&m) == count.inode && m.len() >= count.offset)
        {
            continue;
        }
        let start = count.offset.saturating_sub(TAIL);
        let mut bytes = Vec::new();
        if file.seek(SeekFrom::Start(start)).is_err()
            || file
                .take(count.offset - start)
                .read_to_end(&mut bytes)
                .is_err()
        {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        if let Some(end) = text.rfind('\n') {
            events.extend(job_events(&key, &text[..end]));
        }
    }
    events
}
fn count_jobs(dir: &Path, runner: &mut Runner) -> Result<()> {
    let mut events = if runner.history.is_none() {
        past_events(dir, runner)
    } else {
        Vec::new()
    };
    for (key, path) in log_paths(dir) {
        let Ok(mut file) = fs::File::open(path) else {
            continue;
        };
        let metadata = file.metadata().map_err(err)?;
        let count = runner.counts.entry(key.clone()).or_default();
        if count.inode != platform::file_identity(&metadata) || count.offset > metadata.len() {
            count.inode = platform::file_identity(&metadata);
            count.offset = 0;
            count.pending.clear();
        }
        file.seek(SeekFrom::Start(count.offset)).map_err(err)?;
        let mut bytes = Vec::new();
        file.take(4 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(err)?;
        count.offset += bytes.len() as u64;
        count.pending.push_str(&String::from_utf8_lossy(&bytes));
        if let Some(end) = count.pending.rfind('\n') {
            let found = job_events(&key, &count.pending[..end]);
            count.jobs += found
                .iter()
                .filter(|(_, event)| matches!(event, jobs::Event::Finished { .. }))
                .count() as u64;
            events.extend(found);
            count.pending = count.pending[end + 1..].to_owned();
        }
        if count.pending.len() > 65536 {
            count.pending.clear();
        }
    }
    runner
        .history
        .get_or_insert_with(Default::default)
        .apply(events);
    Ok(())
}
fn save(dir: &Path, runner: &Runner) -> Result<()> {
    write_json(&dir.join(META), runner)
}
fn load(dir: &Path) -> Result<Runner> {
    safe_location(dir)?;
    read_json(&dir.join(META))
}
fn view(dir: &Path, mut runner: Runner) -> Result<RunnerView> {
    if runner.generation.is_empty() {
        runner.generation = generation();
    }
    let identity = identity(dir, &runner)?;
    count_jobs(dir, &mut runner)?;
    save(dir, &runner)?;
    let service = dir.join(".service").is_file();
    let running = if service {
        service_running(dir)
    } else {
        foreground_running(dir, &runner)
    };
    let jobs = runner.counts.values().map(|c| c.jobs).sum();
    let history = runner.history.unwrap_or_default();
    Ok(RunnerView {
        identity,
        id: format!("{}/{}", runner.repo, runner.name),
        repo: runner.repo.clone(),
        name: runner.name.clone(),
        labels: runner.labels.clone(),
        path: dir.to_string_lossy().into_owned(),
        service,
        running,
        jobs,
        current_started: history.started.filter(|_| running),
        current_link: history.link.filter(|_| running),
        current_job: history.current.filter(|_| running),
        recent: history.recent,
        registered: dir.join(".runner").is_file(),
    })
}
fn parse_id(id: &str) -> Result<PathBuf> {
    let (repo, name) = id.rsplit_once('/').ok_or("Invalid runner ID")?;
    location(repo, name)
}
fn children(path: &Path) -> Vec<PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
        .map(|e| e.path())
        .collect()
}
fn discover() -> Result<Snapshot> {
    let base = root()?;
    fs::create_dir_all(&base).map_err(err)?;
    let mut runners = Vec::new();
    for owner in children(&base) {
        for repo in children(&owner) {
            for dir in children(&repo) {
                if safe_location(&dir).is_err() || is_setting_up(&dir) {
                    continue;
                }
                if !dir.join(META).exists() && dir.join(".runner").exists() {
                    if let Ok(value) = read_json::<Value>(&dir.join(".runner")) {
                        let repository = format!(
                            "{}/{}",
                            owner.file_name().unwrap().to_string_lossy(),
                            repo.file_name().unwrap().to_string_lossy()
                        );
                        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
                        let url = format!("https://github.com/{repository}");
                        if value["gitHubUrl"]
                            .as_str()
                            .is_some_and(|v| v.trim_end_matches('/').eq_ignore_ascii_case(&url))
                            && value["agentName"].as_str() == Some(&name)
                        {
                            save(
                                &dir,
                                &Runner {
                                    generation: generation(),
                                    repo: repository,
                                    name,
                                    labels: String::new(),
                                    pid: None,
                                    counts: BTreeMap::new(),
                                    history: None,
                                },
                            )?;
                        }
                    }
                }
                if dir.join(META).is_file() {
                    let runner = load(&dir)?;
                    runners.push(view(&dir, runner)?);
                }
            }
        }
    }
    runners.sort_by(|a, b| a.id.to_lowercase().cmp(&b.id.to_lowercase()));
    Ok(Snapshot {
        root: base.to_string_lossy().into_owned(),
        runners,
    })
}
fn start(dir: &Path, runner: &mut Runner) -> Result<()> {
    if !dir.join(".runner").is_file() {
        return Err("Runner is not registered".into());
    }
    if dir.join(".service").is_file() {
        if !service_running(dir) {
            platform::service_action(dir, "start")?;
        }
    } else if !foreground_running(dir, runner) {
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(OUTPUT))
            .map_err(err)?;
        let child = platform::foreground_command(dir)
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(err)?)
            .stderr(log)
            .spawn()
            .map_err(err)?;
        runner.pid = Some(child.id());
        save(dir, runner)?;
        thread::spawn(move || {
            let mut child = child;
            let _ = child.wait();
        });
    }
    Ok(())
}
fn stop(dir: &Path, runner: &mut Runner) -> Result<()> {
    if service_running(dir) || (cfg!(windows) && dir.join(".service").is_file()) {
        #[cfg(windows)]
        let _ = platform::sync_windows_service_events(dir);
        platform::service_action(dir, "stop")?;
    }
    if let Some(pid) = runner.pid.filter(|pid| pid_matches(dir, *pid)) {
        platform::signal_stop(pid)?;
        for _ in 0..100 {
            if !pid_matches(dir, pid) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        if pid_matches(dir, pid) {
            return Err("Runner is still shutting down; try again shortly".into());
        }
    }
    runner.pid = None;
    // What the runner logged about the job it was stopped in, before that job is let go.
    let _ = count_jobs(dir, runner);
    if let Some(history) = &mut runner.history {
        history.clear_current();
    }
    save(dir, runner)
}
fn configure_runner(dir: &Path, runner: &Runner, service: bool) -> Result<()> {
    let registration = token(&runner.repo, "registration")?;
    let repo_url = format!("https://github.com/{}", runner.repo);
    let mut args = vec![
        "--unattended",
        "--url",
        &repo_url,
        "--token",
        &registration,
        "--name",
        &runner.name,
        "--work",
        "_work",
    ];
    if !runner.labels.is_empty() {
        args.extend(["--labels", &runner.labels]);
    }
    if cfg!(windows) && service {
        args.push("--runasservice");
    }
    script(dir, "config.sh", &args, Some(&registration))?;
    Ok(())
}
fn unregister_runner(dir: &Path, runner: &Runner) -> Result<()> {
    let removal = token(&runner.repo, "remove")?;
    script(
        dir,
        "config.sh",
        &["remove", "--token", &removal],
        Some(&removal),
    )?;
    Ok(())
}
fn set_service(dir: &Path, runner: &mut Runner, enable: bool) -> Result<()> {
    let installed = dir.join(".service").is_file();
    if installed == enable {
        return Ok(());
    }
    if !dir.join(".runner").exists() {
        return Err("Runner is not configured".into());
    }
    #[cfg(windows)]
    platform::require_admin()?;
    let was_running = service_running(dir) || foreground_running(dir, runner);
    stop(dir, runner)?;
    #[cfg(windows)]
    {
        // GitHub's Windows service choice is made by config.cmd, so reconfigure the existing installation.
        unregister_runner(dir, runner)?;
        if let Err(error) = configure_runner(dir, runner, enable) {
            let restoration = configure_runner(dir, runner, installed);
            if restoration.is_ok() && was_running {
                let _ = start(dir, runner);
            }
            return Err(format!(
                "Could not change runner mode: {error}. Previous mode recovery: {}",
                if restoration.is_ok() {
                    "restored"
                } else {
                    "failed"
                }
            ));
        }
        if was_running {
            start(dir, runner)?;
        } else if service_running(dir) {
            platform::service_action(dir, "stop")?;
        }
    }
    #[cfg(not(windows))]
    {
        if enable {
            platform::service_action(dir, "install")?;
            remember_service(dir)?;
        } else {
            remember_service(dir)?;
            platform::service_action(dir, "uninstall")?;
            if dir.join(".service").exists() {
                return Err("Service uninstall did not finish".into());
            }
        }
        if was_running {
            start(dir, runner)?;
        }
    }
    count_jobs(dir, runner)?;
    save(dir, runner)
}
fn downloads_dir() -> Result<PathBuf> {
    Ok(state_dir()?.join("downloads"))
}
fn forget_downloads() {
    if let Ok(dir) = downloads_dir() {
        let _ = fs::remove_dir_all(dir);
    }
}
fn has_checksum(path: &Path, checksum: &str) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(size) => hash.update(&buffer[..size]),
            Err(_) => return false,
        }
    }
    format!("{:x}", hash.finalize()).eq_ignore_ascii_case(checksum)
}
/// GitHub's runner package, reusing the one kept for the previous copy when it is still intact.
fn fetch_archive(url: &str, checksum: &str, folder: &Path) -> Result<PathBuf> {
    let archive = folder.join(checksum.to_ascii_lowercase());
    if has_checksum(&archive, checksum) {
        return Ok(archive);
    }
    if folder.exists() {
        fs::remove_dir_all(folder).map_err(err)?;
    }
    fs::create_dir_all(folder).map_err(err)?;
    platform::restrict(folder, 0o700)?;
    let mut response = reqwest::blocking::Client::builder()
        .user_agent("RunnerDeck")
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(err)?
        .get(url)
        .send()
        .map_err(err)?
        .error_for_status()
        .map_err(err)?;
    let mut file = fs::File::create(&archive).map_err(err)?;
    std::io::copy(&mut response, &mut file).map_err(err)?;
    drop(file);
    if !has_checksum(&archive, checksum) {
        return Err("Runner archive checksum mismatch".into());
    }
    Ok(archive)
}
fn extract_archive(archive: &Path, dir: &Path) -> Result<()> {
    let file = fs::File::open(archive).map_err(err)?;
    if cfg!(windows) {
        zip::ZipArchive::new(file)
            .map_err(err)?
            .extract(dir)
            .map_err(err)
    } else {
        tar::Archive::new(flate2::read::GzDecoder::new(file))
            .unpack(dir)
            .map_err(err)
    }
}
fn validate_labels(labels: &str) -> Result<()> {
    if !labels
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ',' | ' ' | '-' | '_' | '.'))
    {
        return Err(
            "Labels may contain letters, numbers, spaces, commas, dashes, underscores and periods"
                .into(),
        );
    }
    Ok(())
}
fn folder_key(dir: &Path) -> String {
    dir.to_string_lossy().to_lowercase()
}
fn is_setting_up(dir: &Path) -> bool {
    SETTING_UP
        .lock()
        .is_ok_and(|folders| folders.contains(&folder_key(dir)))
}
struct SettingUp(String);
impl SettingUp {
    fn begin(dir: &Path) -> Result<Self> {
        let key = folder_key(dir);
        SETTING_UP.lock().map_err(err)?.insert(key.clone());
        Ok(Self(key))
    }
}
impl Drop for SettingUp {
    fn drop(&mut self) {
        if let Ok(mut folders) = SETTING_UP.lock() {
            folders.remove(&self.0);
        }
    }
}
fn register(input: Registration, owner: String) -> Result<RunnerView> {
    let _one_at_a_time = SETUP.lock().map_err(err)?;
    let repo = input.repo.trim().to_owned();
    let name = input.name.trim().to_owned();
    let dir = location(&repo, &name)?;
    safe_location(&dir)?;
    if dir.exists() {
        return Err(
            "A folder already exists for this runner. Pick a different runner name.".into(),
        );
    }
    validate_labels(&input.labels)?;
    #[cfg(windows)]
    if input.service {
        platform::require_admin()?;
    }
    let downloads = github::api(
        Method::GET,
        &format!("repos/{repo}/actions/runners/downloads"),
    )?;
    let downloads = downloads
        .as_array()
        .ok_or("GitHub runner downloads response invalid")?;
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        "x86" => "x86",
        "arm" => "arm",
        _ => return Err("Unsupported CPU architecture".into()),
    };
    let os = platform::runner_os();
    let (url, checksum) = if let Some(download) = downloads
        .iter()
        .find(|item| item["os"] == os && item["architecture"] == arch)
    {
        (
            download["download_url"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            download["sha256_checksum"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )
    } else {
        let release = github::api(Method::GET, "repos/actions/runner/releases/latest")?;
        let prefix = format!("actions-runner-{os}-{arch}-");
        let extension = if cfg!(windows) { ".zip" } else { ".tar.gz" };
        let asset = release["assets"]
            .as_array()
            .ok_or("Runner release has no assets")?
            .iter()
            .find(|asset| {
                asset["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(extension))
            })
            .ok_or("GitHub did not provide a compatible runner for this platform")?;
        (
            asset["browser_download_url"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            asset["digest"]
                .as_str()
                .unwrap_or_default()
                .trim_start_matches("sha256:")
                .to_owned(),
        )
    };
    if !url.starts_with("https://github.com/actions/runner/releases/download/") {
        return Err("Invalid runner download URL".into());
    }
    if checksum.len() != 64 || !checksum.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("GitHub did not provide a checksum".into());
    }
    fs::create_dir_all(dir.parent().unwrap()).map_err(err)?;
    let _setting_up = SettingUp::begin(&dir)?;
    fs::create_dir(&dir).map_err(err)?;
    platform::restrict(&dir, 0o700)?;
    let mut runner = Runner {
        generation: owner,
        repo,
        name,
        labels: input.labels.trim().to_owned(),
        pid: None,
        counts: BTreeMap::new(),
        history: None,
    };
    let result = (|| {
        let archive = fetch_archive(&url, &checksum, &downloads_dir()?)?;
        extract_archive(&archive, &dir)?;
        save(&dir, &runner)?;
        configure_runner(&dir, &runner, input.service)?;
        if input.service {
            if !cfg!(windows) {
                set_service(&dir, &mut runner, true)?;
            }
            start(&dir, &mut runner)?;
        }
        view(&dir, runner.clone())
    })();
    if result.is_err() && !dir.join(".runner").exists() {
        let _ = fs::remove_dir_all(&dir);
    }
    if !input.more_copies {
        forget_downloads();
    }
    result
}
fn add_runner_labels_impl(id: &str, labels: &str) -> Result<()> {
    validate_labels(labels)?;
    let mut names = Vec::new();
    for label in labels.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !names
            .iter()
            .any(|name: &&str| name.eq_ignore_ascii_case(label))
        {
            names.push(label);
        }
    }
    if names.is_empty() {
        return Err("Enter at least one label".into());
    }
    let dir = parse_id(id)?;
    let mut runner = load(&dir)?;
    let runner_id = registration_id(&dir, &runner)?;
    let response = github::add_labels(&runner.repo, runner_id, &names)?;
    runner.labels = custom_labels(&response)?;
    save(&dir, &runner)
}
fn remove_runner_label_impl(id: &str, label: &str) -> Result<()> {
    let dir = parse_id(id)?;
    let mut runner = load(&dir)?;
    let runner_id = registration_id(&dir, &runner)?;
    let response = github::remove_label(&runner.repo, runner_id, label)?;
    runner.labels = custom_labels(&response)?;
    save(&dir, &runner)
}
/// The installed runner's configuration identifies its GitHub registration, including adopted runners.
fn registration_id(dir: &Path, runner: &Runner) -> Result<u64> {
    repo_parts(&runner.repo)?;
    if !dir.join(".runner").is_file() {
        return Err("Runner is not registered".into());
    }
    let config: Value = read_json(&dir.join(".runner"))?;
    let runner_id = config["agentId"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or("The local runner configuration has no GitHub runner ID")?;
    let url = format!("https://github.com/{}", runner.repo);
    if !config["gitHubUrl"]
        .as_str()
        .is_some_and(|v| v.trim_end_matches('/').eq_ignore_ascii_case(&url))
        || !config["agentName"]
            .as_str()
            .is_some_and(|v| v.eq_ignore_ascii_case(&runner.name))
    {
        return Err("Local runner configuration does not match its registration".into());
    }
    Ok(runner_id)
}
fn custom_labels(response: &Value) -> Result<String> {
    Ok(response["labels"]
        .as_array()
        .ok_or("Invalid GitHub runner labels response")?
        .iter()
        .filter(|label| label["type"] == "custom")
        .filter_map(|label| label["name"].as_str())
        .collect::<Vec<_>>()
        .join(", "))
}
/// Picks up labels changed on GitHub. The request runs outside the lock, so it never holds up the runner list.
fn sync_runner_labels(id: &str) -> Result<()> {
    let dir = parse_id(id)?;
    let before = load(&dir)?;
    let runner_id = registration_id(&dir, &before)?;
    let labels = custom_labels(&github::api(
        Method::GET,
        &format!("repos/{}/actions/runners/{runner_id}", before.repo),
    )?)?;
    let _guard = LOCK.lock().map_err(err)?;
    let mut runner = load(&dir)?;
    if runner.labels != before.labels || runner.labels == labels {
        return Ok(());
    }
    runner.labels = labels;
    save(&dir, &runner)
}
/// The job a runner is on, or else its last one. These requests run outside the lock too.
fn runner_job_impl(id: &str, running: bool) -> Result<Option<activity::Job>> {
    let dir = parse_id(id)?;
    let runner = load(&dir)?;
    let mut history = runner.history.unwrap_or_default();
    if !running {
        // Left over from a runner that ended without saying so.
        history.clear_current();
    }
    let last = history.recent.last();
    let (key, link) = match (&history.current, &history.started, last) {
        (Some(_), Some(started), _) => (started.as_str(), &history.link),
        (_, _, Some(last)) => (last.key(), &last.link),
        _ => return Ok(None),
    };
    if let Some(link) = link {
        return activity::fetch(&runner.repo, link).map(Some);
    }
    if history.current.is_none() {
        return Ok(None);
    }
    let known: Vec<_> = history
        .recent
        .iter()
        .filter_map(|job| job.link.as_ref())
        .collect();
    let job = activity::find_running(&runner.repo, &runner.name, &known)?;
    if let Some(job) = &job {
        // If something else holds the lock, the next look finds the job again.
        if let Ok(_guard) = LOCK.try_lock() {
            let mut runner = load(&dir)?;
            if let Some(history) = &mut runner.history {
                history.set_link(key, job.link());
            }
            save(&dir, &runner)?;
        }
    }
    Ok(job)
}
/// Finds jobs on GitHub that finished while RunnerDeck wasn't there to see them.
fn link_history_impl(id: &str) -> Result<()> {
    let dir = parse_id(id)?;
    let runner = load(&dir)?;
    let unlinked = |history: &jobs::History| history.recent.iter().any(|job| job.link.is_none());
    if !runner.history.as_ref().is_some_and(unlinked) {
        return Ok(());
    }
    let found = activity::finished(&runner.repo, &runner.name)?;
    let _guard = LOCK.lock().map_err(err)?;
    let mut runner = load(&dir)?;
    let Some(history) = &mut runner.history else {
        return Ok(());
    };
    let mut taken: Vec<String> = history
        .recent
        .iter()
        .filter_map(|job| Some(job.link.as_ref()?.url.clone()))
        .collect();
    for job in history.recent.iter_mut().rev() {
        if job.link.is_some() {
            continue;
        }
        if let Some(found) = activity::ended_at(&found, &job.at, &taken) {
            let link = found.link();
            taken.push(link.url.clone());
            job.link = Some(link);
            job.started = job.started.take().or_else(|| found.started());
        }
    }
    save(&dir, &runner)
}
/// The labels GitHub's runner gives itself on this machine when it registers.
fn default_labels() -> [&'static str; 3] {
    [
        "self-hosted",
        match env::consts::OS {
            "macos" => "macOS",
            "windows" => "Windows",
            _ => "Linux",
        },
        match env::consts::ARCH {
            "aarch64" => "ARM64",
            "arm" => "ARM",
            "x86" => "X86",
            _ => "X64",
        },
    ]
}
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Action {
    Start,
    Stop,
    Service,
    Foreground,
    Destroy,
}

fn change(id: &str, action: Action, expected: &str) -> Result<()> {
    let dir = parse_id(id)?;
    if is_setting_up(&dir) {
        return Err("This runner is still being set up".into());
    }
    let mut runner = verify(&dir, expected)?;
    match action {
        Action::Start => start(&dir, &mut runner),
        Action::Stop => stop(&dir, &mut runner),
        Action::Service => set_service(&dir, &mut runner, true),
        Action::Foreground => set_service(&dir, &mut runner, false),
        Action::Destroy => {
            #[cfg(windows)]
            if dir.join(".service").is_file() {
                platform::require_admin()?;
            }
            stop(&dir, &mut runner)?;
            #[cfg(not(windows))]
            if dir.join(".service").is_file() {
                set_service(&dir, &mut runner, false)?;
            }
            verify(&dir, expected)?;
            if dir.join(".runner").is_file() {
                unregister_runner(&dir, &runner)?;
            }
            verify(&dir, &format!("{}:partial", runner.generation))?;
            fs::remove_dir_all(&dir).map_err(err)
        }
    }
}
fn read_logs(id: &str, offsets: BTreeMap<String, u64>) -> Result<Vec<LogChunk>> {
    let dir = parse_id(id)?;
    load(&dir)?;
    #[cfg(windows)]
    if service_running(&dir) {
        let _ = platform::sync_windows_service_events(&dir);
    }
    let mut chunks = Vec::new();
    for (source, path) in log_paths(&dir) {
        let Ok(mut file) = fs::File::open(path) else {
            continue;
        };
        let len = file.metadata().map_err(err)?.len();
        let start = offsets
            .get(&source)
            .copied()
            .filter(|offset| *offset <= len)
            .unwrap_or_else(|| len.saturating_sub(128 * 1024));
        file.seek(SeekFrom::Start(start)).map_err(err)?;
        let mut bytes = Vec::new();
        file.take(256 * 1024).read_to_end(&mut bytes).map_err(err)?;
        chunks.push(LogChunk {
            source,
            offset: start + bytes.len() as u64,
            data: String::from_utf8_lossy(&bytes).into_owned(),
        });
    }
    Ok(chunks)
}
fn settings() -> Result<Settings> {
    let path = state_dir()?.join("settings.json");
    if path.exists() {
        read_json(&path)
    } else {
        Ok(Settings {
            dev_releases: false,
        })
    }
}
async fn background<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = LOCK.lock().map_err(err)?;
        f()
    })
    .await
    .map_err(err)?
}
#[tauri::command]
async fn snapshot() -> Result<Snapshot> {
    background(discover).await
}
#[tauri::command]
async fn register_runner(input: Registration) -> Result<RunnerView> {
    tauri::async_runtime::spawn_blocking(move || register(input, generation()))
        .await
        .map_err(err)?
}
#[tauri::command]
async fn list_repositories() -> Result<Vec<String>> {
    tauri::async_runtime::spawn_blocking(github::repositories)
        .await
        .map_err(err)?
}
#[tauri::command]
async fn add_runner_labels(id: String, labels: String) -> Result<()> {
    background(move || add_runner_labels_impl(&id, &labels)).await
}
#[tauri::command]
async fn remove_runner_label(id: String, label: String) -> Result<()> {
    background(move || remove_runner_label_impl(&id, &label)).await
}
#[tauri::command]
async fn sync_labels(id: String) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || sync_runner_labels(&id))
        .await
        .map_err(err)?
}
#[tauri::command]
async fn workflow_requirements(repo: String) -> Result<Vec<workflows::Requirement>> {
    tauri::async_runtime::spawn_blocking(move || workflows::requirements(&repo))
        .await
        .map_err(err)?
}
#[tauri::command]
async fn runner_job(id: String, running: bool) -> Result<Option<activity::Job>> {
    tauri::async_runtime::spawn_blocking(move || runner_job_impl(&id, running))
        .await
        .map_err(err)?
}
#[tauri::command]
async fn job_queue(repos: Vec<String>) -> Result<activity::Queue> {
    tauri::async_runtime::spawn_blocking(move || activity::queue(&repos))
        .await
        .map_err(err)
}
#[tauri::command]
async fn link_history(id: String) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || link_history_impl(&id))
        .await
        .map_err(err)?
}
/// `link` is given once the job has ended, when GitHub has its log and the runner no longer does.
#[tauri::command]
async fn step_output(
    id: String,
    from: String,
    to: Option<String>,
    link: Option<activity::Link>,
) -> Result<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = parse_id(&id)?;
        match link {
            Some(link) => activity::github_output(&load(&dir)?.repo, &link, &from, to.as_deref()),
            None => activity::local_output(&dir, &from, to.as_deref()),
        }
    })
    .await
    .map_err(err)?
}
#[tauri::command]
fn open_job(url: String) -> Result<()> {
    if !activity::is_job_url(&url) {
        return Err("Invalid job address".into());
    }
    platform::open_url(&url)
}
#[tauri::command]
fn open_repo(repo: String) -> Result<()> {
    repo_parts(&repo)?;
    platform::open_url(&format!("https://github.com/{repo}"))
}
#[tauri::command]
fn machine_labels() -> [&'static str; 3] {
    default_labels()
}
#[tauri::command]
async fn runner_action(id: String, action: Action, identity: String) -> Result<()> {
    background(move || change(&id, action, &identity)).await
}
#[tauri::command]
async fn logs(id: String, offsets: BTreeMap<String, u64>) -> Result<Vec<LogChunk>> {
    background(move || read_logs(&id, offsets)).await
}
#[tauri::command]
async fn auth_status() -> Result<String> {
    tauri::async_runtime::spawn_blocking(github::login)
        .await
        .map_err(err)?
}
#[tauri::command]
async fn get_settings() -> Result<Settings> {
    background(settings).await
}
#[tauri::command]
async fn set_settings(dev_releases: bool) -> Result<Settings> {
    background(move || {
        let value = Settings { dev_releases };
        write_json(&state_dir()?.join("settings.json"), &value)?;
        Ok(value)
    })
    .await
}
#[tauri::command]
fn app_version() -> String {
    if let Some(version) = option_env!("RUNNERDECK_RELEASE_VERSION") {
        return version.into();
    }
    let config: Value = serde_json::from_str(include_str!("../tauri.conf.json"))
        .expect("valid Tauri configuration");
    config["version"].as_str().expect("app version").to_owned()
}
#[tauri::command]
fn open_release(url: String) -> Result<()> {
    if !url.starts_with("https://github.com/DomHough/RunnerDeck/releases/") {
        return Err("Invalid release URL".into());
    }
    platform::open_url(&url)
}
#[tauri::command]
fn oauth_client_id() -> String {
    github::configured_client_id()
}
#[tauri::command]
async fn begin_sign_in(client_id: Option<String>) -> Result<github::DevicePrompt> {
    tauri::async_runtime::spawn_blocking(move || github::begin(client_id))
        .await
        .map_err(err)?
}
#[tauri::command]
async fn poll_sign_in() -> Result<github::Poll> {
    tauri::async_runtime::spawn_blocking(github::poll)
        .await
        .map_err(err)?
}
#[tauri::command]
async fn cancel_sign_in() -> Result<()> {
    tauri::async_runtime::spawn_blocking(github::cancel)
        .await
        .map_err(err)?
}
#[tauri::command]
async fn sign_out() -> Result<()> {
    tauri::async_runtime::spawn_blocking(github::sign_out)
        .await
        .map_err(err)?
}
#[tauri::command]
fn open_device_login() -> Result<()> {
    platform::open_url("https://github.com/login/device")
}
#[tauri::command]
fn platform_name() -> String {
    env::consts::OS.into()
}
fn main() {
    forget_downloads();
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            snapshot,
            register_runner,
            list_repositories,
            add_runner_labels,
            remove_runner_label,
            sync_labels,
            workflow_requirements,
            machine_labels,
            runner_job,
            job_queue,
            link_history,
            step_output,
            open_job,
            open_repo,
            runner_action,
            logs,
            auth_status,
            get_settings,
            set_settings,
            updates::update_status,
            updates::install_update,
            app_version,
            open_release,
            oauth_client_id,
            begin_sign_in,
            poll_sign_in,
            cancel_sign_in,
            sign_out,
            open_device_login,
            platform_name
        ])
        .run(tauri::generate_context!())
        .expect("RunnerDeck failed to start");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_completed_jobs_once_across_partial_reads() {
        let dir = env::temp_dir().join(format!("runnerdeck-count-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let diag = cfg!(any(windows, target_os = "linux"));
        let file = if diag {
            fs::create_dir_all(dir.join("_diag")).unwrap();
            dir.join("_diag/Runner_test.log")
        } else {
            dir.join(OUTPUT)
        };
        let first = if diag {
            "finish job request for job abc with result: Suc"
        } else {
            "2026-12-22 01:00:01Z: Job test completed with result: Suc"
        };
        fs::write(&file, first).unwrap();
        let mut runner = Runner {
            generation: generation(),
            repo: "owner/repo".into(),
            name: "test".into(),
            labels: String::new(),
            pid: None,
            counts: BTreeMap::new(),
            history: None,
        };
        count_jobs(&dir, &mut runner).unwrap();
        assert_eq!(runner.counts.values().map(|c| c.jobs).sum::<u64>(), 0);
        fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap()
            .write_all(if diag {
                b"ceeded\nfinish job request for job def with result: Failed\n".as_slice()
            } else {
                b"ceeded\n2026-12-22 01:01:00Z: Job other completed with result: Failed\n"
                    .as_slice()
            })
            .unwrap();
        count_jobs(&dir, &mut runner).unwrap();
        count_jobs(&dir, &mut runner).unwrap();
        assert_eq!(runner.counts.values().map(|c| c.jobs).sum::<u64>(), 2);
        let results = |runner: &Runner| -> Vec<String> {
            let recent = &runner.history.as_ref().unwrap().recent;
            recent.iter().map(|job| job.result.clone()).collect()
        };
        assert_eq!(results(&runner), ["Succeeded", "Failed"]);
        // Runners counted by an earlier version recover their results without counting again.
        runner.history = None;
        count_jobs(&dir, &mut runner).unwrap();
        assert_eq!(results(&runner), ["Succeeded", "Failed"]);
        assert_eq!(runner.counts.values().map(|c| c.jobs).sum::<u64>(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn folders_are_left_alone_only_while_set_up() {
        let dir = Path::new("/runners/Octo/web/web-01");
        let guard = SettingUp::begin(dir).unwrap();
        // Folder names keep the case they were first created with.
        assert!(is_setting_up(Path::new("/runners/octo/web/web-01")));
        assert!(!is_setting_up(Path::new("/runners/octo/web/web-02")));
        drop(guard);
        assert!(!is_setting_up(dir));
    }

    #[test]
    fn copies_reuse_an_intact_download() {
        let folder = env::temp_dir().join(format!("runnerdeck-download-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let checksum = "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824";
        let kept = folder.join(checksum.to_ascii_lowercase());
        fs::write(&kept, "hello").unwrap();
        // The address is not reachable, so only the kept file can answer.
        let nowhere = "http://127.0.0.1:9/";
        assert_eq!(fetch_archive(nowhere, checksum, &folder).unwrap(), kept);
        fs::write(&kept, "damaged").unwrap();
        assert!(fetch_archive(nowhere, checksum, &folder).is_err());
        assert!(!kept.exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn reads_the_runners_own_configuration() {
        let path = env::temp_dir().join(format!("runnerdeck-config-{}", std::process::id()));
        fs::write(&path, b"\xef\xbb\xbf{\"agentId\": 7}").unwrap();
        let config: Value = read_json(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(config["agentId"], 7);
    }

    #[test]
    fn repository_paths_reject_traversal() {
        assert!(location("owner/repo", "..").is_err());
        assert!(location("owner/../repo", "test").is_err());
        assert!(location("owner/repo", "test/subfolder").is_err());
        assert!(location("owner/repo", "mac-arm64").is_ok());
    }

    // Opt in locally with credentials that administer the explicitly selected test repository.
    #[test]
    #[ignore]
    fn live_runner_lifecycle() {
        github::set_test_token();
        let repo = env::var("RUNNERDECK_TEST_REPO").expect("set RUNNERDECK_TEST_REPO");
        let owner = generation();
        let name = format!("runnerdeck-smoke-{owner}");
        let dir = location(&repo, &name).unwrap();
        let id = format!("{repo}/{name}");
        let act = |action| {
            change(
                &id,
                action,
                &identity::owned(&dir, &owner).ok_or("Test installation changed")?,
            )
        };
        let result = (|| -> Result<()> {
            register(
                Registration {
                    repo,
                    name,
                    labels: "runnerdeck-smoke".into(),
                    service: false,
                    more_copies: false,
                },
                owner.clone(),
            )?;
            eprintln!("Runner registered");
            act(Action::Start)?;
            thread::sleep(Duration::from_secs(5));
            let runner = load(&dir)?;
            if !foreground_running(&dir, &runner) {
                return Err("Foreground runner not running".into());
            }
            eprintln!("Foreground runner started");
            add_runner_labels_impl(&id, "runnerdeck-smoke-added")?;
            let runner = load(&dir)?;
            let labels: Vec<_> = runner.labels.split(',').map(str::trim).collect();
            if !labels.contains(&"runnerdeck-smoke")
                || !labels.contains(&"runnerdeck-smoke-added")
                || !foreground_running(&dir, &runner)
            {
                return Err("Adding labels did not preserve the runner and its labels".into());
            }
            remove_runner_label_impl(&id, "runnerdeck-smoke-added")?;
            if load(&dir)?.labels != "runnerdeck-smoke" {
                return Err("Removing a label did not keep the others".into());
            }
            act(Action::Service)?;
            thread::sleep(Duration::from_secs(3));
            if !service_running(&dir) {
                return Err("Service not running".into());
            }
            eprintln!("Converted to running service");
            act(Action::Foreground)?;
            thread::sleep(Duration::from_secs(3));
            if !foreground_running(&dir, &load(&dir)?) {
                return Err("Foreground runner not restarted".into());
            }
            let logs = read_logs(&id, BTreeMap::new())?;
            if !logs
                .iter()
                .any(|chunk| chunk.data.contains("Listening for Jobs"))
            {
                return Err("Runner listener output is missing".into());
            }
            eprintln!("Converted back to foreground; listener output captured");
            act(Action::Stop)?;
            Ok(())
        })();
        if let Some(expected) = identity::owned(&dir, &owner) {
            change(&id, Action::Destroy, &expected).expect("clean up temporary registered runner");
        }
        result.unwrap();
    }
}
