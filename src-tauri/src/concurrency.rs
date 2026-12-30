//! What a workflow's `concurrency` setting holds back until the run ahead of it has ended.
use super::{github, workflows};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

#[derive(Debug, Deserialize)]
pub struct Run {
    pub id: u64,
    name: Option<String>,
    run_number: u64,
    path: String,
    pub head_branch: Option<String>,
    head_sha: String,
    pub html_url: String,
    pub created_at: Option<String>,
}
impl Run {
    pub fn title(&self) -> String {
        let name = self.name.as_deref().unwrap_or("Run");
        format!("{name} #{}", self.run_number)
    }
}
/// The run that has to end first.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Holder {
    run: u64,
    name: String,
}
/// Empty when GitHub doesn't say. The run is held either way.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Place {
    /// How many go first.
    ahead: Option<u64>,
    holder: Option<Holder>,
}

/// A held run has no jobs yet, so its workflow file has to tell whether it needs a runner of ours.
pub fn may_need_own_runner(repo: &str, run: &Run, requests: &AtomicUsize) -> bool {
    // A file never changes within one commit.
    static KNOWN: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    let path = run.path.split('@').next().unwrap_or_default();
    let key = format!("{repo}/{path}@{}", run.head_sha);
    if let Ok(known) = KNOWN.lock() {
        if let Some(needed) = known.as_ref().and_then(|known| known.get(&key)) {
            return *needed;
        }
    }
    let mut failed = false;
    let mut read = |path: &str| {
        requests.fetch_add(1, Ordering::Relaxed);
        let file = github::file(repo, path, &run.head_sha);
        failed |= file.is_err();
        file.ok()
    };
    let needed = workflows::may_need_own_runner(path, &mut read, 0);
    if failed {
        // Ask again next time, in case GitHub was only out of reach.
        return needed;
    }
    if let Ok(mut known) = KNOWN.lock() {
        // Repositories can produce new commit keys for the lifetime of the app.
        let entries = known.get_or_insert_default();
        if entries.len() >= 1024 {
            entries.clear();
        }
        entries.insert(key, needed);
    }
    needed
}
/// Asks GitHub what a held run, or one held job of a run, waits behind.
pub fn place(
    repo: &str,
    run: u64,
    job: Option<u64>,
    titles: &HashMap<u64, String>,
    requests: &AtomicUsize,
) -> Place {
    let get = |endpoint: &str| {
        requests.fetch_add(1, Ordering::Relaxed);
        github::api(Method::GET, endpoint).ok()
    };
    let groups = get(&format!(
        "repos/{repo}/actions/runs/{run}/concurrency_groups"
    ));
    let Some((ahead, queue)) = groups.and_then(|groups| position(&groups, run, job)) else {
        return Place::default();
    };
    Place {
        ahead: Some(ahead),
        holder: get(&queue).and_then(|group| holder(&group, titles)),
    }
}
/// Its position in the group it waits in, and where to ask for those ahead.
fn position(groups: &Value, run: u64, job: Option<u64>) -> Option<(u64, String)> {
    let member = groups["concurrency_groups"]
        .as_array()?
        .iter()
        .filter_map(|group| group["group_members"].as_array())
        .flatten()
        .find(|member| {
            member["status"] == "pending"
                && member["run_id"] == run
                && (job.is_none() || member["job_id"].as_u64() == job)
        })?;
    let queue = member["position_url"].as_str()?;
    let queue = queue.strip_prefix("https://api.github.com/")?;
    Some((member["position"].as_u64()?, queue.to_owned()))
}
fn holder(group: &Value, titles: &HashMap<u64, String>) -> Option<Holder> {
    let member = group["group_members"]
        .as_array()?
        .iter()
        .find(|member| member["status"] == "in_progress")?;
    let run = member["run_id"].as_u64()?;
    let name = titles
        .get(&run)
        .map(String::as_str)
        .or(member["run_name"].as_str())?;
    Some(Holder {
        run,
        name: name.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn member(run: u64, job: Option<u64>, status: &str, position: u64) -> Value {
        json!({
            "run_id": run, "run_name": "Deploy hotfix", "job_id": job,
            "status": status, "position": position,
            "position_url": format!(
                "https://api.github.com/repos/o/r/actions/concurrency_groups/prod%2Feu?ahead_of_run={run}"
            )
        })
    }

    #[test]
    fn finds_the_place_of_a_run_or_one_of_its_jobs() {
        let groups = json!({ "total_count": 2, "concurrency_groups": [
            { "group_name": "done", "group_members": [] },
            { "group_name": "prod/eu", "group_members": [
                member(9, Some(4), "in_progress", 0), member(9, Some(5), "pending", 2)
            ]},
        ]});
        let queue = "repos/o/r/actions/concurrency_groups/prod%2Feu?ahead_of_run=9";
        let found = Some((2, queue.to_owned()));
        assert_eq!(position(&groups, 9, None), found);
        assert_eq!(position(&groups, 9, Some(5)), found);
        assert_eq!(position(&groups, 9, Some(4)), None);
        assert_eq!(position(&json!({ "message": "Not Found" }), 9, None), None);
    }

    #[test]
    fn names_the_run_that_has_to_end_first() {
        let group = json!({ "group_members": [
            member(7, None, "in_progress", 0), member(9, None, "pending", 1)
        ]});
        let known = HashMap::from([(7, "Deploy #41".to_owned())]);
        assert_eq!(holder(&group, &known).unwrap().name, "Deploy #41");
        // The run can have started after the list of runs was read.
        assert_eq!(
            holder(&group, &HashMap::new()).unwrap().name,
            "Deploy hotfix"
        );
        assert_eq!(holder(&json!({ "group_members": [] }), &known), None);
    }
}
