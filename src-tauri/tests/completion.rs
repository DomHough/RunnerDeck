#![cfg(unix)]
use std::{
    env, fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn only_worker_can_complete_and_next_job_sees_finished_cleanup() {
    let home = env::temp_dir().join(format!(
        "runnerdeck hook {} {}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let id = "owner/project/build";
    let runner = home.join("runners").join(id);
    let path = runner.join("_work/project/project");
    let exe = env!("CARGO_BIN_EXE_runnerdeck");
    let hook = runner.join(".runnerdeck-completion.sh");
    let worker = runner.join("bin/Runner.Worker");
    fs::create_dir_all(&path).unwrap();
    fs::create_dir_all(worker.parent().unwrap()).unwrap();
    fs::copy(env::current_exe().unwrap(), &worker).unwrap();
    fs::write(runner.join(".runner"),concat!("\u{feff}",r#"{"agentId":42,"agentName":"build","gitHubUrl":"https://github.com/owner/project","workFolder":"_work"}"#)).unwrap();
    fs::write(
        runner.join(".runnerdeck.json"),
        r#"{"repo":"owner/project","name":"build"}"#,
    )
    .unwrap();
    let envfile = runner.join(".env");
    let install = || {
        Command::new(exe)
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .args(["--install-completion-hook", id, "42"])
            .output()
            .unwrap()
    };
    fs::write(&envfile, "ACTIONS_RUNNER_HOOK_JOB_COMPLETED=/custom.sh\n").unwrap();
    assert!(!install().status.success());
    assert!(!hook.exists());
    fs::write(&envfile, "LANG=C\n").unwrap();
    for _ in 0..2 {
        let r = install();
        assert!(r.status.success(), "{:?}", r);
    }
    assert_eq!(
        fs::read_to_string(&envfile).unwrap(),
        format!(
            "LANG=C\nACTIONS_RUNNER_HOOK_JOB_COMPLETED={}\n",
            hook.display()
        )
    );
    let policy = home
        .join(if cfg!(target_os = "macos") {
            "Library/Application Support"
        } else {
            ".local/share"
        })
        .join("dev.runnerdeck.app/storage/runner-42.json");
    let launch = |program: &std::path::Path| {
        Command::new(program)
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .env("RUNNER_NAME", "build")
            .env("GITHUB_REPOSITORY", "owner/project")
            .current_dir(&path)
            .env("TEST_HOOK", &hook)
            .env("TEST_DIR", &runner)
            .args(["--exact", "simulated_worker", "--nocapture"])
            .output()
            .unwrap()
    };
    fs::write(path.join("binary"), "contents").unwrap();
    for policy_value in [r#""retain""#, r#"{"limit":1}"#, r#"{"inactive":1}"#] {
        fs::write(&policy, policy_value).unwrap();
        let r = launch(&worker);
        assert!(r.status.success(), "{r:?}");
        assert!(path.join("binary").exists());
    }
    fs::write(&policy, r#""after_jobs""#).unwrap();
    let direct = launch(&env::current_exe().unwrap());
    assert!(path.join("binary").exists(), "{direct:?}");
    let result = launch(&worker);
    let out = String::from_utf8_lossy(&result.stdout);
    assert!(
        out.contains("finished workspace cleanup") && !path.exists(),
        "{result:?}"
    );
    assert!(out.find("finished workspace cleanup").unwrap() < out.find("next-job").unwrap());
    assert!(!out.contains(".runnerdeck-clean-"));
    assert!(runner.join(".runner").exists());
    assert_eq!(
        fs::read_to_string(policy.with_file_name("cleaned-42.json")).unwrap(),
        "1"
    );
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn simulated_worker() {
    let Some(hook) = env::var_os("TEST_HOOK") else {
        return;
    };
    let status = Command::new("/bin/bash")
        .args(["--noprofile", "--norc", "-e", "-o", "pipefail"])
        .arg(hook)
        .status()
        .unwrap();
    assert!(status.success());
    println!("next-job");
    for f in fs::read_dir(env::var_os("TEST_DIR").unwrap()).unwrap() {
        println!("{:?}", f.unwrap().file_name());
    }
}
