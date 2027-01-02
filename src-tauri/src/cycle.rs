//! One listener per job. Only explicit starts create supervision records.
//! Never start a runner just because its folder exists or its process died.
use super::*;
use storage::completion::{read_optional, replace};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Ticket {
    id: String,
    generation: String,
    agent: u64,
    install: bool,
    service: Option<String>,
    ephemeral: bool,
    completed: u64,
    active: bool,
    previous: Option<u64>,
    pub error: Option<String>,
    retry: u64,
}

fn directory() -> Result<PathBuf> {
    #[cfg(test)]
    if let Some(root) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return Ok(root.join(".listeners"));
    }
    Ok(state_dir()?.join("listeners"))
}
fn file(dir: &Path) -> Result<PathBuf> {
    Ok(directory()?.join(format!("{:x}.json", Sha256::digest(folder_key(dir)))))
}
fn total(runner: &Runner) -> u64 {
    runner.counts.values().map(|c| c.jobs).sum()
}
fn service(dir: &Path) -> Result<Option<String>> {
    if dir.join(".service").try_exists().map_err(err)? {
        Ok(Some(
            platform::service_label(dir).ok_or("Cannot identify runner service")?,
        ))
    } else {
        Ok(None)
    }
}

// The service wrappers do not forward extra CLI arguments. Runner.Listener
// reads ACTIONS_RUNNER_INPUT_* from .env before parsing its command flags.
pub fn service_env(dir: &Path) -> Result<()> {
    let path = dir.join(".env");
    let mut text = read_optional(&path)?;
    let setting = "ACTIONS_RUNNER_INPUT_ONCE=true";
    let mut existing = text
        .lines()
        .map(|l| l.trim_start_matches('\u{feff}'))
        .filter(|l| {
            l.split('=')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("ACTIONS_RUNNER_INPUT_ONCE")
        });
    if let Some(line) = existing.next() {
        if line != setting || existing.next().is_some() {
            return Err(
                "Conflicting ACTIONS_RUNNER_INPUT_ONCE in .env. Review it before starting.".into(),
            );
        }
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(setting);
    text.push('\n');
    replace(&path, &text, 0o600)
}

impl Ticket {
    fn save(&self, dir: &Path) -> Result<()> {
        write_json(&file(dir)?, self)
    }
    fn matches(&self, dir: &Path, runner: &Runner) -> Result<bool> {
        if self.generation != runner.generation
            || self.id != format!("{}/{}", runner.repo, runner.name)
            || self.service != service(dir)?
        {
            return Ok(false);
        }
        if dir.join(".runner").try_exists().map_err(err)? {
            Ok(registration_id(dir, runner)? == self.agent)
        } else {
            Ok(self.ephemeral || self.previous.is_some())
        }
    }
    pub fn pending(&self, runner: &Runner) -> bool {
        self.active
            && (total(runner) > self.completed || self.previous.is_some() || self.error.is_some())
    }
    fn record_error(&mut self, dir: &Path, e: String) -> Result<()> {
        self.error = Some(e);
        self.retry = now() + 30;
        self.save(dir)
    }
}
pub fn ticket(dir: &Path, runner: &Runner) -> Result<Option<Ticket>> {
    let path = file(dir)?;
    if !path.try_exists().map_err(err)? {
        return Ok(None);
    }
    let t: Ticket = read_json(&path)?;
    Ok(t.matches(dir, runner)?.then_some(t))
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn arm(dir: &Path, runner: &mut Runner, active: bool) -> Result<()> {
    let service = service(dir)?;
    if service.is_some() {
        if !runner.ephemeral {
            service_env(dir)?;
        }
        if !has_records(true) {
            pause::login(true)?;
        }
    }
    if count_jobs(dir, runner)? {
        save(dir, runner)?;
    }
    Ticket {
        id: format!("{}/{}", runner.repo, runner.name),
        generation: runner.generation.clone(),
        agent: registration_id(dir, runner)?,
        install: false,
        service,
        ephemeral: runner.ephemeral,
        completed: total(runner),
        active,
        previous: None,
        error: None,
        retry: 0,
    }
    .save(dir)
}
pub fn forget(dir: &Path) -> Result<()> {
    let path = file(dir)?;
    if path.try_exists().map_err(err)? {
        let automatic = read_json::<Ticket>(&path).is_ok_and(|t| t.service.is_some());
        fs::remove_file(path).map_err(err)?;
        if automatic {
            pause::release_login()?;
        }
    }
    Ok(())
}
pub fn disarm(dir: &Path, runner: &Runner) -> Result<()> {
    if let Some(mut t) = ticket(dir, runner)? {
        if t.service.is_none() && dir.join(".runner").is_file() && t.previous.is_none() {
            return forget(dir);
        }
        t.active = false;
        t.error = None;
        t.completed = total(runner);
        t.save(dir)?;
    }
    Ok(())
}

fn reconfigure(
    dir: &Path,
    runner: &mut Runner,
    t: &mut Ticket,
    configure: impl FnOnce(&Path, &Runner, bool) -> Result<()>,
) -> Result<()> {
    // A normal ephemeral exit removes .runner and credentials itself. Do
    // not run config remove, replace another registration or touch _work.
    if !dir.join(".runner").try_exists().map_err(err)? {
        if !t.matches(dir, runner)? {
            return Err("Runner changed before renewal".into());
        }
        validate_labels(&runner.labels)?;
        configure(dir, runner, t.install)?;
        t.service = service(dir)?;
        let config: Value = read_json(&dir.join(".runner"))?;
        if config["ephemeral"].as_bool().unwrap_or(false) != runner.ephemeral
            || config["workFolder"] != "_work"
        {
            return Err("The new registration has a different lifecycle or workspace".into());
        }
        t.previous = Some(t.agent);
        t.agent = registration_id(dir, runner)?;
        t.ephemeral = runner.ephemeral;
        t.save(dir)?;
    }
    if let Some(old) = t.previous {
        if !t.matches(dir, runner)? {
            return Err("Registration changed during renewal".into());
        }
        storage::rebind(dir, old, t.agent)?;
        resources::prepare(dir, runner);
        if t.install {
            #[cfg(not(windows))]
            if !dir.join(".service").is_file() {
                platform::service_action(dir, "install")?;
                remember_service(dir)?;
            }
            t.service = service(dir)?;
            t.install = false;
        }
        runner.registration_change = None;
        save(dir, runner)?;
        t.previous = None;
        t.save(dir)?;
    }
    Ok(())
}

pub fn ensure_registration(dir: &Path, runner: &mut Runner) -> Result<()> {
    if dir.join(".runner").is_file() {
        replace_mode(dir, runner)?;
    }
    let missing = !dir.join(".runner").try_exists().map_err(err)?;
    if let Some(mut t) = ticket(dir, runner)? {
        if missing || t.previous.is_some() {
            storage::no_runner_processes(dir, runner)?;
            if let Err(e) = reconfigure(dir, runner, &mut t, configure_runner) {
                t.record_error(dir, e.clone())?;
                return Err(e);
            }
        }
    } else if missing {
        return Err("Runner is not registered".into());
    }
    Ok(())
}

pub fn has_records(services_only: bool) -> bool {
    directory()
        .ok()
        .and_then(|p| fs::read_dir(p).ok())
        .is_some_and(|items| {
            items.flatten().any(|item| {
                item.path().extension().is_some_and(|ext| ext == "json")
                    && read_json::<Ticket>(&item.path()).is_ok_and(|t| {
                        if services_only {
                            t.service.is_some()
                        } else {
                            t.active || t.service.is_some()
                        }
                    })
            })
        })
}

fn advance(t: &Ticket) -> Result<()> {
    let dir = parse_id(&t.id)?;
    let mut runner = load(&dir)?;
    let Some(mut current) = ticket(&dir, &runner)? else {
        return Ok(());
    };
    if current.generation != t.generation || current.agent != t.agent || current.retry > now() {
        return Ok(());
    }
    if service_running(&dir) || foreground_running(&dir, &runner) {
        if !current.active && current.service.is_some() {
            current.active = true;
            current.save(&dir)?;
        }
        return Ok(());
    }
    if !current.active {
        return Ok(());
    }
    if count_jobs(&dir, &mut runner)? {
        save(&dir, &runner)?;
    }
    if !current.pending(&runner) {
        return Ok(());
    }
    let Ok(_gate) = pause::allow_changes() else {
        return Ok(());
    };
    storage::no_runner_processes(&dir, &runner)?;
    if !dir.join(".runner").try_exists().map_err(err)? {
        ensure_registration(&dir, &mut runner)?;
    }
    if pause::requested()? {
        return Ok(());
    }
    let expected = identity(&dir, &runner)?;
    let result = change(&dir, &mut runner, Action::Start, &expected);
    if let Err(e) = result {
        if let Some(mut latest) = ticket(&dir, &load(&dir)?)? {
            latest.record_error(&dir, e)?;
        }
    }
    Ok(())
}

// Called by the desktop and the headless login/quit helper. Re-read intent
// under the installation lease so Stop, removal and pause always win.
pub fn poll() -> bool {
    let Ok(path) = directory() else { return false };
    if !path.is_dir() {
        return false;
    }
    let Ok(Some(_watcher)) = try_file_lease(&path.join("monitor.lock")) else {
        return path.is_dir();
    };
    let Ok(items) = fs::read_dir(path) else {
        return false;
    };
    let mut alive = false;
    let mut services = platform::ServiceSnapshot::default();
    for item in items.flatten() {
        if !item.path().extension().is_some_and(|ext| ext == "json") {
            continue;
        }
        let Ok(t) = read_json::<Ticket>(&item.path()) else {
            continue;
        };
        if !t.active && t.service.is_none() {
            continue;
        }
        let Ok(dir) = parse_id(&t.id) else { continue };
        if file(&dir).as_ref() != Ok(&item.path()) || !dir.join(META).is_file() {
            continue;
        }
        alive = true;
        if t.retry > now() {
            continue;
        }
        if t.active {
            #[cfg(target_os = "macos")]
            let running =
                t.service.is_some() && services.state(&dir) == Some(platform::Agent::Running);
            #[cfg(not(target_os = "macos"))]
            let running = t.service.is_some() && services.running(&dir);
            if running
                || (t.service.is_none() && load(&dir).is_ok_and(|r| foreground_running(&dir, &r)))
            {
                continue;
            }
        }

        if let Err(e) = with_runner(&t.id, || advance(&t)) {
            eprintln!("RunnerDeck listener {}: {e}", t.id);
        }
    }
    alive
}

pub fn agent(dir: &Path, runner: &Runner) -> Result<u64> {
    if dir.join(".runner").is_file() {
        return registration_id(dir, runner);
    }
    ticket(dir, runner)?
        .map(|t| t.agent)
        .ok_or("Missing registration".into())
}

// A confirmed pause may span GitHub's removal of its ephemeral credentials.
// Never transfer it to a different installation or an unrelated registration.
pub fn verify_pause(dir: &Path, expected: &str) -> Result<Runner> {
    let runner = load(dir)?;
    if identity(dir, &runner)? == expected {
        return Ok(runner);
    }
    if let Some(t) = ticket(dir, &runner)? {
        if t.ephemeral
            && !dir.join(".runner").exists()
            && expected == format!("{}:{}", t.generation, t.agent)
        {
            return Ok(runner);
        }
    }
    Err("Runner changed while paused".into())
}

// Changing the registration type is a deliberate user operation, never a
// consequence of a status poll. Commit the preference while stopped, and
// replace the registration only at the user's next Start.
pub fn select(dir: &Path, runner: &mut Runner, ephemeral: bool) -> Result<()> {
    storage::stopped(dir, runner)?;
    if dir.join(".runner").is_file() {
        let config: Value = read_json(&dir.join(".runner"))?;
        if config["workFolder"] != "_work" {
            return Err("Changing registration requires the standard _work folder".into());
        }
        let data = preflight::remote(dir, runner)?;
        if data["busy"] != false || data["status"] != "offline" {
            return Err("Wait for GitHub to report this runner offline and idle".into());
        }
        runner.labels = custom_labels(&data)?;
        runner.registration_change = (config["ephemeral"].as_bool().unwrap_or(false) != ephemeral)
            .then_some(registration_id(dir, runner)?);
    } else if ticket(dir, runner)?.is_none() {
        return Err("Runner is not registered".into());
    }
    disarm(dir, runner)?;
    runner.ephemeral = ephemeral;
    save(dir, runner)
}

fn replace_mode(dir: &Path, runner: &mut Runner) -> Result<()> {
    let config: Value = read_json(&dir.join(".runner"))?;
    if config["ephemeral"].as_bool().unwrap_or(false) == runner.ephemeral {
        return Ok(());
    }
    if runner.registration_change != Some(registration_id(dir, runner)?) {
        return Err(
            "Registration mode changed outside RunnerDeck. Review the runner before starting."
                .into(),
        );
    }
    storage::stopped(dir, runner)?;
    let data = preflight::remote(dir, runner)?;
    if data["busy"] != false || data["status"] != "offline" || config["workFolder"] != "_work" {
        return Err(
            "Changing registration requires an offline, idle runner with a standard workspace"
                .into(),
        );
    }
    runner.labels = custom_labels(&data)?;
    validate_labels(&runner.labels)?;
    let had_service = service(dir)?.is_some() || ticket(dir, runner)?.is_some_and(|t| t.install);
    #[cfg(windows)]
    if had_service {
        platform::require_admin()?;
    }
    let old = registration_id(dir, runner)?;
    save(dir, runner)?;
    #[cfg(not(windows))]
    if service(dir)?.is_some() {
        platform::service_action(dir, "uninstall")?;
    }
    let mut t = Ticket {
        id: format!("{}/{}", runner.repo, runner.name),
        generation: runner.generation.clone(),
        agent: old,
        previous: Some(old),
        service: service(dir)?,
        ephemeral: runner.ephemeral,
        completed: total(runner),
        active: false,
        retry: 0,
        error: None,
        install: had_service,
    };
    t.save(dir)?;
    unregister_runner(dir, runner)?;
    t.service = service(dir)?;
    t.save(dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn service_flag_preserves_cache_and_hook_settings() {
        let dir = env::temp_dir().join(generation());
        fs::create_dir(&dir).unwrap();
        let path = dir.join(".env");
        let settings = "CARGO_HOME=/cache\r\nACTIONS_RUNNER_HOOK_JOB_STARTED=/hook";
        fs::write(&path, settings).unwrap();
        service_env(&dir).unwrap();
        service_env(&dir).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{settings}\nACTIONS_RUNNER_INPUT_ONCE=true\n")
        );
        fs::write(&path, "ACTIONS_RUNNER_INPUT_ONCE=false").unwrap();
        assert!(service_env(&dir).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "ACTIONS_RUNNER_INPUT_ONCE=false"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
