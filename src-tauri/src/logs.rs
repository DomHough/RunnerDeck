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
/// Job events are read from one kind of log per platform, so none is counted twice.
fn job_events(key: &str, text: &str) -> Vec<(String, jobs::Event)> {
    if cfg!(any(windows, target_os = "linux")) != diagnostics(key) {
        return Vec::new();
    }
    text.lines()
        .filter_map(|line| jobs::parse(line, diagnostics(key)))
        .collect()
}
/// Results already counted before RunnerDeck kept them, from what is left of the logs.
fn past_events(dir: &Path, runner: &Runner) -> Vec<(String, jobs::Event)> {
    const TAIL: u64 = 4 * 1024 * 1024;
    let mut events = Vec::new();
    for (key, path) in log_paths(dir) {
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
            events.extend(job_events(&key, &text[..end]));
        }
    }
    events
}
pub(super) fn count_jobs(dir: &Path, runner: &mut Runner) -> Result<()> {
    let mut events = if runner.history.is_none() {
        past_events(dir, runner)
    } else {
        Vec::new()
    };
    for (key, path) in log_paths(dir) {
        let Ok(mut file) = fs::File::open(path) else {
            continue;
        };
        let metadata = file.metadata().map_err(err)?;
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
        count.pending.push_str(&String::from_utf8_lossy(&bytes));
        if let Some(end) = count.pending.rfind('\n') {
            let found = job_events(&key, &count.pending[..end]);
            count.jobs += found
                .iter()
                .filter(|(_, event)| matches!(event, jobs::Event::Finished { .. }))
                .count() as u64;
            events.extend(found);
            count.pending = count.pending[end + 1..].to_owned();
        }
        if count.pending.len() > 65536 {
            count.pending.clear();
        }
    }
    runner
        .history
        .get_or_insert_with(Default::default)
        .apply(events);
    Ok(())
}
pub(super) fn read_logs(id: &str, offsets: BTreeMap<String, u64>) -> Result<Vec<LogChunk>> {
    let dir = parse_id(id)?;
    load(&dir)?;
    #[cfg(windows)]
    if service_running(&dir) {
        let _ = platform::sync_windows_service_events(&dir);
    }
    let mut chunks = Vec::new();
    for (source, path) in log_paths(&dir) {
        let Ok(mut file) = fs::File::open(path) else {
            continue;
        };
        let len = file.metadata().map_err(err)?.len();
        let start = offsets
            .get(&source)
            .copied()
            .filter(|offset| *offset <= len)
            .unwrap_or_else(|| len.saturating_sub(128 * 1024));
        file.seek(SeekFrom::Start(start)).map_err(err)?;
        let mut bytes = Vec::new();
        file.take(256 * 1024).read_to_end(&mut bytes).map_err(err)?;
        chunks.push(LogChunk {
            source,
            offset: start + bytes.len() as u64,
            data: String::from_utf8_lossy(&bytes).into_owned(),
        });
    }
    Ok(chunks)
}
