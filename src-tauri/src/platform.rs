#[cfg(target_os = "macos")]
use super::script;
use super::{checked, command, err, safe_part, Result};
#[cfg(target_os = "linux")]
use sha2::Digest;
#[cfg(unix)]
use std::os::unix::{
    fs::{MetadataExt, PermissionsExt},
    process::CommandExt,
};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub fn restrict(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(err)
    }
    #[cfg(windows)]
    {
        let _ = (path, mode);
        Ok(())
    }
}
pub fn file_identity(metadata: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        metadata.ino()
    }
    #[cfg(windows)]
    {
        metadata
            .created()
            .ok()
            .and_then(|v| v.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|v| v.as_nanos() as u64)
            .unwrap_or_default()
    }
}
pub fn configure_command(command: &mut Command) {
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    #[cfg(unix)]
    let _ = command;
}
pub fn script_command(dir: &Path, name: &str) -> Command {
    #[cfg(unix)]
    {
        let mut cmd = command("/bin/bash");
        cmd.arg(dir.join(name));
        cmd
    }
    #[cfg(windows)]
    {
        let path = dir.join(name.replace(".sh", ".cmd"));
        let mut cmd = Command::new(path);
        configure_command(&mut cmd);
        cmd
    }
}
pub fn foreground_command(dir: &Path) -> Command {
    let mut cmd = script_command(dir, "run.sh");
    #[cfg(unix)]
    {
        cmd.env("RUNNER_MANUALLY_TRAP_SIG", "1").process_group(0);
    }
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000 | 0x00000200);
    }
    cmd
}
pub fn pid_matches(dir: &Path, pid: u32) -> bool {
    #[cfg(unix)]
    {
        if unsafe { libc::kill(pid as i32, 0) } != 0 {
            return false;
        }
        let Ok(output) = command("ps")
            .args(["-p", &pid.to_string(), "-o", "command="])
            .output()
        else {
            return false;
        };
        output.status.success()
            && String::from_utf8_lossy(&output.stdout)
                .contains(&dir.join("run.sh").to_string_lossy().to_string())
    }
    #[cfg(windows)]
    {
        use sysinfo::{Pid, ProcessesToUpdate, System};
        let mut system = System::new();
        let pid = Pid::from_u32(pid);
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        system.process(pid).is_some_and(|process| {
            process.cmd().iter().any(|arg| {
                arg.to_string_lossy()
                    .to_lowercase()
                    .contains(&dir.join("run.cmd").to_string_lossy().to_lowercase())
            })
        })
    }
}
pub fn signal_stop(pid: u32) -> Result<()> {
    #[cfg(unix)]
    {
        if unsafe { libc::kill(pid as i32, libc::SIGTERM) } != 0 {
            Err("Could not signal runner".into())
        } else {
            Ok(())
        }
    }
    #[cfg(windows)]
    {
        checked(
            command("taskkill.exe").args(["/PID", &pid.to_string(), "/T", "/F"]),
            "Stop runner process tree",
        )
        .map(|_| ())
    }
}
pub fn runner_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "osx",
        "windows" => "win",
        _ => "linux",
    }
}
pub fn service_label(dir: &Path) -> Option<String> {
    let value = fs::read_to_string(dir.join(".service")).ok()?;
    let path = PathBuf::from(value.trim());
    #[cfg(target_os = "macos")]
    let value = path.file_stem()?.to_str()?;
    #[cfg(not(target_os = "macos"))]
    let value = path.file_name()?.to_str()?;
    if value.starts_with("actions.runner.") && safe_part(value) {
        Some(value.to_owned())
    } else {
        None
    }
}
pub fn service_running(dir: &Path) -> bool {
    let Some(label) = service_label(dir) else {
        return false;
    };
    #[cfg(target_os = "macos")]
    {
        command("launchctl")
            .args(["list", &label])
            .output()
            .is_ok_and(|r| r.status.success())
    }
    #[cfg(target_os = "linux")]
    {
        let mut cmd = command("systemctl");
        if dir.join(".runnerdeck-user-service").exists() {
            cmd.arg("--user");
        }
        cmd.args(["is-active", "--quiet", &label])
            .status()
            .is_ok_and(|r| r.success())
    }
    #[cfg(windows)]
    {
        windows_service_state(&label) == Some(4)
    }
}
#[cfg(windows)]
fn windows_service_state(label: &str) -> Option<u32> {
    let result = command("sc.exe").args(["query", label]).output().ok()?;
    if !result.status.success() {
        return None;
    }
    String::from_utf8_lossy(&result.stdout)
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.trim() != "STATE" {
                return None;
            }
            value.split_whitespace().next()?.parse().ok()
        })
}
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
fn unit_path(label: &str) -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .ok_or("User config directory unavailable")?
        .join("systemd/user")
        .join(label))
}
#[cfg(target_os = "linux")]
fn unit_escape(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
}

pub fn service_action(dir: &Path, action: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        script(dir, "svc.sh", &[action], None).map(|_| ())
    }
    #[cfg(target_os = "linux")]
    {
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
            let text=format!("[Unit]\nDescription=GitHub Actions Runner ({owner}/{repo}/{name})\n[Service]\nExecStart=\"{}\"\nWorkingDirectory=\"{}\"\nEnvironment=ACTIONS_RUNNER_SVC=1\nStandardOutput=append:{}\nStandardError=append:{}\nKillSignal=SIGTERM\nKillMode=process\nTimeoutStopSec=5min\n[Install]\nWantedBy=default.target\n", unit_escape(&dir.join("runsvc.sh")),unit_escape(dir),unit_escape(&dir.join("runnerdeck-service.log")),unit_escape(&dir.join("runnerdeck-service.log")));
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
    #[cfg(windows)]
    {
        let label = service_label(dir).ok_or("Windows service not configured")?;
        let (target, pending) = match action {
            "start" => (4, 2),
            "stop" => (1, 3),
            _ => return Err("Unsupported Windows service action".into()),
        };
        let state = windows_service_state(&label).ok_or("Windows service could not be found")?;
        if state == target {
            return Ok(());
        }
        if state != pending {
            checked(
                command("sc.exe").args([action, &label]),
                "Windows service (run RunnerDeck as Administrator)",
            )?;
        }
        for _ in 0..120 {
            if windows_service_state(&label) == Some(target) {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        Err("Windows service did not reach the requested state in time".into())
    }
}
#[cfg(windows)]
pub fn require_admin() -> Result<()> {
    let groups = checked(
        &mut command("whoami.exe").arg("/groups"),
        "Check Windows privileges",
    )?;
    if groups.contains("S-1-16-12288") || groups.contains("S-1-16-16384") {
        Ok(())
    } else {
        Err("Restart RunnerDeck as Administrator to install, remove, or change a Windows runner service".into())
    }
}
pub fn open_url(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let mut cmd = command("open");
    #[cfg(target_os = "linux")]
    let mut cmd = command("xdg-open");
    #[cfg(windows)]
    let mut cmd = {
        let mut cmd = command("rundll32.exe");
        cmd.arg("url.dll,FileProtocolHandler");
        cmd
    };
    checked(cmd.arg(url), "Open browser").map(|_| ())
}

#[cfg(windows)]
pub fn sync_windows_service_events(dir: &Path) -> Result<()> {
    use std::io::Write;
    let Some(label) = service_label(dir) else {
        return Ok(());
    };
    let cursor_path = dir.join(".runnerdeck-event-cursor");
    let cursor = fs::read_to_string(&cursor_path).unwrap_or_default();
    // Import only records attributed to this service's process and current lifetime.
    // Classic event providers may omit process identity; diagnostic logs cover those.
    let script = r#"
        $ErrorActionPreference='Stop'
        [Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false)
        $svc=Get-CimInstance Win32_Service | Where-Object {$_.Name -eq $env:RUNNERDECK_SERVICE} | Select-Object -First 1
        if (!$svc.ProcessId) { exit }
        $servicePid=$svc.ProcessId
        $start=(Get-Process -Id $servicePid).StartTime
        $identity=([string]$servicePid)+'/'+$start.ToUniversalTime().Ticks
        $cursor=0
        $parts=$env:RUNNERDECK_CURSOR -split ':'
        if($parts.Count -eq 2 -and $parts[0] -eq $identity) {$cursor=[long]$parts[1]}
        $events=@(Get-WinEvent -FilterHashtable @{LogName='Application';ProviderName='ActionsRunnerService';StartTime=$start} -ErrorAction SilentlyContinue | Where-Object {$_.ProcessId -eq $servicePid -and $_.RecordId -gt $cursor} | Sort-Object RecordId | Select-Object -Property RecordId,Message)
        [pscustomobject]@{identity=$identity;events=$events}|ConvertTo-Json -Depth 4 -Compress
    "#;
    let output = checked(
        command("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("RUNNERDECK_SERVICE", label)
            .env("RUNNERDECK_CURSOR", cursor),
        "Read service event log",
    )?;
    if output.trim().is_empty() {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&output).map_err(err)?;
    let Some(identity) = value["identity"].as_str() else {
        return Ok(());
    };
    let Some(events) = value["events"].as_array() else {
        return Ok(());
    };
    if let Some(last) = events.last().and_then(|event| event["RecordId"].as_u64()) {
        let mut log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("runnerdeck-service.log"))
            .map_err(err)?;
        for event in events {
            if let Some(message) = event["Message"].as_str() {
                writeln!(log, "{message}").map_err(err)?;
            }
        }
        fs::write(cursor_path, format!("{identity}:{last}")).map_err(err)?;
    }
    Ok(())
}
