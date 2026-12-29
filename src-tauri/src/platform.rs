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
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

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
