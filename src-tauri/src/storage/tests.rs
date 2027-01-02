use super::*;
fn status(state: &str, busy: bool) -> Result<Value> {
    serde_json::from_value(
        serde_json::json!({"id":42,"name":"build","busy":busy,"status":state,"labels":[]}),
    )
    .map_err(err)
}
pub(super) fn scenario(rule: Policy) -> (PathBuf, PathBuf, PathBuf) {
    scenario_at(rule, env::temp_dir().join(generation()))
}
pub(super) fn scenario_at(rule: Policy, base: PathBuf) -> (PathBuf, PathBuf, PathBuf) {
    TEST_ROOT.with(|r| *r.borrow_mut() = Some(base.clone()));
    let dir = location("owner/project", "build").unwrap();
    let path = dir.join("_work/project");
    fs::create_dir_all(&path).unwrap();
    write_json(&dir.join(".runner"),&serde_json::json!({"agentId":42,"agentName":"build","gitHubUrl":"https://github.com/owner/project","workFolder":"_work"})).unwrap();
    let mut runner = Runner {
        repo: "owner/project".into(),
        name: "build".into(),
        generation: generation(),
        ..Default::default()
    };
    runner.counts.insert(
        "prior".into(),
        LogCount {
            jobs: 1,
            ..Default::default()
        },
    );
    save(&dir, &runner).unwrap();
    write_json(&policy_path(None).unwrap(), &rule).unwrap();
    (base, dir, path)
}
#[cfg(unix)]
#[test]
fn revalidates_edits_size_replacement_and_policy_after_remote_wait() {
    for mode in ["edit", "size", "replace", "policy"] {
        let rule = if mode == "edit" {
            Policy::Inactive(24)
        } else if mode == "size" {
            Policy::Limit(1)
        } else {
            Policy::AfterJobs
        };
        let (base, dir, path) = scenario(rule);
        let file = path.join("source");
        fs::write(&file, "initial").unwrap();
        if mode == "size" {
            fs::File::create(&file)
                .unwrap()
                .set_len((1 << 30) + 1)
                .unwrap();
        }
        if mode == "edit" {
            for p in [&file, &path] {
                fs::File::open(p)
                    .unwrap()
                    .set_modified(UNIX_EPOCH + Duration::from_secs(1000))
                    .unwrap();
            }
        }
        let mut fetched = false;
        let result = clean_checked(
            &dir,
            42,
            true,
            |_, _| {
                fetched = true;
                match mode {
                    "replace" => {
                        fs::rename(&path, base.join("moved")).unwrap();
                        fs::create_dir(&path).unwrap();
                        fs::write(&file, "local").unwrap();
                    }
                    "policy" => write_json(&policy_path(None).unwrap(), &Policy::Retain).unwrap(),
                    _ => fs::write(&file, "changed").unwrap(),
                }
                status("offline", false)
            },
            |_, _| Ok(()),
        );
        assert!(fetched && file.exists(), "{mode} {result:?}");
        assert!(!marker_path(42).unwrap().exists());
        fs::remove_dir_all(base).unwrap();
    }
}
#[test]
fn third_party_hook_keeps_stopped_fallback_and_zero_byte_cleanup() {
    let (base, dir, path) = scenario(Policy::AfterJobs);
    fs::write(path.join("empty"), "").unwrap();
    let env = dir.join(".env");
    fs::write(&env, "ACTIONS_RUNNER_HOOK_JOB_COMPLETED=/custom.sh").unwrap();
    assert!(completion::configured(&dir).is_err());
    assert!(measure(&dir, &path).unwrap().present);
    clean_checked(
        &dir,
        42,
        true,
        |_, _| status("offline", false),
        |_, _| Ok(()),
    )
    .unwrap();
    assert!(!path.exists());
    assert!(fs::read_to_string(&env).unwrap().ends_with("/custom.sh"));
    fs::remove_file(env).unwrap();
    fs::create_dir(&path).unwrap();
    fs::write(path.join("new"), "edit").unwrap();
    clean_checked(
        &dir,
        42,
        true,
        |_, _| panic!("old job qualified"),
        |_, _| Ok(()),
    )
    .unwrap();
    assert!(path.join("new").exists());
    fs::remove_dir_all(base).unwrap();
}
#[test]
fn changed_detached_tree_stays_recoverable() {
    let (base, dir, path) = scenario(Policy::AfterJobs);
    let before = evidence::inspect(&dir, &path, Policy::AfterJobs).unwrap();
    let detached = detach(&dir, &path, &marker_path(42).unwrap(), 1).unwrap();
    fs::write(detached.join("edit"), "keep").unwrap();
    assert!(evidence::remove(&dir, &detached, Policy::AfterJobs, before).is_err());
    assert!(detached.join("edit").exists());
    assert_eq!(measure(&dir, &path).unwrap().detached.len(), 1);
    fs::remove_dir_all(base).unwrap();
}
#[test]
#[ignore = "local cleanup timing fixture"]
fn benchmark_cleanup_check() {
    let (base, dir, path) = scenario(Policy::Limit(1));
    fs::write(path.join("one"), "x").unwrap();
    let tools = dir.join("_work/_tool");
    fs::create_dir(&tools).unwrap();
    for i in 0..20000 {
        fs::write(tools.join(i.to_string()), "x").unwrap();
    }
    for report in [false, true] {
        let mut samples = Vec::new();
        for _ in 0..5 {
            let now = std::time::Instant::now();
            if report {
                assert_eq!(measure(&dir, &path).unwrap().tools, 20000);
            } else {
                assert!(!evidence::inspect(&dir, &path, Policy::Limit(1))
                    .unwrap()
                    .due(Policy::Limit(1), 0));
            }
            samples.push(now.elapsed());
        }
        samples.sort();
        println!("full report {report}: {samples:?}");
    }
    fs::remove_dir_all(base).unwrap();
}
#[test]
fn thresholds() {
    let usage = Usage {
        builds: 1 << 30,
        latest: 100,
        ..Default::default()
    };
    assert!(!Policy::Retain.due(&usage, 1, 90000));
    assert!(!Policy::AfterJobs.due(&usage, 0, 90000));
    assert!(Policy::AfterJobs.due(&usage, 1, 100));
    assert!(!Policy::Inactive(1).due(&usage, 2, 3699));
    assert!(Policy::Inactive(1).due(&usage, 2, 3700));
    assert!(!Policy::Limit(1).due(&usage, 0, 0));
    assert!(Policy::Limit(1).due(
        &Usage {
            checkout: 1,
            ..usage
        },
        0,
        0
    ));
    assert!(Policy::Limit(0).validate().is_err());
    assert!(Policy::Inactive(0).validate().is_err());
}

#[cfg(unix)]
#[test]
fn detects_detached_worker_without_saved_pid() {
    let dir = env::temp_dir().join(format!(
        "rd-worker-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(dir.join("bin")).unwrap();
    let exe = dir.join("bin/Runner.Worker");
    fs::copy("/bin/sleep", &exe).unwrap();
    let runner = Runner {
        repo: "owner/project".into(),
        name: "build".into(),
        labels: String::new(),
        pid: None,
        ..Default::default()
    };
    let mut worker = Command::new(&exe).arg("30").spawn().unwrap();
    thread::sleep(Duration::from_millis(100));
    let result = stopped(&dir, &runner);
    let _ = worker.kill();
    worker.wait().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        result,
        Err("A local runner process is still active.".into())
    );
}

#[test]
fn cleanup_safety_and_scope() {
    let base = env::temp_dir().join(format!(
        "rd-storage-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    TEST_ROOT.with(|r| *r.borrow_mut() = Some(base.clone()));
    let dir = location("owner/project", "build").unwrap();
    let path = dir.join("_work/project");
    fs::create_dir_all(path.join("project/target")).unwrap();
    fs::create_dir_all(dir.join("_work/_tool")).unwrap();
    fs::write(path.join("project/target/bin"), "12345").unwrap();
    fs::write(path.join("project/source"), "abc").unwrap();
    fs::write(dir.join("_work/_tool/node"), "1234").unwrap();
    fs::write(dir.join(OUTPUT), "12").unwrap();
    let config = |folder: &str, id: u64| {
        fs::write(dir.join(".runner"),serde_json::json!({"agentId":id,"agentName":"build","gitHubUrl":"https://github.com/owner/project","workFolder":folder}).to_string()).unwrap()
    };
    config("_work", 42);
    let mut runner = Runner {
        repo: "owner/project".into(),
        name: "build".into(),
        labels: String::new(),
        pid: None,
        ..Default::default()
    };
    runner.counts.insert(
        "history".into(),
        LogCount {
            jobs: 1,
            ..Default::default()
        },
    );
    save(&dir, &runner).unwrap();
    let outside = base.join("keep");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("data"), "preserve").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, path.join("link")).unwrap();
    let usage = measure(&dir, &path).unwrap();
    assert_eq!(
        (usage.builds, usage.checkout, usage.tools, usage.logs),
        (5, 3, 4, 2)
    );
    let idle = |_: &Path, _: &Runner| Ok(());
    let offline = |_: &Runner, _| status("offline", false);
    fs::write(dir.join(".service"), "invalid").unwrap();
    assert!(clean_checked(&dir, 42, false, offline, stopped).is_err());
    fs::remove_file(dir.join(".service")).unwrap();
    let held = lifecycle_lock(42).unwrap();
    assert!(clean_checked(&dir, 42, false, offline, idle).is_err());
    drop(held);
    assert_eq!(effective(42).unwrap(), Policy::Retain);
    write_json(&policy_path(None).unwrap(), &Policy::AfterJobs).unwrap();
    assert_eq!(effective(42).unwrap(), Policy::AfterJobs);
    write_json(&policy_path(Some(42)).unwrap(), &Policy::Retain).unwrap();
    clean_checked(&dir, 42, true, offline, idle).unwrap();
    assert!(path.exists());
    fs::remove_file(policy_path(Some(42)).unwrap()).unwrap();
    for automatic in [false, true] {
        assert!(clean_checked(&dir, 42, automatic, |_, _| status("offline", true), idle).is_err());
        assert!(clean_checked(&dir, 42, automatic, |_, _| status("online", false), idle).is_err());
        assert!(clean_checked(&dir, 42, automatic, |_, _| Err("network".into()), idle).is_err());
        assert!(clean_checked(&dir, 42, automatic, offline, |_, _| Err("worker".into())).is_err());
        let started = std::cell::Cell::new(false);
        assert!(clean_checked(
            &dir,
            42,
            automatic,
            |_, _| {
                started.set(true);
                status("offline", false)
            },
            |_, _| if started.get() {
                Err("worker started".into())
            } else {
                Ok(())
            }
        )
        .is_err());
        assert!(clean_checked(
            &dir,
            42,
            automatic,
            |_, _| {
                config("_work", 43);
                status("offline", false)
            },
            idle
        )
        .is_err());
        config("../unsafe", 42);
        assert!(clean_checked(&dir, 42, automatic, offline, idle).is_err());
        config("_work", 42);
        assert!(path.join("project/source").exists());
    }
    clean_checked(&dir, 42, true, offline, idle).unwrap();
    assert!(!path.exists());
    fs::create_dir(&path).unwrap();
    fs::write(path.join("new"), "local edit").unwrap();
    clean_checked(&dir, 42, true, offline, idle).unwrap();
    assert!(path.join("new").exists());
    clean_checked(&dir, 42, false, offline, idle).unwrap();
    assert!(!path.exists());
    assert!(
        dir.join("_work/_tool/node").exists()
            && dir.join(OUTPUT).exists()
            && dir.join(".runner").exists()
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(clean_checked(&dir, 42, false, offline, idle).is_err());
    }
    assert!(outside.join("data").exists());
    TEST_ROOT.with(|r| *r.borrow_mut() = None);
    fs::remove_dir_all(base).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "loads a temporary launch agent in the current Mac login session"]
fn recover_exited_launch_agent() {
    let (base, dir, _) = scenario(Policy::Retain);
    let label = format!("actions.runner.test-{}", generation());
    let plist = dir.join(format!("{label}.plist"));
    let script = dir.join("runsvc.sh");
    fs::write(&script, "#!/bin/sh\ntouch \"$0.started\"\n").unwrap();
    platform::restrict(&script, 0o700).unwrap();
    fs::write(dir.join(".service"), plist.to_str().unwrap()).unwrap();
    fs::write(
        &plist,
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array><string>{}</string></array>
</dict></plist>"#,
            script.display()
        ),
    )
    .unwrap();
    let expected = identity(&dir, &load(&dir).unwrap()).unwrap();
    let recover = || recover_service(&dir, &expected, &label);
    assert!(recover().is_err());
    checked(
        command("launchctl").arg("load").arg(&plist),
        "Load test agent",
    )
    .unwrap();
    let result = recover();
    let marker = dir.join("runsvc.sh.started");
    for _ in 0..100 {
        if marker.exists() || result.is_err() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    checked(
        command("launchctl").arg("unload").arg(&plist),
        "Unload test agent",
    )
    .unwrap();
    let started = marker.exists();
    // A second process observes the cooldown, even though launchd is now unloaded.
    let cooling_down = recover().is_ok();
    fs::remove_file(storage_dir().unwrap().join("recovery-42.json")).unwrap();
    let stopped = recover().is_err();
    fs::remove_dir_all(base).unwrap();
    result.unwrap();
    assert!(started && cooling_down && stopped);
}
