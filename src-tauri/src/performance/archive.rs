//! One append-only recording per worker process. The first line is an optional
//! runner ID. Subsequent lines hold time, CPU, resident bytes and an optional filtered step label.
use super::*;
use crate::{err, platform, root, state_dir};
use serde::Deserialize;
use std::io::{BufRead, BufReader, Write};

const KEEP: usize = 100;

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
pub(super) struct Trace {
    pub(super) started: u64,
    pub(super) pid: u32,
}

impl Trace {
    fn name(self) -> String {
        format!("{}-{}.jsonl", self.started, self.pid)
    }

    fn parse(name: &str) -> Option<Self> {
        let (start, pid) = name.strip_suffix(".jsonl")?.split_once('-')?;
        let trace = Self {
            started: start.parse().ok()?,
            pid: pid.parse().ok()?,
        };
        (trace.name() == name).then_some(trace)
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Reading {
    #[serde(default)]
    step: Option<String>,
    at: u64,
    cpu: f32,
    memory: u64,
}

pub(super) fn directory() -> Result<PathBuf> {
    Ok(state_dir()?.join("worker-usage"))
}

fn label(worker: &Worker) -> Option<String> {
    let dir = worker.exe.as_ref()?.parent()?.parent()?;
    let id = dir
        .strip_prefix(root().ok()?.canonicalize().ok()?)
        .ok()?
        .to_str()?
        .replace(std::path::MAIN_SEPARATOR, "/");
    let path = parse_id(&id).ok()?;
    safe_location(&path).ok()?;
    Some(id)
}

fn append(dir: &Path, worker: &Worker, at: u64) -> Result<()> {
    fs::create_dir_all(dir).map_err(err)?;
    let path = dir.join(worker.trace().name());
    let mut file = match fs::OpenOptions::new()
        .create_new(true)
        .append(true)
        .open(&path)
    {
        Ok(mut file) => {
            platform::restrict(&path, 0o600)?;
            writeln!(
                file,
                "{}",
                serde_json::to_string(&label(worker)).map_err(err)?
            )
            .map_err(err)?;
            file
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                return Err("Invalid recording".into());
            }
            fs::OpenOptions::new()
                .append(true)
                .open(path)
                .map_err(err)?
        }
        Err(e) => return Err(err(e)),
    };
    let point = Reading {
        step: worker.step.clone(),
        at,
        cpu: worker.cpu,
        memory: worker.memory,
    };
    let mut line = serde_json::to_vec(&point).map_err(err)?;
    line.push(b'\n');
    file.write_all(&line).map_err(err)
}

fn entries(dir: &Path, active: &[Trace]) -> Result<Vec<Trace>> {
    let files = match fs::read_dir(dir) {
        Ok(files) => files,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(err(e)),
    };
    let mut items = files
        .flatten()
        .filter_map(|e| {
            let trace = Trace::parse(e.file_name().to_str()?)?;
            if active.contains(&trace) || !e.file_type().ok()?.is_file() {
                return None;
            }
            Some((e.metadata().ok()?.modified().ok()?, trace))
        })
        .collect::<Vec<_>>();
    items.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    Ok(items.into_iter().map(|(_, trace)| trace).collect())
}

pub(super) fn record(dir: &Path, sample: &Sample, prune: bool) -> Result<()> {
    let mut failure = Ok(());
    for worker in &sample.workers {
        if let Err(e) = append(dir, worker, sample.at) {
            failure = Err(e);
        }
    }
    if prune {
        let active = sample.workers.iter().map(Worker::trace).collect::<Vec<_>>();
        for old in entries(dir, &active)?.into_iter().skip(KEEP) {
            fs::remove_file(dir.join(old.name())).map_err(err)?;
        }
    }
    failure
}

fn summary(dir: &Path, trace: Trace) -> Option<(String, u64)> {
    let mut file = fs::File::open(dir.join(trace.name())).ok()?;
    let mut header = String::new();
    BufReader::new((&mut file).take(2048))
        .read_line(&mut header)
        .ok()?;
    let id: Option<String> = serde_json::from_str(&header).ok()?;
    let offset = file.metadata().ok()?.len().saturating_sub(512);
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut tail = String::new();
    file.take(512).read_to_string(&mut tail).ok()?;
    let last = tail
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Reading>(line).ok())?;
    Some((
        id.unwrap_or_else(|| "Unmapped worker".into()),
        last.at / 1000,
    ))
}

pub(super) fn merge(dir: &Path, jobs: &mut Vec<Job>, active: &[Trace]) -> Result<()> {
    for trace in entries(dir, active)?.into_iter().take(KEEP) {
        let Some((id, end)) = summary(dir, trace) else {
            continue;
        };
        // The diagnostic file opens just after the OS starts the worker.
        let matching = jobs
            .iter_mut()
            .filter(|j| {
                j.trace.is_none() && j.id == id && j.start.abs_diff(trace.started as i64) <= 5
            })
            .min_by_key(|j| j.start.abs_diff(trace.started as i64));
        if let Some(job) = matching {
            job.trace = Some(trace);
        } else {
            jobs.push(Job {
                id,
                start: trace.started as i64,
                seconds: end.saturating_sub(trace.started),
                outcome: "Last seen",
                trace: Some(trace),
            });
        }
    }
    Ok(())
}

fn read(dir: &Path, trace: Trace) -> Result<Vec<Reading>> {
    let path = dir.join(trace.name());
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return Err("Recording unavailable".into());
    }
    let file = fs::File::open(path).map_err(err)?;
    let mut points = Vec::new();
    let mut lines = BufReader::new(file).lines();
    let header = lines.next().transpose().map_err(err)?.unwrap_or_default();
    for line in lines {
        if let Ok(point) = serde_json::from_str::<Reading>(&line.map_err(err)?) {
            points.push(point);
        }
    }
    // Earlier recordings have no labels. Recover them if diagnostics still exist.
    if points.iter().any(|p| p.step.is_none()) {
        if let Ok(id) = serde_json::from_str::<String>(&header) {
            if let Ok(dir) = parse_id(&id) {
                let mut timeline = steps::Timeline::default();
                if timeline.refresh(&dir, trace.started).is_some() {
                    for point in &mut points {
                        if point.step.is_none() {
                            point.step = timeline.at(point.at);
                        }
                    }
                }
            }
        }
    }
    Ok(points)
}

#[tauri::command]
pub(crate) async fn worker_usage(started: u64, pid: u32) -> Result<Vec<Reading>> {
    background(move || read(&directory()?, Trace { started, pid })).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_entire_recording_and_separates_pid_reuse() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut worker = Worker {
            step: Some("Build".into()),
            started: 10,
            pid: 123,
            id: None,
            exe: None,
            cpu: 180.,
            memory: 400,
            processes: 3,
            seconds: 0,
        };
        let original = worker.trace();
        append(&dir, &worker, 10_050).unwrap();
        worker.cpu = 55.;
        append(&dir, &worker, 7_210_050).unwrap();
        worker.started = 8000;
        append(&dir, &worker, 8_000_050).unwrap();
        let mut jobs = vec![];
        merge(&dir, &mut jobs, &[worker.trace()]).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].seconds, 7200);
        let points = read(&dir, jobs[0].trace.unwrap()).unwrap();
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].cpu, 180.);
        assert_eq!(points[0].step.as_deref(), Some("Build"));
        assert_eq!(points[1].memory, 400);
        assert_eq!(read(&dir, worker.trace()).unwrap().len(), 1);
        // A matching diagnostic enriches the recording instead of duplicating it.
        let path = dir.join(original.name());
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replacen("null", "\"org/repo/build\"", 1)).unwrap();
        let mut jobs = vec![Job {
            id: "org/repo/build".into(),
            start: 11,
            seconds: 7199,
            outcome: "Succeeded",
            trace: None,
        }];
        merge(&dir, &mut jobs, &[worker.trace()]).unwrap();
        assert_eq!(jobs.len(), 1);
        assert!(jobs[0].trace == Some(original));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn earlier_recordings_recover_steps_from_matching_diagnostics() {
        let base = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        crate::TEST_ROOT.with(|r| *r.borrow_mut() = Some(base.clone()));
        let diag = base.join("org/repo/test/_diag");
        fs::create_dir_all(&diag).unwrap();
        let trace = Trace {
            started: 1,
            pid: 22,
        };
        let recording = base.join(trace.name());
        fs::write(
            &recording,
            concat!(
                "\"org/repo/test\"\n",
                r#"{"at":3250,"cpu":3.25,"memory":2048}"#
            ),
        )
        .unwrap();
        assert!(read(&base, trace).unwrap()[0].step.is_none());
        let log = diag.join("Worker_19700101-000001-utc.log");
        fs::write(
            &log,
            concat!(
                "[1970-01-01 00:00:02Z INFO StepsRunner] Processing step: DisplayName='Compile'\n",
                "[1970-01-01 00:00:03Z INFO StepsRunner] Starting the step.\n",
                "[1970-01-01 00:00:09Z INFO StepsRunner] Step result: Succeeded\n"
            ),
        )
        .unwrap();
        assert_eq!(
            read(&base, trace).unwrap()[0].step.as_deref(),
            Some("Compile")
        );
        fs::remove_dir_all(base).unwrap();
        crate::TEST_ROOT.with(|r| *r.borrow_mut() = None);
    }

    #[test]
    fn retention_only_removes_completed_recordings() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let mut point = sample(&mut System::new());
        point.workers = vec![Worker {
            step: None,
            started: 1,
            pid: 123,
            id: None,
            exe: None,
            cpu: 0.,
            memory: 0,
            processes: 1,
            seconds: 0,
        }];
        for started in 2..110 {
            fs::write(dir.join(Trace { started, pid: 123 }.name()), "null\n").unwrap();
        }
        fs::write(dir.join("other.jsonl"), "keep").unwrap();
        record(&dir, &point, true).unwrap();
        assert_eq!(entries(&dir, &[]).unwrap().len(), KEEP + 1);
        assert!(dir.join("1-123.jsonl").exists());
        assert!(dir.join("other.jsonl").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
