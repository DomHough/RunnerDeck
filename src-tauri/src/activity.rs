//! What a runner's job is doing on GitHub, and the output of its steps.
use super::{concurrency, err, github, repo_parts, workflows, Result};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    cmp::Reverse,
    collections::{HashMap, VecDeque},
    fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const TAIL: u64 = 512 * 1024;
const KEEP_LINES: usize = 400;

/// Where a job is on GitHub.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, Hash)]
pub struct Link {
    pub url: String,
    pub workflow: String,
    pub branch: String,
    /// When GitHub queued it. The job started once a runner took it.
    #[serde(default)]
    pub queued: Option<String>,
}
impl Link {
    fn job_id(&self) -> Option<u64> {
        self.url.rsplit_once("/job/")?.1.parse().ok()
    }
    fn run_id(&self) -> Option<u64> {
        let (_, rest) = self.url.split_once("/actions/runs/")?;
        rest.split('/').next()?.parse().ok()
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Step {
    number: u64,
    name: String,
    status: String,
    conclusion: Option<String>,
    started_at: Option<String>,
    completed_at: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Job {
    name: String,
    runner_name: Option<String>,
    status: String,
    conclusion: Option<String>,
    started_at: Option<String>,
    completed_at: Option<String>,
    html_url: String,
    workflow_name: Option<String>,
    head_branch: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    steps: Vec<Step>,
}
impl Job {
    pub fn link(&self) -> Link {
        Link {
            url: self.html_url.clone(),
            workflow: self.workflow_name.clone().unwrap_or_default(),
            branch: self.head_branch.clone().unwrap_or_default(),
            queued: self.created_at.clone(),
        }
    }
    fn ran_on(&self, runner: &str) -> bool {
        self.runner_name
            .as_deref()
            .is_some_and(|name| name.eq_ignore_ascii_case(runner))
    }
}

pub fn fetch(repo: &str, link: &Link) -> Result<Job> {
    repo_parts(repo)?;
    let id = link.job_id().ok_or("Invalid job address")?;
    let job = github::api(Method::GET, &format!("repos/{repo}/actions/jobs/{id}"))?;
    serde_json::from_value(job).map_err(err)
}
fn runs(repo: &str, query: &str) -> Result<Vec<u64>> {
    repo_parts(repo)?;
    let list = github::api(Method::GET, &format!("repos/{repo}/actions/runs?{query}"))?;
    Ok(list["workflow_runs"]
        .as_array()
        .ok_or("Invalid GitHub workflow runs response")?
        .iter()
        .filter_map(|run| run["id"].as_u64())
        .collect())
}
fn jobs_of(repo: &str, run: u64, requests: &AtomicUsize) -> Result<Vec<Job>> {
    job_pages(requests, |page| {
        github::api(
            Method::GET,
            &format!("repos/{repo}/actions/runs/{run}/jobs?per_page=100&page={page}"),
        )
    })
}
fn job_pages(
    requests: &AtomicUsize,
    mut get: impl FnMut(usize) -> Result<serde_json::Value>,
) -> Result<Vec<Job>> {
    let mut jobs = Vec::new();
    for page in 1..=5 {
        requests.fetch_add(1, Ordering::Relaxed);
        let list = get(page)?;
        let found: Vec<Job> = serde_json::from_value(list["jobs"].clone()).map_err(err)?;
        let last = found.len() < 100
            || list["total_count"]
                .as_u64()
                .is_some_and(|n| n <= (page * 100) as u64);
        jobs.extend(found);
        if last {
            return Ok(jobs);
        }
    }
    Err("Run exceeds the 500-job scan limit. Open it on GitHub.".into())
}
/// Looks through runs a few at a time, newest first, until `found` has what it needs.
fn search(
    repo: &str,
    runs: &[u64],
    requests: &AtomicUsize,
    mut found: impl FnMut(Vec<Job>) -> bool,
) -> Result<()> {
    for batch in runs.chunks(6) {
        let results: Vec<Result<Vec<Job>>> = std::thread::scope(|scope| {
            let reads: Vec<_> = batch
                .iter()
                .map(|run| scope.spawn(move || jobs_of(repo, *run, requests)))
                .collect();
            reads
                .into_iter()
                .map(|read| read.join().unwrap_or(Err("Could not read jobs".into())))
                .collect()
        });
        for jobs in results {
            if found(jobs?) {
                return Ok(());
            }
        }
    }
    Ok(())
}
/// The job a runner is on now. `known` are its earlier jobs, which GitHub can still list for a moment.
pub fn find_running(repo: &str, runner: &str, known: &[&Link]) -> Result<Option<Job>> {
    let mut running = None;
    let runs = runs(repo, "status=in_progress&per_page=30")?;
    search(repo, &runs, &AtomicUsize::new(0), |jobs| {
        running = jobs.into_iter().find(|job| {
            job.status == "in_progress"
                && job.ran_on(runner)
                && !known.iter().any(|link| link.url == job.html_url)
        });
        running.is_some()
    })?;
    Ok(running)
}
/// A job GitHub is holding until a self-hosted runner takes it.
#[derive(Debug, PartialEq, Serialize)]
pub struct Waiting {
    repo: String,
    name: String,
    link: Link,
    since: Option<String>,
    /// GitHub only gives it to a runner that has every one of these.
    labels: Vec<String>,
}
/// A run, or one of its jobs, that its workflow's `concurrency` setting holds back.
#[derive(Debug, PartialEq, Serialize)]
pub struct Held {
    repo: String,
    name: String,
    link: Link,
    since: Option<String>,
    place: concurrency::Place,
}
#[derive(Default, Serialize)]
pub struct Queue {
    jobs: Vec<Waiting>,
    held: Vec<Held>,
    /// Repositories that couldn't be checked, with the reason.
    failed: Vec<(String, String)>,
    /// How many requests this took, so the next look can keep within GitHub's limit.
    requests: usize,
}
fn waiting_in(repo: &str, jobs: Vec<Job>) -> Vec<Waiting> {
    jobs.into_iter()
        .filter(|job| job.status == "queued" && !job.labels.is_empty())
        .filter(|job| !workflows::hosted_only(&job.labels))
        .map(|job| Waiting {
            repo: repo.to_owned(),
            name: job.name.clone(),
            link: job.link(),
            since: job.created_at.clone().or(job.started_at.clone()),
            labels: job.labels,
        })
        .collect()
}
fn runs_with(repo: &str, status: &str, requests: &AtomicUsize) -> Result<Vec<concurrency::Run>> {
    run_pages(status, requests, |page| {
        github::api(
            Method::GET,
            &format!("repos/{repo}/actions/runs?status={status}&per_page=100&page={page}"),
        )
    })
}

fn run_pages(
    status: &str,
    requests: &AtomicUsize,
    mut get: impl FnMut(usize) -> Result<serde_json::Value>,
) -> Result<Vec<concurrency::Run>> {
    let mut runs = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // GitHub limits filtered run searches to 1,000 results.
    for page in 1..=10 {
        requests.fetch_add(1, Ordering::Relaxed);
        let mut response = get(page)?;
        let total = response["total_count"].as_u64();
        let found: Vec<concurrency::Run> =
            serde_json::from_value(response["workflow_runs"].take()).map_err(err)?;
        let last = total.map_or(found.len() < 100, |n| n <= page as u64 * 100);
        if found.is_empty() && !last {
            return Err(format!("Incomplete list of {status} runs. Try again."));
        }
        // New runs can shift the page boundary during a scan.
        runs.extend(found.into_iter().filter(|run| seen.insert(run.id)));
        if last {
            return Ok(runs);
        }
    }
    Err(format!(
        "Reached GitHub’s 1,000 {status} run search limit. Check the full queue on GitHub."
    ))
}
fn repo_queue(repo: &str, requests: &AtomicUsize) -> Result<(Vec<Waiting>, Vec<Held>)> {
    repo_parts(repo)?;
    // A run under way can still have jobs that wait.
    let mut titles = HashMap::new();
    for status in ["queued", "in_progress"] {
        let runs = runs_with(repo, status, requests)?;
        titles.extend(runs.iter().map(|run| (run.id, run.title())));
    }
    let pending = runs_with(repo, "pending", requests)?;
    let mut ids: Vec<u64> = titles.keys().copied().collect();
    ids.sort_unstable();
    let mut waiting = Vec::new();
    let mut held_jobs = Vec::new();
    search(repo, &ids, requests, |jobs| {
        let (held, others): (Vec<_>, Vec<_>) =
            jobs.into_iter().partition(|job| job.status == "pending");
        held_jobs.extend(held);
        waiting.extend(waiting_in(repo, others));
        false
    })?;
    let mut held = Vec::new();
    for run in pending {
        if !concurrency::may_need_own_runner(repo, &run, requests) {
            continue;
        }
        held.push(Held {
            repo: repo.to_owned(),
            name: run.title(),
            place: concurrency::place(repo, run.id, None, &titles, requests),
            since: run.created_at,
            link: Link {
                url: run.html_url,
                workflow: String::new(),
                branch: run.head_branch.unwrap_or_default(),
                queued: None,
            },
        });
    }
    // The setting can also be on a single job of a run that is under way.
    for job in held_jobs {
        if workflows::hosted_only(&job.labels) {
            continue;
        }
        let link = job.link();
        let place = match (link.run_id(), link.job_id()) {
            (Some(run), Some(id)) => concurrency::place(repo, run, Some(id), &titles, requests),
            _ => concurrency::Place::default(),
        };
        held.push(Held {
            repo: repo.to_owned(),
            name: job.name,
            link,
            since: job.created_at,
            place,
        });
    }
    Ok((waiting, held))
}
pub fn queue(repos: &[String]) -> Queue {
    let mut queue = Queue::default();
    let requests = &AtomicUsize::new(0);
    for batch in repos.chunks(4) {
        let results: Vec<_> = std::thread::scope(|scope| {
            let reads: Vec<_> = batch
                .iter()
                .map(|repo| (repo, scope.spawn(move || repo_queue(repo, requests))))
                .collect();
            reads
                .into_iter()
                .map(|(repo, read)| {
                    let result = read.join().unwrap_or(Err("Could not read jobs".into()));
                    (repo, result)
                })
                .collect()
        });
        for (repo, result) in results {
            match result {
                Ok((jobs, held)) => {
                    queue.jobs.extend(jobs);
                    queue.held.extend(held);
                }
                Err(error) => {
                    queue.failed.push((repo.clone(), error));
                }
            }
        }
    }
    queue.requests = requests.load(Ordering::Relaxed);
    queue
}
/// Jobs this runner finished in the repository's latest runs.
pub fn finished(repo: &str, runner: &str) -> Result<Vec<Job>> {
    let mut all = Vec::new();
    let runs = runs(repo, "per_page=40")?;
    search(repo, &runs, &AtomicUsize::new(0), |jobs| {
        all.extend(
            jobs.into_iter()
                .filter(|job| job.completed_at.is_some() && job.ran_on(runner)),
        );
        false
    })?;
    Ok(all)
}
/// The runner's log has no job address, so a finished job is recognised by when it ended.
pub fn ended_at<'a>(jobs: &'a [Job], at: &str, taken: &[String]) -> Option<&'a Job> {
    const CLOSE: i64 = 120;
    let at = seconds(at)?;
    jobs.iter()
        .filter(|job| !taken.contains(&job.html_url))
        .filter_map(|job| {
            let away = (seconds(job.completed_at.as_deref()?)? - at).abs();
            (away <= CLOSE).then_some((away, job))
        })
        .min_by_key(|(away, _)| *away)
        .map(|(_, job)| job)
}
impl Job {
    /// When it started, written the way the runner's log writes it.
    pub fn started(&self) -> Option<String> {
        Some(self.started_at.as_ref()?.replace('T', " "))
    }
}
/// Seconds since 1970 for `2026-12-29T08:04:31Z`, with a `T` or a space.
fn seconds(text: &str) -> Option<i64> {
    let part = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (part(0, 4)?, part(5, 7)?, part(8, 10)?);
    let year = if month <= 2 { year - 1 } else { year };
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = 365 * year + year / 4 - year / 100 + year / 400 + day_of_year - 719_468;
    Some(days * 86400 + part(11, 13)? * 3600 + part(14, 16)? * 60 + part(17, 19)?)
}

/// Output between two times from GitHub's log, which exists once the whole job has ended.
pub fn github_output(repo: &str, link: &Link, from: &str, to: Option<&str>) -> Result<String> {
    repo_parts(repo)?;
    let id = link.job_id().ok_or("Invalid job address")?;
    between(
        BufReader::with_capacity(65536, github::job_log(repo, id)?),
        from,
        to,
    )
}
/// The same from the log the runner keeps on this computer while the job runs.
pub fn local_output(dir: &Path, from: &str, to: Option<&str>) -> Result<String> {
    let Some(path) = job_page(&dir.join("_diag/pages")) else {
        return Ok(String::new());
    };
    // The runner deletes the file when it has uploaded it.
    let Ok(mut file) = fs::File::open(path) else {
        return Ok(String::new());
    };
    let length = file.metadata().map_err(err)?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL)))
        .map_err(err)?;
    between(BufReader::new(file.take(TAIL)), from, to)
}
/// Each step writes its own `{timeline}_{record}_{page}.log`, and the job writes one with all of them.
/// The job's is the one that began first, since finished steps are deleted.
fn job_page(pages: &Path) -> Option<PathBuf> {
    let files: Vec<_> = fs::read_dir(pages)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let timeline = name.strip_suffix(".log")?.split_once('_')?.0.to_owned();
            let metadata = entry.metadata().ok()?;
            Some((timeline, entry.path(), metadata))
        })
        .collect();
    let newest = files
        .iter()
        .max_by_key(|(_, _, metadata)| metadata.modified().ok())?;
    files
        .iter()
        .filter(|(timeline, _, _)| *timeline == newest.0)
        .filter_map(|(_, path, metadata)| {
            let mut start = [0u8; 40];
            let size = fs::File::open(path).ok()?.read(&mut start).ok()?;
            let start = String::from_utf8_lossy(&start[..size]).into_owned();
            let (at, _) = stamp(&start)?;
            Some(((at.to_owned(), Reverse(metadata.len())), path))
        })
        .min_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, path)| path.clone())
}
/// Splits `2026-12-29T08:04:31.1234567Z message`.
fn stamp(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start_matches('\u{feff}');
    let bytes = line.as_bytes();
    if bytes.len() < 20 || !bytes[0].is_ascii_digit() || bytes[10] != b'T' || bytes[19] != b'.' {
        return None;
    }
    Some(line.split_once(' ').unwrap_or((line, "")))
}
/// Bound both line count and total bytes, including for progress spinners and
/// build tools that print an entire artifact on one line.
#[derive(Default)]
struct OutputTail {
    lines: VecDeque<String>,
    bytes: usize,
    dropped: bool,
}
impl OutputTail {
    fn push(&mut self, mut text: String) {
        const LIMIT: usize = TAIL as usize;
        if text.len() >= LIMIT {
            text.truncate(text.floor_char_boundary(LIMIT - 4));
            text.push('…');
        }
        self.bytes += text.len() + 1;
        self.lines.push_back(text);
        while self.lines.len() > KEEP_LINES || self.bytes > LIMIT {
            self.bytes -= self.lines.pop_front().unwrap().len() + 1;
            self.dropped = true;
        }
    }
}

fn between(mut log: impl BufRead, from: &str, to: Option<&str>) -> Result<String> {
    fn second(text: &str) -> &str {
        text.get(..19).unwrap_or_default()
    }
    let (from, to) = (second(from), to.map(second));
    let mut lines = OutputTail::default();
    // A new step may start in the same second. Keep the tail through the
    // last error separately until another error confirms the intervening lines.
    let mut after_error: Option<OutputTail> = None;
    let mut inside = false;
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let n = log
            .by_ref()
            .take(TAIL)
            .read_until(b'\n', &mut bytes)
            .map_err(err)?;
        if n == 0 {
            break;
        }
        let clipped = n as u64 == TAIL && !bytes.ends_with(b"\n");
        if clipped {
            log.skip_until(b'\n').map_err(err)?;
        }
        let line = String::from_utf8_lossy(&bytes);
        // A message can span lines. Only its first has a time.
        let text = match stamp(&line) {
            Some((at, text)) => {
                let at = second(at);
                inside = at >= from && to.is_none_or(|to| at <= to);
                if at == from && text.starts_with("##[group]Run ") {
                    lines = OutputTail::default();
                    after_error = None;
                }
                text
            }
            None => &line,
        };
        if !inside {
            continue;
        }
        let Some(mut text) = readable(text) else {
            continue;
        };
        if clipped {
            text.push('…');
        }
        if to.is_some() && text.starts_with("Error: ") {
            if let Some(pending) = after_error.take() {
                if pending.dropped {
                    lines = OutputTail::default();
                }
                for line in pending.lines {
                    lines.push(line);
                }
            }
            lines.push(text);
            after_error = Some(OutputTail::default());
        } else {
            after_error.as_mut().unwrap_or(&mut lines).push(text);
        }
    }
    Ok(lines.lines.make_contiguous().join("\n"))
}
/// Drops colour codes and turns the runner's `##[error]` style markers into words.
fn readable(line: &str) -> Option<String> {
    let mut rest = line.trim_end();
    if !rest.contains(['\u{1b}', '\r']) && !rest.starts_with("##[") {
        return Some(rest.to_owned());
    }
    let mut text = String::with_capacity(rest.len());
    while let Some((before, after)) = rest.split_once('\u{1b}') {
        text.push_str(before);
        rest = match after.strip_prefix('[') {
            Some(code) => code
                .find(|c: char| ('@'..='~').contains(&c))
                .map_or("", |end| &code[end + 1..]),
            None => after,
        };
    }
    text.push_str(rest);
    // A progress line redraws itself. Only its last state is worth showing.
    let text = text.rsplit('\r').next().unwrap_or_default();
    let Some((marker, message)) = text
        .strip_prefix("##[")
        .and_then(|marked| marked.split_once(']'))
    else {
        return Some(text.to_owned());
    };
    match marker {
        "endgroup" => None,
        "error" => Some(format!("Error: {message}")),
        "warning" => Some(format!("Warning: {message}")),
        _ => Some(message.to_owned()),
    }
}
/// Only a run, a job or one of its steps on GitHub may be opened.
pub fn is_job_url(url: &str) -> bool {
    let Some(path) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    let (path, step) = path.split_once('#').unwrap_or((path, "step:1:1"));
    let number = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    let parts: Vec<&str> = path.split('/').collect();
    let step: Vec<&str> = step.split(':').collect();
    let (repo, run) = match parts[..] {
        [owner, repo, "actions", "runs", run, "job", job] if number(job) => {
            (format!("{owner}/{repo}"), run)
        }
        [owner, repo, "actions", "runs", run] => (format!("{owner}/{repo}"), run),
        _ => return false,
    };
    repo_parts(&repo).is_ok()
        && number(run)
        && matches!(step[..], ["step", step, line] if number(step) && number(line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LOG: &str = "\u{feff}2026-12-29T08:04:31.0000000Z the step before
2026-12-29T08:04:31.1000000Z ##[group]Run npm test
2026-12-29T08:04:31.2000000Z \u{1b}[36;1mnpm test\u{1b}[0m
2026-12-29T08:04:31.2000000Z ##[endgroup]
2026-12-29T08:04:40.0000000Z 10%\r100%
2026-12-29T08:04:41.0000000Z expected 1
  received 2
2026-12-29T08:04:42.0000000Z ##[error]Process completed with exit code 1.
2026-12-29T08:04:42.5000000Z Post job cleanup.
2026-12-29T08:04:50.0000000Z later
";

    #[test]
    fn cuts_one_step_out_of_the_log() {
        assert_eq!(
            between(LOG.as_bytes(), "2026-12-29T08:04:31Z", Some("2026-12-29T08:04:42Z")).unwrap(),
            "Run npm test\nnpm test\n100%\nexpected 1\n  received 2\nError: Process completed with exit code 1."
        );
        assert_eq!(
            between(LOG.as_bytes(), "2026-12-29T08:04:50Z", None).unwrap(),
            "later"
        );
        assert_eq!(
            between(LOG.as_bytes(), "2026-12-29T09:00:00Z", None).unwrap(),
            ""
        );
    }

    #[test]
    fn step_tail_keeps_the_last_error_across_large_cleanup_sections() {
        let start = "2026-12-29T08:04:31Z";
        let mut input = b"2026-12-29T08:04:31.000Z ##[error]previous\n".to_vec();
        input.extend_from_slice(b"2026-12-29T08:04:31.001Z ##[group]Run next\noutput\n");
        assert_eq!(
            between(&input[..], start, Some(start)).unwrap(),
            "Run next\noutput"
        );
        input.extend_from_slice(b"##[error]first\n");
        input.extend_from_slice(&b"body\n".repeat(KEEP_LINES + 1));
        input.extend_from_slice(b"##[error]last\n");
        input.extend_from_slice(&b"cleanup\n".repeat(KEEP_LINES + 1));
        let result = between(BufReader::with_capacity(7, &input[..]), start, Some(start)).unwrap();
        assert_eq!(result.lines().count(), KEEP_LINES);
        assert!(result.ends_with("body\nError: last"));
        assert!(!result.contains("first"));
        assert!(!result.contains("cleanup"));
        assert_eq!(
            between(&input[..], start, None).unwrap().lines().last(),
            Some("cleanup")
        );
    }

    #[test]
    fn step_tail_bounds_long_lines_and_resumes_at_the_next_line() {
        let mut input = b"2026-12-29T08:04:31.000Z ".to_vec();
        input.extend_from_slice("€".repeat(TAIL as usize).as_bytes());
        input.extend_from_slice(b"unwanted\nnext\n");
        let result = between(&input[..], "2026-12-29T08:04:31Z", None).unwrap();
        assert!(result.len() <= TAIL as usize);
        assert!(result.ends_with("…\nnext"));
        assert!(!result.contains("unwanted"));
        let mut input = b"2026-12-29T08:04:31.000Z first\n".to_vec();
        input.extend_from_slice(&[0xff; 300_000]);
        let result = between(&input[..], "2026-12-29T08:04:31Z", None).unwrap();
        assert!(result.len() <= TAIL as usize);
        assert!(result.ends_with('…'));
    }

    #[test]
    fn reads_the_job_page_and_not_a_step_or_an_older_job() {
        let dir = std::env::temp_dir().join(format!("runnerdeck-pages-{}", std::process::id()));
        let pages = dir.join("_diag/pages");
        fs::create_dir_all(&pages).unwrap();
        assert_eq!(local_output(&dir, "2026", None).unwrap(), "");
        let write = |name: &str, text: &str, age: u64| {
            let path = pages.join(name);
            fs::write(&path, text).unwrap();
            let time = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        };
        write("old_job_1.log", "2026-12-28T00:00:00.0000000Z old\n", 900);
        write("now_job_1.log", LOG, 1);
        write("now_step_1.log", "2026-12-29T08:04:50.0000000Z step\n", 0);
        assert_eq!(
            local_output(&dir, "2026-12-29T08:04:50Z", None).unwrap(),
            "later"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn matches_finished_jobs_by_time() {
        let job = |id: u32, end: &str| -> Job {
            serde_json::from_value(json!({
                "name": "build", "runner_name": "web-01", "status": "completed",
                "conclusion": "success", "started_at": "2026-12-29T08:00:00Z",
                "completed_at": end, "workflow_name": "CI", "head_branch": "main",
                "html_url": format!("https://github.com/o/r/actions/runs/1/job/{id}"), "steps": []
            }))
            .unwrap()
        };
        let jobs = [
            job(1, "2026-12-29T08:04:00Z"),
            job(2, "2026-12-29T08:05:00Z"),
        ];
        let id = |at, taken: &[String]| ended_at(&jobs, at, taken).and_then(|j| j.link().job_id());
        assert_eq!(id("2026-12-29 08:04:58Z", &[]), Some(2));
        assert_eq!(
            id("2026-12-29 08:04:58Z", &[jobs[1].html_url.clone()]),
            Some(1)
        );
        assert_eq!(id("2026-12-29 09:00:00Z", &[]), None);
        assert_eq!(jobs[0].started().unwrap(), "2026-12-29 08:00:00Z");
        assert_eq!(seconds("2026-03-01T00:00:00Z"), Some(1_772_323_200));
        assert_eq!(seconds("1970-01-01 00:00:09Z"), Some(9));
    }

    #[test]
    fn queue_holds_only_jobs_for_self_hosted_runners() {
        let job = |status: &str, labels: &[&str]| -> Job {
            serde_json::from_value(json!({
                "name": "build", "status": status, "created_at": "2026-12-29T04:13:22Z",
                "started_at": "2026-12-29T04:13:22Z", "runner_name": null, "conclusion": null,
                "completed_at": null, "workflow_name": "CI", "head_branch": "main",
                "html_url": "https://github.com/o/r/actions/runs/1/job/2", "labels": labels
            }))
            .unwrap()
        };
        let waiting = waiting_in(
            "o/r",
            vec![
                job("queued", &["self-hosted", "macOS"]),
                job("in_progress", &["self-hosted", "macOS"]),
                job("queued", &["ubuntu-latest"]),
                job("queued", &[]),
            ],
        );
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].labels, ["self-hosted", "macOS"]);
        assert_eq!(waiting[0].since.as_deref(), Some("2026-12-29T04:13:22Z"));
    }

    #[test]
    fn opens_only_github_jobs() {
        let job = "https://github.com/o/r/actions/runs/12/job/34";
        assert!(is_job_url(job));
        assert!(is_job_url(&format!("{job}#step:6:1")));
        assert!(is_job_url("https://github.com/o/r/actions/runs/12"));
        for url in [
            "https://github.com/o/r/actions/runs",
            "https://github.com/o/r/actions/runs/12/delete",
            "https://github.com.evil.test/o/r/actions/runs/12/job/34",
            "https://github.com/o/r/actions/runs/12/job/34 --help",
            "https://github.com/o/r/actions/runs/12/job/34#x",
            "file:///etc/passwd",
        ] {
            assert!(!is_job_url(url), "{url}");
        }
    }

    #[test]
    fn run_scan_follows_pages_and_deduplicates_moving_runs() {
        let requests = AtomicUsize::new(0);
        let runs =
            run_pages("pending", &requests, |page| {
                let ids = if page == 1 { 1..=100 } else { 100..=101 };
                let rows: Vec<_> = ids.map(|id| serde_json::json!({
                "id":id,"run_number":id,"path":"ci.yml","head_sha":"abc","html_url":"url"
            })).collect();
                Ok(serde_json::json!({"total_count":102,"workflow_runs":rows}))
            })
            .unwrap();
        assert_eq!(requests.load(Ordering::Relaxed), 2);
        assert_eq!(runs.len(), 101);
        assert_eq!(runs[100].id, 101);
    }

    #[test]
    fn counts_pages_including_a_failed_request() {
        let requests = AtomicUsize::new(0);
        let job = serde_json::json!({"name":"check","html_url":"url","status":"queued","labels":["self-hosted","ubuntu-24-build"],"steps":[]});
        let result = job_pages(&requests, |page| {
            if page == 1 {
                Ok(serde_json::json!({"jobs":vec![job.clone();100]}))
            } else {
                Err("offline".into())
            }
        });
        assert_eq!(result.unwrap_err(), "offline");
        assert_eq!(requests.load(Ordering::Relaxed), 2);
        let jobs = job_pages(&requests, |_| Ok(serde_json::json!({"jobs":[job]}))).unwrap();
        assert_eq!(waiting_in("demo/project", jobs).len(), 1);
    }
}
