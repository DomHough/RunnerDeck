//! Optional per-login macOS recovery. The helper exits before Tauri starts.
use super::*;

const LABEL: &str = "dev.runnerdeck.app.recovery";
const CHECK: &str = "--recover-services";

fn manifest(helper: &Path) -> Result<String> {
    let path = helper
        .to_str()
        .ok_or("Invalid helper path")?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>ProgramArguments</key><array><string>{path}</string><string>{CHECK}</string></array>
<key>RunAtLoad</key><true/>
<key>StartInterval</key><integer>60</integer>
<key>ProcessType</key><string>Background</string>
</dict></plist>
"#
    ))
}

fn loaded() -> Result<bool> {
    let list = checked(command("launchctl").arg("list"), "List login agents")?;
    Ok(list
        .lines()
        .any(|line| line.split_whitespace().last() == Some(LABEL)))
}

fn configure(enabled: Option<bool>) -> Result<bool> {
    let state = state_dir()?;
    let helper = state.join("runnerdeck-recovery");
    let agents = home()?.join("Library/LaunchAgents");
    let plist = agents.join(format!("{LABEL}.plist"));
    let xml = manifest(&helper)?;
    fs::create_dir_all(&state).map_err(err)?;
    let _guard =
        try_file_lease(&state.join("recovery.lock"))?.ok_or("Recovery settings are busy")?;
    let installed = plist.try_exists().map_err(err)?;
    let active = loaded()?;
    if installed && fs::read_to_string(&plist).map_err(err)? != xml || active && !installed {
        return Err("Another login agent uses the RunnerDeck recovery name".into());
    }
    let Some(on) = enabled else {
        return Ok(installed && active && helper.is_file());
    };
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    if !on {
        if active {
            checked(
                command("launchctl").args(["bootout", &format!("{domain}/{LABEL}")]),
                "Disable runner recovery",
            )?;
        }
        if installed {
            fs::remove_file(&plist).map_err(err)?;
            if helper.try_exists().map_err(err)? {
                fs::remove_file(&helper).map_err(err)?;
            }
        }
        return Ok(false);
    }
    // Keep a private executable so a moved app or a rebuilt checkout cannot
    // break the login agent. Replace it atomically, even during a check.
    fs::create_dir_all(&agents).map_err(err)?;
    let temp = state.join(generation());
    let result = (|| {
        fs::copy(env::current_exe().map_err(err)?, &temp).map_err(err)?;
        platform::restrict(&temp, 0o700)?;
        fs::rename(&temp, &helper).map_err(err)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result?;
    if !installed {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&plist)
            .map_err(err)?;
        if let Err(e) = file.write_all(xml.as_bytes()) {
            let _ = fs::remove_file(&plist);
            return Err(err(e));
        }
    }
    if !active {
        if let Err(e) = checked(
            command("launchctl")
                .args(["bootstrap", &domain])
                .arg(&plist),
            "Enable runner recovery",
        ) {
            if !installed {
                let _ = fs::remove_file(&plist);
                let _ = fs::remove_file(&helper);
            }
            return Err(e);
        }
    }
    Ok(true)
}

#[tauri::command]
pub async fn background_recovery(enabled: Option<bool>) -> Result<bool> {
    background(move || configure(enabled)).await
}

pub fn handle_cli() {
    let mut args = env::args_os().skip(1);
    let Some(flag) = args.next() else { return };
    let result = if flag == CHECK {
        storage::scheduled_pass(true);
        Ok(())
    } else if flag == "--enable-recovery" || flag == "--disable-recovery" {
        configure(Some(flag == "--enable-recovery")).map(|_| ())
    } else {
        return;
    };
    if let Err(error) = result {
        eprintln!("RunnerDeck: {error}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

#[test]
fn agent_invokes_only_the_headless_check() {
    let xml = manifest(Path::new("/A & B/runnerdeck")).unwrap();
    assert!(
        xml.contains("<string>/A &amp; B/runnerdeck</string><string>--recover-services</string>")
    );
    assert!(xml.contains("<key>StartInterval</key><integer>60</integer>"));
}
