use super::*;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    Manager,
};

pub fn setup(app: &mut tauri::App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let Some(icon) = app.default_window_icon() else {
        thread::spawn(|| monitor(false, |_| {}));
        return Ok(());
    };
    let item = |id, title| MenuItem::with_id(app, id, title, true, None::<&str>);
    let pause = item("pause", "Pause all runners…")?;
    let resume = item("resume", "Resume all runners")?;
    let menu = Menu::with_items(
        app,
        &[
            &item("show", "Show RunnerDeck")?,
            &pause,
            &resume,
            &item("quit", "Quit RunnerDeck")?,
        ],
    )?;
    thread::spawn(move || {
        let mut previous = None;
        monitor(false, |plan| {
            let enabled = (plan.is_none(), plan.is_some_and(|p| !p.resuming));
            if previous != Some(enabled) {
                let _ = pause.set_enabled(enabled.0);
                let _ = resume.set_enabled(enabled.1);
                previous = Some(enabled);
            }
        });
    });
    let tray = TrayIconBuilder::new()
        .icon(icon.clone())
        .tooltip("RunnerDeck")
        .menu(&menu)
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            if id == "quit" {
                app.exit(0);
                return;
            }
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
                match id {
                    "pause" => {
                        let _ = window.eval("window.dispatchEvent(new Event('runnerdeck-pause'))");
                    }
                    "resume" => {
                        let _ = window.eval("window.dispatchEvent(new Event('runnerdeck-resume'))");
                    }
                    _ => {}
                }
            }
        })
        .build(app);
    if let Err(e) = tray {
        eprintln!("RunnerDeck tray unavailable: {e}");
        return Ok(());
    }
    if let Some(window) = app.get_webview_window("main") {
        let main = window.clone();
        window.on_window_event(move |event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if read().is_ok_and(|p| p.is_some()) && main.hide().is_ok() {
                    api.prevent_close();
                }
            }
        });
    }
    Ok(())
}
