//! Foreground and native service transitions for a verified installation.
use super::*;

pub(super) fn foreground_running(dir: &Path, runner: &Runner) -> bool {
    runner.pid.is_some_and(|pid| pid_matches(dir, pid))
}
pub(super) fn start(dir: &Path, runner: &mut Runner) -> Result<()> {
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
pub(super) fn stop(dir: &Path, runner: &mut Runner) -> Result<()> {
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
pub(super) fn set_service(dir: &Path, runner: &mut Runner, enable: bool) -> Result<()> {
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
    #[cfg(windows)]
    conversion::switch(dir, runner, enable, was_running)?;
    #[cfg(not(windows))]
    {
        stop(dir, runner)?;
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
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    Start,
    Stop,
    Service,
    Foreground,
    Destroy,
}

pub(super) fn change(
    dir: &Path,
    runner: &mut Runner,
    action: Action,
    expected: &str,
) -> Result<()> {
    if is_setting_up(dir) {
        return Err("This runner is still being set up".into());
    }
    let _exclusive = if dir.join(".runner").is_file() {
        Some(storage::lifecycle_lock(registration_id(dir, runner)?)?)
    } else {
        None
    };
    match action {
        Action::Start => start(dir, runner),
        Action::Stop => stop(dir, runner),
        Action::Service => set_service(dir, runner, true),
        Action::Foreground => set_service(dir, runner, false),
        Action::Destroy => {
            #[cfg(windows)]
            if dir.join(".service").is_file() {
                platform::require_admin()?;
            }
            stop(dir, runner)?;
            #[cfg(not(windows))]
            if dir.join(".service").is_file() {
                set_service(dir, runner, false)?;
            }
            verify(dir, expected)?;
            if dir.join(".runner").is_file() {
                unregister_runner(dir, runner)?;
            }
            verify(dir, &format!("{}:partial", runner.generation))?;
            fs::remove_dir_all(dir).map_err(err)
        }
    }
}
