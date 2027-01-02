//! Download, verify and configure the official GitHub runner.
use super::*;

#[cfg(test)]
thread_local! {pub(crate) static LIVE_REGISTRATION: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};}

fn token(repo: &str, kind: &str) -> Result<String> {
    #[cfg(test)]
    if TEST_ROOT.with(|r| r.borrow().is_some()) && !LIVE_REGISTRATION.with(|flag| flag.get()) {
        return Ok("fixture-token".into());
    }
    github::api(
        Method::POST,
        &format!("repos/{repo}/actions/runners/{kind}-token"),
    )?["token"]
        .as_str()
        .map(str::to_owned)
        .ok_or("GitHub did not return a runner registration token".into())
}
pub(super) fn configure_runner(dir: &Path, runner: &Runner, service: bool) -> Result<()> {
    let expected = identity(dir, runner)?;
    let registration = token(&runner.repo, "registration")?;
    verify(dir, &expected)?;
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
    if runner.ephemeral {
        args.push("--ephemeral");
    }
    if cfg!(windows) && service {
        if !runner.ephemeral {
            cycle::service_env(dir)?;
        }
        args.push("--runasservice");
    }
    script(dir, "config.sh", &args, Some(&registration))?;
    Ok(())
}
pub(super) fn unregister_runner(dir: &Path, runner: &Runner) -> Result<()> {
    let expected = identity(dir, runner)?;
    let removal = token(&runner.repo, "remove")?;
    verify(dir, &expected)?;
    script(
        dir,
        "config.sh",
        &["remove", "--token", &removal],
        Some(&removal),
    )?;
    Ok(())
}
fn downloads_dir() -> Result<PathBuf> {
    Ok(state_dir()?.join("downloads"))
}
pub(super) fn forget_downloads() {
    if let Ok(dir) = downloads_dir() {
        let _ = fs::remove_dir_all(dir);
    }
}
fn has_checksum(path: &Path, checksum: &str) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(size) => hash.update(&buffer[..size]),
            Err(_) => return false,
        }
    }
    format!("{:x}", hash.finalize()).eq_ignore_ascii_case(checksum)
}
/// GitHub's runner package, reusing the one kept for the previous copy when it is still intact.
pub(super) fn fetch_archive(url: &str, checksum: &str, folder: &Path) -> Result<PathBuf> {
    let archive = folder.join(checksum.to_ascii_lowercase());
    if has_checksum(&archive, checksum) {
        return Ok(archive);
    }
    if folder.exists() {
        fs::remove_dir_all(folder).map_err(err)?;
    }
    fs::create_dir_all(folder).map_err(err)?;
    platform::restrict(folder, 0o700)?;
    let mut response = reqwest::blocking::Client::builder()
        .user_agent("RunnerDeck")
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(err)?
        .get(url)
        .send()
        .map_err(err)?
        .error_for_status()
        .map_err(err)?;
    let mut file = fs::File::create(&archive).map_err(err)?;
    std::io::copy(&mut response, &mut file).map_err(err)?;
    drop(file);
    if !has_checksum(&archive, checksum) {
        return Err("Runner archive checksum mismatch".into());
    }
    Ok(archive)
}
fn extract_archive(archive: &Path, dir: &Path) -> Result<()> {
    let file = fs::File::open(archive).map_err(err)?;
    if cfg!(windows) {
        zip::ZipArchive::new(file)
            .map_err(err)?
            .extract(dir)
            .map_err(err)
    } else {
        tar::Archive::new(flate2::read::GzDecoder::new(file))
            .unpack(dir)
            .map_err(err)
    }
}
pub(super) fn validate_labels(labels: &str) -> Result<()> {
    if !labels
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ',' | ' ' | '-' | '_' | '.'))
    {
        return Err(
            "Labels may contain letters, numbers, spaces, commas, dashes, underscores and periods"
                .into(),
        );
    }
    Ok(())
}
pub(super) fn is_setting_up(dir: &Path) -> bool {
    SETTING_UP
        .lock()
        .is_ok_and(|folders| folders.contains(&folder_key(dir)))
}
pub(super) struct SettingUp(String);
impl SettingUp {
    pub(super) fn begin(dir: &Path) -> Result<Self> {
        let key = folder_key(dir);
        SETTING_UP.lock().map_err(err)?.insert(key.clone());
        Ok(Self(key))
    }
}
impl Drop for SettingUp {
    fn drop(&mut self) {
        if let Ok(mut folders) = SETTING_UP.lock() {
            folders.remove(&self.0);
        }
    }
}
pub(super) fn register(input: Registration, owner: String) -> Result<RunnerView> {
    let _one_at_a_time = SETUP.lock().map_err(err)?;
    let _gate = pause::allow_changes()?;
    let repo = input.repo.trim().to_owned();
    let name = input.name.trim().to_owned();
    let dir = location(&repo, &name)?;
    safe_location(&dir)?;
    if dir.exists() {
        return Err(
            "A folder already exists for this runner. Pick a different runner name.".into(),
        );
    }
    validate_labels(&input.labels)?;
    #[cfg(windows)]
    if input.service {
        platform::require_admin()?;
    }
    let downloads = github::api(
        Method::GET,
        &format!("repos/{repo}/actions/runners/downloads"),
    )?;
    let downloads = downloads
        .as_array()
        .ok_or("GitHub runner downloads response invalid")?;
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        "x86" => "x86",
        "arm" => "arm",
        _ => return Err("Unsupported CPU architecture".into()),
    };
    let os = platform::runner_os();
    let (url, checksum) = if let Some(download) = downloads
        .iter()
        .find(|item| item["os"] == os && item["architecture"] == arch)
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
        let release = github::api(Method::GET, "repos/actions/runner/releases/latest")?;
        let prefix = format!("actions-runner-{os}-{arch}-");
        let extension = if cfg!(windows) { ".zip" } else { ".tar.gz" };
        let asset = release["assets"]
            .as_array()
            .ok_or("Runner release has no assets")?
            .iter()
            .find(|asset| {
                asset["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(extension))
            })
            .ok_or("GitHub did not provide a compatible runner for this platform")?;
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
    let slot = entry(&dir)?;
    let _guard = slot.operation.lock().map_err(err)?;
    let _lease = installation_lock(&dir)?;
    let _setting_up = SettingUp::begin(&dir)?;
    fs::create_dir(&dir).map_err(err)?;
    platform::restrict(&dir, 0o700)?;
    let mut runner = Runner {
        schema_version: 1,
        generation: owner,
        ephemeral: input.ephemeral,
        repo,
        name,
        labels: input.labels.trim().to_owned(),
        pid: None,
        counts: BTreeMap::new(),
        ..Runner::default()
    };
    let expected = format!("{}:partial", runner.generation);
    let result = (|| {
        save(&dir, &runner)?;
        let archive = fetch_archive(&url, &checksum, &downloads_dir()?)?;
        verify(&dir, &expected)?;
        extract_archive(&archive, &dir)?;
        verify(&dir, &expected)?;
        configure_runner(&dir, &runner, input.service)?;
        resources::prepare(&dir, &runner);
        if input.service {
            if !cfg!(windows) {
                set_service(&dir, &mut runner, true)?;
            }
            if service_running(&dir) {
                cycle::arm(&dir, &mut runner, true)?;
            } else {
                start(&dir, &mut runner)?;
            }
        }
        view(&dir, runner.clone())
    })();
    if result.is_err() && verify(&dir, &expected).is_ok() {
        let _ = fs::remove_dir_all(&dir);
    }
    if !input.more_copies {
        forget_downloads();
    }
    result
}
