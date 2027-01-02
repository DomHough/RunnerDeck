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
        ..Runner::default()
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
                ephemeral: false,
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
        let logs = read_logs(&id, BTreeMap::new(), None)?;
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

fn fixture() -> (PathBuf, PathBuf) {
    let base = env::temp_dir().join(generation());
    TEST_ROOT.with(|r| *r.borrow_mut() = Some(base.clone()));
    let dir = location("org/project", "one").unwrap();
    fs::create_dir_all(&dir).unwrap();
    let runner = Runner {
        repo: "org/project".into(),
        name: "one".into(),
        generation: generation(),
        ..Default::default()
    };
    save(&dir, &runner).unwrap();
    (base, dir)
}

#[test]
fn partial_destroy_and_discovery_respect_another_writer() {
    let (base, dir) = fixture();
    let _slot = entry(&dir).unwrap();
    let before = discover().unwrap().runners[0].identity.clone();
    let lease = installation_lock(&dir).unwrap();
    assert!(with_runner("org/project/one", || Ok(())).is_err());
    let mut replacement = load(&dir).unwrap();
    replacement.generation = generation();
    save(&dir, &replacement).unwrap();
    assert_eq!(discover().unwrap().runners[0].identity, before);
    drop(lease);
    assert!(preflight::execute("org/project/one", Action::Destroy, &before, None).is_err());
    assert_ne!(discover().unwrap().runners[0].identity, before);
    assert_eq!(load(&dir).unwrap().generation, replacement.generation);
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn metadata_round_trip_and_unsupported_schema() {
    let (base, dir) = fixture();
    let file = dir.join(META);
    let mut raw: Value = read_json(&file).unwrap();
    raw["extension"] = serde_json::json!({"other":[1,2]});
    raw["history"] = serde_json::json!({"recent":[{"at":"2026-12-23 00:00:01Z","name":"previous","result":"Succeeded"}]});
    write_json(&file, &raw).unwrap();
    fs::write(dir.join(OUTPUT), "new output\n").unwrap();
    for _ in 0..2 {
        assert_eq!(discover().unwrap().runners[0].recent[0].name, "previous");
    }
    let mut after: Value = read_json(&file).unwrap();
    assert_eq!(after["schema_version"], 1);
    for key in ["generation", "extension"] {
        assert_eq!(raw[key], after[key]);
    }
    after["schema_version"] = serde_json::json!(2);
    write_json(&file, &after).unwrap();
    assert!(load(&dir).is_err());
    assert_eq!(discover().unwrap().issues.len(), 1);
    assert_eq!(read_json::<Value>(&file).unwrap(), after);
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn buffered_metadata_flushes_tail_and_preserves_original_on_failure() {
    let (base, dir) = fixture();
    let file = dir.join(META);
    let mut value: Value = read_json(&file).unwrap();
    value["extension"] = serde_json::json!(vec!["ü".repeat(47); 1000]);
    write_json(&file, &value).unwrap();
    assert_eq!(read_json::<Value>(&file).unwrap(), value);

    // JSON object keys cannot be arrays. Failed serialization must never
    // replace the original file, even after writing more than one buffer.
    let invalid = BTreeMap::from([([1, 2], 3)]);
    assert!(write_json(&file, &(&value, invalid)).is_err());
    assert_eq!(read_json::<Value>(&file).unwrap(), value);
    assert!(!fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .any(|item| item.file_name().to_string_lossy().ends_with(".tmp")));
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn terminal_rotation_truncation_and_split_unicode() {
    let (base, dir) = fixture();
    let path = dir.join(OUTPUT);
    let next = |cursor: Option<LogCursor>| {
        let offsets = cursor
            .map(|c| BTreeMap::from([("runner".to_owned(), c)]))
            .unwrap_or_default();
        read_logs("org/project/one", offsets, None)
            .unwrap()
            .pop()
            .unwrap()
    };
    fs::write(&path, "a".repeat(64)).unwrap();
    let first = next(None);
    fs::rename(&path, dir.join("old")).unwrap();
    fs::write(&path, "b".repeat(65)).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        let created = fs::metadata(dir.join("old")).unwrap().created().unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_created(created))
            .unwrap();
    }
    let second = next(Some(first.cursor));
    assert_eq!(second.data, "b".repeat(65));
    fs::write(&path, [b'-', 0xe2, 0x82]).unwrap();
    let third = next(Some(second.cursor));
    assert_eq!(third.data, "-");
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(&[0xac])
        .unwrap();
    assert_eq!(next(Some(third.cursor)).data, "€");
    fs::write(&path, vec![0xff; 128 * 1024]).unwrap();
    assert!(next(None).data.len() <= 64 * 1024);
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn missing_diagnostic_preserves_completed_jobs() {
    let (base, dir) = fixture();
    let mut runner = load(&dir).unwrap();
    runner.counts.insert(
        "diag/Runner_gone.log".into(),
        LogCount {
            jobs: 15,
            ..Default::default()
        },
    );
    assert!(count_jobs(&dir, &mut runner).unwrap());
    assert!(!count_jobs(&dir, &mut runner).unwrap());
    assert_eq!(runner.counts["retired"].jobs, 15);
    assert!(!runner.counts.contains_key("diag/Runner_gone.log"));
    fs::remove_dir_all(base).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "local launchd timing fixture"]
fn benchmark_service_scan() {
    let (base, _) = fixture();
    for size in [4, 20] {
        for index in 0..size {
            let name = if index == 0 {
                "one".to_owned()
            } else {
                format!("runner{index}")
            };
            let dir = location("org/project", &name).unwrap();
            fs::create_dir_all(&dir).unwrap();
            save(
                &dir,
                &Runner {
                    repo: "org/project".into(),
                    name,
                    generation: generation(),
                    ..Default::default()
                },
            )
            .unwrap();
            fs::write(
                dir.join(".service"),
                format!("actions.runner.fixture.{}.plist", generation()),
            )
            .unwrap();
        }
        assert_eq!(discover().unwrap().runners.len(), size);
        let mut samples = Vec::new();
        for _ in 0..7 {
            let now = std::time::Instant::now();
            assert_eq!(discover().unwrap().runners.len(), size);
            samples.push(now.elapsed());
        }
        samples.sort();
        println!("services {size} {samples:?}");
    }
    fs::remove_dir_all(base).unwrap();
}
