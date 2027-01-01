use super::*;
use std::collections::BTreeMap;

// GitHub's wrapper can exit successfully even after a fatal listener error.
// launchd retains the job without a PID until svc.sh stop unloads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Agent {
    Running,
    Exited,
}

fn parse_agents(list: &str) -> BTreeMap<String, Agent> {
    list.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?;
            fields.next()?.parse::<i32>().ok()?;
            let label = fields.next()?;
            if !label.starts_with("actions.runner.") || fields.next().is_some() {
                return None;
            }
            let state = match pid {
                "-" => Agent::Exited,
                s if s.parse::<u32>().is_ok_and(|pid| pid > 0) => Agent::Running,
                _ => return None,
            };
            Some((label.to_owned(), state))
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct ServiceSnapshot {
    agents: Option<BTreeMap<String, Agent>>,
}
impl ServiceSnapshot {
    pub(crate) fn state(&mut self, dir: &Path) -> Option<Agent> {
        let label = service_label(dir)?;
        self.agents
            .get_or_insert_with(|| {
                checked(command("launchctl").arg("list"), "List launch agents")
                    .map(|list| parse_agents(&list))
                    .unwrap_or_default()
            })
            .get(&label)
            .copied()
    }
}

pub fn service_running(dir: &Path) -> bool {
    ServiceSnapshot::default().state(dir) == Some(Agent::Running)
}

pub(crate) fn start_exited(dir: &Path, label: &str) -> Result<()> {
    // Recheck the exact loaded job. Never load an unloaded job or kill a live one.
    let info = checked(
        command("launchctl").args(["list", label]),
        "Check launch agent",
    )?;
    let program = format!(r#""Program" = "{}";"#, dir.join("runsvc.sh").display());
    if !info.lines().any(|line| line.trim() == program) {
        return Err("Launch agent does not match this runner".into());
    }
    if ServiceSnapshot::default().state(dir) != Some(Agent::Exited)
        || service_label(dir).as_deref() != Some(label)
    {
        return Err("Launch agent changed before restart".into());
    }
    checked(
        command("launchctl").args(["start", label]),
        "Restart launch agent",
    )
    .map(|_| ())
}

pub fn service_action(dir: &Path, action: &str) -> Result<()> {
    if action == "start" && ServiceSnapshot::default().state(dir) == Some(Agent::Exited) {
        return start_exited(dir, &service_label(dir).ok_or("Missing service label")?);
    }
    script(dir, "svc.sh", &[action], None).map(|_| ())
}

#[test]
fn loaded_is_not_running() {
    let agents = parse_agents("PID Status Label\n42\t0\tactions.runner.up\n- 0 actions.runner.down\n- -9 actions.runner.killed\n? 0 actions.runner.bad\n- 0 unrelated");
    assert_eq!(agents.len(), 3);
    assert_eq!(agents["actions.runner.up"], Agent::Running);
    assert_eq!(agents["actions.runner.down"], Agent::Exited);
    assert_eq!(agents["actions.runner.killed"], Agent::Exited);
    assert!(!agents.contains_key("actions.runner.stopped"));
}
