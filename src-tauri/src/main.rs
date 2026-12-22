#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env, fs,
    io::{Read, Seek, SeekFrom, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        process::CommandExt,
    },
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
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Default, Deserialize, Serialize)]
struct LogCount {
    inode: u64,
    offset: u64,
    pending: String,
    jobs: u64,
}
#[derive(Clone, Deserialize, Serialize)]
struct Runner {
    repo: String,
    name: String,
    #[serde(default)]
    labels: String,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    counts: BTreeMap<String, LogCount>,
}
#[derive(Serialize)]
struct RunnerView {
    id: String,
    repo: String,
    name: String,
    labels: String,
    path: String,
    service: bool,
    running: bool,
    jobs: u64,
    registered: bool,
}
#[derive(Deserialize)]
struct Registration {
    repo: String,
    name: String,
    labels: String,
    service: bool,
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
#[derive(Serialize)]
struct Update {
    version: String,
    url: String,
    prerelease: bool,
    newer: bool,
}

fn home() -> Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("HOME is unavailable".into())
}
fn root() -> Result<PathBuf> {
    Ok(home()?.join("runners"))
}
fn state_dir() -> Result<PathBuf> {
    Ok(home()?.join("Library/Application Support/dev.runnerdeck.app"))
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
    serde_json::from_slice(&fs::read(p).map_err(err)?).map_err(err)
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
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(err)?;
    file.write_all(&serde_json::to_vec_pretty(value).map_err(err)?)
        .map_err(err)?;
    file.sync_all().map_err(err)?;
    fs::rename(temporary, p).map_err(err)
}
fn command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    let old = env::var("PATH").unwrap_or_default();
    let user_bin = home().unwrap_or_default().join(".local/bin");
    cmd.env(
        "PATH",
        format!(
            "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:{}:{old}",
            user_bin.display()
        ),
    );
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
fn gh(args: &[&str]) -> Result<String> {
    checked(command("gh").args(args), "GitHub CLI")
}
fn token(repo: &str, kind: &str) -> Result<String> {
    let endpoint = format!("repos/{repo}/actions/runners/{kind}-token");
    gh(&["api", "--method", "POST", &endpoint, "--jq", ".token"]).map(|s| s.trim().to_owned())
}
fn script(dir: &Path, name: &str, args: &[&str], secret: Option<&str>) -> Result<String> {
    let output = command("/bin/bash")
        .arg(dir.join(name))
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
fn service_label(dir: &Path) -> Option<String> {
    let value = fs::read_to_string(dir.join(".service")).ok()?;
    let path = PathBuf::from(value.trim());
    path.file_stem()
        .and_then(|v| v.to_str())
        .filter(|v| v.starts_with("actions.runner.") && safe_part(v))
        .map(str::to_owned)
}
fn service_running(dir: &Path) -> bool {
    service_label(dir).is_some_and(|label| {
        command("launchctl")
            .args(["list", &label])
            .output()
            .is_ok_and(|output| output.status.success())
    })
}
fn pid_matches(dir: &Path, pid: u32) -> bool {
    if unsafe { libc::kill(pid as i32, 0) } != 0 {
        return false;
    }
    let Ok(output) = command("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
    else {
        return false;
    };
    output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .contains(&dir.join("run.sh").to_string_lossy().to_string())
}
fn foreground_running(dir: &Path, runner: &Runner) -> bool {
    runner.pid.is_some_and(|pid| pid_matches(dir, pid))
}
fn log_paths(dir: &Path) -> BTreeMap<String, PathBuf> {
    let mut paths = BTreeMap::from([("runner".into(), dir.join(OUTPUT))]);
    // The launch agent keeps its own stdout and stderr even after uninstalling.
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
    paths
}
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
fn count_jobs(dir: &Path, runner: &mut Runner) -> Result<()> {
    for (key, path) in log_paths(dir) {
        let Ok(mut file) = fs::File::open(path) else {
            continue;
        };
        let metadata = file.metadata().map_err(err)?;
        let count = runner.counts.entry(key).or_default();
        if count.inode != metadata.ino() || count.offset > metadata.len() {
            count.inode = metadata.ino();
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
            count.jobs += count.pending[..end]
                .lines()
                .filter(|line| line.contains(": Job ") && line.contains(" completed with result: "))
                .count() as u64;
            count.pending = count.pending[end + 1..].to_owned();
        }
        if count.pending.len() > 65536 {
            count.pending.clear();
        }
    }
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
    count_jobs(dir, &mut runner)?;
    save(dir, &runner)?;
    let service = dir.join(".service").is_file();
    Ok(RunnerView {
        id: format!("{}/{}", runner.repo, runner.name),
        repo: runner.repo.clone(),
        name: runner.name.clone(),
        labels: runner.labels.clone(),
        path: dir.to_string_lossy().into_owned(),
        service,
        running: if service {
            service_running(dir)
        } else {
            foreground_running(dir, &runner)
        },
        jobs: runner.counts.values().map(|c| c.jobs).sum(),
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
                if safe_location(&dir).is_err() {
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
                                    repo: repository,
                                    name,
                                    labels: String::new(),
                                    pid: None,
                                    counts: BTreeMap::new(),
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
            script(dir, "svc.sh", &["start"], None)?;
        }
    } else if !foreground_running(dir, runner) {
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(OUTPUT))
            .map_err(err)?;
        let child = command("/bin/bash")
            .arg(dir.join("run.sh"))
            .current_dir(dir)
            .env("RUNNER_MANUALLY_TRAP_SIG", "1")
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(err)?)
            .stderr(log)
            .process_group(0)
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
    if service_running(dir) {
        script(dir, "svc.sh", &["stop"], None)?;
    }
    if let Some(pid) = runner.pid.filter(|pid| pid_matches(dir, *pid)) {
        if unsafe { libc::kill(pid as i32, libc::SIGTERM) } != 0 {
            return Err("Could not signal runner".into());
        }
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
    save(dir, runner)
}
fn set_service(dir: &Path, runner: &mut Runner, enable: bool) -> Result<()> {
    let installed = dir.join(".service").is_file();
    if installed == enable {
        return Ok(());
    }
    let was_running = service_running(dir) || foreground_running(dir, runner);
    stop(dir, runner)?;
    if enable {
        script(dir, "svc.sh", &["install"], None)?;
        remember_service(dir)?;
    } else {
        remember_service(dir)?;
        script(dir, "svc.sh", &["uninstall"], None)?;
        if dir.join(".service").exists() {
            return Err("Service uninstall did not finish".into());
        }
    }
    if was_running {
        start(dir, runner)?;
    }
    count_jobs(dir, runner)?;
    save(dir, runner)
}
fn register(input: Registration) -> Result<RunnerView> {
    let repo = input.repo.trim().to_owned();
    let name = input.name.trim().to_owned();
    let dir = location(&repo, &name)?;
    safe_location(&dir)?;
    if dir.exists() {
        return Err(
            "A folder already exists for this runner. Pick a different runner name.".into(),
        );
    }
    let downloads: Vec<Value> = serde_json::from_str(&gh(&[
        "api",
        &format!("repos/{repo}/actions/runners/downloads"),
    ])?)
    .map_err(err)?;
    let arch = if env::consts::ARCH == "aarch64" {
        "arm64"
    } else {
        "x64"
    };
    let (url, checksum) = if let Some(download) = downloads
        .iter()
        .find(|item| item["os"] == "osx" && item["architecture"] == arch)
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
        // Newly created repositories can return an empty download list.
        let release: Value =
            serde_json::from_str(&gh(&["api", "repos/actions/runner/releases/latest"])?)
                .map_err(err)?;
        let prefix = format!("actions-runner-osx-{arch}-");
        let assets = release["assets"]
            .as_array()
            .ok_or("Runner release has no assets")?;
        let asset = assets
            .iter()
            .find(|asset| {
                asset["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".tar.gz"))
            })
            .ok_or("GitHub did not provide a compatible macOS runner")?;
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
    fs::create_dir(&dir).map_err(err)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(err)?;
    let mut runner = Runner {
        repo,
        name,
        labels: input.labels.trim().to_owned(),
        pid: None,
        counts: BTreeMap::new(),
    };
    let result = (|| {
        let archive = dir.join("runner.tar.gz");
        checked(
            command("curl")
                .args([
                    "--fail",
                    "--location",
                    "--silent",
                    "--show-error",
                    "--output",
                ])
                .arg(&archive)
                .arg(&url),
            "Runner download",
        )?;
        let actual = checked(
            command("shasum").args(["-a", "256"]).arg(&archive),
            "Checksum",
        )?;
        if actual
            .split_whitespace()
            .next()
            .map(|s| s.eq_ignore_ascii_case(&checksum))
            != Some(true)
        {
            return Err("Runner archive checksum mismatch".into());
        }
        checked(
            command("tar").arg("-xzf").arg(&archive).arg("-C").arg(&dir),
            "Runner extraction",
        )?;
        fs::remove_file(&archive).map_err(err)?;
        save(&dir, &runner)?;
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
        script(&dir, "config.sh", &args, Some(&registration))?;
        if input.service {
            set_service(&dir, &mut runner, true)?;
        }
        view(&dir, runner.clone())
    })();
    if result.is_err() && !dir.join(".runner").exists() {
        let _ = fs::remove_dir_all(&dir);
    }
    result
}
fn change(id: &str, action: &str) -> Result<()> {
    let dir = parse_id(id)?;
    let mut runner = load(&dir)?;
    match action {
        "start" => start(&dir, &mut runner),
        "stop" => stop(&dir, &mut runner),
        "service" => set_service(&dir, &mut runner, true),
        "foreground" => set_service(&dir, &mut runner, false),
        "destroy" => {
            stop(&dir, &mut runner)?;
            if dir.join(".service").is_file() {
                set_service(&dir, &mut runner, false)?;
            }
            if dir.join(".runner").is_file() {
                let removal = token(&runner.repo, "remove")?;
                script(
                    &dir,
                    "config.sh",
                    &["remove", "--token", &removal],
                    Some(&removal),
                )?;
            }
            fs::remove_dir_all(&dir).map_err(err)
        }
        _ => Err("Unknown runner operation".into()),
    }
}
fn read_logs(id: &str, offsets: BTreeMap<String, u64>) -> Result<Vec<LogChunk>> {
    let dir = parse_id(id)?;
    load(&dir)?;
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
fn check_update(dev: bool) -> Result<Option<Update>> {
    let releases: Vec<Value> = serde_json::from_str(&gh(&[
        "api",
        &format!("repos/{RELEASE_REPO}/releases?per_page=100"),
    ])?)
    .map_err(err)?;
    let current = semver::Version::parse(&app_version()).map_err(err)?;
    let latest = releases
        .iter()
        .filter(|r| r["draft"] != true && (dev || r["prerelease"] != true))
        .filter_map(|r| {
            let version =
                semver::Version::parse(r["tag_name"].as_str()?.trim_start_matches('v')).ok()?;
            Some((version, r))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    Ok(latest.map(|(version, release)| Update {
        newer: version > current,
        version: version.to_string(),
        url: release["html_url"].as_str().unwrap_or_default().into(),
        prerelease: release["prerelease"] == true,
    }))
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
    background(move || register(input)).await
}
#[tauri::command]
async fn runner_action(id: String, action: String) -> Result<()> {
    background(move || change(&id, &action)).await
}
#[tauri::command]
async fn logs(id: String, offsets: BTreeMap<String, u64>) -> Result<Vec<LogChunk>> {
    background(move || read_logs(&id, offsets)).await
}
#[tauri::command]
async fn auth_status() -> Result<String> {
    background(|| gh(&["api", "user", "--jq", ".login"]).map(|s| s.trim().to_owned())).await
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
async fn update_status(dev: bool) -> Result<Option<Update>> {
    background(move || check_update(dev)).await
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
    checked(command("open").arg(url), "Open release").map(|_| ())
}
fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            snapshot,
            register_runner,
            runner_action,
            logs,
            auth_status,
            get_settings,
            set_settings,
            update_status,
            app_version,
            open_release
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
        let file = dir.join(OUTPUT);
        fs::write(&file, "2026-12-22 01:00:00Z: Running job: test\n2026-12-22 01:00:01Z: Job test completed with result: Suc").unwrap();
        let mut runner = Runner {
            repo: "owner/repo".into(),
            name: "test".into(),
            labels: String::new(),
            pid: None,
            counts: BTreeMap::new(),
        };
        count_jobs(&dir, &mut runner).unwrap();
        assert_eq!(runner.counts.values().map(|c| c.jobs).sum::<u64>(), 0);
        fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap()
            .write_all(b"ceeded\n2026-12-22 01:01:00Z: Job other completed with result: Failed\n")
            .unwrap();
        count_jobs(&dir, &mut runner).unwrap();
        count_jobs(&dir, &mut runner).unwrap();
        assert_eq!(runner.counts.values().map(|c| c.jobs).sum::<u64>(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn repository_paths_reject_traversal() {
        assert!(location("owner/repo", "..").is_err());
        assert!(location("owner/../repo", "test").is_err());
        assert!(location("owner/repo", "test/subfolder").is_err());
        assert!(location("owner/repo", "mac-arm64").is_ok());
    }

    // Opt in only from a Mac signed into a GitHub account that administers the test repository.
    #[test]
    #[ignore]
    fn live_runner_lifecycle() {
        let repo = env::var("RUNNERDECK_TEST_REPO").expect("set RUNNERDECK_TEST_REPO");
        let name = format!("runnerdeck-smoke-{}", std::process::id());
        let dir = location(&repo, &name).unwrap();
        let id = format!("{repo}/{name}");
        let result = (|| -> Result<()> {
            register(Registration {
                repo,
                name,
                labels: "runnerdeck-smoke".into(),
                service: false,
            })?;
            eprintln!("Runner registered");
            change(&id, "start")?;
            thread::sleep(Duration::from_secs(5));
            let runner = load(&dir)?;
            if !foreground_running(&dir, &runner) {
                return Err("Foreground runner not running".into());
            }
            eprintln!("Foreground runner started");
            change(&id, "service")?;
            thread::sleep(Duration::from_secs(3));
            if !service_running(&dir) {
                return Err("LaunchAgent not running".into());
            }
            eprintln!("Converted to running macOS service");
            change(&id, "foreground")?;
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
            change(&id, "stop")?;
            Ok(())
        })();
        if dir.join(META).is_file() {
            change(&id, "destroy").expect("clean up temporary registered runner");
        }
        result.unwrap();
    }
}
