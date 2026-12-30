//! Local samples only. Never send process arguments, log lines or step names to the webview.
use crate::{background, parse_id, safe_location, Result};
use serde::Serialize;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use time::{macros::format_description, PrimitiveDateTime};

#[derive(Serialize)]
pub(crate) struct Sample {
    cores: usize,
    cpu: f32,
    memory: u64,
    total: u64,
    swap: u64,
    workers: Vec<Worker>,
}

#[derive(Serialize)]
struct Worker {
    id: Option<String>,
    seconds: u64,
}

#[derive(Serialize)]
pub(crate) struct Job {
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

fn sample(ids: Vec<String>) -> Result<Sample> {
    let paths = dirs(ids)?
        .into_iter()
        .filter_map(|(id, dir)| Some((id, dir.canonicalize().ok()?)))
        .collect::<Vec<_>>();
    let mut sys = System::new();
    sys.refresh_cpu_usage();
    sys.refresh_memory();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_exe(UpdateKind::Always),
    );
    let mut workers = Vec::new();
    for p in sys.processes().values() {
        let name = p.name().to_string_lossy();
        if !name.eq_ignore_ascii_case("Runner.Worker")
            && !name.eq_ignore_ascii_case("Runner.Worker.exe")
        {
            continue;
        }
        let path = p.exe().and_then(|exe| exe.canonicalize().ok());
        let id = paths
            .iter()
            .find(|(_, dir)| {
                path.as_ref()
                    .is_some_and(|exe| exe.starts_with(dir.join("bin")))
            })
            .map(|(id, _)| id.clone());
        workers.push(Worker {
            id,
            seconds: p.run_time(),
        });
    }
    workers.sort_by_key(|w| std::cmp::Reverse(w.seconds));
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    sys.refresh_cpu_usage();
    Ok(Sample {
        cores: sys.cpus().len(),
        cpu: sys.global_cpu_usage(),
        memory: sys.used_memory(),
        total: sys.total_memory(),
        swap: sys.used_swap(),
        workers,
    })
}

#[tauri::command]
pub(crate) async fn performance_snapshot(ids: Vec<String>) -> Result<Sample> {
    background(move || sample(ids)).await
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
pub(crate) async fn performance_history(ids: Vec<String>) -> Result<Vec<Job>> {
    background(move || {
        let mut jobs = Vec::new();
        for (id, dir) in dirs(ids)? {
            jobs.extend(history(&id, &dir));
        }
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
        let s = sample(ids.clone()).unwrap();
        let jobs: Vec<_> = dirs(ids)
            .unwrap()
            .into_iter()
            .flat_map(|(id, dir)| history(&id, &dir))
            .collect();
        println!("{}", serde_json::json!({"sample": s, "history": jobs}));
        assert!(!jobs.is_empty());
    }

    #[test]
    fn sample_host() {
        let s = sample(vec![]).unwrap();
        assert!(s.cores > 0 && s.total > 0 && s.cpu.is_finite());
    }
}
