//! Associate local job history with remote jobs.
use super::*;

/// The job a runner is on, or else its last one. These requests run outside the lock too.
pub(super) fn runner_job_impl(id: &str, running: bool) -> Result<Option<activity::Job>> {
    let dir = parse_id(id)?;
    let runner = load(&dir)?;
    let expected = identity(&dir, &runner)?;
    let mut history = runner.history.unwrap_or_default();
    if !running {
        // Left over from a runner that ended without saying so.
        history.clear_current();
    }
    let last = history.recent.last();
    let (key, link) = match (&history.current, &history.started, last) {
        (Some(_), Some(started), _) => (started.as_str(), &history.link),
        (_, _, Some(last)) => (last.key(), &last.link),
        _ => return Ok(None),
    };
    if let Some(link) = link {
        return activity::fetch(&runner.repo, link).map(Some);
    }
    if history.current.is_none() {
        return Ok(None);
    }
    let known: Vec<_> = history
        .recent
        .iter()
        .filter_map(|job| job.link.as_ref())
        .collect();
    let job = activity::find_running(&runner.repo, &runner.name, &known)?;
    if let Some(job) = &job {
        // If something else holds the lock, the next look finds the job again.
        let slot = entry(&dir)?;
        if let Ok(_guard) = slot.operation.try_lock() {
            let _lease = installation_lock(&dir)?;
            let mut runner = verify(&dir, &expected)?;
            if let Some(history) = &mut runner.history {
                history.set_link(key, job.link());
            }
            save(&dir, &runner)?;
        };
    }
    Ok(job)
}
/// Finds jobs on GitHub that finished while RunnerDeck wasn't there to see them.
pub(super) fn link_history_impl(id: &str) -> Result<()> {
    let dir = parse_id(id)?;
    let runner = load(&dir)?;
    let expected = identity(&dir, &runner)?;
    let unlinked = |history: &jobs::History| history.recent.iter().any(|job| job.link.is_none());
    if !runner.history.as_ref().is_some_and(unlinked) {
        return Ok(());
    }
    let found = activity::finished(&runner.repo, &runner.name)?;
    let slot = entry(&dir)?;
    let _guard = slot.operation.lock().map_err(err)?;
    let _lease = installation_lock(&dir)?;
    let mut runner = verify(&dir, &expected)?;
    let Some(history) = &mut runner.history else {
        return Ok(());
    };
    let mut taken: Vec<String> = history
        .recent
        .iter()
        .filter_map(|job| Some(job.link.as_ref()?.url.clone()))
        .collect();
    for job in history.recent.iter_mut().rev() {
        if job.link.is_some() {
            continue;
        }
        if let Some(found) = activity::ended_at(&found, &job.at, &taken) {
            let link = found.link();
            taken.push(link.url.clone());
            job.link = Some(link);
            job.started = job.started.take().or_else(|| found.started());
        }
    }
    save(&dir, &runner)
}
