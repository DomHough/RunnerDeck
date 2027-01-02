//! Opt-in GitHub test. Run only through tests/live/run.sh in a dedicated
//! private sandbox. Everything including the pause gate uses a fresh test root.
use super::*;
use std::time::Instant;

fn until(label: &str, limit: u64, mut check: impl FnMut() -> Result<bool>) -> Result<()> {
    let begin = Instant::now();
    while begin.elapsed().as_secs() < limit {
        if check()? {
            return Ok(());
        }
        thread::sleep(Duration::from_secs(1));
    }
    Err(format!("Timeout waiting for {label}"))
}

struct Probe {
    repo: String,
    label: String,
    name: String,
    dir: PathBuf,
    owner: String,
    token: String,
}
impl Probe {
    fn get(&self, path: &str) -> Result<Value> {
        github::api(Method::GET, &format!("repos/{}/actions/{path}", self.repo))
    }
    fn send(&self, method: Method, path: &str, body: Value) -> Result<()> {
        github::client()?
            .request(
                method,
                format!("https://api.github.com/repos/{}/actions/{path}", self.repo),
            )
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .and_then(|v| v.error_for_status())
            .map_err(err)?;
        Ok(())
    }
    fn local(&self) -> Result<RunnerView> {
        let mut snapshot = discover()?;
        if snapshot.runners.len() != 1
            || snapshot.runners[0].name != self.name
            || !snapshot.issues.is_empty()
        {
            return Err(format!(
                "Unexpected isolated snapshot: {:?}",
                snapshot.issues
            ));
        }
        let view = snapshot.runners.remove(0);
        if let Some(e) = view.cycle_error {
            return Err(e);
        }
        Ok(view)
    }
    fn cleanup(&self) -> Result<()> {
        if let Some(expected) = identity::owned(&self.dir, &self.owner) {
            let mut runner = verify(&self.dir, &expected)?;
            if foreground_running(&self.dir, &runner) {
                stop(&self.dir, &mut runner)?;
            }
            cycle::forget(&self.dir)?;
        }
        for runner in self.get("runners")?["runners"]
            .as_array()
            .ok_or("Missing runner list")?
        {
            if runner["name"] == self.name {
                let id = runner["id"].as_u64().ok_or("Missing agent ID")?;
                self.send(Method::DELETE, &format!("runners/{id}"), Value::Null)?;
            }
        }
        Ok(())
    }
    fn exercise(&self, ephemeral: bool) -> Result<()> {
        let repo = &self.repo;
        let metadata = github::api(Method::GET, &format!("repos/{repo}"))?;
        let branch = metadata["default_branch"]
            .as_str()
            .ok_or("Missing branch")?;
        if metadata["private"] != true
            || self.get("runners")?["total_count"] != 0
            || self.get("workflows")?["total_count"] != 1
            || github::file(repo, ".github/workflows/continuity.yml", branch)?
                != include_str!("../../../tests/live/continuity.yml")
        {
            return Err("Expected a dedicated private repository with no runners and only the matching manual probe".into());
        }
        eprintln!("Registering {} in {}", self.name, self.dir.display());
        let row = register(
            Registration {
                repo: repo.clone(),
                name: self.name.clone(),
                labels: self.name.clone(),
                service: false,
                ephemeral,
                more_copies: false,
            },
            self.owner.clone(),
        )?;
        storage::cache::manage(
            &self.dir,
            &row.identity,
            storage::cache::Request::Save {
                repository: Default::default(),
                dependencies: true,
                compiler: false,
                limit: 1,
            },
        )?;
        let mut runner = verify(&self.dir, &row.identity)?;
        start(&self.dir, &mut runner)?;
        let workspace = self
            .dir
            .join("_work")
            .join(repo_parts(repo)?.1)
            .join(repo_parts(repo)?.1);
        until("listener", 90, || {
            if !self.local()?.running {
                return Err("Listener exited before dispatch".into());
            }
            Ok(preflight::remote(&self.dir, &runner)?["status"] == "online")
        })?;
        self.send(
            Method::POST,
            "workflows/continuity.yml/dispatches",
            serde_json::json!({"ref":branch,"inputs":{"label":self.label}}),
        )?;
        let mut run = 0;
        until("workflow run", 45, || {
            let runs = self.get("workflows/continuity.yml/runs")?;
            for r in runs["workflow_runs"].as_array().ok_or("No runs")? {
                if r["display_title"] == format!("Continuity {}", self.label) {
                    run = r["id"].as_u64().ok_or("No run ID")?;
                    eprintln!("https://github.com/{repo}/actions/runs/{run}");
                    return Ok(true);
                }
            }
            Ok(false)
        })?;
        let jobs = || -> Result<Vec<Value>> {
            let response = self.get(&format!("runs/{run}/jobs"))?;
            let list = response["jobs"].as_array().ok_or("No jobs")?.clone();
            for job in &list {
                if job["status"] == "completed" && job["conclusion"] != "success" {
                    return Err(format!("Job {} ended {}", job["name"], job["conclusion"]));
                }
            }
            Ok(list)
        };
        until("seed job barrier", 150, || {
            if !self.local()?.running {
                return Err("Seed listener exited early".into());
            }
            Ok(workspace.join(".ready").exists())
        })?;
        if preflight::remote(&self.dir, &runner)?["busy"] != true {
            return Err("GitHub did not report a busy runner".into());
        }
        let plan = apply(Request::Pause, None, false)?;
        if plan.targets.len() != 1 || plan.targets[0].id != row.id || !plan.targets[0].running {
            return Err("Unexpected pause scope".into());
        }
        pass()?;
        let active = self.local()?;
        eprintln!(
            "Paused while running {:?}, registration {}",
            active.current_job, active.identity
        );
        if !active.running || read()?.unwrap().targets[0].stopped {
            return Err("Pause interrupted seed".into());
        }
        fs::write(
            workspace.join(".release"),
            b"resume permitted after listener exits",
        )
        .map_err(err)?;
        until("drain", 90, || {
            if self.local()?.running {
                return Ok(false);
            }
            pass()?;
            Ok(read()?.unwrap().targets[0].stopped)
        })?;
        let queued = || -> Result<bool> {
            let list = jobs()?;
            Ok(list
                .iter()
                .any(|j| j["name"] == "seed" && j["conclusion"] == "success")
                && list
                    .iter()
                    .any(|j| j["name"] == "resume" && j["status"] == "queued"))
        };
        until("queued second job", 60, queued)?;
        let began = Instant::now();
        for _ in 0..12 {
            cycle::poll();
            let view = self.local()?;
            if view.running
                || view.jobs != 1
                || view.recent.len() != 1
                || workspace.join(".resumed").exists()
            {
                return Err("Runner did not remain paused with one history entry".into());
            }
            thread::sleep(Duration::from_secs(1));
        }
        if !queued()? {
            return Err("Second job escaped queue".into());
        }
        eprintln!(
            "Seed succeeded. Second job stayed queued for {:.1}s with listener stopped. Resuming.",
            began.elapsed().as_secs_f32()
        );
        apply(Request::Resume, None, false)?;
        pass()?;
        if let Some(p) = read()? {
            return Err(format!(
                "Resume failed: {:?}",
                p.targets.first().and_then(|t| t.error.as_ref())
            ));
        }
        let mut last = String::new();
        until("automatic turnover", 180, || {
            let local = self.local()?;
            if last != local.identity {
                last = local.identity.clone();
                eprintln!("{} local jobs, identity {last}", local.jobs);
            }
            if local.jobs >= 3 {
                return Ok(true);
            }
            cycle::poll();
            Ok(false)
        })?;
        until("third job conclusion", 60, || {
            let list = jobs()?;
            Ok(list.len() == 3 && list.iter().all(|j| j["conclusion"] == "success"))
        })?;
        until("final listener exit", 60, || Ok(!self.local()?.running))?;
        let list = jobs()?;
        let mut ids = BTreeSet::new();
        for j in &list {
            eprintln!(
                "{} runner {} result {}",
                j["name"], j["runner_id"], j["conclusion"]
            );
            if j["runner_name"] != self.name {
                return Err("Unexpected runner".into());
            }
            ids.insert(j["runner_id"].as_u64().ok_or("Missing runner ID")?);
        }
        let view = self.local()?;
        let names: Vec<_> = view.recent.iter().map(|j| j.name.as_str()).collect();
        eprintln!("Local history persisted: {names:?}");
        if names != ["seed", "resume", "turnover"]
            || view.jobs != 3
            || ids.len() != if ephemeral { 3 } else { 1 }
            || !workspace.join(".complete").exists()
        {
            return Err("Continuity assertion failed".into());
        }
        Ok(())
    }
}

#[test]
#[ignore = "requires a dedicated private GitHub repository and tests/live/run.sh"]
fn github_continuity() -> Result<()> {
    let repo = env::var("RUNNERDECK_TEST_REPO").map_err(err)?;
    if repo_parts(&repo)?.1 != "RunnerDeck-Live-Test" {
        return Err("Use a dedicated RunnerDeck-Live-Test repository".into());
    }
    let mode = env::var("RUNNERDECK_LIVE_MODE").map_err(err)?;
    if !matches!(mode.as_str(), "once" | "ephemeral") {
        return Err("Unknown mode".into());
    }
    let root = home()?.join("live-runners");
    fs::create_dir(&root).map_err(err)?;
    TEST_ROOT.with(|r| *r.borrow_mut() = Some(root));
    LIVE_REGISTRATION.with(|flag| flag.set(true));
    let mut secret = String::new();
    std::io::stdin().read_line(&mut secret).map_err(err)?;
    if secret.trim().is_empty() {
        return Err("Missing test credential".into());
    }
    let token = secret.trim().to_owned();
    github::use_test_token(token.clone());
    let label = format!("{mode}-{}", generation());
    let name = format!("rd-{label}");
    let dir = location(&repo, &name)?;
    let probe = Probe {
        repo,
        label,
        name,
        dir,
        owner: generation(),
        token,
    };
    let result = probe.exercise(mode == "ephemeral");
    let cleanup = probe.cleanup();
    if let Err(e) = cleanup {
        eprintln!("Cleanup failed: {e}");
        return Err(e);
    }
    eprintln!("Test runner removed");
    result
}
