//! Foreground and native service transitions for a verified installation.
use super::*;

pub(super) fn foreground_running(dir: &Path, runner: &Runner) -> bool {
    runner.pid.is_some_and(|pid| pid_matches(dir, pid))
}
pub(super) fn start(dir: &Path, runner: &mut Runner) -> Result<()> {
    if foreground_running(dir, runner) || service_running(dir) {
        return Ok(());
    }
    runner.pid = None;
    cycle::ensure_registration(dir, runner)?;
    cycle::arm(dir, runner, true)?;
    let expected = identity(dir, runner)?;
    resources::prepare(dir, runner);
    if dir.join(".service").is_file() {
        if !service_running(dir) {
            #[cfg(any(windows, target_os = "linux"))]
            if platform::service_stopped(dir)? {
                rotate_owned_log(dir, "runnerdeck-service.log", runner)?;
            }
            platform::service_action(dir, "start")?;
        }
    } else if !foreground_running(dir, runner) {
        runner.pid = None;
        storage::stopped(dir, runner)?;
        verify(dir, &expected)?;
        rotate_owned_log(dir, OUTPUT, runner)?;
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(OUTPUT))
            .map_err(err)?;
        let mut command = platform::foreground_command(dir);
        if !runner.ephemeral {
            command.arg("--once");
        }
        let child = command
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(err)?)
            .stderr(log)
            .spawn()
            .map_err(err)?;
        track_child(dir, runner, child, |dir, runner| {
            verify(dir, &expected)?;
            save(dir, runner)
        })?;
    }
    Ok(())
}
fn track_child(
    dir: &Path,
    runner: &mut Runner,
    mut child: std::process::Child,
    persist: impl FnOnce(&Path, &Runner) -> Result<()>,
) -> Result<()> {
    let pid = child.id();
    runner.pid = Some(pid);
    if let Err(error) = persist(dir, runner) {
        runner.pid = None;
        // foreground_command gives each Unix child a private process group.
        #[cfg(unix)]
        let stopped = if unsafe { libc::kill(-(pid as i32), libc::SIGKILL) } == 0 {
            Ok(())
        } else {
            Err(err(std::io::Error::last_os_error()))
        };
        #[cfg(windows)]
        let stopped = platform::signal_stop(pid);
        if let Err(reason) = stopped {
            let _ = child.kill();
            thread::spawn(move || {
                let _ = child.wait();
            });
            return Err(format!(
                "Could not save PID {pid}: {error}. Verify the process tree stopped: {reason}"
            ));
        }
        child.wait().map_err(err)?;
        return Err(format!(
            "Could not save PID {pid}. Stopped the runner: {error}"
        ));
    }
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
pub(super) fn stop(dir: &Path, runner: &mut Runner) -> Result<()> {
    let expected = identity(dir, runner)?;
    #[cfg(target_os = "macos")]
    let should_stop = !platform::service_stopped(dir)?;
    #[cfg(not(target_os = "macos"))]
    let should_stop = service_running(dir) || (cfg!(windows) && dir.join(".service").is_file());
    if should_stop {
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
    verify(dir, &expected)?;
    runner.pid = None;
    // What the runner logged about the job it was stopped in, before that job is let go.
    let _ = count_jobs(dir, runner);
    if let Some(history) = &mut runner.history {
        history.clear_current();
    }
    save(dir, runner)?;
    cycle::disarm(dir, runner)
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
    if enable && (!was_running || cycle::ticket(dir, runner)?.is_none()) {
        cycle::arm(dir, runner, was_running)?;
    } else if !enable && !was_running {
        cycle::forget(dir)?;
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
    Ephemeral,
    Once,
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
        Action::Ephemeral | Action::Once => cycle::select(dir, runner, action == Action::Ephemeral),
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
            cycle::forget(dir)?;
            fs::remove_dir_all(dir).map_err(err)
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn failed_pid_persistence_and_immediate_exit_leave_no_listener() {
    use std::os::unix::process::CommandExt;
    let mut runner = Runner::default();
    for (script, success) in [("sleep 20", false), ("exit 0", true)] {
        let child = Command::new("/bin/sh")
            .args(["-c", script])
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let result = track_child(Path::new("."), &mut runner, child, |_, r| {
            assert_eq!(r.pid, Some(pid));
            if success {
                Ok(())
            } else {
                Err("simulated disk full".into())
            }
        });
        assert_eq!(result.is_ok(), success);
        assert_eq!(runner.pid, success.then_some(pid));
        for _ in 0..100 {
            if unsafe { libc::kill(pid as i32, 0) } != 0 {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_ne!(unsafe { libc::kill(pid as i32, 0) }, 0);
    }
}
