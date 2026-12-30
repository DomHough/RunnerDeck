//! A bounded-memory inventory of just the deletion target. The full usage
//! breakdown also walks tool caches, which are irrelevant to eligibility.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Default, PartialEq)]
pub(super) struct Evidence {
    root: u64,
    entries: u64,
    fingerprint: u64,
    latest: u64,
    bytes: u64,
}

impl Evidence {
    pub(super) fn due(&self, rule: Policy, jobs: u64) -> bool {
        rule.due(
            &Usage {
                present: true,
                checkout: self.bytes,
                latest: self.latest,
                ..Default::default()
            },
            jobs,
            seconds(SystemTime::now()),
        )
    }
}

pub(super) fn inspect(dir: &Path, path: &Path, rule: Policy) -> Result<Evidence> {
    let mut state = Evidence::default();
    // Keep one iterator per level, even in directories with millions of files.
    let mut dirs: Vec<fs::ReadDir> = Vec::new();
    let mut root = Some(path.to_owned());
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(unix)]
    let device = fs::metadata(dir).map_err(err)?.dev();
    let threshold = match rule {
        Policy::Limit(gib) => u64::from(gib) << 30,
        _ => 0,
    };
    loop {
        let item = if let Some(root) = root.take() {
            root
        } else if let Some(children) = dirs.last_mut() {
            if let Some(child) = children.next() {
                child.map_err(err)?.path()
            } else {
                dirs.pop();
                continue;
            }
        } else {
            break;
        };
        let m = fs::symlink_metadata(&item).map_err(err)?;
        #[cfg(unix)]
        if m.dev() != device {
            return Err("Workspace contains a mounted filesystem".into());
        }
        if item == path {
            if !m.is_dir() || linked(&m) {
                return Err("Workspace changed".into());
            }
            state.root = platform::file_identity(&m);
        }
        #[cfg(windows)]
        if linked(&m) {
            return Err("Workspace contains a reparse point".into());
        }
        let modified = m.modified().map_err(err)?;
        state.latest = state.latest.max(seconds(modified));
        let mut hash = DefaultHasher::new();
        (
            item.strip_prefix(path).map_err(err)?,
            platform::file_identity(&m),
            m.len(),
            modified,
            m.file_type(),
        )
            .hash(&mut hash);
        #[cfg(unix)]
        if item != path {
            (m.ctime(), m.ctime_nsec()).hash(&mut hash);
        }
        // Directory enumeration order can change after a rename.
        state.fingerprint = state.fingerprint.wrapping_add(hash.finish());
        state.entries += 1;
        if linked(&m) {
            continue;
        }
        if m.is_dir() {
            dirs.push(fs::read_dir(&item).map_err(err)?);
        } else if m.is_file() && threshold != 0 && state.bytes <= threshold {
            state.bytes = state.bytes.saturating_add(m.len()).min(threshold + 1);
        }
    }
    if matches!(rule, Policy::Inactive(_)) {
        let diag = dir.join("_diag");
        if diag.try_exists().map_err(err)? {
            if linked(&fs::symlink_metadata(&diag).map_err(err)?) {
                return Err("Linked diagnostics".into());
            }
            for entry in fs::read_dir(diag).map_err(err)? {
                let entry = entry.map_err(err)?;
                if entry.file_name().to_string_lossy().starts_with("Worker_") {
                    let m = fs::symlink_metadata(entry.path()).map_err(err)?;
                    if linked(&m) {
                        return Err("Linked worker diagnostic".into());
                    }
                    state.latest = state.latest.max(seconds(m.modified().map_err(err)?));
                }
            }
        }
    }
    Ok(state)
}

/// Keep an unexpected tree recoverable. Never delete a replacement checkout.
pub(super) fn remove(dir: &Path, detached: &Path, rule: Policy, expected: Evidence) -> Result<()> {
    if !inspect(dir, detached, rule).is_ok_and(|actual| actual == expected) {
        return Err(format!(
            "Workspace changed during cleanup. Files retained at {}",
            detached.display()
        ));
    }
    fs::remove_dir_all(detached)
        .map_err(|e| format!("Incomplete cleanup at {}: {e}", detached.display()))
}
