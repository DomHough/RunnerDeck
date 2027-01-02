pub mod cache;
pub mod completion;
mod evidence;
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
use sysinfo::{ProcessesToUpdate, System};

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    #[default]
    Retain,
    AfterJobs,
    Inactive(u32),
    Limit(u32),
}

#[derive(Default, Serialize)]
pub struct Usage {
    builds: u64,
    checkout: u64,
    tools: u64,
    logs: u64,
    other: u64,
    available: Option<u64>,
    present: bool,
    detached: Vec<String>,
    last_attempt: Option<String>,
    #[serde(skip)]
    latest: u64,
}

impl Usage {
    fn workspace(&self) -> u64 {
        self.builds + self.checkout
    }
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Policy {
    fn validate(self) -> Result<()> {
        match self {
            Self::Inactive(1..=8760) | Self::Limit(1..=100000) | Self::Retain | Self::AfterJobs => {
                Ok(())
            }
            _ => Err("Use 1–8760 hours or 1–100000 GiB".into()),
        }
    }
    fn due(self, usage: &Usage, jobs: u64, now: u64) -> bool {
        (usage.present || usage.workspace() > 0)
            && match self {
                Self::Retain => false,
                Self::AfterJobs => jobs > 0,
                Self::Inactive(hours) => {
                    usage.latest > 0 && now.saturating_sub(usage.latest) >= u64::from(hours) * 3600
                }
                Self::Limit(gib) => usage.workspace() > u64::from(gib) * (1 << 30),
            }
    }
}

static POLICY_LOCK: Mutex<()> = Mutex::new(());

fn check_registration(dir: &Path, runner: &Runner, agent: u64) -> Result<()> {
    if location(&runner.repo, &runner.name)? != dir || registration_id(dir, runner)? != agent {
        return Err("Runner registration changed. Refresh before continuing.".into());
    }
    Ok(())
}

fn target(dir: &Path, expected: &str) -> Result<u64> {
    if is_setting_up(dir) {
        return Err("Runner setup is still in progress".into());
    }
    let runner = verify(dir, expected)?;
    let agent = registration_id(dir, &runner)?;
    check_registration(dir, &runner, agent)?;
    Ok(agent)
}

fn scope(id: Option<String>, expected: Option<String>) -> Result<Option<u64>> {
    match (id, expected) {
        (None, None) => Ok(None),
        (Some(id), Some(expected)) => target(&parse_id(&id)?, &expected).map(Some),
        _ => Err("Invalid policy scope".into()),
    }
}
fn storage_dir() -> Result<PathBuf> {
    #[cfg(test)]
    if let Some(path) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return Ok(path.join("storage"));
    }
    Ok(state_dir()?.join("storage"))
}
fn policy_path(agent: Option<u64>) -> Result<PathBuf> {
    Ok(storage_dir()?.join(match agent {
        Some(id) => format!("runner-{id}.json"),
        None => "default.json".into(),
    }))
}
fn policy(agent: Option<u64>) -> Result<Option<Policy>> {
    let path = policy_path(agent)?;
    if !path.try_exists().map_err(err)? {
        return Ok(None);
    }
    let value: Policy = read_json(&path)?;
    value.validate()?;
    Ok(Some(value))
}
fn effective(agent: u64) -> Result<Policy> {
    match policy(Some(agent))? {
        Some(p) => Ok(p),
        None => Ok(policy(None)?.unwrap_or_default()),
    }
}

#[tauri::command]
pub async fn storage_policy(
    id: Option<String>,
    expected: Option<String>,
) -> Result<(Policy, Option<Policy>)> {
    background(move || {
        Ok((
            policy(None)?.unwrap_or_default(),
            match scope(id, expected)? {
                Some(id) => policy(Some(id))?,
                None => None,
            },
        ))
    })
    .await
}
#[tauri::command]
pub async fn save_storage_policy(
    id: Option<String>,
    expected: Option<String>,
    value: Option<Policy>,
) -> Result<()> {
    background(move || {
        let agent = scope(id, expected)?;
        if agent.is_none() && value.is_none() {
            return Err("A default policy is required".into());
        }
        let path = policy_path(agent)?;
        let _guard = POLICY_LOCK.lock().map_err(err)?;
        let _file = policy_lock()?;
        if let Some(p) = value {
            p.validate()?;
            write_json(&path, &p)?;
        } else if path.try_exists().map_err(err)? {
            fs::remove_file(path).map_err(err)?;
        }
        Ok(())
    })
    .await
}

// Also serialize starts and mode changes from other RunnerDeck instances.
pub(super) fn lifecycle_lock(agent: u64) -> Result<FileLease> {
    file_lock(&format!("runner-{agent}.lock"))
}

fn policy_lock() -> Result<FileLease> {
    file_lock("policies.lock")
}
fn file_lock(name: &str) -> Result<FileLease> {
    let dir = storage_dir()?;
    fs::create_dir_all(&dir).map_err(err)?;
    try_file_lease(&dir.join(name))?
        .ok_or_else(|| "Runner is already being managed. Try again shortly.".into())
}

fn linked(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    m.is_symlink()
}

fn workspace(dir: &Path, runner: &Runner) -> Result<PathBuf> {
    let config: Value = read_json(&dir.join(".runner"))?;
    let (_, repo) = repo_parts(&runner.repo)?;
    if config["workFolder"] != "_work"
        || matches!(
            repo.to_ascii_lowercase().as_str(),
            "_tool"
                | "_temp"
                | "_actions"
                | "_tasks"
                | "_update"
                | "_pipelines"
                | "_toolcache"
                | "_pipelinemapping"
                | "_updatebackup"
        )
        || repo.ends_with('.')
    {
        return Err("Storage management requires a standard, unambiguous _work folder.".into());
    }
    let work = dir.join("_work");
    let path = work.join(repo);
    for ancestor in dir.ancestors().take(4) {
        if linked(&fs::symlink_metadata(ancestor).map_err(err)?) {
            return Err("Linked runner directories are unsupported".into());
        }
    }
    for p in [&work, &path] {
        match fs::symlink_metadata(p) {
            Ok(m) if !linked(&m) && m.is_dir() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            _ => return Err(format!("Unsafe workspace path: {}", p.display())),
        }
    }
    Ok(path)
}

// Count logical bytes once per directory entry. Never descend through links.
fn measure(dir: &Path, workspace: &Path) -> Result<Usage> {
    let mut usage = Usage::default();
    let mut stack = vec![(dir.to_owned(), false)];
    #[cfg(unix)]
    let device = std::os::unix::fs::MetadataExt::dev(&fs::metadata(dir).map_err(err)?);
    while let Some((parent, build)) = stack.pop() {
        for entry in fs::read_dir(&parent).map_err(err)? {
            let entry = entry.map_err(err)?;
            let path = entry.path();
            if path == workspace {
                usage.present = true;
            }
            if parent == dir
                && entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".runnerdeck-clean-")
            {
                usage.detached.push(path.display().to_string());
            }
            let m = match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                r => r.map_err(err)?,
            };
            if linked(&m) {
                #[cfg(windows)]
                if path.starts_with(workspace) {
                    return Err("Workspace contains a reparse point".into());
                }
                continue;
            }
            #[cfg(unix)]
            if std::os::unix::fs::MetadataExt::dev(&m) != device {
                return Err("Runner contains a mounted filesystem".into());
            }
            let rel = path.strip_prefix(dir).map_err(err)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let inside = path.starts_with(workspace);
            let diag = rel.starts_with("_diag");
            if inside || (diag && name.starts_with("Worker_")) {
                usage.latest = usage.latest.max(seconds(m.modified().map_err(err)?));
            }
            if m.is_dir() {
                stack.push((
                    path.clone(),
                    build
                        || (inside
                            && path != workspace
                            && matches!(
                                &*name,
                                "target" | "dist" | "build" | "node_modules" | ".next" | ".gradle"
                            )),
                ));
            } else if m.is_file() {
                let bucket = if inside {
                    if build {
                        &mut usage.builds
                    } else {
                        &mut usage.checkout
                    }
                } else if diag || name.ends_with(".log") {
                    &mut usage.logs
                } else if rel.starts_with("_work/_tool") || rel.starts_with("_work/_actions") {
                    &mut usage.tools
                } else {
                    &mut usage.other
                };
                *bucket += m.len();
            }
        }
    }
    Ok(usage)
}

pub(super) fn stopped(dir: &Path, runner: &Runner) -> Result<()> {
    if foreground_running(dir, runner) || !platform::service_stopped(dir)? {
        return Err("Wait for all jobs to finish and stop the runner first.".into());
    }
    no_runner_processes(dir, runner)
}

pub(super) fn no_runner_processes(dir: &Path, runner: &Runner) -> Result<()> {
    // A detached worker can outlive its listener. Don't rely on the saved PID.
    let mut system = System::new();
    if system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::nothing()
            .without_tasks()
            .with_exe(sysinfo::UpdateKind::Always),
    ) == 0
    {
        return Err("Could not verify local runner processes".into());
    }
    if runner
        .pid
        .is_some_and(|pid| system.process(sysinfo::Pid::from_u32(pid)).is_some())
    {
        return Err("Runner process ID is still in use. Verify the runner has stopped.".into());
    }
    let installation = dir
        .canonicalize()
        .map_err(err)?
        .to_string_lossy()
        .to_lowercase();
    for process in system.processes().values() {
        let name = process.name().to_string_lossy().to_lowercase();
        if name.starts_with("runner.worker")
            || name.starts_with("runner.listener")
            || name.starts_with("runner.service")
        {
            let exe = process
                .exe()
                .ok_or("Could not identify a local runner process")?;
            let exe = exe.canonicalize().map_err(err)?;
            if Path::new(&exe.to_string_lossy().to_lowercase()).starts_with(&installation) {
                return Err("A local runner process is still active.".into());
            }
        }
    }
    Ok(())
}

fn verify_offline(status: Result<Value>) -> Result<()> {
    let status = status.map_err(|e| format!("Cannot verify job status with GitHub: {e}"))?;
    if status["busy"].as_bool() != Some(false) || status["status"] != "offline" {
        return Err(
            "GitHub must report the runner offline with no active job. Try again later.".into(),
        );
    }
    Ok(())
}

fn clean(dir: &Path, expected: &str, automatic: bool) -> Result<()> {
    let slot = entry(dir)?;
    let _guard = slot
        .operation
        .try_lock()
        .map_err(|_| "Runner is busy. Try again later.")?;
    let _lease = installation_lock(dir)?;
    let agent = target(dir, expected)?;
    clean_checked(
        dir,
        agent,
        automatic,
        |runner, _| preflight::remote(dir, runner),
        stopped,
    )
}

fn clean_checked(
    dir: &Path,
    agent: u64,
    automatic: bool,
    fetch: impl FnOnce(&Runner, u64) -> Result<Value>,
    check_local: impl Fn(&Path, &Runner) -> Result<()>,
) -> Result<()> {
    let mut runner = load(dir)?;
    let _exclusive = lifecycle_lock(agent)?;
    check_registration(dir, &runner, agent)?;
    let path = workspace(dir, &runner)?;
    if !path.try_exists().map_err(err)? {
        return Ok(());
    }
    let rule = if automatic {
        effective(agent)?
    } else {
        Policy::Retain
    };
    if automatic
        && (rule == Policy::Retain
            || (matches!(rule, Policy::AfterJobs | Policy::Limit(_)) && completion::managed(dir)?))
    {
        return Ok(());
    }
    check_local(dir, &runner)?;
    count_jobs(dir, &mut runner)?;
    let jobs: u64 = runner.counts.values().map(|c| c.jobs).sum();
    let marker = marker_path(agent)?;
    let last: u64 = if rule == Policy::AfterJobs && marker.try_exists().map_err(err)? {
        read_json(&marker)?
    } else {
        0
    };
    if rule == Policy::AfterJobs && jobs <= last {
        return Ok(());
    }
    let before = evidence::inspect(dir, &path, rule)?;
    if automatic && !before.due(rule, jobs.saturating_sub(last)) {
        return Ok(());
    }
    verify_offline(fetch(&runner, agent))?;
    check_local(dir, &runner)?;
    if workspace(dir, &runner)? != path || evidence::inspect(dir, &path, rule)? != before {
        return Err("Workspace changed while checking job status. Cleanup skipped.".into());
    }
    let detached = {
        let _guard = POLICY_LOCK.lock().map_err(err)?;
        let _file = policy_lock()?;
        verify(dir, &format!("{}:{agent}", runner.generation))?;
        if automatic
            && (effective(agent)? != rule
                || (matches!(rule, Policy::AfterJobs | Policy::Limit(_))
                    && completion::managed(dir)?))
        {
            return Ok(());
        }
        if workspace(dir, &runner)? != path {
            return Err("Workspace changed".into());
        }
        detach(dir, &path, &marker, jobs)?
    };
    evidence::remove(dir, &detached, rule, before)?;
    record(agent, "Workspace cleared")
}

fn marker_path(agent: u64) -> Result<PathBuf> {
    Ok(storage_dir()?.join(format!("cleaned-{agent}.json")))
}
fn attempt_path(agent: u64) -> Result<PathBuf> {
    Ok(storage_dir()?.join(format!("attempt-{agent}.json")))
}
fn record(agent: u64, message: &str) -> Result<()> {
    let path = attempt_path(agent)?;
    if read_json::<String>(&path).as_deref() != Ok(message) {
        write_json(&path, &message)?;
    }
    Ok(())
}
fn detach(dir: &Path, path: &Path, marker: &Path, jobs: u64) -> Result<PathBuf> {
    // Record the boundary before we expose an empty slot for a new checkout.
    // A failed rename leaves the existing files for manual cleanup.
    let detached = dir.join(format!(".runnerdeck-clean-{}", generation()));
    write_json(marker, &jobs)?;
    fs::rename(path, &detached).map_err(err)?;
    Ok(detached)
}

#[tauri::command]
pub async fn runner_storage(id: String, expected: String) -> Result<Usage> {
    background(move || {
        let dir = parse_id(&id)?;
        let runner = verify(&dir, &expected)?;
        let agent = target(&dir, &expected)?;
        let mut usage = measure(&dir, &workspace(&dir, &runner)?)?;
        usage.last_attempt = read_json(&attempt_path(agent)?).ok();
        let disks = sysinfo::Disks::new_with_refreshed_list();
        usage.available = disks
            .list()
            .iter()
            .filter(|disk| dir.starts_with(disk.mount_point()) && disk.total_space() > 0)
            .max_by_key(|disk| disk.mount_point().components().count())
            .map(|disk| disk.available_space());
        Ok(usage)
    })
    .await
}
#[tauri::command]
pub async fn clean_workspace(id: String, expected: String) -> Result<()> {
    background(move || clean(&parse_id(&id)?, &expected, false)).await
}

fn children(path: &Path) -> Vec<PathBuf> {
    directories(path, &mut Vec::new()).unwrap_or_default()
}
#[cfg(target_os = "macos")]
fn recover_service(dir: &Path, expected: &str, label: &str) -> Result<()> {
    let _gate = pause::allow_changes()?;
    let slot = entry(dir)?;
    let _guard = slot.operation.try_lock().map_err(err)?;
    let _lease = installation_lock(dir)?;
    let agent = target(dir, expected)?;
    let _exclusive = lifecycle_lock(agent)?;
    let runner = verify(dir, expected)?;
    // Both the desktop scheduler and the login agent hold the same lifecycle
    // lock, so even simultaneous checks respect the last successful restart.
    let marker = storage_dir()?.join(format!("recovery-{agent}.json"));
    let now = seconds(SystemTime::now());
    if marker.try_exists().map_err(err)? {
        let (last_identity, last): (String, u64) = read_json(&marker)?;
        if last_identity == expected && now >= last && now - last < 600 {
            return Ok(());
        }
    }
    no_runner_processes(dir, &runner)?;
    if cycle::ticket(dir, &runner)?.is_some_and(|t| t.pending(&runner)) {
        return Ok(());
    }
    platform::start_exited(dir, label)?;
    write_json(&marker, &(expected, now))
}

pub fn schedule() {
    thread::spawn(|| loop {
        thread::sleep(Duration::from_secs(60));
        scheduled_pass(false);
    });
}

pub(super) fn scheduled_pass(recovery_only: bool) {
    let Ok(base) = root() else { return };
    #[cfg(target_os = "macos")]
    let mut services = platform::ServiceSnapshot::default();
    for dir in children(&base)
        .iter()
        .flat_map(|o| children(o))
        .flat_map(|r| children(&r))
    {
        let Ok(runner) = load(&dir) else { continue };
        let Ok(agent) = registration_id(&dir, &runner) else {
            continue;
        };
        let expected = format!("{}:{agent}", runner.generation);
        #[cfg(target_os = "macos")]
        if let Some(state) = services.state(&dir) {
            if state == platform::Agent::Exited {
                if let Some(label) = platform::service_label(&dir) {
                    if let Err(e) = recover_service(&dir, &expected, &label) {
                        eprintln!("Recovery deferred for {label}: {e}");
                    }
                }
            }
            continue;
        }
        if recovery_only
            || matches!(effective(agent), Ok(Policy::Retain) | Err(_))
            || foreground_running(&dir, &runner)
            || service_running(&dir)
        {
            continue;
        }
        if let Err(e) = clean(&dir, &expected, true) {
            let _ = record(agent, &e);
            eprintln!("Storage cleanup deferred for {}: {e}", runner.name);
        }
    }
}

#[cfg(test)]
mod tests;

// Registration IDs change after ephemeral jobs. Carry only runner-owned policy
// and cleanup evidence, never a lock or a live worker's lease.
pub(super) fn rebind(dir: &Path, old: u64, new: u64) -> Result<()> {
    if old == new {
        return Ok(());
    }
    let _guard = POLICY_LOCK.lock().map_err(err)?;
    let _file = policy_lock()?;
    let files = [
        (policy_path(Some(old))?, policy_path(Some(new))?),
        (marker_path(old)?, marker_path(new)?),
        (attempt_path(old)?, attempt_path(new)?),
    ];
    for (from, to) in &files {
        if from.try_exists().map_err(err)? {
            let data: Value = read_json(from)?;
            write_json(to, &data)?;
        }
    }
    completion::rebind(dir, old, new)?;
    for (old_path, _) in files {
        let _ = fs::remove_file(old_path);
    }
    Ok(())
}
