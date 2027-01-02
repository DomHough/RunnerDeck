//! Cooperative admission for compute-heavy workflow commands. Each invocation
//! owns a lease through child exit. No listener credentials or GUI required.
use super::*;
mod hooks;
pub(super) use hooks::prepare;
use std::time::Instant;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Profile {
    #[default]
    Off,
    Personal,
    Balanced,
    Dedicated,
}

impl Profile {
    fn limits(self, cores: usize) -> (usize, usize, u64) {
        let (jobs, percent, reserve) = match self {
            Self::Off => (0, 0, 0),
            Self::Personal => (1, 50, 6),
            Self::Balanced => (2, 75, 4),
            Self::Dedicated => (3, 90, 2),
        };
        let budget = (cores * percent / 100).max(1);
        (jobs.min(budget), budget, reserve << 30)
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct QueueRun {
    // Keep the GitHub run ID separate from the workflow's display number.
    #[serde(default)]
    id: Option<String>,
    workflow: Option<String>,
    branch: Option<String>,
    number: Option<String>,
}

fn queue_run(get: impl Fn(&str) -> Option<String>) -> Option<QueueRun> {
    let field = |key: &str| {
        let raw = get(key)?;
        let value = raw.trim();
        if value.is_empty() || value.len() > 1024 || value.chars().any(char::is_control) {
            return None;
        }
        Some(value.to_string())
    };
    let workflow = field("GITHUB_WORKFLOW");
    let positive_integer = |key| {
        field(key)?
            .parse::<std::num::NonZeroU64>()
            .ok()
            .map(|n| n.to_string())
    };
    let number = positive_integer("GITHUB_RUN_NUMBER");
    let id = positive_integer("GITHUB_RUN_ID");
    let branch = field("GITHUB_HEAD_REF").or_else(|| {
        let name = field("GITHUB_REF_NAME")?;
        Some(if field("GITHUB_REF_TYPE").as_deref() == Some("tag") {
            format!("Tag {name}")
        } else {
            name
        })
    });
    (workflow.is_some() || branch.is_some() || number.is_some()).then_some(QueueRun {
        id,
        workflow,
        branch,
        number,
    })
}

#[derive(Default, Serialize, Deserialize, Clone)]
struct Task {
    // Slots are reused, so only a per-enqueue ticket can identify a stale click.
    #[serde(default)]
    ticket: String,
    slot: usize,
    #[serde(default)]
    job: bool,
    runner: String,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run: Option<QueueRun>,
    threads: usize,
    wait: u64,
    seconds: u64,
    peak: u64,
    cpu: f32,
    code: Option<i32>,
    #[serde(default)]
    started: u64,
}
#[derive(Default, Serialize, Deserialize)]
struct State {
    profile: Profile,
    tasks: Vec<Task>,
    history: Vec<Task>,
}

// Serialize the read/modify/write across all app and workflow processes.
// Waiting tasks follow vector order. A terminated wrapper releases its OS lock.
fn transaction<T>(dir: &Path, change: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
    fs::create_dir_all(dir).map_err(err)?;
    let start = Instant::now();
    let _guard = loop {
        if let Some(lock) = try_file_lease(&dir.join("manager.lock"))? {
            break lock;
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err("Resource manager busy".into());
        }
        thread::sleep(Duration::from_millis(25));
    };
    let path = dir.join("state.json");
    let mut state: State = if path.try_exists().map_err(err)? {
        read_json(&path)?
    } else {
        State::default()
    };
    let before = serde_json::to_vec(&state).map_err(err)?;
    let mut live = Vec::new();
    for task in state.tasks.drain(..) {
        if lease(dir, task.slot)?.is_none() {
            live.push(task)
        }
    }
    state.tasks = live;
    let answer = change(&mut state)?;
    if before != serde_json::to_vec(&state).map_err(err)? {
        write_json(&path, &state)?
    }
    Ok(answer)
}
fn lease(dir: &Path, slot: usize) -> Result<Option<FileLease>> {
    try_file_lease(&dir.join(format!("slot-{slot}.lock")))
}
fn enqueue(dir: &Path, runner: String, job: bool) -> Result<Option<(Task, FileLease)>> {
    transaction(dir, |s| {
        if s.profile == Profile::Off {
            return Ok(None);
        }
        for slot in 0..128 {
            if let Some(lock) = lease(dir, slot)? {
                let task = Task {
                    ticket: generation(),
                    run: queue_run(|key| env::var(key).ok()),
                    repo: env::var("GITHUB_REPOSITORY")
                        .ok()
                        .filter(|repo| repo_parts(repo).is_ok()),
                    slot,
                    job,
                    runner,
                    ..Default::default()
                };
                s.tasks.push(task.clone());
                return Ok(Some((task, lock)));
            }
        }
        Err("Resource queue full".into())
    })
}

fn allocate(s: &State, slot: usize, cores: usize, available: u64, total: u64) -> Option<usize> {
    if s.profile == Profile::Off {
        return Some(0);
    }
    if s.tasks.iter().find(|t| t.threads == 0)?.slot != slot {
        return None;
    }
    let (cap, budget, reserve) = s.profile.limits(cores);
    let running = s.tasks.iter().filter(|t| t.threads > 0).count();
    if running >= cap {
        return None;
    }
    // Always allow one command to progress, even on a small host.
    let pressure = total > 0 && available < reserve.min(total / 2);
    if pressure && running > 0 {
        return None;
    }
    let used: usize = s.tasks.iter().map(|t| t.threads).sum();
    if used >= budget {
        return None;
    }
    // A whole job cannot be resized once the hook returns. Leave up to two
    // slots per later arrival rather than serializing staggered builds.
    let remaining = budget - used;
    let demand = s.tasks.len().min(cap) - running;
    let share = if s.tasks.iter().any(|t| t.slot == slot && t.job) {
        let spare = (cap - running - demand) * (budget / cap).min(2);
        remaining.saturating_sub(spare).div_ceil(demand)
    } else {
        budget / s.tasks.len().min(cap).max(1)
    };
    Some(if pressure {
        1
    } else {
        share.min(budget.saturating_sub(used)).max(1)
    })
}

#[derive(Serialize)]
pub(crate) struct Report {
    #[serde(flatten)]
    state: State,
    hooks: Option<hooks::Summary>,
}
fn do_next(state: &mut State, ticket: &str) -> Result<()> {
    if state.profile == Profile::Off {
        return Err("Local scheduling is off.".into());
    }
    let selected = state
        .tasks
        .iter()
        .position(|task| !ticket.is_empty() && task.ticket == ticket && task.threads == 0)
        .ok_or("That job is no longer waiting for capacity.")?;
    let first = state
        .tasks
        .iter()
        .position(|task| task.threads == 0)
        .unwrap_or(selected);
    state.tasks[first..=selected].rotate_right(1);
    Ok(())
}

#[tauri::command]
pub(crate) async fn resource_manager(
    profile: Option<Profile>,
    next: Option<String>,
) -> Result<Report> {
    background(move || {
        let dir = state_dir()?.join("resources");
        let state = transaction(&dir, |s| {
            if let Some(ticket) = next {
                if profile.is_some() {
                    return Err("Change scheduling and queue order separately.".into());
                }
                do_next(s, &ticket)?;
            }
            if let Some(p) = profile {
                s.profile = p;
            }
            Ok(State {
                profile: s.profile,
                tasks: s.tasks.clone(),
                history: s.history.clone(),
            })
        })?;
        Ok(Report {
            state,
            hooks: profile.map(|_| hooks::sync()).transpose()?,
        })
    })
    .await
}

// Sample the command tree, excluding the wrapper. Never capture argv or env.
fn measure(sys: &mut System, root: Pid, task: &mut Task) {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cpu()
            .with_memory(),
    );
    let mut ids = BTreeSet::from([root]);
    loop {
        let before = ids.len();
        for (pid, p) in sys.processes() {
            if p.parent().is_some_and(|id| ids.contains(&id)) {
                ids.insert(*pid);
            }
        }
        if before == ids.len() {
            break;
        }
    }
    let mut bytes = 0;
    let mut cpu = 0.;
    for p in ids.iter().filter_map(|id| sys.process(*id)) {
        bytes += p.memory();
        cpu += p.cpu_usage();
    }
    task.peak = task.peak.max(bytes);
    task.cpu = task.cpu.max(cpu);
}

fn acquire(dir: &Path, worker: Option<(Pid, u64)>) -> Result<Option<(Task, FileLease)>> {
    let runner = env::var("RUNNER_NAME")
        .ok()
        .filter(|v| safe_part(v))
        .unwrap_or_else(|| "Local".into());
    let Some((mut task, _lease)) = enqueue(dir, runner, worker.is_some())? else {
        return Ok(None);
    };
    let queued = Instant::now();
    // Let simultaneous arrivals share the budget before launching Cargo.
    thread::sleep(Duration::from_millis(250));
    let mut sys = System::new();
    sys.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
    let cores = sys.cpus().len();
    let slot = task.slot;
    loop {
        if let Some((pid, born)) = worker {
            if !hooks::alive(&mut sys, pid, born) {
                return Err("Worker exited while waiting".into());
            }
        }
        sys.refresh_memory();
        task.wait = queued.elapsed().as_secs();
        if task.wait >= 1800 {
            return Err("Timed out waiting for build capacity".into());
        }
        let ready = transaction(dir, |s| {
            let grant = allocate(s, slot, cores, sys.available_memory(), sys.total_memory());
            task.threads = grant.unwrap_or(0);
            if grant.is_some() {
                task.run = None;
            }
            let entry = s
                .tasks
                .iter_mut()
                .find(|t| t.slot == slot)
                .ok_or("Lost allocation")?;
            *entry = task.clone();
            if grant == Some(0) {
                s.tasks.retain(|t| t.slot != slot)
            }
            Ok(grant.is_some())
        })?;
        if ready {
            break;
        }

        thread::sleep(Duration::from_secs(1));
    }
    if task.threads == 0 {
        return Ok(None);
    }
    task.started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok(Some((task, _lease)))
}

fn record(dir: &Path, task: Task) {
    if let Err(e) = transaction(dir, |s| {
        s.tasks.retain(|t| t.slot != task.slot);
        s.history.insert(0, task);
        s.history.truncate(50);
        Ok(())
    }) {
        eprintln!("RunnerDeck could not save history: {e}")
    }
}

fn sample(dir: &Path, sys: &mut System, root: Pid, task: &mut Task) {
    measure(sys, root, task);
    // Losing telemetry must never interrupt a running build.
    let _ = transaction(dir, |s| {
        if let Some(row) = s.tasks.iter_mut().find(|t| t.slot == task.slot) {
            *row = task.clone()
        }
        Ok(())
    });
}

fn execute(dir: &Path, cmd: &mut Command) -> Result<i32> {
    if env::var_os("RUNNERDECK_JOB_MANAGED").is_some() {
        return cmd.status().map(|s| s.code().unwrap_or(1)).map_err(err);
    }
    let Some((mut task, _lease)) = acquire(dir, None)? else {
        return cmd.status().map(|s| s.code().unwrap_or(1)).map_err(err);
    };
    let mut sys = System::new();
    eprintln!(
        "RunnerDeck allocated {} build slots after {}s",
        task.threads, task.wait
    );
    for key in [
        "CARGO_BUILD_JOBS",
        "RUST_TEST_THREADS",
        "RUNNERDECK_THREADS",
    ] {
        cmd.env(key, task.threads.to_string());
    }
    let start = Instant::now();
    let mut child = cmd.spawn().map_err(err)?;
    let mut next = Duration::ZERO;
    loop {
        task.seconds = start.elapsed().as_secs();
        if let Some(status) = child.try_wait().map_err(err)? {
            task.code = Some(status.code().unwrap_or(1));
            break;
        }
        if start.elapsed() >= next {
            sample(dir, &mut sys, Pid::from_u32(child.id()), &mut task);
            next = start.elapsed() + Duration::from_secs(3);
        }
        thread::sleep(Duration::from_millis(100));
    }
    let code = task.code.unwrap_or(1);
    record(dir, task);
    Ok(code)
}

pub(super) fn handle_cli() {
    hooks::handle_cli();
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--manage-build")) {
        return;
    }
    let result = (|| {
        let mut cmd = Command::new(args.next().ok_or("Expected a build executable")?);
        cmd.args(args);
        execute(&state_dir()?.join("resources"), &mut cmd)
    })();
    std::process::exit(result.unwrap_or_else(|e| {
        eprintln!("RunnerDeck: {e}");
        1
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(n: usize) -> State {
        State {
            profile: Profile::Balanced,
            tasks: (0..n)
                .map(|slot| Task {
                    slot,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }
    #[test]
    fn respects_fifo_memory_and_allocations() {
        let mut s = queue(1);
        let grant = |s: &State, id| allocate(s, id, 8, 8 << 30, 16 << 30);
        assert_eq!(grant(&s, 0), Some(6));
        s = queue(3);
        assert_eq!(grant(&s, 1), None);
        assert_eq!(grant(&s, 0), Some(3));
        s.tasks[0].threads = 3;
        assert_eq!(grant(&s, 1), Some(3));
        assert_eq!(allocate(&s, 1, 8, 1 << 30, 16 << 30), None);
        s.tasks[0].threads = 6;
        assert_eq!(grant(&s, 1), None);
        s.tasks[0].threads = 3;
        s.tasks[1].threads = 3;
        assert_eq!(grant(&s, 2), None);
        s.profile = Profile::Off;
        assert_eq!(grant(&s, 2), Some(0));
        assert_eq!(allocate(&queue(1), 0, 1, 0, 1024), Some(1));
    }

    #[test]
    fn later_jobs_can_start_without_resizing_active_builds() {
        let grant = |s: &State, id| allocate(s, id, 8, 8 << 30, 16 << 30);
        for (profile, expected) in [
            (Profile::Balanced, vec![4, 2]),
            (Profile::Dedicated, vec![3, 2, 2]),
        ] {
            let mut s = State {
                profile,
                ..Default::default()
            };
            for (slot, n) in expected.into_iter().enumerate() {
                s.tasks.push(Task {
                    job: true,
                    slot,
                    ..Default::default()
                });
                assert_eq!(grant(&s, slot), Some(n));
                s.tasks[slot].threads = n;
            }
            s.tasks.push(Task {
                job: true,
                slot: 4,
                ..Default::default()
            });
            assert_eq!(grant(&s, 4), None);
        }
        let mut s = queue(2);
        for task in &mut s.tasks {
            task.job = true
        }
        assert_eq!(grant(&s, 0), Some(3));
        s.tasks[0].threads = 3;
        assert_eq!(grant(&s, 1), Some(3));
    }

    #[test]
    fn reads_local_run_details_without_requiring_every_field() {
        let read = |pairs: &[(&str, &str)]| {
            queue_run(|key| {
                pairs
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| value.to_string())
            })
        };
        assert!(read(&[]).is_none());
        let push = read(&[
            ("GITHUB_HEAD_REF", ""),
            ("GITHUB_REF_NAME", "feature/local"),
            ("GITHUB_RUN_NUMBER", "bad"),
            ("GITHUB_RUN_ID", "123/job/4"),
        ])
        .unwrap();
        assert_eq!(push.branch.as_deref(), Some("feature/local"));
        assert!(push.number.is_none());
        assert!(push.id.is_none());
        let old: QueueRun = serde_json::from_str(r#"{"number":"782"}"#).unwrap();
        assert!(old.id.is_none());
        let tag = read(&[("GITHUB_REF_TYPE", "tag"), ("GITHUB_REF_NAME", "v1")]).unwrap();
        assert_eq!(tag.branch.as_deref(), Some("Tag v1"));
    }

    #[test]
    fn promotion_honors_capacity_and_rejects_stale_tickets() {
        let dir = env::temp_dir().join(generation());
        transaction(&dir, |s| {
            s.profile = Profile::Balanced;
            Ok(())
        })
        .unwrap();
        let active = enqueue(&dir, "active".into(), true).unwrap().unwrap();
        let first = enqueue(&dir, "first".into(), true).unwrap().unwrap();
        let second = enqueue(&dir, "second".into(), false).unwrap().unwrap();
        let last = enqueue(&dir, "last".into(), true).unwrap().unwrap();
        transaction(&dir, |s| {
            s.tasks[0].threads = 3;
            assert!(do_next(s, &active.0.ticket).is_err());
            do_next(s, &last.0.ticket)
        })
        .unwrap();
        transaction(&dir, |s| {
            assert_eq!(
                s.tasks
                    .iter()
                    .map(|t| t.runner.as_str())
                    .collect::<Vec<_>>(),
                ["active", "last", "first", "second"]
            );
            assert_eq!(s.tasks[0].threads, 3);
            assert_eq!(allocate(s, first.0.slot, 8, 8 << 30, 16 << 30), None);
            assert_eq!(allocate(s, last.0.slot, 8, 1 << 30, 16 << 30), None);
            assert_eq!(allocate(s, last.0.slot, 8, 8 << 30, 16 << 30), Some(3));
            Ok(())
        })
        .unwrap();
        let stale = last.0.ticket;
        drop(last.1);
        let replacement = enqueue(&dir, "last".into(), true).unwrap().unwrap();
        assert_eq!(replacement.0.slot, last.0.slot);
        assert!(transaction(&dir, |s| do_next(s, &stale)).is_err());
        drop((active, first, second, replacement));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn removes_abandoned_leases() {
        let dir = env::temp_dir().join(generation());
        assert!(enqueue(&dir, "test".into(), false).unwrap().is_none());
        transaction(&dir, |s| {
            s.profile = Profile::Personal;
            Ok(())
        })
        .unwrap();
        let first = enqueue(&dir, "one".into(), false).unwrap().unwrap();
        let second = enqueue(&dir, "two".into(), false).unwrap().unwrap();
        assert_ne!(first.0.slot, second.0.slot);
        drop(first);
        transaction(&dir, |s| {
            assert_eq!(s.tasks.len(), 1);
            assert_eq!(s.tasks[0].runner, "two");
            Ok(())
        })
        .unwrap();
        drop(second);
        transaction(&dir, |s| {
            assert!(s.tasks.is_empty());
            Ok(())
        })
        .unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn forwards_build_status_and_environment() {
        let dir = env::temp_dir().join(generation());
        transaction(&dir, |s| {
            s.profile = Profile::Personal;
            Ok(())
        })
        .unwrap();
        let code=execute(&dir,Command::new("/bin/sh").args(["-c",r#"test "$CARGO_BUILD_JOBS" -ge 1 && test "$RUNNERDECK_THREADS" = "$RUST_TEST_THREADS" && exit 23"#])).unwrap();
        assert_eq!(code, 23);
        transaction(&dir, |s| {
            assert!(s.tasks.is_empty());
            assert_eq!(s.history[0].code, Some(23));
            Ok(())
        })
        .unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
