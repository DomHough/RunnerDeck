use super::{app_version, err, github, settings, Result, RELEASE_REPO};
use semver::Version;
use serde::Serialize;
use serde_json::{json, Value};
use std::{env, sync::Mutex};
use tauri::utils::{config::BundleType, platform::bundle_type};
use tauri_plugin_updater::UpdaterExt;

static INSTALL: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
pub struct Update {
    version: String,
    url: String,
    prerelease: bool,
    newer: bool,
    installable: bool,
    #[serde(skip)]
    assets: Option<(u64, u64)>,
}

fn package() -> Option<&'static str> {
    match (bundle_type()?, env::consts::ARCH) {
        (BundleType::App, arch) => {
            let exe = env::current_exe().ok()?;
            if !exe.parent()?.ends_with("Contents/MacOS") {
                return None;
            }
            match arch {
                "aarch64" => Some("RunnerDeck-arm64.app.tar.gz"),
                "x86_64" => Some("RunnerDeck-x64.app.tar.gz"),
                _ => None,
            }
        }
        (BundleType::Nsis, "x86_64") => Some("RunnerDeck-windows-x64-setup.exe"),
        (BundleType::AppImage, "x86_64") => Some("RunnerDeck-linux-x64.AppImage"),
        (BundleType::Deb, "x86_64") => Some("RunnerDeck-linux-x64.deb"),
        _ => None,
    }
}

fn manual_packages() -> &'static [&'static str] {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "aarch64") => &["RunnerDeck-arm64.zip"],
        ("macos", "x86_64") => &["RunnerDeck-x64.zip"],
        ("windows", "x86_64") => &["RunnerDeck-windows-x64-setup.exe"],
        ("linux", "x86_64") => &["RunnerDeck-linux-x64.deb", "RunnerDeck-linux-x64.AppImage"],
        _ => &[],
    }
}

fn select(
    releases: &[Value],
    current: &Version,
    dev: bool,
    package: Option<&str>,
) -> Option<Update> {
    releases
        .iter()
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
            let prerelease = r["prerelease"] == true || !version.pre.is_empty();
            if r["draft"] == true || (!dev && prerelease) {
                return None;
            }
            let files = r["assets"].as_array()?;
            let find = |name: &str| files.iter().find(|a| a["name"] == name);
            let assets = package.and_then(|name| {
                Some((
                    find(name)?["id"].as_u64()?,
                    find(&format!("{name}.sig"))?["id"].as_u64()?,
                ))
            });
            if assets.is_none() && !manual_packages().iter().any(|name| find(name).is_some()) {
                return None;
            }
            Some((version, prerelease, r, assets))
        })
        .max_by(|a, b| a.0.cmp_precedence(&b.0))
        .map(|(version, prerelease, release, assets)| Update {
            newer: version.cmp_precedence(current).is_gt(),
            version: version.to_string(),
            url: release["html_url"].as_str().unwrap_or_default().into(),
            prerelease,
            installable: assets.is_some(),
            assets,
        })
}

fn check(dev: bool) -> Result<Option<Update>> {
    let releases: Value = github::client()?
        .get(format!(
            "https://api.github.com/repos/{RELEASE_REPO}/releases?per_page=100"
        ))
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.json())
        .map_err(err)?;
    Ok(select(
        releases.as_array().ok_or("Invalid releases response")?,
        &Version::parse(&app_version()).map_err(err)?,
        dev,
        package(),
    ))
}

#[tauri::command]
pub async fn update_status(dev: bool) -> Result<Option<Update>> {
    tauri::async_runtime::spawn_blocking(move || check(dev))
        .await
        .map_err(err)?
}

#[tauri::command]
pub async fn install_update(
    app: tauri::AppHandle,
    version: String,
    progress: tauri::ipc::Channel<String>,
) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = INSTALL
            .try_lock()
            .map_err(|_| "An update is already in progress")?;
        let release = check(settings()?.dev_releases)?
            .filter(|r| r.newer && r.version == version)
            .ok_or("The available release changed. Check for updates again.")?;
        let (id, sig) = release
            .assets
            .ok_or("No signed package for this installation")?;
        let _ = progress.send("Downloading…".into());
        let signature = String::from_utf8(github::release_asset(sig, 16384)?).map_err(err)?;
        let url = format!("https://api.github.com/repos/{RELEASE_REPO}/releases/assets/{id}");
        // The private release API needs authenticated requests. Rebuild the manifest
        // locally so neither URLs nor credentials come from the webview.
        let current = Version::parse(&app_version()).map_err(err)?;
        let update = app
            .updater_builder()
            .endpoints(vec![url.parse().map_err(err)?])
            .map_err(err)?
            .version_comparator(move |_, release| release.version.cmp_precedence(&current).is_gt())
            .build()
            .map_err(err)?
            .restore_update(json!({"version": version, "url": url, "signature": signature.trim()}))
            .map_err(err)?
            .ok_or("Already up to date")?;
        let bytes = github::release_asset(id, 256 * 1024 * 1024)?;
        let _ = progress.send("Verifying and installing…".into());
        // install verifies both the bytes and the signed version before replacement.
        update
            .install(bytes)
            .map_err(|e| format!("Update failed: {e}"))?;
        let _ = progress.send("Restarting…".into());
        app.request_restart();
        Ok(())
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_drafts_and_prereleases_and_compares_running_version() {
        let release = |tag, draft, prerelease| {
            json!({
                "tag_name": tag, "draft": draft, "prerelease": prerelease,
                "assets": [{"name":"package","id":42},{"name":"package.sig","id":43}]
            })
        };
        let releases = [
            release("v2.0.0", true, false),
            release("v1.9.0", false, true),
            release("v1.8.0-dev.1", false, false),
            release("v1.7.0", false, false),
        ];
        let current = Version::parse("1.7.0").unwrap();
        let stable = select(&releases, &current, false, Some("package")).unwrap();
        assert_eq!(stable.version, "1.7.0");
        assert!(!stable.newer);
        let dev = select(&releases, &current, true, Some("package")).unwrap();
        assert!(dev.newer && dev.prerelease && dev.installable);
        assert_eq!(dev.assets, Some((42, 43)));
        assert!(select(&releases, &current, false, Some("other")).is_none());
    }

    #[test]
    fn missing_or_mismatched_signature_only_allows_manual_download() {
        let Some(&name) = manual_packages().first() else {
            return;
        };
        let releases = [json!({"tag_name":"v1.0.0","assets":[
            {"name":name,"id":1}, {"name":"other.sig","id":2}
        ]})];
        let update = select(&releases, &Version::new(0, 1, 0), false, Some(name)).unwrap();
        assert!(update.newer && !update.installable);
        assert_eq!(update.assets, None);
    }
}
