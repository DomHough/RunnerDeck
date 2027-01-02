use super::*;

const VERSION: &str = "0.23.0";
const MAX_DOWNLOAD: u64 = 64 * 1024 * 1024;

// Pin the archive digests from mozilla/sccache release assets in the app.
fn asset() -> Result<(&'static str, &'static str)> {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "aarch64") => Ok((
            "aarch64-apple-darwin",
            "7fb58b9f629842d2922912ba81ef27b06c41f32e2b5b44db389b4a98da55753b",
        )),
        ("macos", "x86_64") => Ok((
            "x86_64-apple-darwin",
            "39bb185430daf7bb3fce6e1ddc5be4d97a1cb6824031818d29a1e10ebd1ebf37",
        )),
        ("windows", "x86_64") => Ok((
            "x86_64-pc-windows-msvc",
            "46af930d69ee37e5a2153813d726b77597517c77a01d0744c56e2d19a4e7bc9d",
        )),
        ("windows", "aarch64") => Ok((
            "aarch64-pc-windows-msvc",
            "bfba650b3f37e1df900818c7f6e719fca3e5c53bd53a175f6dd2eaf4b0b12bf2",
        )),
        ("linux", "x86_64") => Ok((
            "x86_64-unknown-linux-musl",
            "14a7dbbc66390341a5107c442d01e2c79b384d9730eaa5e480c7fbb75133fecb",
        )),
        ("linux", "aarch64") => Ok((
            "aarch64-unknown-linux-musl",
            "1fbb6f1e11cd2ffff123b448c45d4b436f79f308a7134a9f1bfb3f1138109007",
        )),
        _ => Err("Install sccache 0.23.0 or newer manually on this platform".into()),
    }
}

pub(super) fn managed() -> Result<PathBuf> {
    Ok(state_dir()?
        .join(format!("sccache-{VERSION}"))
        .join(format!("sccache{}", env::consts::EXE_SUFFIX)))
}

pub(super) fn compatible(path: &Path) -> bool {
    let Ok(path) = text_path(path) else {
        return false;
    };
    checked(command(path).arg("--version"), "Check sccache")
        .ok()
        .and_then(|s| {
            semver::Version::parse(s.strip_prefix("sccache ")?.split_whitespace().next()?).ok()
        })
        .is_some_and(|v| v >= semver::Version::new(0, 23, 0))
}

// Called under the shared cache lock. Only publish a working executable.
pub(super) fn install() -> Result<PathBuf> {
    let (platform, digest) = asset()?;
    let name = format!("sccache-v{VERSION}-{platform}");
    let url =
        format!("https://github.com/mozilla/sccache/releases/download/v{VERSION}/{name}.tar.gz");
    let response = reqwest::blocking::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(err)?
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Download sccache: {e}"))?;
    let mut bytes = Vec::new();
    response
        .take(MAX_DOWNLOAD + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    publish(&bytes, digest, &name)
}

fn publish(bytes: &[u8], digest: &str, name: &str) -> Result<PathBuf> {
    if bytes.len() as u64 > MAX_DOWNLOAD || format!("{:x}", Sha256::digest(bytes)) != digest {
        return Err("sccache download failed checksum verification".into());
    }
    let dest = managed()?;
    let folder = dest.parent().unwrap();
    directory(folder, true)?;
    let wanted = Path::new(name).join(dest.file_name().unwrap());
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    for entry in archive.entries().map_err(err)? {
        let mut entry = entry.map_err(err)?;
        if entry.path().map_err(err)?.as_ref() != wanted || !entry.header().entry_type().is_file() {
            continue;
        }
        // sccache treats other executable names as compiler aliases.
        let staging = folder.join(generation());
        fs::create_dir(&staging).map_err(err)?;
        let tmp = staging.join(dest.file_name().unwrap());
        let result = (|| {
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .map_err(err)?;
            std::io::copy(&mut entry, &mut out).map_err(err)?;
            out.sync_all().map_err(err)?;
            drop(out);
            platform::restrict(&tmp, 0o700)?;
            if !compatible(&tmp) {
                return Err("Downloaded sccache failed its version check".into());
            }
            fs::rename(&tmp, &dest).map_err(err)?;
            Ok(dest)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        let _ = fs::remove_dir(staging);
        return result;
    }
    Err("sccache executable missing from download".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_corrupt_download() {
        assert!(publish(b"corrupt", asset().unwrap().1, "test")
            .unwrap_err()
            .contains("checksum"));
    }
    #[test]
    #[ignore = "downloads the pinned sccache release"]
    fn download_and_compile() {
        let base = env::temp_dir().join(format!("Application Support {}", generation()));
        TEST_ROOT.with(|r| *r.borrow_mut() = Some(base.clone()));
        fs::create_dir_all(state_dir().unwrap()).unwrap();
        let path = match compiler_tool(false).unwrap() {
            Some(_) => install().unwrap(),
            None => compiler_tool(true).unwrap().unwrap(),
        };
        assert_eq!(compiler_tool(false).unwrap().unwrap(), path);
        assert_eq!(compiler_tool(true).unwrap().unwrap(), path);
        assert!(!base.join("cache").exists());
        #[cfg(unix)]
        super::super::tests::compiler_reuses_output_across_checkouts();
        fs::remove_dir_all(base).unwrap();
    }
}
