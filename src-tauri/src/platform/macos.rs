use super::*;

pub fn service_running(dir: &Path) -> bool {
    let Some(label) = service_label(dir) else {
        return false;
    };
    command("launchctl")
        .args(["list", &label])
        .output()
        .is_ok_and(|r| r.status.success())
}
pub fn service_action(dir: &Path, action: &str) -> Result<()> {
    script(dir, "svc.sh", &[action], None).map(|_| ())
}
