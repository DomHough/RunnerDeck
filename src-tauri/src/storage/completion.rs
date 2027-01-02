//! GitHub calls this script synchronously as its final post-job step.
//! No Tauri runtime, background task, or GitHub token is needed in the worker.
use super::*;

const KEY: &str = "ACTIONS_RUNNER_HOOK_JOB_COMPLETED";
const FLAG: &str = "--runnerdeck-completed";
const INSTALL: &str = "--install-completion-hook";
const OWNER: &str = "# RunnerDeck completion hook v1";
const SCRIPT: &str = if cfg!(windows) {
    ".runnerdeck-completion.ps1"
} else {
    ".runnerdeck-completion.sh"
};

pub(crate) fn text_path(path: &Path) -> Result<&str> {
    path.to_str()
        .filter(|p| !p.contains(['\n', '\r', '\0']))
        .ok_or_else(|| "Unsupported hook path".into())
}
pub(crate) fn read_optional(path: &Path) -> Result<String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !linked(&m) => fs::read_to_string(path).map_err(err),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        _ => Err("Unsafe hook or environment file".into()),
    }
}

fn setting(dir: &Path) -> Result<String> {
    Ok(format!("{KEY}={}", text_path(&dir.join(SCRIPT))?))
}
fn is_key(line: &str) -> bool {
    line.trim_start_matches('\u{feff}')
        .split('=')
        .next()
        .is_some_and(|k| k.trim().eq_ignore_ascii_case(KEY))
}

// External hooks remain untouched. They do not run our cleanup, so stopped
// runners still qualify for the desktop fallback.
pub(super) fn managed(dir: &Path) -> Result<bool> {
    let ours = setting(dir)?;
    if read_optional(&dir.join(".env"))?.lines().any(|s| s == ours) {
        configured(dir)
    } else {
        Ok(false)
    }
}

pub(super) fn configured(dir: &Path) -> Result<bool> {
    let env = read_optional(&dir.join(".env"))?;
    let mut entries = env.lines().filter(|s| is_key(s));
    let Some(entry) = entries.next() else {
        return Ok(false);
    };
    if entry != setting(dir)? || entries.next().is_some() {
        return Err(
            "A different completion hook is already configured. RunnerDeck will leave it in place."
                .into(),
        );
    }
    if !read_optional(&dir.join(SCRIPT))?.contains(OWNER) {
        return Err("RunnerDeck completion script is missing or has been replaced".into());
    }
    Ok(true)
}

pub(crate) fn replace(path: &Path, text: &str, mode: u32) -> Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", generation()));
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .map_err(err)?;
    let result = (|| {
        platform::restrict(&tmp, mode)?;
        f.write_all(text.as_bytes()).map_err(err)?;
        f.sync_all().map_err(err)?;
        drop(f);
        fs::rename(&tmp, path).map_err(err)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn script(dir: &Path, id: &str, agent: u64, exe: &Path) -> Result<String> {
    let exe = text_path(exe)?;
    let root = text_path(dir)?;
    #[cfg(unix)]
    {
        let quote = |s: &str| s.replace('\'', "'\\''");
        Ok(format!("#!/bin/sh\n{OWNER}\ncd '{}' || exit 1\n'{}' {FLAG} '{id}' {agent} || echo '::warning::RunnerDeck cleanup failed. Check runner storage.'\nexit 0\n",quote(root),quote(exe)))
    }
    #[cfg(windows)]
    {
        let quote = |s: &str| s.replace('\'', "''");
        Ok(format!("{OWNER}\r\nSet-Location -LiteralPath '{}' -ErrorAction Stop\r\n& '{}' {FLAG} '{id}' {agent} | Out-Host\r\nif ($LASTEXITCODE -ne 0) {{ Write-Output '::warning::RunnerDeck cleanup failed. Check runner storage.' }}\r\nexit 0\r\n",quote(root),quote(exe)))
    }
}

fn configure(id: &str, agent: u64, enabled: bool, exe: &Path) -> Result<()> {
    let dir = parse_id(id)?;

    let _lease = installation_lock(&dir)?;
    let _exclusive = lifecycle_lock(agent)?;
    let runner = load(&dir)?;
    check_registration(&dir, &runner, agent)?;
    let installed = configured(&dir)?;
    let path = dir.join(".env");
    let mut env = read_optional(&path)?;
    if enabled {
        workspace(&dir, &runner)?;
        let file = dir.join(SCRIPT);
        if file.try_exists().map_err(err)? && !read_optional(&file)?.contains(OWNER) {
            return Err("A different file occupies the completion script path".into());
        }
        replace(&file, &script(&dir, id, agent, exe)?, 0o700)?;
        if installed {
            return Ok(());
        }
        if !env.is_empty() && !env.ends_with('\n') {
            env.push('\n')
        }
        env.push_str(&setting(&dir)?);
        env.push('\n');
    } else if installed {
        // An already running listener still has the old path. Keep an inert
        // script there until restart so GitHub won't fail on a missing hook.
        env = env.split_inclusive('\n').filter(|s| !is_key(s)).collect();
    } else {
        return Ok(());
    }
    replace(&path, &env, 0o600)
}

#[tauri::command]
pub async fn completion_hook(id: String, expected: String, enabled: Option<bool>) -> Result<bool> {
    background(move || {
        let dir = parse_id(&id)?;
        let slot = entry(&dir)?;
        let _guard = slot.operation.lock().map_err(err)?;
        let _lease = installation_lock(&dir)?;
        let expected = target(&dir, &expected)?;
        if let Some(on) = enabled {
            configure(&id, expected, on, &env::current_exe().map_err(err)?)?;
        }
        configured(&dir)
    })
    .await
}

// Refuse direct calls and normal workflow scripts, including calls with forged
// job variables. The worker must have invoked the installed hook as its shell.
fn verify_worker(dir: &Path) -> Result<()> {
    hook_worker(dir, SCRIPT).map(|_| ())
}

pub(crate) fn hook_worker(dir: &Path, script: &str) -> Result<(u32, u64)> {
    let mut system = System::new();
    let mut pid = sysinfo::get_current_pid().map_err(err)?;
    for depth in 0..3 {
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            sysinfo::ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cmd(sysinfo::UpdateKind::Always)
                .with_exe(sysinfo::UpdateKind::Always),
        );
        let p = system.process(pid).ok_or("Cannot identify hook caller")?;
        if depth == 1 {
            let hook = dir.join(script);
            let name = text_path(&hook)?;
            if !p.cmd().iter().any(|a| {
                a == hook.as_os_str()
                    || (cfg!(windows) && a.to_string_lossy() == format!(". '{name}'"))
            }) {
                return Err("Expected the installed runner hook".into());
            }
        }
        if depth == 2 {
            let worker = dir.join("bin").join(if cfg!(windows) {
                "Runner.Worker.exe"
            } else {
                "Runner.Worker"
            });
            if p.exe()
                .ok_or("Worker executable unavailable")?
                .canonicalize()
                .map_err(err)?
                != worker.canonicalize().map_err(err)?
            {
                return Err("Unexpected worker for runner hook".into());
            }
            return Ok((pid.as_u32(), p.start_time()));
        }
        pid = p.parent().ok_or("Missing worker parent")?;
    }
    Err("Missing worker".into())
}

fn run(id: &str, agent: u64) -> Result<()> {
    let dir = parse_id(id)?;
    let runner = load(&dir)?;
    check_registration(&dir, &runner, agent)?;
    if !configured(&dir)? {
        return Ok(());
    }
    let rule = effective(agent)?;
    if !matches!(rule, Policy::AfterJobs | Policy::Limit(_)) {
        return Ok(());
    }
    if env::var("RUNNER_NAME").ok().as_deref() != Some(&runner.name)
        || !env::var("GITHUB_REPOSITORY").is_ok_and(|r| r.eq_ignore_ascii_case(&runner.repo))
    {
        return Err("Unexpected runner or repository".into());
    }
    verify_worker(&dir)?;
    complete(&dir, agent, rule).inspect_err(|e| {
        let _ = record(agent, e);
    })
}

fn complete(dir: &Path, agent: u64, rule: Policy) -> Result<()> {
    let _exclusive = lifecycle_lock(agent)?;
    let mut runner = load(dir)?;
    check_registration(dir, &runner, agent)?;
    let path = workspace(dir, &runner)?;
    let present = path.try_exists().map_err(err)?;
    if !present && rule != Policy::AfterJobs {
        return Ok(());
    }
    let before = if present {
        let state = evidence::inspect(dir, &path, rule)?;
        if !state.due(rule, 1) {
            return Ok(());
        }
        Some(state)
    } else {
        None
    };
    count_jobs(dir, &mut runner)?;
    // The listener records completion only after this synchronous hook returns.
    let jobs = runner
        .counts
        .values()
        .map(|c| c.jobs)
        .sum::<u64>()
        .saturating_add(1);
    let marker = marker_path(agent)?;
    let detached = {
        let _file = policy_lock()?;
        verify_worker(dir)?;
        check_registration(dir, &runner, agent)?;
        if !configured(dir)? || effective(agent)? != rule || workspace(dir, &runner)? != path {
            return Ok(());
        }
        if before.is_none() {
            return write_json(&marker, &jobs);
        }
        detach(dir, &path, &marker, jobs)?
    };
    if let Some(before) = before {
        evidence::remove(dir, &detached, rule, before)?;
    }
    record(agent, "Completion hook cleared the workspace")?;
    println!("RunnerDeck finished workspace cleanup.");
    Ok(())
}

pub fn handle_cli() {
    let mut args = env::args_os().skip(1);
    let Some(flag) = args.next() else { return };
    if flag != FLAG && flag != INSTALL {
        return;
    }
    let result = (|| {
        let id = args
            .next()
            .and_then(|a| a.into_string().ok())
            .ok_or("Expected owner/repo/runner")?;
        let agent = args
            .next()
            .and_then(|a| a.to_str()?.parse::<u64>().ok())
            .ok_or("Expected registration ID")?;
        if args.next().is_some() {
            return Err("Too many arguments".into());
        }
        if flag == INSTALL {
            configure(&id, agent, true, &env::current_exe().map_err(err)?)
        } else {
            run(&id, agent)
        }
    })();
    if let Err(e) = result {
        eprintln!("RunnerDeck: {e}");
        std::process::exit(1)
    }
    std::process::exit(0)
}

pub(super) fn rebind(dir: &Path, old: u64, new: u64) -> Result<()> {
    if !managed(dir)? {
        return Ok(());
    }
    let runner = load(dir)?;
    check_registration(dir, &runner, new)?;
    let id = format!("{}/{}", runner.repo, runner.name);
    let path = dir.join(SCRIPT);
    let body = read_optional(&path)?;
    let previous = format!("'{id}' {old} ");
    let next = format!("'{id}' {new} ");
    if body.contains(&next) {
        return Ok(());
    }
    if !body.contains(&previous) {
        return Err("Completion hook registration changed".into());
    }
    replace(
        &path,
        &script(dir, &id, new, &env::current_exe().map_err(err)?)?,
        0o700,
    )
}
