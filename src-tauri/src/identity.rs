//! A folder can be reused. Confirmations belong to one installation and GitHub registration.
use super::*;

pub(crate) fn generation() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub(crate) fn identity(dir: &Path, runner: &Runner) -> Result<String> {
    let registration = if dir.join(".runner").try_exists().map_err(err)? {
        registration_id(dir, runner)?.to_string()
    } else {
        "partial".into()
    };
    Ok(format!("{}:{registration}", runner.generation))
}

pub(crate) fn verify(dir: &Path, expected: &str) -> Result<Runner> {
    let current = load(dir)?;
    if identity(dir, &current)? != expected {
        return Err("The runner changed. Review it again before continuing.".into());
    }
    Ok(current)
}

/// A failed registration can leave a partially configured installation behind.
#[cfg(test)]
pub(crate) fn owned(dir: &Path, owner: &str) -> Option<String> {
    let runner: Runner = read_json(&dir.join(META)).ok()?;
    (runner.generation == owner)
        .then(|| identity(dir, &runner).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_requires_ownership_and_registration_changes_invalidate_identity() {
        let dir = env::temp_dir().join(generation());
        fs::create_dir(&dir).unwrap();
        let runner = Runner {
            generation: generation(),
            repo: "org/project".into(),
            name: "one".into(),
            ..Default::default()
        };
        save(&dir, &runner).unwrap();
        assert_eq!(owned(&dir, &generation()), None);
        let partial = owned(&dir, &runner.generation).unwrap();
        let register = |id: u64| {
            write_json(
                &dir.join(".runner"),
                &serde_json::json!({
                    "agentId":id,"agentName":"one","gitHubUrl":"https://github.com/org/project"
                }),
            )
            .unwrap()
        };
        register(5);
        let first = identity(&dir, &runner).unwrap();
        assert_ne!(first, partial);
        register(6);
        assert_ne!(first, identity(&dir, &runner).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }
}
