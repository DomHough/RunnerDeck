//! Admission runs as GitHub's synchronous start hook. A separate process owns
//! the lease until the exact Runner.Worker exits, including on cancellation.
use super::*;
use crate::storage::completion::{hook_worker, read_optional, replace, text_path};
use std::io::{BufRead, BufReader};

const KEY: &str = "ACTIONS_RUNNER_HOOK_JOB_STARTED";
const SCRIPT: &str = if cfg!(windows) {
    ".runnerdeck-start.ps1"
} else {
    ".runnerdeck-start.sh"
};
const OWNER: &str = "# RunnerDeck job admission v1";
const START: &str = "--runnerdeck-job-start";
const WATCH: &str = "--runnerdeck-watch-job";
const SYNC: &str = "--sync-resource-hooks";

#[derive(Default, Serialize)]
pub(super) struct Summary {
    configured: usize,
    restart: Vec<String>,
    warnings: Vec<String>,
}

fn script(id: &str, agent: u64, exe: &Path) -> Result<String> {
    let exe = text_path(exe)?;
    #[cfg(unix)]
    return Ok(format!("#!/bin/sh\n{OWNER}\n'{}' {START} '{id}' {agent} || echo '::warning::RunnerDeck unavailable. Continuing without resource management.'\nexit 0\n",exe.replace('\'',"'\\''")));
    #[cfg(windows)]
    return Ok(format!("{OWNER}\r\ntry {{ & '{}' {START} '{id}' {agent} | Out-Host; if ($LASTEXITCODE -ne 0) {{ throw 'unavailable' }} }} catch {{ Write-Output '::warning::RunnerDeck unavailable. Continuing without resource management.' }}\r\nexit 0\r\n",exe.replace('\'',"''")));
}

fn key(line: &str) -> bool {
    line.trim_start_matches('\u{feff}')
        .split('=')
        .next()
        .is_some_and(|k| k.trim().eq_ignore_ascii_case(KEY))
}

// Called under the same installation lease as registration and cleanup hooks.
fn install(dir: &Path, runner: &Runner, enabled: bool) -> Result<bool> {
    safe_location(dir)?;
    let agent = registration_id(dir, runner)?;
    let id = format!("{}/{}", runner.repo, runner.name);
    if parse_id(&id)? != dir {
        return Err("Runner folder mismatch".into());
    }
    let file = dir.join(SCRIPT);
    let setting = format!("{KEY}={}", text_path(&file)?);
    let envfile = dir.join(".env");
    let mut contents = read_optional(&envfile)?;
    let entries: Vec<_> = contents.lines().filter(|l| key(l)).collect();
    if !entries.is_empty() && entries != [setting.as_str()] {
        return Err("Another job-start hook is configured. Left unchanged.".into());
    }
    let installed = !entries.is_empty();
    if !installed && !enabled {
        return Ok(false);
    }
    let old = read_optional(&file)?;
    if (file.try_exists().map_err(err)? || installed) && !old.lines().take(2).any(|l| l == OWNER) {
        return Err("Unrecognised or missing start script. Left unchanged.".into());
    }
    if enabled {
        let body = script(&id, agent, &env::current_exe().map_err(err)?)?;
        if old != body {
            replace(&file, &body, 0o700)?
        }
        if installed {
            return Ok(false);
        }
        if !contents.is_empty() && !contents.ends_with('\n') {
            contents.push('\n')
        }
        contents.push_str(&setting);
        contents.push('\n');
    } else {
        // Keep a valid script for listeners still holding the previous path.
        contents = contents.split_inclusive('\n').filter(|l| !key(l)).collect();
    }
    replace(&envfile, &contents, 0o600)?;
    Ok(true)
}

fn enabled() -> Result<bool> {
    let path = state_dir()?.join("resources/state.json");
    Ok(path.try_exists().map_err(err)? && read_json::<State>(&path)?.profile != Profile::Off)
}

pub(crate) fn prepare(dir: &Path, runner: &Runner) {
    // The recovery executable is a copy which may predate the desktop app.
    if env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--recover-services")
    {
        return;
    }
    if let Err(e) = enabled().and_then(|on| install(dir, runner, on)) {
        eprintln!("RunnerDeck job management unchanged: {e}");
    }
}

pub(super) fn sync() -> Result<Summary> {
    let snapshot = discover()?;
    let mut summary = Summary {
        warnings: snapshot.issues,
        ..Default::default()
    };
    for row in snapshot.runners.into_iter().filter(|r| r.registered) {
        let result = with_runner(&row.id, || {
            let dir = parse_id(&row.id)?;
            let runner = verify(&dir, &row.identity)?;
            let on = enabled()?;
            let changed = install(&dir, &runner, on)?;
            if on {
                summary.configured += 1
            }
            if changed && row.running && on {
                summary.restart.push(row.id.clone())
            }
            Ok(())
        });
        if let Err(e) = result {
            summary.warnings.push(format!("{}: {e}", row.id))
        }
    }
    Ok(summary)
}

pub(super) fn alive(sys: &mut System, pid: Pid, born: u64) -> bool {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    sys.process(pid).is_some_and(|p| p.start_time() == born)
}

fn watch(pid: Pid, born: u64) -> Result<()> {
    let dir = state_dir()?.join("resources");
    let Some((mut task, _lease)) = acquire(&dir, Some((pid, born)))? else {
        println!("0");
        return Ok(());
    };
    let start = Instant::now();
    let mut sys = System::new();
    writeln!(std::io::stdout(), "{}", task.threads).map_err(err)?;
    std::io::stdout().flush().map_err(err)?;
    let mut next = Duration::ZERO;
    while alive(&mut sys, pid, born) {
        if start.elapsed() >= next {
            task.seconds = start.elapsed().as_secs();
            sample(&dir, &mut sys, pid, &mut task);
            next = start.elapsed() + Duration::from_secs(3);
        }
        thread::sleep(Duration::from_millis(500));
    }
    task.seconds = start.elapsed().as_secs();
    record(&dir, task);
    Ok(())
}

fn start_job(id: &str, agent: u64) -> Result<()> {
    let dir = parse_id(id)?;
    let runner = load(&dir)?;
    if registration_id(&dir, &runner)? != agent {
        return Err("Registration changed".into());
    }
    if !enabled()? {
        return Ok(());
    }
    let (pid, born) = hook_worker(&dir, SCRIPT)?;
    // Don't pass any GitHub secrets, log handles or process cleanup tokens to
    // the monitor. Allow only runner identity, queue labels and system paths.
    let mut cmd = Command::new(env::current_exe().map_err(err)?);
    cmd.env_clear()
        .current_dir(&dir)
        .env("RUNNER_NAME", &runner.name)
        .env("GITHUB_REPOSITORY", &runner.repo);
    for key in [
        "GITHUB_WORKFLOW",
        "GITHUB_RUN_NUMBER",
        "GITHUB_RUN_ID",
        "GITHUB_HEAD_REF",
        "GITHUB_REF_NAME",
        "GITHUB_REF_TYPE",
        "HOME",
        "XDG_DATA_HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "USERPROFILE",
        "SystemRoot",
        "TEMP",
        "TMP",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let mut child = cmd
        .args([WATCH, &pid.to_string(), &born.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(err)?;
    let mut reply = String::new();
    BufReader::new(child.stdout.take().ok_or("No monitor pipe")?)
        .read_line(&mut reply)
        .map_err(err)?;
    let slots = reply
        .trim()
        .parse::<usize>()
        .map_err(|_| "No allocation from RunnerDeck")?;
    if slots == 0 {
        return Ok(());
    }
    println!("RunnerDeck allocated {slots} build slots for this job.");
    if let Some(path) = env::var_os("GITHUB_ENV") {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(err)?;
        writeln!(file,"RUNNERDECK_JOB_MANAGED=1\nRUNNERDECK_THREADS={slots}\nCARGO_BUILD_JOBS={slots}\nRUST_TEST_THREADS={slots}").map_err(err)?;
    } else {
        println!("::warning::No job environment file. Only concurrency is managed.");
    }
    Ok(())
}

pub(super) fn handle_cli() {
    let mut args = env::args_os().skip(1);
    let Some(flag) = args.next() else { return };
    let result = (|| {
        if flag == SYNC {
            println!("{}", serde_json::to_string(&sync()?).map_err(err)?);
            return Ok(());
        }
        let arg = |arg: Option<std::ffi::OsString>| {
            arg.and_then(|v| v.into_string().ok())
                .ok_or("Missing job argument")
        };
        if flag == START {
            start_job(&arg(args.next())?, arg(args.next())?.parse().map_err(err)?)
        } else if flag == WATCH {
            watch(
                Pid::from_u32(arg(args.next())?.parse().map_err(err)?),
                arg(args.next())?.parse().map_err(err)?,
            )
        } else {
            Ok(())
        }
    })();
    if flag == START || flag == WATCH || flag == SYNC {
        if let Err(e) = result {
            eprintln!("RunnerDeck: {e}");
            std::process::exit(1)
        }
        std::process::exit(0)
    }
}
