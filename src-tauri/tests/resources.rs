#![cfg(unix)]
use std::{env, fs, process::Command};

#[test]
fn concurrent_wrappers_serialize_without_desktop() {
    let home = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let dir = home
        .join(if cfg!(target_os = "macos") {
            "Library/Application Support"
        } else {
            ".local/share"
        })
        .join("dev.runnerdeck.app/resources");
    fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.json");
    fs::write(&state, r#"{"profile":"personal","tasks":[],"history":[]}"#).unwrap();
    let mut commands: Vec<_> = (0..3)
        .map(|i| {
            Command::new(env!("CARGO_BIN_EXE_runnerdeck"))
                .env("HOME", &home)
                .env_remove("XDG_DATA_HOME")
                .env("RUNNER_NAME", format!("worker-{i}"))
                .current_dir(&home)
                .args([
                    "--manage-build",
                    "/bin/sh",
                    "-c",
                    r#"set -e
 mkdir exclusive
 test "$RUNNERDECK_THREADS" -ge 1
 sleep 0.4
 rmdir exclusive"#,
                ])
                .spawn()
                .unwrap()
        })
        .collect();
    for command in &mut commands {
        assert!(command.wait().unwrap().success())
    }
    let report: serde_json::Value = serde_json::from_slice(&fs::read(state).unwrap()).unwrap();
    assert_eq!(report["tasks"], serde_json::json!([]));
    let history = report["history"].as_array().unwrap();
    assert_eq!(history.len(), 3);
    assert!(history.iter().any(|t| t["wait"].as_u64().unwrap() >= 1));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn simulated_job() {
    let Some(dir) = env::var_os("RD_MOCK_JOB").map(std::path::PathBuf::from) else {
        return;
    };
    let file = dir.join("job.env");
    fs::write(&file, "").unwrap();
    let result = Command::new("/bin/bash")
        .arg("-e")
        .arg(dir.join(".runnerdeck-start.sh"))
        .env("GITHUB_ENV", &file)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let vars = fs::read_to_string(&file).unwrap();
    assert!(
        vars.contains("RUNNERDECK_JOB_MANAGED=1")
            && vars.contains("CARGO_BUILD_JOBS=")
            && vars.contains("RUST_TEST_THREADS="),
        "{result:?}"
    );
    fs::write(dir.join("started"), "").unwrap();
    while !dir.join("finish").exists() {
        std::thread::sleep(std::time::Duration::from_millis(30))
    }
}

#[test]
fn hooks_control_unmodified_jobs_and_recover_after_cancellation() {
    let home = env::temp_dir().join(format!("test runner's {}", uuid::Uuid::new_v4()));
    let dir = home
        .join(if cfg!(target_os = "macos") {
            "Library/Application Support"
        } else {
            ".local/share"
        })
        .join("dev.runnerdeck.app/resources");
    fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.json");
    fs::write(&state, r#"{"profile":"personal","tasks":[],"history":[]}"#).unwrap();
    let setup = |name: &str| {
        let folder = home.join("runners/org/project").join(name);
        fs::create_dir_all(folder.join("bin")).unwrap();
        fs::copy(
            env::current_exe().unwrap(),
            folder.join("bin/Runner.Worker"),
        )
        .unwrap();
        fs::write(folder.join(".runner"),serde_json::json!({"agentId":42,"agentName":name,"gitHubUrl":"https://github.com/org/project","workFolder":"_work"}).to_string()).unwrap();
        fs::write(
            folder.join(".runnerdeck.json"),
            serde_json::json!({"name":name,"repo":"org/project"}).to_string(),
        )
        .unwrap();
        fs::write(
            folder.join(".env"),
            "LANG=C\nACTIONS_RUNNER_HOOK_JOB_COMPLETED=/custom.sh\n",
        )
        .unwrap();
        folder
    };
    let one = setup("one");
    let two = setup("two");
    let custom = setup("custom");
    let external = "ACTIONS_RUNNER_HOOK_JOB_STARTED=/custom.sh\n";
    fs::write(custom.join(".env"), external).unwrap();
    let sync = || {
        let r = Command::new(env!("CARGO_BIN_EXE_runnerdeck"))
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .arg("--sync-resource-hooks")
            .output()
            .unwrap();
        assert!(r.status.success(), "{r:?}");
        serde_json::from_slice::<serde_json::Value>(&r.stdout).unwrap()
    };
    for _ in 0..2 {
        let summary = sync();
        assert_eq!(summary["configured"], 2, "{summary}");
        assert_eq!(summary["warnings"].as_array().unwrap().len(), 1);
    }
    assert_eq!(fs::read_to_string(custom.join(".env")).unwrap(), external);
    assert_eq!(
        fs::read_to_string(one.join(".env"))
            .unwrap()
            .matches("JOB_STARTED=")
            .count(),
        1
    );
    let launch = |folder: &std::path::Path| {
        Command::new(folder.join("bin/Runner.Worker"))
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .env("GITHUB_REPOSITORY", "other/project")
            .env("GITHUB_WORKFLOW", "Engine validation")
            .env("GITHUB_RUN_NUMBER", "782")
            .env("GITHUB_RUN_ID", "9876543210")
            .env("GITHUB_REF_NAME", "51/merge")
            .env("GITHUB_HEAD_REF", "feature/animation")
            .env("RD_MOCK_JOB", folder)
            .args(["--exact", "simulated_job", "--nocapture"])
            .spawn()
            .unwrap()
    };
    let wait = |check: &dyn Fn() -> bool| {
        for _ in 0..180 {
            if check() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50))
        }
        panic!("Timed out: {:?}", fs::read_to_string(&state))
    };
    let read = || serde_json::from_slice::<serde_json::Value>(&fs::read(&state).unwrap()).unwrap();
    let mut first = launch(&one);
    wait(&|| one.join("started").exists());
    let mut second = launch(&two);
    wait(&|| read()["tasks"].as_array().unwrap().len() == 2);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(!two.join("started").exists());
    assert_eq!(read()["tasks"][1]["repo"], "org/project");
    assert_eq!(
        read()["tasks"][1]["run"],
        serde_json::json!({
            "workflow":"Engine validation", "number":"782", "id":"9876543210", "branch":"feature/animation"
        })
    );
    first.kill().unwrap();
    first.wait().unwrap();
    wait(&|| two.join("started").exists());
    fs::write(two.join("finish"), "").unwrap();
    assert!(second.wait().unwrap().success());
    wait(&|| read()["history"].as_array().unwrap().len() == 2);
    assert_eq!(read()["tasks"], serde_json::json!([]));
    assert!(read()["history"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t.get("run").is_none()));
    fs::write(&state, r#"{"profile":"off","tasks":[],"history":[]}"#).unwrap();
    assert_eq!(sync()["configured"], 0);
    assert_eq!(
        fs::read_to_string(one.join(".env")).unwrap(),
        "LANG=C\nACTIONS_RUNNER_HOOK_JOB_COMPLETED=/custom.sh\n"
    );
    fs::remove_dir_all(home).unwrap();
}
