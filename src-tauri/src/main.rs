#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod concurrency;
#[cfg(any(windows, test))]
mod conversion;
mod cycle;
mod github;
mod history;
mod identity;
mod jobs;
mod labels;
mod lifecycle;
mod logs;
mod pause;
mod preflight;
#[cfg(target_os = "macos")]
mod recovery;
mod registration;
mod storage;
mod store;
use identity::{generation, identity, verify};
mod performance;
mod platform;
mod resources;
mod sources;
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
use history::*;
use labels::*;
use lifecycle::*;
use logs::*;
use registration::*;
use store::*;

static SETTINGS_LOCK: Mutex<()> = Mutex::new(());
/// Registration serializes access to the shared download cache.
static SETUP: Mutex<()> = Mutex::new(());
/// Folders being set up. Nothing else may read or change them until they are ready.
static SETTING_UP: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
struct LogCount {
    inode: u64,
    offset: u64,
    pending: String,
    jobs: u64,
}
#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
struct Runner {
    #[serde(default)]
    schema_version: u32,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
    #[serde(default)]
    generation: String,
    repo: String,
    name: String,
    #[serde(default)]
    labels: String,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    ephemeral: bool,
    #[serde(default)]
    registration_change: Option<u64>,
    #[serde(default)]
    counts: BTreeMap<String, LogCount>,
    #[serde(default)]
    history: Option<jobs::History>,
}
#[derive(Clone, Serialize, Hash)]
struct RunnerView {
    identity: String,
    id: String,
    repo: String,
    name: String,
    labels: String,
    path: String,
    service: bool,
    running: bool,
    disconnected: bool,
    jobs: u64,
    current_job: Option<String>,
    current_started: Option<String>,
    current_link: Option<activity::Link>,
    recent: Vec<jobs::Finished>,
    registered: bool,
    ephemeral: bool,
    supervised: bool,
    renewing: bool,
    cycle_error: Option<String>,
}
#[derive(Deserialize)]
struct Registration {
    #[serde(default)]
    ephemeral: bool,
    repo: String,
    name: String,
    labels: String,
    service: bool,
    /// Another copy follows, so the downloaded package is worth keeping.
    #[serde(default)]
    more_copies: bool,
}
#[derive(Deserialize, Serialize, Clone)]
struct LogCursor {
    file: String,
    offset: u64,
}
#[derive(Serialize)]
struct LogChunk {
    source: String,
    cursor: LogCursor,
    data: String,
}
#[derive(Serialize, Hash)]
struct Snapshot {
    revision: String,
    issues: Vec<String>,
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
#[cfg(test)]
thread_local! {static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> = const {std::cell::RefCell::new(None)};}
fn root() -> Result<PathBuf> {
    #[cfg(test)]
    if let Some(path) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return Ok(path);
    }
    Ok(home()?.join("runners"))
}
fn state_dir() -> Result<PathBuf> {
    #[cfg(test)]
    if let Some(root) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return Ok(root.join(".app"));
    }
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
use platform::{pid_matches, service_running};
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
    tauri::async_runtime::spawn_blocking(f).await.map_err(err)?
}
fn with_runner<T>(id: &str, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let slot = entry(&parse_id(id)?)?;
    let _guard = slot.operation.lock().map_err(err)?;
    let _lease = installation_lock(&parse_id(id)?)?;
    work()
}

#[tauri::command]
async fn snapshot(known: Option<String>) -> Result<Option<Snapshot>> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    background(move || {
        let mut snapshot = discover()?;
        let mut hash = DefaultHasher::new();
        snapshot.hash(&mut hash);
        snapshot.revision = format!("{:x}", hash.finish());
        Ok((known.as_ref() != Some(&snapshot.revision)).then_some(snapshot))
    })
    .await
}
#[tauri::command]
async fn register_runner(input: Registration, owner: String) -> Result<RunnerView> {
    let generation = uuid::Uuid::parse_str(&owner).map_err(err)?.to_string();
    tauri::async_runtime::spawn_blocking(move || register(input, generation))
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
async fn add_runner_labels(id: String, identity: String, labels: String) -> Result<()> {
    background(move || with_runner(&id, || add_runner_labels_impl(&id, &identity, &labels))).await
}
#[tauri::command]
async fn remove_runner_label(id: String, identity: String, label: String) -> Result<()> {
    background(move || with_runner(&id, || remove_runner_label_impl(&id, &identity, &label))).await
}
#[tauri::command]
async fn sync_labels(id: String, expected: String) -> Result<labels::Status> {
    tauri::async_runtime::spawn_blocking(move || sync_runner_labels(&id, &expected))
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
async fn runner_action(
    id: String,
    action: Action,
    identity: String,
    accepted: Option<preflight::Warning>,
) -> Result<Option<preflight::Warning>> {
    background(move || {
        let _gate = pause::allow_changes()?;
        with_runner(&id, || preflight::execute(&id, action, &identity, accepted))
    })
    .await
}
#[tauri::command]
async fn logs(
    id: String,
    identity: String,
    offsets: BTreeMap<String, LogCursor>,
    archive: Option<usize>,
) -> Result<Vec<LogChunk>> {
    background(move || {
        let dir = parse_id(&id)?;
        verify(&dir, &identity)?;
        read_logs(&id, offsets, archive)
    })
    .await
}
#[tauri::command]
async fn import_service_events(id: String, identity: String) -> Result<()> {
    background(move || {
        with_runner(&id, || {
            let dir = parse_id(&id)?;
            verify(&dir, &identity)?;
            #[cfg(windows)]
            return platform::sync_windows_service_events(&dir);
            #[cfg(not(windows))]
            Err("Only Windows services have an event log".into())
        })
    })
    .await
}
#[tauri::command]
async fn auth_status() -> std::result::Result<String, github::LoginError> {
    tauri::async_runtime::spawn_blocking(github::login)
        .await
        .map_err(|e| github::LoginError {
            offline: true,
            message: err(e),
        })?
}
#[tauri::command]
async fn get_settings() -> Result<Settings> {
    background(settings).await
}
#[tauri::command]
async fn set_settings(dev_releases: bool) -> Result<Settings> {
    background(move || {
        let _guard = SETTINGS_LOCK.lock().map_err(err)?;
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
    pause::handle_cli();
    resources::handle_cli();
    #[cfg(target_os = "macos")]
    recovery::handle_cli();
    storage::completion::handle_cli();
    storage::schedule();
    forget_downloads();
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(performance::monitor())
        .setup(pause::setup)
        .invoke_handler(tauri::generate_handler![
            pause::global_pause,
            #[cfg(target_os = "macos")]
            recovery::background_recovery,
            snapshot,
            performance::performance_snapshot,
            performance::performance_history,
            performance::archive::worker_usage,
            resources::resource_manager,
            sources::workflow_sources,
            sources::recent_jobs,
            sources::open_run,
            sources::open_workflow,
            storage::completion::completion_hook,
            storage::runner_storage,
            storage::cache::build_cache,
            storage::cache::sccache_tool,
            storage::storage_policy,
            storage::save_storage_policy,
            storage::clean_workspace,
            register_runner,
            list_repositories,
            add_runner_labels,
            remove_runner_label,
            sync_labels,
            machine_labels,
            runner_job,
            job_queue,
            link_history,
            step_output,
            open_job,
            open_repo,
            runner_action,
            logs,
            import_service_events,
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
        .build(tauri::generate_context!())
        .expect("RunnerDeck failed to start")
        .run(|_, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                pause::continue_after_exit();
            }
        });
}

#[cfg(test)]
mod tests;
