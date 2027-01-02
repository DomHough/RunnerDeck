//! Temporarily inhibit native auto-start, including for services already stopped.
use super::*;

#[cfg(target_os = "macos")]
pub fn automatic(_: &Path, label: &str) -> Result<bool> {
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    let list = checked(
        command("launchctl").args(["print-disabled", &domain]),
        "Read login service settings",
    )?;
    Ok(!list.lines().any(|line| {
        line.split_once("=>").is_some_and(|(key, value)| {
            key.trim().trim_matches('"') == label && matches!(value.trim(), "disabled" | "true")
        })
    }))
}
#[cfg(target_os = "macos")]
pub fn set(_: &Path, label: &str, on: bool) -> Result<()> {
    let target = format!("gui/{}/{label}", unsafe { libc::getuid() });
    checked(
        command("launchctl").args([if on { "enable" } else { "disable" }, &target]),
        "Change login service settings",
    )
    .map(drop)
}

#[cfg(target_os = "linux")]
pub fn automatic(dir: &Path, label: &str) -> Result<bool> {
    let mut cmd = command("systemctl");
    if dir.join(".runnerdeck-user-service").is_file() {
        cmd.arg("--user");
    }
    let value = checked(
        cmd.args(["show", "--property=UnitFileState", "--value", label]),
        "Read systemd startup",
    )?;
    match value.trim() {
        "enabled" => Ok(true),
        "disabled" | "static" | "masked" => Ok(false),
        _ => Err(format!("Unsupported systemd startup mode for {label}")),
    }
}
#[cfg(target_os = "linux")]
pub fn set(dir: &Path, _: &str, on: bool) -> Result<()> {
    platform::service_action(dir, if on { "enable" } else { "disable" })
}
#[cfg(windows)]
pub fn automatic(_: &Path, label: &str) -> Result<bool> {
    let key = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{label}");
    let value = checked(
        command("reg.exe").args(["query", &key, "/v", "Start"]),
        "Read service startup",
    )?;
    match value.split_whitespace().last() {
        Some("0x2") => Ok(true),
        Some("0x3" | "0x4") => Ok(false),
        _ => Err(format!("Unsupported Windows startup mode for {label}")),
    }
}
#[cfg(windows)]
pub fn set(_: &Path, label: &str, on: bool) -> Result<()> {
    checked(
        command("sc.exe").args([
            "config",
            label,
            "start=",
            if on { "auto" } else { "demand" },
        ]),
        "Change service startup as Administrator",
    )
    .map(drop)
}

// One login helper handles the pause deadline and automatic listener restarts.
#[cfg(unix)]
pub fn login(on: bool) -> Result<()> {
    #[cfg(target_os = "macos")]
    let path = home()?.join("Library/LaunchAgents/dev.runnerdeck.app.pause.plist");
    #[cfg(target_os = "linux")]
    let path = dirs::config_dir()
        .ok_or("Missing config directory")?
        .join("autostart/runnerdeck-pause.desktop");
    if !on {
        if path.try_exists().map_err(err)? {
            fs::remove_file(path).map_err(err)?;
        }
        return Ok(());
    }
    let exe = env::current_exe().map_err(err)?;
    let exe = exe.to_str().ok_or("Invalid executable path")?;
    #[cfg(target_os = "macos")]
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>dev.runnerdeck.app.pause</string>
<key>ProgramArguments</key><array><string>{}</string><string>{FLAG}</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>"#,
        exe.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    );
    #[cfg(target_os = "linux")]
    let body = {
        if exe.contains(['\n', '\r']) {
            return Err("Invalid executable path".into());
        }
        let escaped = exe
            .replace('\\', r"\\\\")
            .replace('%', "%%")
            .replace('"', r#"\\""#)
            .replace('$', r"\\$")
            .replace('`', r"\\`");
        format!("[Desktop Entry]\nType=Application\nName=RunnerDeck listener supervisor\nExec=\"{escaped}\" {FLAG}\n")
    };
    fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
    let temp = path.with_extension(generation());
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)
        .and_then(|mut f| f.write_all(body.as_bytes()))
        .map_err(err)?;
    fs::rename(temp, path).map_err(err)
}

#[cfg(windows)]
pub fn login(on: bool) -> Result<()> {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut cmd = command("reg.exe");
    cmd.args([
        if on { "add" } else { "delete" },
        key,
        "/v",
        "RunnerDeckPause",
        "/f",
    ]);
    if on {
        cmd.args([
            "/d",
            &format!("\"{}\" {FLAG}", env::current_exe().map_err(err)?.display()),
        ]);
    }
    checked(&mut cmd, "Configure RunnerDeck pause timer").map(drop)
}
