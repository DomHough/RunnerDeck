use super::*;

/// NTFS can reuse a creation timestamp when a log rotates. Identify the
/// actual open file so a replacement starts with a fresh terminal cursor.
pub fn log_file_key(file: &fs::File) -> Result<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The borrowed file stays open and info is writable for the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(format!(
        "{:x}:{:08x}{:08x}",
        info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
    ))
}

pub fn service_running(dir: &Path) -> bool {
    let Some(label) = service_label(dir) else {
        return false;
    };
    windows_service_state(&label) == Some(SERVICE_RUNNING)
}
use windows_sys::Win32::System::Services::*;
pub(super) fn service_is_stopped(label: &str) -> bool {
    windows_service_state(label) == Some(SERVICE_STOPPED)
}
fn windows_service_state(label: &str) -> Option<u32> {
    use std::ptr::null;
    let name: Vec<u16> = label.encode_utf16().chain([0]).collect();
    // SAFETY: the UTF-16 buffer lives through OpenServiceW. Each successful
    // open owns one handle, closed below on every path. No handles escape.
    unsafe {
        let manager = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        if manager.is_null() {
            return None;
        }
        let service = OpenServiceW(manager, name.as_ptr(), SERVICE_QUERY_STATUS);
        CloseServiceHandle(manager);
        if service.is_null() {
            return None;
        }
        let mut status = SERVICE_STATUS::default();
        let success = QueryServiceStatus(service, &mut status);
        CloseServiceHandle(service);
        (success != 0).then_some(status.dwCurrentState)
    }
}
pub fn service_action(dir: &Path, action: &str) -> Result<()> {
    let label = service_label(dir).ok_or("Windows service not configured")?;
    let (target, pending) = match action {
        "start" => (SERVICE_RUNNING, SERVICE_START_PENDING),
        "stop" => (SERVICE_STOPPED, SERVICE_STOP_PENDING),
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
pub fn require_admin() -> Result<()> {
    let groups = checked(
        command("whoami.exe").arg("/groups"),
        "Check Windows privileges",
    )?;
    if groups.contains("S-1-16-12288") || groups.contains("S-1-16-16384") {
        Ok(())
    } else {
        Err("Restart RunnerDeck as Administrator to install, remove, or change a Windows runner service".into())
    }
}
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
        $events=@(Get-WinEvent -MaxEvents 256 -FilterHashtable @{LogName='Application';ProviderName='ActionsRunnerService';StartTime=$start} -ErrorAction SilentlyContinue | Where-Object {$_.ProcessId -eq $servicePid -and $_.RecordId -gt $cursor} | Sort-Object RecordId | Select-Object -Property RecordId,Message)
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
