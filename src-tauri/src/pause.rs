//! A machine-wide pause for this user's managed installations. Persist the
//! restore plan before touching any service, then checkpoint each transition.
use super::*;
#[cfg(all(test, unix))]
mod live;
mod startup;
mod tray;
pub use tray::setup;
const FLAG: &str = "--runnerdeck-pause-timer";

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Target {
    id: String,
    identity: String,
    service: Option<String>,
    automatic: bool,
    running: bool,
    inhibited: bool,
    stopped: bool,
    error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Pause {
    revision: String,
    until: Option<u64>,
    immediate: bool,
    resuming: bool,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Request {
    Pause,
    Extend,
    Resume,
    Force,
    Finish,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn pause_dir() -> Result<PathBuf> {
    #[cfg(test)]
    if let Some(dir) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return Ok(dir.join(".pause"));
    }
    state_dir()
}
pub(super) fn login(on: bool) -> Result<()> {
    #[cfg(test)]
    if TEST_ROOT.with(|r| r.borrow().is_some()) {
        return Ok(());
    }
    if !on && cycle::has_records(true) {
        return Ok(());
    }
    startup::login(on)
}
pub(super) fn release_login() -> Result<()> {
    if read()?.is_none() {
        login(false)?;
    }
    Ok(())
}
fn path() -> Result<PathBuf> {
    Ok(pause_dir()?.join("pause.json"))
}
fn read() -> Result<Option<Pause>> {
    let file = path()?;
    if file.try_exists().map_err(err)? {
        read_json(&file).map(Some)
    } else {
        Ok(None)
    }
}
fn lock() -> Result<FileLease> {
    fs::create_dir_all(pause_dir()?).map_err(err)?;
    try_file_lease(&path()?.with_extension("lock"))?
        .ok_or_else(|| "RunnerDeck is changing runner state. Try again shortly.".into())
}

// Multiple independent operations can proceed together, but the restore plan
// must never be captured halfway through a registration or a mode switch.
pub fn allow_changes() -> Result<fs::File> {
    fs::create_dir_all(pause_dir()?).map_err(err)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path()?.with_extension("lock"))
        .map_err(err)?;
    file.try_lock_shared()
        .map_err(|_| "RunnerDeck is changing runner state. Try again shortly.")?;
    if requested()? || path()?.try_exists().map_err(err)? {
        return Err("Resume all runners before changing runners or startup modes.".into());
    }
    Ok(file)
}

fn capture(view: RunnerView) -> Result<Target> {
    let dir = parse_id(&view.id)?;
    let runner = cycle::verify_pause(&dir, &view.identity)?;
    let service = if view.service {
        Some(platform::service_label(&dir).ok_or("Cannot identify runner service")?)
    } else {
        None
    };
    let automatic = match &service {
        Some(label) => startup::automatic(&dir, label)?,
        None => false,
    };
    let running = service_running(&dir) || foreground_running(&dir, &runner);
    let wanted = cycle::ticket(&dir, &runner)?.is_some_and(|t| t.pending(&runner));
    Ok(Target {
        id: view.id,
        identity: view.identity,
        service,
        automatic,
        running: running || wanted,
        inhibited: !automatic,
        stopped: !running && platform::service_stopped(&dir)?,
        error: None,
    })
}

fn deadline(base: u64, minutes: Option<u32>) -> Result<Option<u64>> {
    minutes
        .map(|m| {
            if m == 0 {
                return Err("Enter at least one minute".into());
            }
            base.checked_add(u64::from(m) * 60)
                .ok_or_else(|| "Invalid pause duration".into())
        })
        .transpose()
}

impl Pause {
    fn begin_resume(&mut self) {
        self.resuming = true;
        for target in &mut self.targets {
            target.error = None;
        }
    }
    fn due(&self) -> bool {
        self.until.is_some_and(|t| t <= now())
    }
    fn update(&mut self, request: Request, minutes: Option<u32>) -> Result<()> {
        if self.resuming
            && matches!(request, Request::Finish)
            && self.targets.iter().all(|t| t.error.is_some())
        {
            for target in &self.targets {
                let dir = parse_id(&target.id)?;
                if let Ok(runner) = cycle::verify_pause(&dir, &target.identity) {
                    with_runner(&target.id, || cycle::disarm(&dir, &runner))?;
                }
            }
            self.targets.clear();
            self.revision = generation();
            return Ok(());
        }
        if self.resuming || self.due() {
            return Err("Runners are already resuming.".into());
        }
        match request {
            Request::Resume => self.begin_resume(),
            Request::Finish => return Err("Wait for runner restoration to finish.".into()),
            Request::Force => self.immediate = true,
            Request::Extend => self.until = deadline(self.until.unwrap_or_else(now), minutes)?,
            Request::Pause => return Err("Runners are already paused.".into()),
        }
        self.revision = generation();
        Ok(())
    }
}

fn apply(request: Request, minutes: Option<u32>, immediate: bool) -> Result<Pause> {
    let _gate = lock()?;
    apply_locked(request, minutes, immediate)
}
fn apply_locked(request: Request, minutes: Option<u32>, immediate: bool) -> Result<Pause> {
    let mut plan = read()?;
    let creating = plan.is_none();
    if let Some(existing) = &mut plan {
        existing.update(request, minutes)?;
    } else if matches!(request, Request::Pause) {
        let snapshot = discover_for_pause()?;
        if !snapshot.issues.is_empty() {
            return Err(snapshot.issues.join("\n"));
        }
        let targets = snapshot
            .runners
            .into_iter()
            .filter(|r| r.registered)
            .map(capture)
            .collect::<Result<Vec<_>>>()?;
        let until = deadline(now(), minutes)?;
        login(true)?;
        plan = Some(Pause {
            revision: generation(),
            until,
            immediate,
            resuming: false,
            targets,
        });
    }
    let plan = plan.ok_or("There is no active pause.")?;
    if let Err(e) = write_json(&path()?, &plan) {
        if creating {
            let _ = login(false);
        }
        return Err(e);
    }
    Ok(plan)
}

// Suppress the next launch as soon as the request arrives, including when
// an ephemeral runner is still exchanging credentials with GitHub.
fn request_lock() -> Result<Option<FileLease>> {
    fs::create_dir_all(pause_dir()?).map_err(err)?;
    try_file_lease(&path()?.with_extension("request"))
}
pub(super) fn requested() -> Result<bool> {
    Ok(request_lock()?.is_none())
}

#[tauri::command]
pub async fn global_pause(
    request: Option<Request>,
    minutes: Option<u32>,
    immediate: Option<bool>,
) -> Result<Option<Pause>> {
    background(move || match request {
        Some(Request::Pause) => {
            let _intent = request_lock()?.ok_or("A pause is already being requested")?;
            for _ in 0..300 {
                if let Ok(_gate) = lock() {
                    return apply_locked(Request::Pause, minutes, immediate.unwrap_or(false))
                        .map(Some);
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err("A runner operation is still in progress. Please retry the pause.".into())
        }
        Some(action) => apply(action, minutes, immediate.unwrap_or(false)).map(Some),
        None => read(),
    })
    .await
}

impl Target {
    fn transition(&mut self, plan: &Pause, inhibit_only: bool) -> Result<()> {
        let dir = parse_id(&self.id)?;
        let runner = cycle::verify_pause(&dir, &self.identity)?;
        if self.service != platform::service_label(&dir)
            || self.service.is_some() != dir.join(".service").try_exists().map_err(err)?
        {
            return Err("Service registration changed".into());
        }
        let resume = plan.resuming;
        if let Some(label) = &self.service {
            if self.automatic && (resume || inhibit_only) {
                let _lease = storage::lifecycle_lock(cycle::agent(&dir, &runner)?)?;
                if !resume || !startup::automatic(&dir, label)? {
                    startup::set(&dir, label, resume)?;
                }
                self.inhibited = !resume;
            }
        }
        if inhibit_only {
            return Ok(());
        }
        let running = foreground_running(&dir, &runner) || service_running(&dir);
        if resume {
            if self.running && !running {
                let mut current = cycle::verify_pause(&dir, &self.identity)?;
                if !dir.join(".runner").try_exists().map_err(err)? {
                    let result = cycle::ensure_registration(&dir, &mut current);
                    if cycle::ticket(&dir, &current)?.is_some() {
                        self.identity = identity(&dir, &current)?;
                    }
                    result?;
                }
                change(&dir, &mut current, Action::Start, &self.identity)?;
            }
            return Ok(());
        }
        if !running && platform::service_stopped(&dir)? {
            storage::stopped(&dir, &runner)?;
            self.stopped = true;
            return Ok(());
        }
        if !running {
            storage::no_runner_processes(&dir, &runner)?;
        } else if !plan.immediate {
            let mut local = runner;
            count_jobs(&dir, &mut local)?;
            if local.history.as_ref().is_some_and(|h| h.current.is_some()) {
                return Err("Waiting for the current job to finish".into());
            }
            let remote = preflight::remote(&dir, &local).ok();
            count_jobs(&dir, &mut local)?;
            if let Some(warning) = preflight::warning(
                local.history.as_ref(),
                remote.and_then(|data| data["busy"].as_bool()),
            ) {
                return Err(warning.pause_reason().into());
            }
        }
        // A slow network response may arrive after an extension or resume.
        if plan.due() || read()?.is_none_or(|active| active.revision != plan.revision) {
            return Err("Pause changed".into());
        }
        let mut current = cycle::verify_pause(&dir, &self.identity)?;
        change(&dir, &mut current, Action::Stop, &self.identity)?;
        storage::stopped(&dir, &current)?;
        self.stopped = true;
        Ok(())
    }
}

// The worker lease excludes duplicate desktop instances and the login helper.
// Control requests remain available while GitHub or the OS is responding.
fn pass() -> Result<()> {
    let Some(mut plan) = read()? else {
        return Ok(());
    };
    let Some(_worker) = try_file_lease(&path()?.with_extension("worker"))? else {
        return Ok(());
    };
    let Some(current) = read()? else {
        return Ok(());
    };
    if current != plan {
        return Ok(());
    }
    if !plan.resuming && plan.due() {
        let _gate = lock()?;
        if read()?.as_ref() != Some(&plan) {
            return Ok(());
        }
        plan.begin_resume();
        write_json(&path()?, &plan)?;
    }
    let resume = plan.resuming;
    // Inhibit startup for the whole fleet before waiting for busy jobs.
    for inhibit_only in [true, false] {
        for target in plan.targets.clone() {
            if inhibit_only && (resume || target.inhibited)
                || !inhibit_only
                    && !resume
                    && (!target.inhibited || target.stopped && target.error.is_none())
            {
                continue;
            }
            if !resume && plan.due() {
                return Ok(());
            }
            let mut next = target.clone();
            let result = with_runner(&target.id, || next.transition(&plan, inhibit_only));
            next.error = result.err();
            let _gate = lock()?;
            let Some(mut latest) = read()? else {
                return Ok(());
            };
            if latest.revision != plan.revision {
                return Ok(());
            }
            if resume && next.error.is_none() {
                latest.targets.retain(|t| t.id != target.id);
            } else if next != target {
                if let Some(slot) = latest.targets.iter_mut().find(|t| t.id == target.id) {
                    *slot = next;
                }
            }
            if latest != plan {
                write_json(&path()?, &latest)?;
            }
            plan = latest;
        }
    }
    if resume && plan.targets.is_empty() {
        let _gate = lock()?;
        if read()?.as_ref() != Some(&plan) {
            return Ok(());
        }
        if let Err(e) = login(false) {
            // An orphaned login check exits immediately without a plan.
            eprintln!("RunnerDeck timer cleanup: {e}");
        }
        fs::remove_file(path()?).map_err(err)?;
    }
    Ok(())
}

fn monitor(headless: bool, mut status: impl FnMut(Option<&Pause>)) {
    let mut last = None;
    let mut retry = 0;
    loop {
        let state = read();
        if let Ok(plan) = &state {
            status(plan.as_ref());
        }
        match state {
            Ok(None) => {
                if !cycle::poll() && headless {
                    break;
                }
            }
            Ok(Some(plan))
                if headless
                    && !plan.resuming
                    && plan.until.is_none()
                    && plan.targets.iter().all(|t| t.stopped && t.inhibited) =>
            {
                break
            }
            Ok(Some(plan))
                if last.as_ref() != Some(&plan.revision)
                    || now() >= retry
                    || (!plan.resuming && plan.due()) =>
            {
                last = Some(plan.revision);
                retry = now()
                    + if plan.targets.iter().any(|t| {
                        t.error.as_deref() == Some("Waiting for the current job to finish")
                    }) {
                        3
                    } else {
                        15
                    };
                if let Err(e) = pass() {
                    eprintln!("RunnerDeck pause: {e}");
                    retry = now() + 1;
                }
            }
            Err(e) => eprintln!("RunnerDeck pause: {e}"),
            _ => {}
        }
        thread::sleep(Duration::from_secs(1));
    }
}
pub fn handle_cli() {
    if env::args_os().nth(1).is_some_and(|s| s == FLAG) {
        let Ok(Some(_lease)) =
            pause_dir().and_then(|p| try_file_lease(&p.join("listener-helper.lock")))
        else {
            std::process::exit(0)
        };
        monitor(true, |_| {});
        std::process::exit(0);
    }
}

pub fn continue_after_exit() {
    if cycle::has_records(false)
        || read().is_ok_and(|plan| {
            plan.is_some_and(|p| {
                p.until.is_some()
                    || p.resuming
                    || p.targets.iter().any(|t| !t.stopped || !t.inhibited)
            })
        })
    {
        if let Ok(exe) = env::current_exe() {
            let mut cmd = Command::new(exe);
            platform::configure_command(&mut cmd);
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                cmd.process_group(0);
            }
            if let Err(e) = cmd
                .arg(FLAG)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                eprintln!("Pause timer: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        let base = env::temp_dir().join(generation());
        TEST_ROOT.with(|slot| *slot.borrow_mut() = Some(base.clone()));
        for (name, agent) in [("one", 12), ("two", 13)] {
            let dir = location("org/project", name).unwrap();
            fs::create_dir_all(&dir).unwrap();
            write_json(&dir.join(".runner"),&serde_json::json!({"agentId":agent,"agentName":name,"gitHubUrl":"https://github.com/org/project"})).unwrap();
            save(
                &dir,
                &Runner {
                    repo: "org/project".into(),
                    name: name.into(),
                    generation: generation(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        base
    }
    #[test]
    fn pause_is_exclusive_persistent_and_extendable() {
        let base = fixture();
        let lease = allow_changes().unwrap();
        assert!(apply(Request::Pause, None, false).is_err());
        drop(lease);
        assert!(apply(Request::Pause, Some(0), false).is_err());
        let paused = apply(Request::Pause, Some(15), false).unwrap();
        assert!(allow_changes().is_err());
        assert!(apply(Request::Pause, None, true).is_err());
        let extended = apply(Request::Extend, Some(30), false).unwrap();
        assert_eq!(extended.until.unwrap(), paused.until.unwrap() + 1800);
        apply(Request::Extend, None, false).unwrap();
        pass().unwrap();
        assert!(read().unwrap().unwrap().until.is_none());
        apply(Request::Resume, None, false).unwrap();
        pass().unwrap();
        assert!(read().unwrap().is_none());
        assert!(allow_changes().is_ok());
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn changed_registration_cannot_be_restarted() {
        let base = fixture();
        let mut plan = apply(Request::Pause, None, false).unwrap();
        plan.targets[0].running = true;
        plan.targets[0].identity = generation();
        plan.until = Some(1);
        write_json(&path().unwrap(), &plan).unwrap();
        pass().unwrap();
        let remaining = read().unwrap().unwrap();
        assert!(remaining.resuming);
        assert_eq!(remaining.targets.len(), 1);
        assert!(remaining.targets[0]
            .error
            .as_ref()
            .unwrap()
            .contains("changed"));
        apply(Request::Finish, None, false).unwrap();
        pass().unwrap();
        assert!(read().unwrap().is_none());
        fs::remove_dir_all(base).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn timer_restores_only_the_previously_running_listener() {
        let base = fixture();
        let dir = location("org/project", "one").unwrap();
        fs::write(
            dir.join("run.sh"),
            "trap 'exit 0' TERM\nfor i in {1..300}; do sleep 0.1; done\n",
        )
        .unwrap();
        start(&dir, &mut load(&dir).unwrap()).unwrap();
        let mut active = load(&dir).unwrap();
        active.history = Some(jobs::History {
            current: Some("build".into()),
            ..Default::default()
        });
        save(&dir, &active).unwrap();
        let mut plan = apply(Request::Pause, Some(1), false).unwrap();
        assert!(plan.targets[0].running);
        pass().unwrap();
        assert!(foreground_running(&dir, &load(&dir).unwrap()));
        let waiting = read().unwrap().unwrap();
        assert!(!waiting.targets[0].stopped);
        assert_eq!(
            waiting.targets[0].error.as_deref(),
            Some("Waiting for the current job to finish")
        );
        apply(Request::Force, None, true).unwrap();
        pass().unwrap();
        assert!(load(&dir).unwrap().pid.is_none());
        plan = read().unwrap().unwrap();
        assert!(plan.targets.iter().all(|t| t.stopped));
        plan.until = Some(1);
        write_json(&path().unwrap(), &plan).unwrap();
        pass().unwrap();
        let mut current = load(&dir).unwrap();
        assert!(foreground_running(&dir, &current));
        stop(&dir, &mut current).unwrap();
        assert!(load(&location("org/project", "two").unwrap())
            .unwrap()
            .pid
            .is_none());
        assert!(read().unwrap().is_none());
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn both_modes_wait_for_resume_and_preserve_the_installation() {
        for ephemeral in [false, true] {
            let base = fixture();
            let dir = location("org/project", "one").unwrap();
            let mut runner = load(&dir).unwrap();
            let generation = runner.generation.clone();
            runner.ephemeral = ephemeral;
            runner.labels = "build".into();
            save(&dir, &runner).unwrap();
            let config = |id: u64| serde_json::json!({"agentId":id,"agentName":"one","gitHubUrl":"https://github.com/org/project","workFolder":"_work","ephemeral":ephemeral});
            write_json(&dir.join(".runner"), &config(12)).unwrap();
            fs::create_dir_all(dir.join("_work/project")).unwrap();
            fs::create_dir_all(dir.join("_work/_tool")).unwrap();
            fs::create_dir_all(base.join("cache")).unwrap();
            let files = [
                dir.join("_work/project/checkout"),
                dir.join("_work/_tool/compiler"),
                base.join("cache/deps"),
            ];
            for path in &files {
                fs::write(path, "warm").unwrap();
            }
            let hook = dir.join(".runnerdeck-completion.sh");
            fs::write(&hook,"#!/bin/sh\n# RunnerDeck completion hook v1\n'fixture' --runnerdeck-completed 'org/project/one' 12 || exit 0\n").unwrap();
            let settings = format!(
                "CARGO_HOME={}\nACTIONS_RUNNER_HOOK_JOB_COMPLETED={}\n",
                base.join("cache").display(),
                hook.display()
            );
            fs::write(dir.join(".env"), &settings).unwrap();
            write_json(
                &base.join("storage/runner-12.json"),
                &storage::Policy::Retain,
            )
            .unwrap();
            write_json(&dir.join("next.json"), &config(77)).unwrap();
            fs::write(
                dir.join("config.sh"),
                r#"set -eu
[[ "$*" == *"--ephemeral"* && "$*" == *"--labels build"* && "$*" == *"--work _work"* ]] || exit 1
[[ ! -f offline ]] || exit 2
cp next.json .runner
"#,
            )
            .unwrap();
            fs::write(
                dir.join("run.sh"),
                r#"set -eu
echo "start $*" >> starts
for i in {1..300}; do
  if [[ -f finish ]]; then
    rm finish
    echo "2026-12-22 01:00:01Z: Job build completed with result: Succeeded"
    mkdir -p _diag
    echo "finish job request for job abc with result: Succeeded" >> _diag/Runner_fixture.log
    if [[ "$*" != "--once" ]]; then rm .runner; fi
    exit 0
  fi
  sleep 0.05
done
"#,
            )
            .unwrap();
            start(&dir, &mut runner).unwrap();
            apply(Request::Pause, None, false).unwrap();
            fs::write(dir.join("finish"), "").unwrap();
            for _ in 0..100 {
                if !foreground_running(&dir, &runner) {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            assert!(!foreground_running(&dir, &runner));
            pass().unwrap();
            assert!(read().unwrap().unwrap().targets[0].stopped);
            cycle::poll();
            let first = fs::read_to_string(dir.join("starts")).unwrap();
            assert_eq!(first.lines().count(), 1);
            assert_eq!(first.contains("--once"), !ephemeral);
            let view = discover().unwrap().runners.remove(0);
            assert!(view.registered);
            assert_eq!(view.jobs, 1);
            assert_eq!(view.recent.len(), 1);
            if ephemeral {
                fs::write(dir.join("offline"), "").unwrap();
            }
            apply(Request::Resume, None, false).unwrap();
            pass().unwrap();
            if ephemeral {
                assert!(read().unwrap().unwrap().targets[0].error.is_some());
                assert!(!dir.join(".runner").exists());
                fs::remove_file(dir.join("offline")).unwrap();
                pass().unwrap();
            }
            assert!(read().unwrap().is_none());
            let mut next = load(&dir).unwrap();
            assert!(foreground_running(&dir, &next));
            let agent = if ephemeral { 77 } else { 12 };
            assert_eq!(registration_id(&dir, &next).unwrap(), agent);
            assert_eq!(next.generation, generation);
            assert_eq!(next.history.as_ref().unwrap().recent.len(), 1);
            assert_eq!(fs::read_to_string(dir.join(".env")).unwrap(), settings);
            assert!(fs::read_to_string(&hook)
                .unwrap()
                .contains(&format!("'org/project/one' {agent} ")));
            assert!(base.join(format!("storage/runner-{agent}.json")).is_file());
            for path in &files {
                assert_eq!(fs::read_to_string(path).unwrap(), "warm");
            }
            write_json(&dir.join("next.json"), &config(78)).unwrap();
            fs::write(dir.join("finish"), "").unwrap();
            for _ in 0..100 {
                if !foreground_running(&dir, &next) {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            assert!(!foreground_running(&dir, &next));
            assert!(cycle::poll());
            next = load(&dir).unwrap();
            assert!(foreground_running(&dir, &next));
            assert_eq!(
                registration_id(&dir, &next).unwrap(),
                if ephemeral { 78 } else { 12 }
            );
            assert_eq!(next.counts.values().map(|c| c.jobs).sum::<u64>(), 2);
            assert_eq!(next.history.as_ref().unwrap().recent.len(), 2);
            stop(&dir, &mut next).unwrap();
            assert!(!cycle::poll());
            fs::remove_dir_all(base).unwrap();
        }
    }
}
