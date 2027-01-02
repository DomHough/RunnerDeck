//! Recheck the target and work in progress at execution time, including after a prompt.
use super::*;

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub(crate) struct Warning {
    job: Option<String>,
    started: Option<String>,
    busy: Option<bool>,
}

impl Warning {
    pub fn pause_reason(&self) -> &'static str {
        if self.busy == Some(true) || self.job.is_some() {
            "Waiting for the current job to finish"
        } else {
            "Cannot verify idle status. Check GitHub access."
        }
    }
}

pub(crate) fn warning(history: Option<&jobs::History>, busy: Option<bool>) -> Option<Warning> {
    let job = history.and_then(|h| h.current.clone());
    if busy == Some(false) && job.is_none() {
        return None;
    }
    Some(Warning {
        job,
        started: history.and_then(|h| h.started.clone()),
        busy,
    })
}

// An acknowledgment applies only to the same warning. A positive busy
// response is never an override, even when a client resubmits the warning.
fn requires_prompt(risk: &Option<Warning>, accepted: &Option<Warning>) -> bool {
    risk.as_ref()
        .is_some_and(|warning| warning.busy == Some(true) || risk != accepted)
}

pub(crate) fn remote(dir: &Path, runner: &Runner) -> Result<Value> {
    let id = registration_id(dir, runner)?;
    let data = github::api(
        Method::GET,
        &format!("repos/{}/actions/runners/{id}", runner.repo),
    )?;
    if data["id"].as_u64() != Some(id) || data["name"].as_str() != Some(&runner.name) {
        return Err("GitHub registration changed. Refresh the runner.".into());
    }
    Ok(data)
}

pub(crate) fn execute(
    id: &str,
    action: Action,
    expected: &str,
    accepted: Option<Warning>,
) -> Result<Option<Warning>> {
    let dir = parse_id(id)?;
    let mut runner = verify(&dir, expected)?;
    let running = service_running(&dir) || foreground_running(&dir, &runner);
    // Windows needs both the labels and the job state from the same live registration.
    let conversion = cfg!(windows) && matches!(action, Action::Service | Action::Foreground);
    let needs_status = !matches!(action, Action::Start | Action::Once | Action::Ephemeral)
        && (running || dir.join(".runner").is_file());
    let data = if conversion {
        Some(remote(&dir, &runner)?)
    } else if needs_status {
        remote(&dir, &runner).ok()
    } else {
        None
    };
    if needs_status {
        let busy = data.as_ref().and_then(|info| info["busy"].as_bool());
        if running {
            count_jobs(&dir, &mut runner)?;
        }
        let risk = warning(runner.history.as_ref().filter(|_| running), busy);
        if requires_prompt(&risk, &accepted) {
            return Ok(risk);
        }
    }
    // Reopen after waiting for GitHub. A path can now point at another installation.
    let mut current = verify(&dir, expected)?;
    if conversion {
        current.labels = custom_labels(data.as_ref().ok_or("Missing runner registration")?)?;
    }
    change(&dir, &mut current, action, expected)?;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_verified_idle_work_can_stop_without_a_prompt() {
        assert_eq!(warning(None, Some(false)), None);
        assert!(warning(None, None).is_some());
        let busy = warning(None, Some(true));
        assert!(requires_prompt(&busy, &busy));
        let unknown = warning(None, None);
        assert!(!requires_prompt(&unknown, &unknown));
        assert!(requires_prompt(&unknown, &busy));
        assert!(!requires_prompt(&None, &busy));
        let mut history = jobs::History {
            current: Some("build".into()),
            started: Some("first".into()),
            ..Default::default()
        };
        let first = warning(Some(&history), Some(false));
        assert!(first.is_some());
        history.started = Some("second".into());
        assert_ne!(first, warning(Some(&history), Some(false)));
    }
}
