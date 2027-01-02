//! Runner storage, legacy adoption and fault-isolated snapshots.
use super::*;

pub(super) fn safe_location(dir: &Path) -> Result<()> {
    check_path(&root()?, dir)
}
fn check_path(base: &Path, dir: &Path) -> Result<()> {
    let relative = dir.strip_prefix(base).map_err(|_| "Invalid runner path")?;
    if relative.components().count() != 3 {
        return Err("Invalid runner path".into());
    }
    let mut current = base.to_path_buf();
    for component in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(part) = component {
            current.push(part);
        }
        if fs::symlink_metadata(&current).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!(
                "Runner path contains a symbolic link: {}",
                current.display()
            ));
        }
    }
    Ok(())
}
pub(super) fn read_json<T: serde::de::DeserializeOwned>(p: &Path) -> Result<T> {
    let bytes = fs::read(p).map_err(err)?;
    // GitHub's runner starts its own configuration files with a byte order mark.
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)).map_err(err)
}
pub(super) fn write_json<T: Serialize>(p: &Path, value: &T) -> Result<()> {
    fs::create_dir_all(p.parent().ok_or("Invalid data path")?).map_err(err)?;
    let temporary = p.with_extension(format!("{}.tmp", generation()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(err)?;
    let result = (|| {
        platform::restrict(&temporary, 0o600)?;
        // Serde emits many small tokens for a runner's history. Batch them,
        // and surface any buffered write failure before syncing or replacing.
        {
            let mut writer = std::io::BufWriter::new(&mut file);
            serde_json::to_writer(&mut writer, value).map_err(err)?;
            writer.flush().map_err(err)?;
        }
        file.sync_all().map_err(err)?;
        drop(file);
        fs::rename(&temporary, p).map_err(err)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub(super) struct FileLease(fs::File);

impl Drop for FileLease {
    fn drop(&mut self) {
        // A concurrent process launch can temporarily inherit the descriptor
        // on Unix. Closing our copy alone would leave the lock held until exec.
        let _ = self.0.unlock();
    }
}

pub(super) fn try_file_lease(path: &Path) -> Result<Option<FileLease>> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(err)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(FileLease(file))),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(e) => Err(err(e)),
    }
}

// The path outlives registration, partial setup and deletion. Always acquire the
// in-process mutex first, this lease second, then the agent lock if needed.
fn try_installation_lock(dir: &Path) -> Result<Option<FileLease>> {
    #[cfg(test)]
    let root = dir
        .ancestors()
        .nth(3)
        .ok_or("Invalid test root")?
        .join(".locks");
    #[cfg(not(test))]
    let root = state_dir()?.join("locks");
    fs::create_dir_all(&root).map_err(err)?;
    let name = format!("{:x}.lock", Sha256::digest(folder_key(dir)));
    try_file_lease(&root.join(name))
}

pub(super) fn installation_lock(dir: &Path) -> Result<FileLease> {
    try_installation_lock(dir)?.ok_or_else(|| {
        "Another RunnerDeck operation is using this installation. Try again shortly.".into()
    })
}
const SCHEMA_VERSION: u32 = 1;

fn metadata(dir: &Path) -> Result<Runner> {
    let runner: Runner = read_json(&dir.join(META))?;
    if runner.schema_version > SCHEMA_VERSION {
        return Err(
            "Runner metadata requires a newer RunnerDeck version. No changes were made.".into(),
        );
    }
    Ok(runner)
}
pub(super) fn save(dir: &Path, runner: &Runner) -> Result<()> {
    write_json(&dir.join(META), runner)
}
pub(super) fn load(dir: &Path) -> Result<Runner> {
    safe_location(dir)?;
    let runner = metadata(dir)?;
    if !location(&runner.repo, &runner.name)?
        .to_string_lossy()
        .eq_ignore_ascii_case(&dir.to_string_lossy())
    {
        return Err("Runner metadata does not match this folder".into());
    }
    Ok(runner)
}
pub(super) fn view(dir: &Path, runner: Runner) -> Result<RunnerView> {
    view_with_status(dir, runner, &mut platform::ServiceSnapshot::default())
}
fn view_with_status(
    dir: &Path,
    mut runner: Runner,
    services: &mut platform::ServiceSnapshot,
) -> Result<RunnerView> {
    let changed = runner.generation.is_empty() || runner.schema_version < SCHEMA_VERSION;
    runner.schema_version = SCHEMA_VERSION;
    if runner.generation.is_empty() {
        runner.generation = generation();
    }
    let identity = identity(dir, &runner)?;
    if count_jobs(dir, &mut runner)? || changed {
        save(dir, &runner)?;
    }
    let service = dir.join(".service").is_file();
    #[cfg(target_os = "macos")]
    let (running, disconnected) = if service {
        let state = services.state(dir);
        (
            state == Some(platform::Agent::Running),
            state == Some(platform::Agent::Exited),
        )
    } else {
        (foreground_running(dir, &runner), false)
    };
    #[cfg(not(target_os = "macos"))]
    let disconnected = false;
    #[cfg(not(target_os = "macos"))]
    let running = if service {
        services.running(dir)
    } else {
        foreground_running(dir, &runner)
    };
    let jobs = runner.counts.values().map(|c| c.jobs).sum();
    let ticket = cycle::ticket(dir, &runner)?;
    let renewing = ticket
        .as_ref()
        .is_some_and(|t| !dir.join(".runner").is_file() || (!running && t.pending(&runner)));
    let history = runner.history.unwrap_or_default();
    Ok(RunnerView {
        identity,
        id: format!("{}/{}", runner.repo, runner.name),
        repo: runner.repo.clone(),
        name: runner.name.clone(),
        labels: runner.labels.clone(),
        path: dir.to_string_lossy().into_owned(),
        service,
        running,
        disconnected,
        jobs,
        current_started: history.started.filter(|_| running),
        current_link: history.link.filter(|_| running),
        current_job: history.current.filter(|_| running),
        recent: history.recent,
        registered: dir.join(".runner").is_file() || renewing,
        supervised: ticket.is_some(),
        ephemeral: runner.ephemeral,
        renewing,
        cycle_error: ticket.and_then(|t| t.error),
    })
}
pub(super) fn parse_id(id: &str) -> Result<PathBuf> {
    let (repo, name) = id.rsplit_once('/').ok_or("Invalid runner ID")?;
    location(repo, name)
}
pub(super) fn folder_key(dir: &Path) -> String {
    dir.to_string_lossy().to_lowercase()
}
use std::sync::{Arc, LazyLock, TryLockError};

/// Only the table lookup is global. Pollers can keep showing the last completed
/// view while an installation is waiting on the network or its service manager.
#[derive(Default)]
pub(super) struct Entry {
    pub(super) operation: Mutex<()>,
    last: Mutex<Option<RunnerView>>,
}
static ENTRIES: LazyLock<Mutex<BTreeMap<String, Arc<Entry>>>> = LazyLock::new(Default::default);

pub(super) fn entry(dir: &Path) -> Result<Arc<Entry>> {
    Ok(ENTRIES
        .lock()
        .map_err(err)?
        .entry(folder_key(dir))
        .or_default()
        .clone())
}

pub(super) fn directories(path: &Path, issues: &mut Vec<String>) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for item in fs::read_dir(path).map_err(err)? {
        match item.and_then(|item| Ok((item.file_type()?, item.path()))) {
            Ok((kind, path)) if kind.is_dir() => dirs.push(path),
            Err(e) => issues.push(format!("{}: {e}", path.display())),
            _ => {}
        }
    }
    Ok(dirs)
}

struct Store {
    require_fresh: bool,
    base: PathBuf,
}
impl Store {
    fn inspect(
        &self,
        dir: &Path,
        repo: &str,
        name: &str,
        services: &mut platform::ServiceSnapshot,
    ) -> Result<Option<RunnerView>> {
        check_path(&self.base, dir)?;
        if is_setting_up(dir) {
            return Ok(None);
        }
        let slot = entry(dir)?;
        let _guard = match slot.operation.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) if self.require_fresh => {
                return Err("Runner is busy. Try again shortly.".into())
            }
            Err(TryLockError::WouldBlock) => return Ok(slot.last.lock().map_err(err)?.clone()),
            Err(e) => return Err(err(e)),
        };
        let Some(_lease) = try_installation_lock(dir)? else {
            if self.require_fresh {
                return Err("Installation is busy. Try again shortly.".into());
            }
            return Ok(slot.last.lock().map_err(err)?.clone());
        };
        *slot.last.lock().map_err(err)? = None;
        let meta = dir.join(META);
        let runner: Runner = if meta.try_exists().map_err(err)? {
            metadata(dir)?
        } else if dir.join(".runner").try_exists().map_err(err)? {
            // Adopt only registrations whose GitHub identity matches the directory.
            Runner {
                repo: repo.into(),
                name: name.into(),
                ..Default::default()
            }
        } else {
            return Ok(None);
        };
        if !runner.repo.eq_ignore_ascii_case(repo) || runner.name != name {
            return Err("Runner metadata does not match this folder".into());
        }
        let current = view_with_status(dir, runner, services)?;
        *slot.last.lock().map_err(err)? = Some(current.clone());
        Ok(Some(current))
    }

    fn scan(&self) -> Result<Snapshot> {
        fs::create_dir_all(&self.base).map_err(err)?;
        let mut runners = Vec::new();
        let mut issues = Vec::new();
        let mut present = BTreeSet::new();
        let mut services = platform::ServiceSnapshot::default();
        let owners = directories(&self.base, &mut issues)?;
        for owner in owners {
            let repos = directories(&owner, &mut issues).unwrap_or_else(|e| {
                issues.push(format!("{}: {e}", owner.display()));
                Vec::new()
            });
            for repo in repos {
                let repository = match file_name(&owner)
                    .and_then(|o| file_name(&repo).map(|r| format!("{o}/{r}")))
                {
                    Ok(repo) => repo,
                    Err(e) => {
                        issues.push(e);
                        continue;
                    }
                };
                let dirs = directories(&repo, &mut issues).unwrap_or_else(|e| {
                    issues.push(format!("{}: {e}", repo.display()));
                    Vec::new()
                });
                for dir in dirs {
                    present.insert(folder_key(&dir));
                    match file_name(&dir)
                        .and_then(|name| self.inspect(&dir, &repository, name, &mut services))
                    {
                        Ok(Some(runner)) => runners.push(runner),
                        Ok(None) => {}
                        Err(error) => issues.push(format!("{}: {error}", dir.display())),
                    }
                }
            }
        }
        // Retain slots held by other operations, including registrations that
        // obtained their lock before creating a folder.
        ENTRIES
            .lock()
            .map_err(err)?
            .retain(|key, slot| present.contains(key) || Arc::strong_count(slot) > 1);
        runners.sort_by_cached_key(|r| r.id.to_lowercase());
        Ok(Snapshot {
            revision: String::new(),
            root: self.base.to_string_lossy().into_owned(),
            runners,
            issues,
        })
    }
}
fn file_name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("Invalid folder name: {}", path.display()))
}

pub(super) fn discover() -> Result<Snapshot> {
    Store {
        require_fresh: false,
        base: root()?,
    }
    .scan()
}
pub(super) fn discover_for_pause() -> Result<Snapshot> {
    Store {
        require_fresh: true,
        base: root()?,
    }
    .scan()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lease_ends_even_if_a_duplicate_handle_remains_open() {
        let path = env::temp_dir().join(generation());
        let first = try_file_lease(&path).unwrap().unwrap();
        let duplicate = first.0.try_clone().unwrap();
        assert!(try_file_lease(&path).unwrap().is_none());
        drop(first);
        let second = try_file_lease(&path).unwrap().unwrap();
        drop(duplicate);
        assert!(try_file_lease(&path).unwrap().is_none());
        drop(second);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn damaged_and_busy_siblings_do_not_block_healthy_runners() {
        let store = Store {
            require_fresh: false,
            base: env::temp_dir().join(generation()),
        };
        let good = store.base.join("org/repo/one");
        let bad = store.base.join("org/repo/two");
        for dir in [&good, &bad] {
            fs::create_dir_all(dir).unwrap();
        }
        let meta = good.join(META);
        fs::write(&meta, r#"{"repo":"org/repo","name":"one"}"#).unwrap();
        fs::write(bad.join(META), "{").unwrap();
        let first = store.scan().unwrap();
        assert_eq!(first.runners.len(), 1);
        assert_eq!(first.issues.len(), 1);
        assert_eq!(fs::read_to_string(bad.join(META)).unwrap(), "{");
        let old = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        fs::File::options()
            .write(true)
            .open(&meta)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let slot = entry(&bad).unwrap();
        let _guard = slot.operation.lock().unwrap();
        let second = store.scan().unwrap();
        assert_eq!(second.runners[0].identity, first.runners[0].identity);
        assert_eq!(fs::metadata(meta).unwrap().modified().unwrap(), old);
        fs::remove_dir_all(store.base).unwrap();
    }
}
