pub mod completion;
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
        usage.workspace() > 0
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
pub fn lifecycle_lock(agent: u64) -> Result<fs::File> {
    let dir = storage_dir()?;
    fs::create_dir_all(&dir).map_err(err)?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(format!("runner-{agent}.lock")))
        .map_err(err)?;
    file.try_lock()
        .map_err(|_| "Runner is already being managed. Try again shortly.")?;
    Ok(file)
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

fn stopped(dir: &Path, runner: &Runner) -> Result<()> {
    if foreground_running(dir, runner) || !platform::service_stopped(dir)? {
        return Err("Wait for all jobs to finish and stop the runner first.".into());
    }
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
            || (matches!(rule, Policy::AfterJobs | Policy::Limit(_))
                && completion::configured(dir)?))
    {
        return Ok(());
    }
    check_local(dir, &runner)?;
    count_jobs(dir, &mut runner)?;
    let jobs: u64 = runner.counts.values().map(|c| c.jobs).sum();
    let marker = storage_dir()?.join(format!("cleaned-{agent}.json"));
    let last: u64 = if rule == Policy::AfterJobs && marker.try_exists().map_err(err)? {
        read_json(&marker)?
    } else {
        0
    };
    if rule == Policy::AfterJobs && jobs <= last {
        return Ok(());
    }
    let usage = measure(dir, &path)?;
    if automatic
        && !rule.due(
            &usage,
            jobs.saturating_sub(last),
            seconds(SystemTime::now()),
        )
    {
        return Ok(());
    }
    verify_offline(fetch(&runner, agent))?;
    check_local(dir, &runner)?;
    verify(dir, &format!("{}:{agent}", runner.generation))?;
    let _policy_guard = POLICY_LOCK.lock().map_err(err)?;
    if automatic && effective(agent)? != rule {
        return Ok(());
    }
    if workspace(dir, &runner)? != path {
        return Err("Workspace changed".into());
    }
    let detached = detach(dir, &path)?;
    drop(_policy_guard);
    let recorded = write_json(&marker, &jobs);
    remove_detached(&detached)?;
    recorded.map_err(|e| format!("Workspace cleared but job count could not be recorded: {e}"))
}

fn detach(dir: &Path, path: &Path) -> Result<PathBuf> {
    // Detach in one same-filesystem rename. Never recurse into a newly created checkout.
    let detached = dir.join(format!(
        ".runnerdeck-clean-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(err)?
            .as_nanos()
    ));
    fs::rename(path, &detached).map_err(err)?;
    Ok(detached)
}

fn remove_detached(detached: &Path) -> Result<()> {
    fs::remove_dir_all(detached)
        .map_err(|e| format!("Incomplete cleanup at {}: {e}", detached.display()))
}

#[tauri::command]
pub async fn runner_storage(id: String, expected: String) -> Result<Usage> {
    background(move || {
        let dir = parse_id(&id)?;
        let runner = verify(&dir, &expected)?;
        target(&dir, &expected)?;
        let mut usage = measure(&dir, &workspace(&dir, &runner)?)?;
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
pub fn schedule() {
    thread::spawn(|| loop {
        thread::sleep(Duration::from_secs(60));
        let Ok(base) = root() else { continue };
        for dir in children(&base)
            .iter()
            .flat_map(|o| children(o))
            .flat_map(|r| children(&r))
        {
            let Ok(runner) = load(&dir) else { continue };
            let Ok(agent) = registration_id(&dir, &runner) else {
                continue;
            };
            if matches!(effective(agent), Ok(Policy::Retain) | Err(_))
                || foreground_running(&dir, &runner)
                || service_running(&dir)
            {
                continue;
            }
            if let Err(e) = clean(&dir, &format!("{}:{agent}", runner.generation), true) {
                eprintln!("Storage cleanup deferred for {}: {e}", runner.name);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn status(state: &str, busy: bool) -> Result<Value> {
        serde_json::from_value(
            serde_json::json!({"id":42,"name":"build","busy":busy,"status":state,"labels":[]}),
        )
        .map_err(err)
    }
    #[test]
    fn thresholds() {
        let usage = Usage {
            builds: 1 << 30,
            latest: 100,
            ..Default::default()
        };
        assert!(!Policy::Retain.due(&usage, 1, 90000));
        assert!(!Policy::AfterJobs.due(&usage, 0, 90000));
        assert!(Policy::AfterJobs.due(&usage, 1, 100));
        assert!(!Policy::Inactive(1).due(&usage, 2, 3699));
        assert!(Policy::Inactive(1).due(&usage, 2, 3700));
        assert!(!Policy::Limit(1).due(&usage, 0, 0));
        assert!(Policy::Limit(1).due(
            &Usage {
                checkout: 1,
                ..usage
            },
            0,
            0
        ));
        assert!(Policy::Limit(0).validate().is_err());
        assert!(Policy::Inactive(0).validate().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn detects_detached_worker_without_saved_pid() {
        let dir = env::temp_dir().join(format!(
            "rd-worker-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("bin")).unwrap();
        let exe = dir.join("bin/Runner.Worker");
        fs::copy("/bin/sleep", &exe).unwrap();
        let runner = Runner {
            repo: "owner/project".into(),
            name: "build".into(),
            labels: String::new(),
            pid: None,
            ..Default::default()
        };
        let mut worker = Command::new(&exe).arg("30").spawn().unwrap();
        thread::sleep(Duration::from_millis(100));
        let result = stopped(&dir, &runner);
        let _ = worker.kill();
        worker.wait().unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            result,
            Err("A local runner process is still active.".into())
        );
    }

    #[test]
    fn cleanup_safety_and_scope() {
        let base = env::temp_dir().join(format!(
            "rd-storage-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        TEST_ROOT.with(|r| *r.borrow_mut() = Some(base.clone()));
        let dir = location("owner/project", "build").unwrap();
        let path = dir.join("_work/project");
        fs::create_dir_all(path.join("project/target")).unwrap();
        fs::create_dir_all(dir.join("_work/_tool")).unwrap();
        fs::write(path.join("project/target/bin"), "12345").unwrap();
        fs::write(path.join("project/source"), "abc").unwrap();
        fs::write(dir.join("_work/_tool/node"), "1234").unwrap();
        fs::write(dir.join(OUTPUT), "12").unwrap();
        let config = |folder: &str, id: u64| {
            fs::write(dir.join(".runner"),serde_json::json!({"agentId":id,"agentName":"build","gitHubUrl":"https://github.com/owner/project","workFolder":folder}).to_string()).unwrap()
        };
        config("_work", 42);
        let mut runner = Runner {
            repo: "owner/project".into(),
            name: "build".into(),
            labels: String::new(),
            pid: None,
            ..Default::default()
        };
        runner.counts.insert(
            "history".into(),
            LogCount {
                jobs: 1,
                ..Default::default()
            },
        );
        save(&dir, &runner).unwrap();
        let outside = base.join("keep");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("data"), "preserve").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, path.join("link")).unwrap();
        let usage = measure(&dir, &path).unwrap();
        assert_eq!(
            (usage.builds, usage.checkout, usage.tools, usage.logs),
            (5, 3, 4, 2)
        );
        let idle = |_: &Path, _: &Runner| Ok(());
        let offline = |_: &Runner, _| status("offline", false);
        fs::write(dir.join(".service"), "invalid").unwrap();
        assert!(clean_checked(&dir, 42, false, offline, stopped).is_err());
        fs::remove_file(dir.join(".service")).unwrap();
        let held = lifecycle_lock(42).unwrap();
        assert!(clean_checked(&dir, 42, false, offline, idle).is_err());
        drop(held);
        assert_eq!(effective(42).unwrap(), Policy::Retain);
        write_json(&policy_path(None).unwrap(), &Policy::AfterJobs).unwrap();
        assert_eq!(effective(42).unwrap(), Policy::AfterJobs);
        write_json(&policy_path(Some(42)).unwrap(), &Policy::Retain).unwrap();
        clean_checked(&dir, 42, true, offline, idle).unwrap();
        assert!(path.exists());
        fs::remove_file(policy_path(Some(42)).unwrap()).unwrap();
        for automatic in [false, true] {
            assert!(
                clean_checked(&dir, 42, automatic, |_, _| status("offline", true), idle).is_err()
            );
            assert!(
                clean_checked(&dir, 42, automatic, |_, _| status("online", false), idle).is_err()
            );
            assert!(
                clean_checked(&dir, 42, automatic, |_, _| Err("network".into()), idle).is_err()
            );
            assert!(
                clean_checked(&dir, 42, automatic, offline, |_, _| Err("worker".into())).is_err()
            );
            let started = std::cell::Cell::new(false);
            assert!(clean_checked(
                &dir,
                42,
                automatic,
                |_, _| {
                    started.set(true);
                    status("offline", false)
                },
                |_, _| if started.get() {
                    Err("worker started".into())
                } else {
                    Ok(())
                }
            )
            .is_err());
            assert!(clean_checked(
                &dir,
                42,
                automatic,
                |_, _| {
                    config("_work", 43);
                    status("offline", false)
                },
                idle
            )
            .is_err());
            config("../unsafe", 42);
            assert!(clean_checked(&dir, 42, automatic, offline, idle).is_err());
            config("_work", 42);
            assert!(path.join("project/source").exists());
        }
        clean_checked(&dir, 42, true, offline, idle).unwrap();
        assert!(!path.exists());
        fs::create_dir(&path).unwrap();
        fs::write(path.join("new"), "local edit").unwrap();
        clean_checked(&dir, 42, true, offline, idle).unwrap();
        assert!(path.join("new").exists());
        clean_checked(&dir, 42, false, offline, idle).unwrap();
        assert!(!path.exists());
        assert!(
            dir.join("_work/_tool/node").exists()
                && dir.join(OUTPUT).exists()
                && dir.join(".runner").exists()
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, &path).unwrap();
            assert!(clean_checked(&dir, 42, false, offline, idle).is_err());
        }
        assert!(outside.join("data").exists());
        TEST_ROOT.with(|r| *r.borrow_mut() = None);
        fs::remove_dir_all(base).unwrap();
    }
}
