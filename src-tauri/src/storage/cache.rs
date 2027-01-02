//! Repository-local caches, shared only by installations explicitly opted in.
mod installer;
use super::*;
use completion::{read_optional, replace, text_path};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", tag = "action")]
pub enum Request {
    Inspect,
    Measure,
    Save {
        dependencies: bool,
        compiler: bool,
        #[serde(default)]
        repository: Scope,
        limit: u32,
    },
    Clear,
}

// A runner's Storage panel can opt peers into compiler caching only.
// Repository settings apply both choices to an explicit set of installations.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Scope {
    IncludeCompilerPeers(bool),
    All(BTreeMap<String, String>),
}
impl Default for Scope {
    fn default() -> Self {
        Self::IncludeCompilerPeers(false)
    }
}

const STALE: &str = "Repository runners changed. Reopen repository settings.";

impl Scope {
    fn check(&self, dir: &Path, runner: &Runner) -> Result<()> {
        if let Self::All(members) = self {
            let id = format!("{}/{}", runner.repo, runner.name);
            if members.get(&id) != Some(&identity(dir, runner)?) {
                return Err(STALE.into());
            }
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub struct Report {
    dependencies: bool,
    compiler: bool,
    available: bool,
    configured: usize,
    limit: u32,
    path: PathBuf,
    bytes: Option<u64>,
    stats: Option<Stats>,
}
#[derive(Serialize)]
struct Stats {
    hits: u64,
    misses: u64,
}

fn binary() -> Option<PathBuf> {
    let mut paths = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    if let Ok(home) = home() {
        paths.push(home.join(".cargo/bin"));
    }
    #[cfg(target_os = "macos")]
    paths.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    let system = paths
        .into_iter()
        .filter(|p| p.is_absolute())
        .map(|p| p.join(format!("sccache{}", env::consts::EXE_SUFFIX)))
        .filter(|p| p.is_file());
    installer::managed()
        .ok()
        .into_iter()
        .chain(system)
        .find(|p| p.is_file() && installer::compatible(p))
}

fn directory(p: &Path, create: bool) -> Result<bool> {
    if create && !p.try_exists().map_err(err)? {
        fs::create_dir(p).map_err(err)?;
        platform::restrict(p, 0o700)?;
    }
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() && !linked(&m) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(format!("Unsafe cache directory: {}", p.display())),
    }
}

fn cache_path(repo: &str) -> Result<PathBuf> {
    let key = format!("{:x}", Sha256::digest(repo.to_ascii_lowercase()));
    #[cfg(test)]
    if let Some(base) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return Ok(base.join("cache").join(&key[..24]));
    }
    Ok(home()?.join(".runnerdeck-cache").join(&key[..24]))
}

#[cfg(unix)]
fn endpoint(root: &Path) -> Result<(&'static str, String)> {
    let path = root.join("server.sock");
    let socket = text_path(&path)?;
    if socket.len() >= 104 || socket.contains('\\') {
        return Err("Home directory path is unsupported for an sccache socket".into());
    }
    Ok(("SCCACHE_SERVER_UDS", socket.to_owned()))
}

#[cfg(windows)]
fn endpoint(root: &Path) -> Result<(&'static str, String)> {
    // Reserve a distinct loopback port for each repository under the cache lock.
    let file = storage_dir()?.join("cache-ports.json");
    let mut ports: BTreeMap<PathBuf, u16> = if file.try_exists().map_err(err)? {
        read_json(&file)?
    } else {
        BTreeMap::new()
    };
    if !ports.contains_key(root) {
        let port = (25000..42000)
            .find(|p| {
                !ports.values().any(|v| v == p)
                    && std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok()
            })
            .ok_or("No available sccache port")?;
        ports.insert(root.into(), port);
        write_json(&file, &ports)?;
    }
    Ok(("SCCACHE_SERVER_PORT", ports[root].to_string()))
}

fn config(root: &Path, limit: u32) -> Result<String> {
    if !(1..=100000).contains(&limit) {
        return Err("Use 1–100000 GiB".into());
    }
    let dir = serde_json::to_string(text_path(&root.join("compiler"))?).map_err(err)?;
    Ok(format!(
        "[cache.disk]\nsize = {}\ndir = {dir}\n",
        u64::from(limit) << 30
    ))
}

fn read_limit(root: &Path) -> Result<u32> {
    let file = root.join("cache.toml");
    if !file.try_exists().map_err(err)? {
        return Ok(10);
    }
    let data = read_optional(&file)?;
    let limit = data
        .lines()
        .nth(1)
        .and_then(|s| s.strip_prefix("size = "))
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or_default()
        >> 30;
    if data != config(root, limit as u32)? {
        return Err("Shared compiler configuration has changed".into());
    }
    Ok(limit as u32)
}

const MARKER: &str = "RUNNERDECK_BUILD_CACHE";
fn key(line: &str) -> String {
    line.trim_start_matches('\u{feff}')
        .split('=')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase()
}

fn block(dir: &Path, root: &Path, deps: bool, wrapper: Option<&str>) -> Result<String> {
    if !deps && wrapper.is_none() {
        return Ok(String::new());
    }
    let mut s = String::new();
    if deps {
        s += &format!(
            "CARGO_HOME={}\nnpm_config_cache={}\n",
            text_path(&root.join("cargo"))?,
            text_path(&root.join("npm"))?
        );
    }
    if let Some(exe) = wrapper {
        let (name, value) = endpoint(root)?;
        #[cfg(unix)]
        let canonical = dir.canonicalize().map_err(err)?;
        #[cfg(unix)]
        let dir = canonical.as_path();
        let base = text_path(dir)?;
        if base.contains(if cfg!(windows) { ';' } else { ':' }) {
            return Err("Unsupported path separator in runner folder".into());
        }
        s += &format!(
            "RUSTC_WRAPPER={exe}\nSCCACHE_CONF={}\n{name}={value}\nSCCACHE_BASEDIRS={base}\nSCCACHE_BASEDIRS_VERBATIM_ENV_DEPS=CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH\nSCCACHE_ALLOW_INCREMENTAL=1\n",
            text_path(&root.join("cache.toml"))?
        );
    }
    let digest = Sha256::digest(s.as_bytes());
    Ok(format!("{MARKER}={digest:x}\n{s}"))
}

// Only remove an intact block. Never interpret a saved wrapper path as a command.
fn split_env(dir: &Path, root: &Path, data: &str) -> Result<(bool, bool, String)> {
    if !data.lines().any(|l| key(l) == MARKER) {
        return Ok((false, false, data.into()));
    }
    let mut lines = data
        .lines()
        .skip_while(|l| key(l) != MARKER)
        .skip(1)
        .peekable();
    let deps = lines.peek().is_some_and(|l| key(l) == "CARGO_HOME");
    if deps {
        lines.next();
        lines.next();
    }
    let wrapper = lines.next().and_then(|l| l.strip_prefix("RUSTC_WRAPPER="));
    let mut expected = block(dir, root, deps, wrapper)?;
    // A user-provided wrapper can immediately follow our dependencies-only block.
    let marker = data.lines().find(|l| key(l) == MARKER);
    let compiler = wrapper.is_some() && marker == expected.lines().next();
    if !compiler && deps {
        expected = block(dir, root, true, None)?;
    }
    let invalid =
        "RunnerDeck cache settings in .env were modified. Review the file before continuing.";
    if expected.is_empty() {
        return Err(invalid.into());
    }
    let mut rest = String::new();
    let mut iter = data.split_inclusive('\n');
    for line in iter.by_ref() {
        if key(line) == MARKER {
            let mut actual = line.to_owned();
            for _ in 1..expected.lines().count() {
                actual.push_str(iter.next().ok_or(invalid)?);
            }
            if actual.replace("\r\n", "\n") != expected {
                return Err(invalid.into());
            }
            break;
        }
        rest.push_str(line);
    }
    rest.extend(iter);
    if rest.lines().any(|l| key(l) == MARKER) {
        return Err(invalid.into());
    }
    Ok((deps, compiler, rest))
}

fn merge(mut rest: String, settings: &str) -> Result<String> {
    for line in rest.lines() {
        let name = key(line);
        if settings.lines().any(|l| key(l) == name)
            || (settings.contains("RUSTC_WRAPPER=") && name.starts_with("SCCACHE_"))
        {
            return Err(format!(
                "{name} is already configured in .env. Left unchanged."
            ));
        }
    }
    if !settings.is_empty() && !rest.is_empty() && !rest.ends_with('\n') {
        rest.push('\n')
    }
    rest.push_str(settings);
    Ok(rest)
}

fn server(root: &Path, stop: bool) -> Result<Option<Stats>> {
    let (name, value) = endpoint(root)?;
    #[cfg(unix)]
    let connection = std::os::unix::net::UnixStream::connect(&value);
    #[cfg(windows)]
    let connection = std::net::TcpStream::connect(format!("127.0.0.1:{value}"));
    match connection {
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None)
        }
        Err(e) => return Err(err(e)),
        Ok(stream) => drop(stream),
    }
    let exe = binary().ok_or("Stop the repository sccache server before continuing")?;
    let mut cmd = command(text_path(&exe)?);
    cmd.env_remove("SCCACHE_SERVER_UDS")
        .env_remove("SCCACHE_SERVER_PORT");
    cmd.env(name, &value)
        .env("SCCACHE_CONF", root.join("cache.toml"));
    let data = checked(
        cmd.args(["--show-stats", "--stats-format=json"]),
        "Read compiler cache",
    )?;
    let info: Value = serde_json::from_str(&data).map_err(err)?;
    let location = serde_json::to_string(text_path(&root.join("compiler"))?).map_err(err)?;
    if info["cache_location"] != format!("Local disk: {location}") {
        return Err("Unexpected sccache server at this address".into());
    }
    if stop {
        let mut cmd = command(text_path(&exe)?);
        cmd.env_remove("SCCACHE_SERVER_UDS")
            .env_remove("SCCACHE_SERVER_PORT");
        checked(
            cmd.env(name, &value)
                .env("SCCACHE_CONF", root.join("cache.toml"))
                .arg("--stop-server"),
            "Stop compiler cache",
        )?;
    }
    let count = |field: &str| -> Result<u64> {
        Ok(info["stats"][field]["counts"]
            .as_object()
            .ok_or("Unsupported sccache statistics")?
            .values()
            .filter_map(Value::as_u64)
            .sum())
    };
    Ok(Some(Stats {
        hits: count("cache_hits")?,
        misses: count("cache_misses")?,
    }))
}

struct Change {
    path: PathBuf,
    before: String,
    after: String,
    existed: bool,
}

fn plan(changes: &mut Vec<Change>, path: PathBuf, before: String, after: String) -> Result<()> {
    if before != after {
        changes.push(Change {
            existed: path.try_exists().map_err(err)?,
            path,
            before,
            after,
        });
    }
    Ok(())
}

fn apply(changes: &[Change]) -> Result<()> {
    for (index, change) in changes.iter().enumerate() {
        let write = || {
            if read_optional(&change.path)? != change.before {
                return Err("Cache settings changed. Refresh and try again.".into());
            }
            replace(&change.path, &change.after, 0o600)
        };
        if let Err(mut error) = write() {
            for previous in changes[..index].iter().rev() {
                let restored = if read_optional(&previous.path).as_ref() != Ok(&previous.after) {
                    Err("File changed".into())
                } else if previous.existed {
                    replace(&previous.path, &previous.before, 0o600)
                } else {
                    fs::remove_file(&previous.path).map_err(err)
                };
                if let Err(e) = restored {
                    error.push_str(&format!(
                        " Could not restore {}: {e}",
                        previous.path.display()
                    ));
                }
            }
            return Err(error);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Peers {
    leases: Vec<FileLease>,
    changes: Vec<Change>,
    count: usize,
}

struct PeerSettings<'a> {
    scope: &'a Scope,
    dependencies: bool,
    wrapper: Option<&'a str>,
}

// The caller holds the selected installation and lifecycle leases. Include
// case variants of the same GitHub repository on case-sensitive volumes.
fn lock_peers(dir: &Path, root: &Path, enable: Option<PeerSettings<'_>>) -> Result<Peers> {
    let mut peers = Peers::default();
    let mut issues = vec![];
    let base = crate::root()?;
    for owner in directories(&base, &mut issues)? {
        if folder_key(&owner) != folder_key(dir.ancestors().nth(2).unwrap()) {
            continue;
        }
        for repo in directories(&owner, &mut issues)? {
            if folder_key(&repo) != folder_key(dir.parent().unwrap()) {
                continue;
            }
            for peer in directories(&repo, &mut issues)? {
                if peer.canonicalize().map_err(err)? == dir.canonicalize().map_err(err)? {
                    continue;
                }
                let file = peer.join(".env");
                if enable.is_some() {
                    if !peer.join(META).try_exists().map_err(err)? {
                        if peer.join(".runner").try_exists().map_err(err)? {
                            return Err(format!("Refresh runner metadata for {}", peer.display()));
                        }
                        continue;
                    }
                } else if !read_optional(&file)?.lines().any(|l| key(l) == MARKER) {
                    continue;
                }
                peers.leases.push(installation_lock(&peer)?);
                let runner = load(&peer)?;
                let agent = target(&peer, &identity(&peer, &runner)?)?;
                peers.leases.push(lifecycle_lock(agent)?);
                stopped(&peer, &runner).map_err(|e| format!("{}: {e}", runner.name))?;
                let data = read_optional(&file)?;
                let (deps, _, rest) = split_env(&peer, root, &data)?;
                if let Some(settings) = &enable {
                    settings.scope.check(&peer, &runner)?;
                    let deps = match settings.scope {
                        Scope::All(_) => settings.dependencies,
                        Scope::IncludeCompilerPeers(_) => deps,
                    };
                    let updated = merge(rest, &block(&peer, root, deps, settings.wrapper)?)
                        .map_err(|e| format!("{}: {e}", runner.name))?;
                    plan(&mut peers.changes, file, data, updated)?;
                }
                peers.count += 1;
            }
        }
    }
    if !issues.is_empty() {
        return Err(issues.join("\n"));
    }
    Ok(peers)
}

fn clear(root: &Path) -> Result<()> {
    // Check mount boundaries from the cache root before deleting anything.
    measure(root, root)?;
    // Preserve Cargo credentials, installed binaries, config and unrelated data.
    for name in ["cargo/registry", "cargo/git", "npm/_cacache", "compiler"] {
        let path = root.join(name);
        if directory(&path, false)? {
            fs::remove_dir_all(path).map_err(err)?;
        }
    }
    Ok(())
}

pub(crate) fn manage(dir: &Path, expected: &str, request: Request) -> Result<Report> {
    let agent = target(dir, expected)?;
    let runner = verify(dir, expected)?;
    let root = cache_path(&runner.repo)?;
    let _lock = file_lock("shared-cache.lock")?;
    let envfile = dir.join(".env");
    let data = read_optional(&envfile)?;
    let (mut dependencies, mut compiler, rest) = split_env(dir, &root, &data)?;
    let create = matches!(
        request,
        Request::Save {
            dependencies: true,
            ..
        } | Request::Save { compiler: true, .. }
    );
    let exists = directory(root.parent().unwrap(), create)? && directory(&root, create)?;
    let mut limit = read_limit(&root)?;
    let mut exe = binary();
    let mut configured = 0;
    let mut bytes = None;
    let mut stats = None;
    if exists {
        for name in ["cargo", "npm", "compiler"] {
            directory(&root.join(name), false)?;
        }
    }
    match request {
        Request::Inspect => (),
        Request::Measure => {
            bytes = Some(if exists {
                measure(&root, &root)?.workspace()
            } else {
                0
            });
            if root.join("cache.toml").is_file() {
                stats = server(&root, false)?;
            }
        }
        Request::Save {
            dependencies: d,
            compiler: c,
            limit: n,
            repository,
        } => {
            let _lease = lifecycle_lock(agent)?;
            stopped(dir, &runner)?;
            repository.check(dir, &runner)?;
            let all = !matches!(repository, Scope::IncludeCompilerPeers(false));
            if matches!(repository, Scope::IncludeCompilerPeers(true)) && !c {
                return Err("Select compiler caching to enable it for all runners".into());
            }
            let install = c && exe.is_none();
            if install {
                exe = Some(installer::managed()?);
            }
            let wrapper = if c {
                exe.as_deref().map(text_path).transpose()?
            } else {
                None
            };
            let updated = merge(rest, &block(dir, &root, d, wrapper)?)?;
            let mut peers = if all || (c && n != limit) {
                lock_peers(
                    dir,
                    &root,
                    all.then_some(PeerSettings {
                        scope: &repository,
                        dependencies: d,
                        wrapper,
                    }),
                )?
            } else {
                Peers::default()
            };
            if let Scope::All(members) = &repository {
                if members.len() != peers.count + 1 {
                    return Err(STALE.into());
                }
            }
            let mut changes = vec![];
            let file = root.join("cache.toml");
            if c {
                plan(
                    &mut changes,
                    file.clone(),
                    read_optional(&file)?,
                    config(&root, n)?,
                )?;
                if install {
                    exe = Some(installer::install()?);
                }
                if !changes.is_empty() && file.is_file() {
                    server(&root, true)?;
                }
                limit = n;
            }
            plan(&mut changes, envfile, data, updated)?;
            changes.append(&mut peers.changes);
            apply(&changes)?;
            configured = if all { 1 + peers.count } else { 1 };
            dependencies = d;
            compiler = c;
        }
        Request::Clear => {
            let _lease = lifecycle_lock(agent)?;
            stopped(dir, &runner)?;
            let _peers = lock_peers(dir, &root, None)?;
            if exists {
                if root.join("cache.toml").is_file() {
                    server(&root, true)?;
                }
                clear(&root)?;
            }
        }
    }
    Ok(Report {
        dependencies,
        compiler,
        available: exe.is_some(),
        configured,
        limit,
        path: root,
        bytes,
        stats,
    })
}

fn compiler_tool(install: bool) -> Result<Option<PathBuf>> {
    let _lock = file_lock("shared-cache.lock")?;
    match binary() {
        None if install => installer::install().map(Some),
        found => Ok(found),
    }
}

#[tauri::command]
pub async fn sccache_tool(install: bool) -> Result<Option<PathBuf>> {
    background(move || compiler_tool(install)).await
}

#[tauri::command]
pub async fn build_cache(id: String, expected: String, request: Request) -> Result<Report> {
    background(move || with_runner(&id, || manage(&parse_id(&id)?, &expected, request))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::scenario;

    fn save_deps(enabled: bool) -> Request {
        Request::Save {
            dependencies: enabled,
            compiler: false,
            repository: Scope::default(),
            limit: 10,
        }
    }

    #[test]
    fn opt_in_preserves_hooks_and_rejects_conflicts_and_stale_identity() {
        let (base, dir, _) = scenario(Policy::Retain);
        let id = identity(&dir, &load(&dir).unwrap()).unwrap();
        let env = dir.join(".env");
        let hook = "ACTIONS_RUNNER_HOOK_JOB_COMPLETED=/custom.sh\r\n";
        fs::write(&env, hook).unwrap();
        assert!(manage(&dir, "stale", save_deps(true)).is_err());
        let report = manage(&dir, &id, save_deps(true)).unwrap();
        assert_eq!(report.path, cache_path("Owner/Project").unwrap());
        assert_ne!(report.path, cache_path("other/project").unwrap());
        let data = read_optional(&env).unwrap();
        assert!(data.contains("npm_config_cache="));
        manage(&dir, &id, save_deps(true)).unwrap();
        assert_eq!(data, read_optional(&env).unwrap());
        manage(&dir, &id, save_deps(false)).unwrap();
        assert_eq!(hook, read_optional(&env).unwrap());
        for custom in [
            "NPM_CONFIG_CACHE=/other",
            "cargo_home=/custom",
            "RUNNERDECK_BUILD_CACHE=1\nCARGO_HOME=/edited",
        ] {
            fs::write(&env, custom).unwrap();
            assert!(manage(&dir, &id, save_deps(true)).is_err());
            assert_eq!(read_optional(&env).unwrap(), custom);
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn failed_write_restores_earlier_files() {
        let (base, dir, _) = scenario(Policy::Retain);
        let file = dir.join(".env");
        let new = dir.join("new");
        let stale = dir.join("stale");
        fs::write(&file, "old").unwrap();
        let mut changes = vec![];
        for path in [&file, &new, &stale] {
            plan(
                &mut changes,
                path.clone(),
                read_optional(path).unwrap(),
                "updated".into(),
            )
            .unwrap();
        }
        fs::write(&stale, "external edit").unwrap();
        assert!(apply(&changes).is_err());
        assert_eq!(read_optional(&file).unwrap(), "old");
        assert!(!new.exists());
        assert_eq!(read_optional(&stale).unwrap(), "external edit");
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn repository_enable_preflights_peers_and_preserves_dependency_preferences() {
        // Keep socket paths below the macOS limit.
        let (base, dir, _) = crate::storage::tests::scenario_at(
            Policy::Retain,
            PathBuf::from("/tmp").join(generation()),
        );
        let wrapper = installer::managed().unwrap();
        fs::create_dir_all(wrapper.parent().unwrap()).unwrap();
        replace(&wrapper, "#!/bin/sh\necho sccache 0.23.0\n", 0o700).unwrap();
        let mut runner = load(&dir).unwrap();
        let id = identity(&dir, &runner).unwrap();
        let peer = dir.with_file_name("peer");
        fs::create_dir(&peer).unwrap();
        runner.name = "peer".into();
        save(&peer, &runner).unwrap();
        write_json(&peer.join(".runner"),&serde_json::json!({"agentId":43,"agentName":"peer","gitHubUrl":"https://github.com/owner/project","workFolder":"_work"})).unwrap();
        let other = identity(&peer, &runner).unwrap();
        assert_eq!(compiler_tool(true).unwrap(), Some(wrapper));
        assert!(!dir.join(".env").exists());
        let save_all = || {
            manage(
                &dir,
                &id,
                Request::Save {
                    compiler: true,
                    dependencies: false,
                    repository: Scope::IncludeCompilerPeers(true),
                    limit: 4,
                },
            )
        };
        fs::write(peer.join(".env"), "RUSTC_WRAPPER=/custom").unwrap();
        assert!(save_all().err().unwrap().contains("RUSTC_WRAPPER"));
        assert!(!dir.join(".env").exists());
        fs::write(peer.join(".env"), "KEEP=1\n").unwrap();
        let lease = lifecycle_lock(43).unwrap();
        assert!(save_all().is_err());
        drop(lease);
        manage(&peer, &other, save_deps(true)).unwrap();
        let report = save_all().unwrap();
        assert_eq!(report.configured, 2);
        assert!(report.compiler && !report.dependencies);
        let second = manage(&peer, &other, Request::Inspect).unwrap();
        assert!(second.compiler && second.dependencies);
        assert_eq!(second.limit, 4);
        assert!(read_optional(&peer.join(".env"))
            .unwrap()
            .starts_with("KEEP=1\n"));
        assert_eq!(save_all().unwrap().configured, 2);

        let apply_all = |peer_id: &str, deps: bool, compiler: bool| {
            let request = serde_json::from_value(serde_json::json!({
                "action":"save", "compiler":compiler, "dependencies":deps, "limit":6,
                "repository":{"owner/project/build":id, "owner/project/peer":peer_id}
            }))
            .unwrap();
            manage(&dir, &id, request)
        };
        assert_eq!(apply_all("stale", true, true).err().unwrap(), STALE);
        assert!(!manage(&dir, &id, Request::Inspect).unwrap().dependencies);
        assert_eq!(apply_all(&other, true, true).unwrap().configured, 2);
        for (path, expected) in [(&dir, &id), (&peer, &other)] {
            let report = manage(path, expected, Request::Inspect).unwrap();
            assert!(report.dependencies && report.compiler);
            assert_eq!(report.limit, 6);
        }
        apply_all(&other, true, false).unwrap();
        let report = manage(&peer, &other, Request::Inspect).unwrap();
        assert!(report.dependencies && !report.compiler);
        apply_all(&other, false, false).unwrap();
        assert_eq!(read_optional(&peer.join(".env")).unwrap(), "KEEP=1\n");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn shared_cleanup_respects_peer_leases_and_preserves_non_cache_data() {
        let (base, dir, workspace) = scenario(Policy::Retain);
        let mut runner = load(&dir).unwrap();
        let id = identity(&dir, &runner).unwrap();
        let root = manage(&dir, &id, save_deps(true)).unwrap().path;
        let peer = dir.with_file_name("peer");
        fs::create_dir(&peer).unwrap();
        runner.name = "peer".into();
        save(&peer, &runner).unwrap();
        write_json(&peer.join(".runner"),&serde_json::json!({"agentId":43,"agentName":"peer","gitHubUrl":"https://github.com/owner/project","workFolder":"_work"})).unwrap();
        let other = identity(&peer, &runner).unwrap();
        assert_eq!(manage(&peer, &other, save_deps(true)).unwrap().path, root);
        let file = root.join("cargo/registry/data");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "cache").unwrap();
        let keep = root.join("cargo/credentials.toml");
        fs::write(&keep, "keep").unwrap();
        assert_eq!(manage(&dir, &id, Request::Measure).unwrap().bytes, Some(9));
        let lease = lifecycle_lock(43).unwrap();
        assert!(manage(&dir, &id, Request::Clear).is_err());
        assert!(file.exists());
        drop(lease);
        manage(&dir, &id, Request::Clear).unwrap();
        assert!(!file.exists() && keep.exists() && workspace.exists());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&workspace, root.join("npm")).unwrap();
            assert!(manage(&dir, &id, Request::Clear).is_err());
            assert!(workspace.exists());
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires sccache on PATH"]
    pub(super) fn compiler_reuses_output_across_checkouts() {
        let wrapper = binary().unwrap();
        let root = PathBuf::from("/tmp").join(generation());
        fs::create_dir(&root).unwrap();
        fs::write(root.join("cache.toml"), config(&root, 2).unwrap()).unwrap();
        assert_eq!(read_limit(&root).unwrap(), 2);
        let build = |name: &str| {
            let dir = root.join(name);
            fs::create_dir(&dir).unwrap();
            let settings = block(&dir, &root, true, Some(text_path(&wrapper).unwrap())).unwrap();
            assert_eq!(
                split_env(&dir, &root, &settings).unwrap(),
                (true, true, String::new())
            );

            fs::write(dir.join("lib.rs"), "pub fn add(a:u32,b:u32)->u32 {a+b}").unwrap();
            fs::write(
                dir.join("Cargo.toml"),
                "[package]\nname='sample'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib.rs'\n",
            )
            .unwrap();
            let mut cmd = Command::new("cargo");
            cmd.current_dir(&dir)
                .env_remove("CARGO_TARGET_DIR")
                .envs(settings.lines().map(|l| l.split_once('=').unwrap()))
                .args(["build", "--release", "--offline"]);
            checked(&mut cmd, "compile").unwrap();
            assert!(dir.join("target/release/libsample.rlib").is_file());
        };
        build("first");
        std::thread::scope(|s| {
            s.spawn(|| build("second"));
            s.spawn(|| build("third"));
        });
        let stats = server(&root, true).unwrap().unwrap();
        fs::remove_dir_all(root).unwrap();
        assert_eq!((stats.hits, stats.misses), (2, 1));
    }
}
