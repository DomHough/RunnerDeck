use super::*;

pub fn service_running(dir: &Path) -> bool {
    let Some(label) = service_label(dir) else {
        return false;
    };
    let mut cmd = command("systemctl");
    if dir.join(".runnerdeck-user-service").exists() {
        cmd.arg("--user");
    }
    cmd.args(["is-active", "--quiet", &label])
        .status()
        .is_ok_and(|r| r.success())
}
fn systemd_control(dir: &Path, action: &str, label: &str) -> Result<()> {
    let mut cmd = command("systemctl");
    if dir.join(".runnerdeck-user-service").exists() {
        cmd.arg("--user");
    } else {
        cmd = command("pkexec");
        cmd.arg("systemctl");
    }
    checked(cmd.args([action, label]), "systemd service").map(|_| ())
}
fn unit_path(label: &str) -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .ok_or("User config directory unavailable")?
        .join("systemd/user")
        .join(label))
}
fn unit_escape(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
}

fn render_unit(dir: &Path, runner: &str) -> String {
    let script = unit_escape(&dir.join("runsvc.sh"));
    let log = unit_escape(&dir.join("runnerdeck-service.log"));
    let working = unit_escape(dir);
    format!(
        r#"[Unit]
Description=GitHub Actions Runner ({runner})
[Service]
ExecStart="{script}"
WorkingDirectory={working}
Environment=ACTIONS_RUNNER_SVC=1
StandardOutput=append:{log}
StandardError=append:{log}
KillSignal=SIGTERM
KillMode=process
TimeoutStopSec=5min
[Install]
WantedBy=default.target
"#
    )
}
pub fn service_action(dir: &Path, action: &str) -> Result<()> {
    if action == "install" {
        let parent = dir.parent().ok_or("Runner directory missing")?;
        let owner = parent
            .parent()
            .and_then(Path::file_name)
            .ok_or("Invalid runner path")?
            .to_string_lossy();
        let repo = parent
            .file_name()
            .ok_or("Invalid runner path")?
            .to_string_lossy();
        let name = dir
            .file_name()
            .ok_or("Invalid runner path")?
            .to_string_lossy();
        let identity = sha2::Sha256::digest(format!("{owner}/{repo}/{name}").as_bytes());
        let label = format!(
            "actions.runner.runnerdeck-{:x}.service",
            u64::from_be_bytes(identity[..8].try_into().unwrap())
        );
        let unit = unit_path(&label)?;
        if unit.exists() {
            return Err("A systemd unit already exists for this runner".into());
        }
        fs::create_dir_all(unit.parent().unwrap()).map_err(err)?;
        fs::copy(dir.join("bin/runsvc.sh"), dir.join("runsvc.sh")).map_err(err)?;
        restrict(&dir.join("runsvc.sh"), 0o700)?;
        let text = render_unit(dir, &format!("{owner}/{repo}/{name}"));
        fs::write(&unit, text).map_err(err)?;
        fs::write(dir.join(".runnerdeck-user-service"), "").map_err(err)?;
        fs::write(dir.join(".service"), &label).map_err(err)?;
        let result = checked(
            command("systemctl").args(["--user", "daemon-reload"]),
            "Reload user services",
        )
        .and_then(|_| systemd_control(dir, "enable", &label));
        if result.is_err() {
            let _ = fs::remove_file(unit);
            let _ = fs::remove_file(dir.join(".service"));
            let _ = fs::remove_file(dir.join(".runnerdeck-user-service"));
        }
        return result;
    }
    let label = service_label(dir).ok_or("Service not configured")?;
    if action == "uninstall" {
        if dir.join(".runnerdeck-user-service").exists() {
            systemd_control(dir, "disable", &label)?;
            fs::remove_file(unit_path(&label)?).map_err(err)?;
            fs::remove_file(dir.join(".service")).map_err(err)?;
            fs::remove_file(dir.join(".runnerdeck-user-service")).map_err(err)?;
            checked(
                command("systemctl").args(["--user", "daemon-reload"]),
                "Reload user services",
            )?;
            Ok(())
        } else {
            checked(
                command("pkexec")
                    .arg("/bin/bash")
                    .args([
                        "-c",
                        "cd \"$1\" && exec /bin/bash ./svc.sh uninstall",
                        "runnerdeck",
                    ])
                    .arg(dir),
                "Uninstall system runner service",
            )
            .map(|_| ())
        }
    } else {
        systemd_control(dir, action, &label)
    }
}

#[test]
fn unit_uses_the_same_escaped_runner_directory_for_process_and_logs() {
    let unit = render_unit(Path::new("/home/ci 100%/r"), "org/repo/one");
    assert!(unit.contains(r#"ExecStart="/home/ci 100%%/r/runsvc.sh""#));
    assert!(unit.contains("WorkingDirectory=/home/ci 100%%/r\n"));
    assert_eq!(
        unit.matches("append:/home/ci 100%%/r/runnerdeck-service.log")
            .count(),
        2
    );
}
