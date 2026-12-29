use super::*;

#[test]
fn count_completed_jobs_once_across_partial_reads() {
    let dir = env::temp_dir().join(format!("runnerdeck-count-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let diag = cfg!(any(windows, target_os = "linux"));
    let file = if diag {
        fs::create_dir_all(dir.join("_diag")).unwrap();
        dir.join("_diag/Runner_test.log")
    } else {
        dir.join(OUTPUT)
    };
    let first = if diag {
        "finish job request for job abc with result: Suc"
    } else {
        "2026-12-22 01:00:01Z: Job test completed with result: Suc"
    };
    fs::write(&file, first).unwrap();
    let mut runner = Runner {
        generation: generation(),
        repo: "owner/repo".into(),
        name: "test".into(),
        labels: String::new(),
        pid: None,
        counts: BTreeMap::new(),
        history: None,
    };
    count_jobs(&dir, &mut runner).unwrap();
    assert_eq!(runner.counts.values().map(|c| c.jobs).sum::<u64>(), 0);
    save(&dir, &runner).unwrap();
    let mut runner: Runner = read_json(&dir.join(META)).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap()
        .write_all(if diag {
            b"ceeded\nfinish job request for job def with result: Failed\n".as_slice()
        } else {
            b"ceeded\n2026-12-22 01:01:00Z: Job other completed with result: Failed\n".as_slice()
        })
        .unwrap();
    count_jobs(&dir, &mut runner).unwrap();
    count_jobs(&dir, &mut runner).unwrap();
    assert_eq!(runner.counts.values().map(|c| c.jobs).sum::<u64>(), 2);
    let results = |runner: &Runner| -> Vec<String> {
        let recent = &runner.history.as_ref().unwrap().recent;
        recent.iter().map(|job| job.result.clone()).collect()
    };
    assert_eq!(results(&runner), ["Succeeded", "Failed"]);
    // Runners counted by an earlier version recover their results without counting again.
    runner.history = None;
    count_jobs(&dir, &mut runner).unwrap();
    assert_eq!(results(&runner), ["Succeeded", "Failed"]);
    assert_eq!(runner.counts.values().map(|c| c.jobs).sum::<u64>(), 2);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn folders_are_left_alone_only_while_set_up() {
    let dir = Path::new("/runners/Octo/web/web-01");
    let guard = SettingUp::begin(dir).unwrap();
    // Folder names keep the case they were first created with.
    assert!(is_setting_up(Path::new("/runners/octo/web/web-01")));
    assert!(!is_setting_up(Path::new("/runners/octo/web/web-02")));
    drop(guard);
    assert!(!is_setting_up(dir));
}

#[test]
fn copies_reuse_an_intact_download() {
    let folder = env::temp_dir().join(format!("runnerdeck-download-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let checksum = "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824";
    let kept = folder.join(checksum.to_ascii_lowercase());
    fs::write(&kept, "hello").unwrap();
    // The address is not reachable, so only the kept file can answer.
    let nowhere = "http://127.0.0.1:9/";
    assert_eq!(fetch_archive(nowhere, checksum, &folder).unwrap(), kept);
    fs::write(&kept, "damaged").unwrap();
    assert!(fetch_archive(nowhere, checksum, &folder).is_err());
    assert!(!kept.exists());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn reads_the_runners_own_configuration() {
    let path = env::temp_dir().join(format!("runnerdeck-config-{}", std::process::id()));
    fs::write(&path, b"\xef\xbb\xbf{\"agentId\": 7}").unwrap();
    let config: Value = read_json(&path).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(config["agentId"], 7);
}

#[test]
fn repository_paths_reject_traversal() {
    assert!(location("owner/repo", "..").is_err());
    assert!(location("owner/../repo", "test").is_err());
    assert!(location("owner/repo", "test/subfolder").is_err());
    assert!(location("owner/repo", "mac-arm64").is_ok());
}

// Opt in locally with credentials that administer the explicitly selected test repository.
#[test]
#[ignore]
fn live_runner_lifecycle() {
    github::set_test_token();
    let repo = env::var("RUNNERDECK_TEST_REPO").expect("set RUNNERDECK_TEST_REPO");
    let owner = generation();
    let name = format!("runnerdeck-smoke-{owner}");
    let dir = location(&repo, &name).unwrap();
    let id = format!("{repo}/{name}");
    let act = |action| -> Result<()> {
        let expected = identity::owned(&dir, &owner).ok_or("Test installation changed")?;
        if preflight::execute(&id, action, &expected, None)?.is_some() {
            return Err("Cannot interrupt a potentially active test runner".into());
        }
        Ok(())
    };
    let result = (|| -> Result<()> {
        register(
            Registration {
                repo,
                name,
                labels: "runnerdeck-smoke".into(),
                service: false,
                more_copies: false,
            },
            owner.clone(),
        )?;
        eprintln!("Runner registered");
        act(Action::Start)?;
        thread::sleep(Duration::from_secs(5));
        let runner = load(&dir)?;
        if !foreground_running(&dir, &runner) {
            return Err("Foreground runner not running".into());
        }
        eprintln!("Foreground runner started");
        add_runner_labels_impl(
            &id,
            &identity::owned(&dir, &owner).unwrap(),
            "runnerdeck-smoke-added",
        )?;
        let runner = load(&dir)?;
        let labels: Vec<_> = runner.labels.split(',').map(str::trim).collect();
        if !labels.contains(&"runnerdeck-smoke")
            || !labels.contains(&"runnerdeck-smoke-added")
            || !foreground_running(&dir, &runner)
        {
            return Err("Adding labels did not preserve the runner and its labels".into());
        }
        remove_runner_label_impl(
            &id,
            &identity::owned(&dir, &owner).unwrap(),
            "runnerdeck-smoke-added",
        )?;
        if load(&dir)?.labels != "runnerdeck-smoke" {
            return Err("Removing a label did not keep the others".into());
        }
        act(Action::Service)?;
        thread::sleep(Duration::from_secs(3));
        if !service_running(&dir) {
            return Err("Service not running".into());
        }
        eprintln!("Converted to running service");
        act(Action::Foreground)?;
        thread::sleep(Duration::from_secs(3));
        if !foreground_running(&dir, &load(&dir)?) {
            return Err("Foreground runner not restarted".into());
        }
        let logs = read_logs(&id, BTreeMap::new())?;
        if !logs
            .iter()
            .any(|chunk| chunk.data.contains("Listening for Jobs"))
        {
            return Err("Runner listener output is missing".into());
        }
        eprintln!("Converted back to foreground; listener output captured");
        act(Action::Stop)?;
        Ok(())
    })();
    if identity::owned(&dir, &owner).is_some() {
        act(Action::Destroy).expect("clean up temporary registered runner");
    }
    result.unwrap();
}
