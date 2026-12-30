//! Registration metadata and GitHub label synchronization.
use super::*;

pub(super) fn add_runner_labels_impl(id: &str, expected: &str, labels: &str) -> Result<()> {
    validate_labels(labels)?;
    let mut names = Vec::new();
    for label in labels.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !names
            .iter()
            .any(|name: &&str| name.eq_ignore_ascii_case(label))
        {
            names.push(label);
        }
    }
    if names.is_empty() {
        return Err("Enter at least one label".into());
    }
    let dir = parse_id(id)?;
    let runner = verify(&dir, expected)?;
    let runner_id = registration_id(&dir, &runner)?;
    let response = github::add_labels(&runner.repo, runner_id, &names)?;
    let mut runner = verify(&dir, expected)?;
    runner.labels = custom_labels(&response)?;
    save(&dir, &runner)
}
pub(super) fn remove_runner_label_impl(id: &str, expected: &str, label: &str) -> Result<()> {
    let dir = parse_id(id)?;
    let runner = verify(&dir, expected)?;
    let runner_id = registration_id(&dir, &runner)?;
    let response = github::remove_label(&runner.repo, runner_id, label)?;
    let mut runner = verify(&dir, expected)?;
    runner.labels = custom_labels(&response)?;
    save(&dir, &runner)
}
/// The installed runner's configuration identifies its GitHub registration, including adopted runners.
pub(super) fn registration_id(dir: &Path, runner: &Runner) -> Result<u64> {
    repo_parts(&runner.repo)?;
    if !dir.join(".runner").is_file() {
        return Err("Runner is not registered".into());
    }
    let config: Value = read_json(&dir.join(".runner"))?;
    let runner_id = config["agentId"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or("The local runner configuration has no GitHub runner ID")?;
    let url = format!("https://github.com/{}", runner.repo);
    if !config["gitHubUrl"]
        .as_str()
        .is_some_and(|v| v.trim_end_matches('/').eq_ignore_ascii_case(&url))
        || !config["agentName"]
            .as_str()
            .is_some_and(|v| v.eq_ignore_ascii_case(&runner.name))
    {
        return Err("Local runner configuration does not match its registration".into());
    }
    Ok(runner_id)
}
pub(super) fn custom_labels(response: &Value) -> Result<String> {
    let labels = response["labels"]
        .as_array()
        .ok_or("Invalid GitHub runner labels response")?;
    let mut custom = Vec::new();
    for label in labels {
        match label["type"].as_str() {
            Some("read-only") => {}
            Some("custom") => custom.push(
                label["name"]
                    .as_str()
                    .filter(|name| {
                        !name.is_empty()
                            && name.trim() == *name
                            && !name.contains(',')
                            && validate_labels(name).is_ok()
                    })
                    .ok_or(
                        "Cannot preserve a GitHub custom label exactly. Check labels on GitHub.",
                    )?,
            ),
            _ => return Err("Unknown runner label type".into()),
        }
    }
    Ok(custom.join(", "))
}

#[test]
fn malformed_live_labels_must_not_be_silently_dropped() {
    use serde_json::json;
    for name in ["x,y", " bad", "unusual:label"] {
        assert!(custom_labels(&json!({"labels":[{"type":"custom","name":name}]})).is_err());
    }
    assert!(custom_labels(&json!({"labels":[{"type":"custom"}]})).is_err());
    assert_eq!(custom_labels(&json!({"labels":[{"type":"read-only","name":"Windows"},{"type":"custom","name":"Build"}]})).unwrap(),"Build");
}

#[derive(Serialize)]
pub(super) struct Status {
    status: String,
    busy: bool,
    defaults: Vec<String>,
    custom: String,
}

/// Fetch outside the lock. Do not overwrite a simultaneous label edit.
pub(super) fn sync_runner_labels(id: &str, expected: &str) -> Result<Status> {
    let dir = parse_id(id)?;
    let before = verify(&dir, expected)?;
    let data = preflight::remote(&dir, &before)?;
    let labels = custom_labels(&data)?;
    let defaults = data["labels"]
        .as_array()
        .ok_or("Missing runner labels")?
        .iter()
        .filter(|label| label["type"] == "read-only")
        .map(|label| {
            label["name"]
                .as_str()
                .map(str::to_owned)
                .ok_or("Missing runner label")
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let status = Status {
        defaults,
        custom: labels.clone(),
        status: data["status"]
            .as_str()
            .filter(|s| matches!(*s, "online" | "offline"))
            .ok_or("Missing GitHub runner status")?
            .into(),
        busy: data["busy"].as_bool().ok_or("Missing GitHub job status")?,
    };
    let slot = entry(&dir)?;
    let _guard = slot.operation.lock().map_err(err)?;
    let _lease = installation_lock(&dir)?;
    let mut runner = verify(&dir, expected)?;
    if runner.labels == before.labels && runner.labels != labels {
        runner.labels = labels;
        save(&dir, &runner)?;
    }
    Ok(status)
}
/// The labels GitHub's runner gives itself on this machine when it registers.
pub(super) fn default_labels() -> [&'static str; 3] {
    [
        "self-hosted",
        match env::consts::OS {
            "macos" => "macOS",
            "windows" => "Windows",
            _ => "Linux",
        },
        match env::consts::ARCH {
            "aarch64" => "ARM64",
            "arm" => "ARM",
            "x86" => "X86",
            _ => "X64",
        },
    ]
}
