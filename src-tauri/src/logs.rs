//! Read runner logs incrementally, keeping incomplete lines between scans.
use super::*;

pub(super) fn log_paths(dir: &Path) -> BTreeMap<String, PathBuf> {
    let mut paths = BTreeMap::from([("runner".into(), dir.join(OUTPUT))]);
    #[cfg(target_os = "macos")]
    {
        let labels = fs::read_to_string(dir.join(".runnerdeck-services")).unwrap_or_default();
        let current = platform::service_label(dir).unwrap_or_default();
        if let Ok(home) = home() {
            for label in labels.lines().chain(std::iter::once(current.as_str())) {
                if !label.starts_with("actions.runner.") || !safe_part(label) {
                    continue;
                }
                for stream in ["stdout", "stderr"] {
                    paths.insert(
                        format!("{label}/{stream}"),
                        home.join("Library/Logs")
                            .join(label)
                            .join(format!("{stream}.log")),
                    );
                }
            }
        }
    }
    #[cfg(any(target_os = "linux", windows))]
    {
        paths.insert("service".into(), dir.join("runnerdeck-service.log"));
    }
    #[cfg(any(target_os = "linux", windows))]
    {
        // The per-runner listener diagnostics include job completion events and service activity.
        if let Ok(entries) = fs::read_dir(dir.join("_diag")) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("Runner_") && name.ends_with(".log") {
                    paths.insert(format!("diag/{name}"), entry.path());
                }
            }
        }
    }
    paths
}
#[cfg(not(windows))]
pub(super) fn remember_service(dir: &Path) -> Result<()> {
    if let Some(label) = platform::service_label(dir) {
        let path = dir.join(".runnerdeck-services");
        let old = fs::read_to_string(&path).unwrap_or_default();
        if !old.lines().any(|v| v == label) {
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(err)?
                .write_all(format!("{label}\n").as_bytes())
                .map_err(err)?;
        }
    }
    Ok(())
}
fn diagnostics(key: &str) -> bool {
    key.starts_with("diag/")
}
/// Results already counted before RunnerDeck kept them, from what is left of the logs.
fn past_events(dir: &Path, runner: &Runner) -> jobs::Events {
    const TAIL: u64 = 4 * 1024 * 1024;
    let mut events = jobs::Events::default();
    for (key, path) in log_paths(dir) {
        if cfg!(any(windows, target_os = "linux")) != diagnostics(&key) {
            continue;
        }
        let Some(count) = runner.counts.get(&key).filter(|count| count.offset > 0) else {
            continue;
        };
        let Ok(mut file) = fs::File::open(path) else {
            continue;
        };
        if !file
            .metadata()
            .is_ok_and(|m| platform::file_identity(&m) == count.inode && m.len() >= count.offset)
        {
            continue;
        }
        let start = count.offset.saturating_sub(TAIL);
        let mut bytes = Vec::new();
        if file.seek(SeekFrom::Start(start)).is_err()
            || file
                .take(count.offset - start)
                .read_to_end(&mut bytes)
                .is_err()
        {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        if let Some(end) = text.rfind('\n') {
            events.read(&text[..end], diagnostics(&key));
        }
    }
    events
}
pub(super) fn count_jobs(dir: &Path, runner: &mut Runner) -> Result<bool> {
    let mut changed = runner.history.is_none();
    let mut events = if runner.history.is_none() {
        past_events(dir, runner)
    } else {
        jobs::Events::default()
    };
    let paths = log_paths(dir);
    let mut retired = 0;
    runner.counts.retain(|key, count| {
        let Some(name) = key.strip_prefix("diag/") else {
            return true;
        };
        if paths.contains_key(key) {
            return true;
        }
        let missing = fs::symlink_metadata(dir.join("_diag").join(name))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        if missing {
            retired += count.jobs;
            changed = true;
        }
        !missing
    });
    if retired != 0 {
        runner.counts.entry("retired".into()).or_default().jobs += retired;
    }
    for (key, path) in paths {
        if cfg!(any(windows, target_os = "linux")) && !diagnostics(&key) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file()
            || runner.counts.get(&key).is_some_and(|c| {
                c.inode == platform::file_identity(&meta) && c.offset == meta.len()
            })
        {
            continue;
        }
        let Ok(mut file) = fs::File::open(path) else {
            continue;
        };
        let metadata = file.metadata().map_err(err)?;
        changed = true;
        let count = runner.counts.entry(key.clone()).or_default();
        if count.inode != platform::file_identity(&metadata) || count.offset > metadata.len() {
            count.inode = platform::file_identity(&metadata);
            count.offset = 0;
            count.pending.clear();
        }
        file.seek(SeekFrom::Start(count.offset)).map_err(err)?;
        let mut bytes = Vec::new();
        file.take(4 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(err)?;
        count.offset += bytes.len() as u64;
        if count.pending.is_empty() {
            count.pending = String::from_utf8(bytes)
                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        } else {
            count.pending.push_str(&String::from_utf8_lossy(&bytes));
        }
        if let Some(end) = count.pending.rfind('\n') {
            count.jobs += events.read(&count.pending[..end], diagnostics(&key));
            count.pending = count.pending[end + 1..].to_owned();
        }
        if count.pending.len() > 65536 {
            count.pending = String::new();
        }
    }
    events.apply_to(runner.history.get_or_insert_with(Default::default));
    Ok(changed)
}

// Rotate only at a stopped boundary: a running child may still hold the old file.
pub(super) fn rotate_owned_log(dir: &Path, name: &str, runner: &mut Runner) -> Result<()> {
    let path = dir.join(name);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return Ok(());
    };
    if !meta.is_file() {
        return Err("Unexpected runner log type".into());
    }
    if meta.len() < 16 * 1024 * 1024 {
        return Ok(());
    }
    if cfg!(target_os = "macos") && name == OUTPUT {
        count_jobs(dir, runner)?;
        if !runner
            .counts
            .get("runner")
            .is_some_and(|c| c.offset == meta.len())
        {
            return Ok(()); // let discovery catch up before rotating
        }
        save(dir, runner)?;
    }
    fs::rename(&path, dir.join(format!("{name}.1"))).map_err(err)
}

const MAX_BYTES: usize = 256 * 1024;
const MAX_SOURCES: usize = 4;

pub(super) fn read_logs(
    id: &str,
    offsets: BTreeMap<String, LogCursor>,
    archive: Option<usize>,
) -> Result<Vec<LogChunk>> {
    let dir = parse_id(id)?;
    let mut paths = log_paths(&dir);
    for log in [OUTPUT, "runnerdeck-service.log"] {
        let path = dir.join(format!("{log}.1"));
        if path.is_file() {
            paths.insert(format!("previous/{log}"), path);
        }
    }
    read_chunks(paths, offsets, archive)
}

fn read_chunks(
    paths: BTreeMap<String, PathBuf>,
    offsets: BTreeMap<String, LogCursor>,
    archive: Option<usize>,
) -> Result<Vec<LogChunk>> {
    // Order by recency, so historic listener logs cannot starve live output.
    let mut files = paths
        .into_iter()
        .filter_map(|(source, path)| {
            let m = fs::symlink_metadata(&path).ok()?;
            m.is_file().then(|| (m.modified().ok(), source, path))
        })
        .collect::<Vec<_>>();
    files.sort_unstable_by(|a, b| b.cmp(a));
    let first = archive.unwrap_or(0).saturating_mul(MAX_SOURCES);
    let mut chunks = Vec::new();
    let limit = MAX_BYTES / MAX_SOURCES;
    for (_, source, path) in files.into_iter().skip(first).take(MAX_SOURCES) {
        let Ok(mut file) = fs::File::open(path) else {
            continue;
        };
        let meta = file.metadata().map_err(err)?;
        #[cfg(windows)]
        let key = platform::log_file_key(&file)?;
        #[cfg(unix)]
        let key = format!("{:x}", platform::file_identity(&meta));
        let offset = offsets
            .get(&source)
            .filter(|c| c.file == key && c.offset <= meta.len())
            .map(|c| c.offset);
        if offset == Some(meta.len()) {
            continue;
        }
        let start = offset.unwrap_or_else(|| meta.len().saturating_sub(limit as u64));
        file.seek(SeekFrom::Start(start)).map_err(err)?;
        let mut bytes = Vec::new();
        file.take(limit as u64)
            .read_to_end(&mut bytes)
            .map_err(err)?;
        // Leave a partial trailing UTF-8 character for the next read, even if
        // the first character was cut by the initial tail seek.
        let mut end = bytes.len();
        if let Some(i) = bytes.iter().rposition(|b| b & 0xc0 != 0x80) {
            if std::str::from_utf8(&bytes[i..]).is_err_and(|e| e.error_len().is_none()) {
                end = i;
            }
        }
        let mut data = String::from_utf8_lossy(&bytes[..end]).into_owned();
        let mut consumed = end;
        if data.len() > limit {
            consumed = limit / 3;
            while consumed > 0 && bytes[consumed] & 0xc0 == 0x80 && consumed > limit / 3 - 3 {
                consumed -= 1;
            }
            data = String::from_utf8_lossy(&bytes[..consumed]).into_owned();
        }
        chunks.push(LogChunk {
            source,
            cursor: LogCursor {
                file: key,
                offset: start + consumed as u64,
            },
            data,
        });
    }
    Ok(chunks)
}

#[test]
fn terminal_pages_many_sources_with_a_shared_limit() {
    let dir = env::temp_dir().join(generation());
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("output");
    fs::write(&file, vec![b'x'; 256 * 1024]).unwrap();
    let paths: BTreeMap<_, _> = (0..100)
        .map(|i| (format!("{i:03}"), file.clone()))
        .collect();
    let first = read_chunks(paths.clone(), BTreeMap::new(), None).unwrap();
    let next = read_chunks(paths, BTreeMap::new(), Some(1)).unwrap();
    assert_eq!(first.len(), 4);
    assert_eq!(
        first.iter().map(|c| c.data.len()).sum::<usize>(),
        256 * 1024
    );
    assert_eq!(next.len(), 4);
    assert!(first
        .iter()
        .all(|f| next.iter().all(|n| n.source != f.source)));
    fs::remove_dir_all(dir).unwrap();
}
