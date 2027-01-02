//! Local samples and filtered step labels only. Never send process arguments or raw log lines to the webview.
pub(crate) mod archive;
mod steps;
use crate::{background, parse_id, safe_location, Result};
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use time::{macros::format_description, PrimitiveDateTime};

#[derive(Clone, Serialize)]
pub(crate) struct Sample {
    at: u64,
    cores: usize,
    cpu: f32,
    memory: u64,
    total: u64,
    swap: u64,
    workers: Vec<Worker>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recording_error: Option<String>,
}

#[derive(Clone, Serialize)]
struct Worker {
    step: Option<String>,
    #[serde(skip)]
    exe: Option<PathBuf>,
    started: u64,
    id: Option<String>,
    pid: u32,
    cpu: f32,
    memory: u64,
    processes: usize,
    seconds: u64,
}

impl Worker {
    fn trace(&self) -> archive::Trace {
        archive::Trace {
            pid: self.pid,
            started: self.started,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Job {
    trace: Option<archive::Trace>,
    id: String,
    start: i64,
    seconds: u64,
    outcome: &'static str,
}

fn dirs(ids: Vec<String>) -> Result<Vec<(String, std::path::PathBuf)>> {
    ids.into_iter()
        .map(|id| {
            let dir = parse_id(&id)?;
            safe_location(&dir)?;
            Ok((id, dir))
        })
        .collect()
}

// Consume each edge once. A nested worker owns its own subtree.
fn process_tree(root: Pid, roots: &[Pid], children: &mut HashMap<Pid, Vec<Pid>>) -> Vec<Pid> {
    let mut tree = vec![root];
    let mut index = 0;
    while index < tree.len() {
        if let Some(next) = children.remove(&tree[index]) {
            tree.extend(next.into_iter().filter(|pid| !roots.contains(pid)));
        }
        index += 1;
    }
    tree
}

fn refresh(sys: &mut System) {
    sys.refresh_cpu_usage();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cpu()
            .with_memory()
            .with_exe(UpdateKind::OnlyIfNotSet),
    );
}

fn sample(sys: &mut System) -> Sample {
    refresh(sys);
    sys.refresh_memory();
    let mut children = HashMap::<Pid, Vec<Pid>>::new();
    for (pid, process) in sys.processes() {
        if let Some(parent) = process.parent() {
            children.entry(parent).or_default().push(*pid);
        }
    }
    let mut workers = Vec::new();
    for p in sys.processes().values() {
        let name = p.name().to_string_lossy();
        if !name.eq_ignore_ascii_case("Runner.Worker")
            && !name.eq_ignore_ascii_case("Runner.Worker.exe")
        {
            continue;
        }
        let path = p.exe().and_then(|exe| exe.canonicalize().ok());
        workers.push(Worker {
            step: None,
            id: None,
            exe: path,
            started: p.start_time(),
            pid: p.pid().as_u32(),
            cpu: 0.,
            memory: 0,
            processes: 0,
            seconds: p.run_time(),
        });
    }
    let roots: Vec<_> = workers.iter().map(|w| Pid::from_u32(w.pid)).collect();
    for (worker, root) in workers.iter_mut().zip(&roots) {
        for pid in process_tree(*root, &roots, &mut children) {
            if let Some(process) = sys.process(pid) {
                worker.cpu += process.cpu_usage();
                worker.memory += process.memory();
                worker.processes += 1;
            }
        }
    }
    workers.sort_by_key(|w| (std::cmp::Reverse(w.seconds), w.pid));
    Sample {
        at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        cores: sys.cpus().len(),
        cpu: sys.global_cpu_usage(),
        memory: sys.used_memory(),
        total: sys.total_memory(),
        swap: sys.used_swap(),
        workers,
        recording_error: None,
    }
}

#[derive(Default)]
pub(crate) struct Monitor(Mutex<VecDeque<Sample>>);

impl Monitor {
    fn record(&self, next: Sample) {
        let mut history = self.0.lock().unwrap_or_else(|e| e.into_inner());
        history.retain(|s| s.at < next.at && next.at - s.at <= 3_600_000);
        if history.len() >= 1201 {
            history.pop_front();
        }
        history.push_back(next);
    }

    fn read(&self, ids: Vec<String>, minutes: u64) -> Result<Vec<Sample>> {
        // Resolve runner labels only when the panel opens, outside the sampler lock.
        let paths = dirs(ids)?
            .into_iter()
            .filter_map(|(id, dir)| Some((id, dir.canonicalize().ok()?.join("bin"))))
            .collect::<Vec<_>>();
        let mut history: Vec<_> = {
            let buffer = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let end = buffer.back().map_or(0, |s| s.at);
            buffer
                .iter()
                .filter(|s| end.saturating_sub(s.at) <= minutes.clamp(2, 60) * 60_000)
                .cloned()
                .collect()
        };
        for worker in history.iter_mut().flat_map(|s| &mut s.workers) {
            worker.id = paths
                .iter()
                .find(|(_, bin)| worker.exe.as_ref().is_some_and(|exe| exe.starts_with(bin)))
                .map(|(id, _)| id.clone());
        }
        Ok(history)
    }
}

// Only the desktop app starts this thread. Hidden webviews may suspend JS timers.
pub(crate) fn monitor() -> Arc<Monitor> {
    start_monitor(archive::directory())
}

fn start_monitor(dir: Result<PathBuf>) -> Arc<Monitor> {
    let state = Arc::new(Monitor::default());
    let weak = Arc::downgrade(&state);
    std::thread::spawn(move || {
        let mut sys = System::new();
        refresh(&mut sys);
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        let mut previous = None;
        let mut timelines = HashMap::new();
        loop {
            let Some(monitor) = weak.upgrade() else { break };
            let mut point = sample(&mut sys);
            steps::annotate(&mut point, &mut timelines);
            let active = point.workers.iter().map(Worker::trace).collect::<Vec<_>>();
            point.recording_error = match &dir {
                Ok(path) => archive::record(path, &point, previous.as_ref() != Some(&active)).err(),
                Err(error) => Some(error.clone()),
            };
            previous = Some(active);
            monitor.record(point);
            drop(monitor);
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    state
}

#[tauri::command]
pub(crate) async fn performance_snapshot(
    ids: Vec<String>,
    minutes: u64,
    state: tauri::State<'_, Arc<Monitor>>,
) -> Result<Vec<Sample>> {
    let monitor = Arc::clone(state.inner());
    background(move || monitor.read(ids, minutes)).await
}

fn parse_job(id: &str, name: &str, tail: &str) -> Option<Job> {
    let start = PrimitiveDateTime::parse(
        name,
        format_description!("Worker_[year][month][day]-[hour][minute][second]-utc.log"),
    )
    .ok()?
    .assume_utc()
    .unix_timestamp();
    let (stamp, outcome) = tail.lines().rev().find_map(|line| {
        line.strip_prefix('[')?
            .split_once("Z INFO JobRunner] Job result after all job steps finish: ")
    })?;
    let outcome = match outcome {
        "Succeeded" => "Succeeded",
        "Failed" => "Failed",
        "Canceled" => "Canceled",
        "SucceededWithIssues" => "With issues",
        _ => return None,
    };
    let end = PrimitiveDateTime::parse(
        stamp,
        format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
    )
    .ok()?
    .assume_utc()
    .unix_timestamp();
    Some(Job {
        trace: None,
        id: id.to_owned(),
        start,
        seconds: (end - start).try_into().ok()?,
        outcome,
    })
}

fn history(id: &str, dir: &Path) -> Vec<Job> {
    let diag = dir.join("_diag");
    if !fs::symlink_metadata(&diag).is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let mut logs = fs::read_dir(diag)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name().to_string_lossy().starts_with("Worker_")
                && e.file_type().is_ok_and(|t| t.is_file())
        })
        .collect::<Vec<_>>();
    logs.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
    logs.into_iter()
        .take(6)
        .filter_map(|entry| {
            let mut file = fs::File::open(entry.path()).ok()?;
            let offset = file.metadata().ok()?.len().saturating_sub(65536);
            file.seek(SeekFrom::Start(offset)).ok()?;
            let mut bytes = Vec::new();
            file.take(65536).read_to_end(&mut bytes).ok()?;
            parse_job(
                id,
                entry.file_name().to_str()?,
                &String::from_utf8_lossy(&bytes),
            )
        })
        .take(5)
        .collect()
}

#[tauri::command]
pub(crate) async fn performance_history(
    ids: Vec<String>,
    state: tauri::State<'_, Arc<Monitor>>,
) -> Result<Vec<Job>> {
    let active = state
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .back()
        .map(|s| s.workers.iter().map(Worker::trace).collect::<Vec<_>>())
        .unwrap_or_default();
    background(move || {
        let mut jobs = Vec::new();
        for (id, dir) in dirs(ids)? {
            jobs.extend(history(&id, &dir));
        }
        archive::merge(&archive::directory()?, &mut jobs, &active)?;
        jobs.sort_by_key(|j| std::cmp::Reverse(j.start));
        Ok(jobs)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_across_midnight_and_incomplete_logs() {
        let file = "Worker_20261229-235940-utc.log";
        let line = "[2026-12-30 00:00:10Z INFO JobRunner] Job result after all job steps finish: Canceled\r\n";
        let job = parse_job("id", file, line).unwrap();
        assert_eq!(job.seconds, 30);
        assert_eq!(job.outcome, "Canceled");
        assert!(parse_job("id", file, "").is_none());
        assert!(parse_job("id", file, &line.replace("Canceled", "unexpected")).is_none());
        assert!(parse_job("id", file, &line.replace("2026-12-30", "2026-12-28")).is_none());
    }

    #[test]
    fn history_skips_incomplete_and_limits_results() {
        let root = std::env::temp_dir().join(format!("runnerdeck-history-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let diag = root.join("_diag");
        fs::create_dir(&diag).unwrap();
        for day in 1..=7 {
            let path = diag.join(format!("Worker_202612{day:02}-010000-utc.log"));
            let mut text = " ".repeat(70_000);
            if day < 7 {
                text.push_str(&format!("\n[2026-12-{day:02} 01:05:00Z INFO JobRunner] Job result after all job steps finish: Succeeded\n"));
            }
            fs::write(path, text).unwrap();
        }
        let jobs = history("owner/repo/runner", &root);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(jobs.len(), 5);
        assert!(jobs.iter().all(|j| j.seconds == 300));
        assert!(jobs.windows(2).all(|pair| pair[0].start > pair[1].start));
    }

    #[test]
    #[ignore = "requires local runner IDs in RUNNERDECK_SAMPLE_IDS"]
    fn live_performance() {
        let ids: Vec<String> = std::env::var("RUNNERDECK_SAMPLE_IDS")
            .unwrap()
            .split(',')
            .map(str::to_owned)
            .collect();
        let monitor = Monitor::default();
        let mut current = sample(&mut System::new());
        steps::annotate(&mut current, &mut HashMap::new());
        monitor.record(current);
        let s = monitor.read(ids.clone(), 2).unwrap();
        let jobs: Vec<_> = dirs(ids)
            .unwrap()
            .into_iter()
            .flat_map(|(id, dir)| history(&id, &dir))
            .collect();
        println!("{}", serde_json::json!({"sample": s, "history": jobs}));
        assert!(!jobs.is_empty());
    }

    #[test]
    fn nested_workers_do_not_double_count_children() {
        let [a, b, c, d, e] = [1, 2, 3, 4, 5].map(Pid::from_u32);
        let mut children = HashMap::from([(a, vec![b, c]), (b, vec![d]), (c, vec![e])]);
        assert_eq!(process_tree(a, &[a, c], &mut children), vec![a, b, d]);
        assert_eq!(process_tree(c, &[a, c], &mut children), vec![c, e]);
    }

    #[test]
    fn sample_host() {
        let tmp = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let monitor = start_monitor(Ok(tmp.clone()));
        // No webview or snapshot requests while the sampler runs.
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(100));
            if monitor.0.lock().unwrap().len() >= 2 {
                break;
            }
        }
        let history = monitor.read(vec![], 2).unwrap();
        assert!(history.len() >= 2);
        assert!(history.iter().all(|s| s.recording_error.is_none()));
        drop(monitor);
        if tmp.exists() {
            fs::remove_dir_all(tmp).unwrap();
        }
        let s = history.last().unwrap();
        assert!(s.cores > 0 && s.total > 0 && s.cpu.is_finite());
        assert!(!serde_json::to_string(&history).unwrap().contains("\"exe\""));
    }

    #[test]
    fn rolling_window_expires_samples_and_resets_on_clock_reversal() {
        let monitor = Monitor::default();
        let mut point = sample(&mut System::new());
        for at in 0..100 {
            point.at = at * 3000;
            monitor.record(point.clone());
        }
        let history = monitor.read(vec![], 2).unwrap();
        assert_eq!(history.len(), 41);
        assert_eq!(monitor.read(vec![], 10).unwrap().len(), 100);
        assert_eq!(history[0].at, 59 * 3000);
        point.at += 121_000;
        monitor.record(point.clone());
        assert_eq!(monitor.read(vec![], 2).unwrap().len(), 1);
        point.at = 0;
        monitor.record(point);
        assert_eq!(monitor.read(vec![], 2).unwrap().len(), 1);
    }
}
