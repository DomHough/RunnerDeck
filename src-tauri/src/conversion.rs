//! Windows changes service mode by replacing the registration. Keep the old
//! label set through both the conversion and any recovery attempt.
use super::*;

pub(crate) fn convert(
    labels: Result<String>,
    enable: bool,
    mut replace: impl FnMut(&str, bool) -> Result<()>,
) -> Result<()> {
    let labels = labels?;
    if let Err(error) = replace(&labels, enable) {
        let recovery = match replace(&labels, !enable) {
            Ok(()) => "restored".to_owned(),
            Err(e) => format!("failed ({e})"),
        };
        return Err(format!(
            "Could not change runner mode: {error}. Previous mode recovery: {recovery}"
        ));
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn switch(
    dir: &Path,
    runner: &mut Runner,
    enable: bool,
    was_running: bool,
) -> Result<()> {
    let expected = identity(dir, runner)?;
    let labels = runner.labels.clone();
    verify(dir, &expected)?;
    stop(dir, runner)?;
    verify(dir, &expected)?;
    unregister_runner(dir, runner)?;
    convert(Ok(labels), enable, |labels, mode| {
        // A partially successful config may already have created a registration.
        if load(dir)?.generation != runner.generation {
            return Err("Installation changed".into());
        }
        if dir.join(".runner").exists() {
            // Do not tear down a replacement whose state we cannot verify.
            let current = preflight::remote(dir, runner)?;
            if current["busy"].as_bool() != Some(false) {
                return Err("Cannot recover while the new registration may be busy".into());
            }
            stop(dir, runner)?;
            unregister_runner(dir, runner)?;
        }
        configure_runner(dir, runner, mode)?;
        let actual = custom_labels(&preflight::remote(dir, runner)?)?;
        if label_set(&actual) != label_set(labels) || dir.join(".service").is_file() != mode {
            return Err("The new registration has different labels or service mode".into());
        }
        if was_running {
            start(dir, runner)?
        } else if service_running(dir) {
            platform::service_action(dir, "stop")?
        }
        if (service_running(dir) || foreground_running(dir, runner)) != was_running {
            return Err("Runner did not resume its previous running state".into());
        }
        Ok(())
    })
}

fn label_set(labels: &str) -> BTreeSet<String> {
    labels
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_labels_abort_before_any_mutation() {
        assert!(convert(Err("offline".into()), true, |_, _| panic!(
            "unexpected change"
        ))
        .is_err());
    }
    #[test]
    fn recovery_reuses_live_labels_and_reports_restart_failure() {
        let mut attempts = Vec::new();
        let failure = convert(Ok("new, external".into()), true, |labels, mode| {
            assert_eq!(label_set(labels), label_set("EXTERNAL,new"));
            attempts.push(mode);
            Err(if mode {
                "configuration failed"
            } else {
                "restart failed"
            }
            .into())
        })
        .unwrap_err();
        assert_eq!(attempts, [true, false]);
        assert!(failure.contains("restart failed"));
    }
}
