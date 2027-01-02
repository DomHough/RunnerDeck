//! Read only structured step transitions. Never forward a script or raw log line.
use super::*;

#[derive(Default)]
pub(super) struct Timeline {
    path: Option<PathBuf>,
    offset: u64,
    pending: Option<String>,
    in_name: bool,
    named_steps: std::collections::HashSet<String>,
    events: Vec<(u64, Option<String>)>,
}

fn diagnostic(dir: &Path, started: u64) -> Option<PathBuf> {
    safe_location(dir).ok()?;
    let diag = dir.join("_diag");
    if !fs::symlink_metadata(&diag).ok()?.is_dir() {
        return None;
    }
    // Generate only plausible filenames, even when a runner has thousands of logs.
    for delta in [0, 1, -1, 2, 3, 4, 5] {
        let t = time::OffsetDateTime::from_unix_timestamp(started as i64 + delta).ok()?;
        let path = diag.join(format!(
            "Worker_{:04}{:02}{:02}-{:02}{:02}{:02}-utc.log",
            t.year(),
            t.month() as u8,
            t.day(),
            t.hour(),
            t.minute(),
            t.second()
        ));
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return Some(path);
        }
    }
    None
}

fn display_name(name: &str, named: bool) -> String {
    // Unnamed shell steps default to "Run <command>". Only keep action references.
    let action = name
        .strip_prefix("Run ")
        .or_else(|| name.strip_prefix("Post Run "))
        .or_else(|| name.strip_prefix("Pre Run "));
    if let Some(value) = action.filter(|_| !named) {
        if !value.contains('/')
            || !value.contains('@')
            || !value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_./@".contains(c))
        {
            return "Run script".into();
        }
    }
    let lower = name.to_ascii_lowercase();
    if name.is_empty()
        || name.len() > 160
        || name.chars().any(char::is_control)
        || [
            "${{",
            "***",
            "github_pat_",
            "ghp_",
            "ghs_",
            "bearer ",
            "://",
            "password=",
            "token=",
        ]
        .iter()
        .any(|s| lower.contains(s))
    {
        return "Unnamed step".into();
    }
    name.into()
}

impl Timeline {
    fn process(&mut self, line: &str) {
        // A literal workflow name such as "Run integration tests" is safe to
        // distinguish from the runner's generated "Run <shell command>" label.
        let token = line.trim();
        if token == "\"displayNameToken\": {" {
            self.in_name = true;
            return;
        }
        if self.in_name {
            if let Some(literal) = token.strip_prefix("\"lit\": ") {
                if literal.len() <= 640 {
                    if let Ok(name) = serde_json::from_str::<String>(literal.trim_end_matches(','))
                    {
                        self.named_steps.insert(name);
                    }
                }
                self.in_name = false;
            } else if token.starts_with('}') || token.starts_with('[') {
                self.in_name = false;
            }
        }
        if !line.contains(" INFO StepsRunner]") && !line.contains(" INFO JobRunner] Job result") {
            return;
        }
        let Some((stamp, msg)) = line.strip_prefix('[').and_then(|s| s.split_once("Z INFO "))
        else {
            return;
        };
        let Ok(t) = PrimitiveDateTime::parse(
            stamp,
            format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
        ) else {
            return;
        };
        let at = t.assume_utc().unix_timestamp() as u64 * 1000;
        if let Some(value) = msg.strip_prefix("StepsRunner] Processing step: DisplayName='") {
            self.pending = value
                .strip_suffix('\'')
                .map(|name| display_name(name, self.named_steps.contains(name)));
            self.events.push((at, None));
        } else if msg == "StepsRunner] Starting the step." {
            self.events.push((at, self.pending.take()));
        } else if msg.starts_with("StepsRunner] Step result:")
            || msg.starts_with("JobRunner] Job result after all job steps finish:")
        {
            self.pending = None;
            self.events.push((at, None));
        }
    }

    pub(super) fn refresh(&mut self, dir: &Path, started: u64) -> Option<()> {
        if self.path.is_none() {
            self.path = diagnostic(dir, started);
        }
        let path = self.path.as_ref()?;
        if !fs::symlink_metadata(path).ok()?.is_file() {
            return None;
        }
        let mut file = fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        if len == self.offset {
            return Some(());
        }
        if len < self.offset || len - self.offset > 4 * 1024 * 1024 {
            self.offset = len.saturating_sub(4 * 1024 * 1024);
            self.pending = None;
            self.events.clear();
        }
        file.seek(SeekFrom::Start(self.offset)).ok()?;
        let mut bytes = Vec::new();
        file.take(len - self.offset).read_to_end(&mut bytes).ok()?;
        if let Some(end) = bytes.iter().rposition(|b| *b == b'\n') {
            for line in String::from_utf8_lossy(&bytes[..=end]).lines() {
                self.process(line);
            }
            self.offset += end as u64 + 1;
        }
        Some(())
    }

    pub(super) fn at(&self, at: u64) -> Option<String> {
        let end = self.events.partition_point(|(t, _)| *t <= at);
        self.events[..end].last()?.1.clone()
    }
}

pub(super) fn annotate(sample: &mut Sample, timelines: &mut HashMap<(u32, u64), Timeline>) {
    timelines.retain(|key, _| sample.workers.iter().any(|w| *key == (w.pid, w.started)));
    for w in &mut sample.workers {
        let Some(dir) = w
            .exe
            .as_deref()
            .and_then(Path::parent)
            .and_then(Path::parent)
        else {
            continue;
        };
        let timeline = timelines.entry((w.pid, w.started)).or_default();
        if timeline.refresh(dir, w.started).is_some() {
            w.step = timeline.at(sample.at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skipped_steps_and_boundaries() {
        let mut t = Timeline::default();
        t.process(r#""displayNameToken": {"#);
        t.process(r#""lit": "Run tests""#);
        t.process(
            "[1970-01-01 00:00:00Z INFO StepsRunner] Processing step: DisplayName='Run tests'",
        );
        t.process("[1970-01-01 00:00:00Z INFO StepsRunner] Starting the step.");
        assert_eq!(t.at(100).as_deref(), Some("Run tests"));
        for (second, msg) in [
            (1, "Processing step: DisplayName='Skipped'"),
            (2, "Processing step: DisplayName='Compile'"),
            (3, "Starting the step."),
            (7, "Step result: Succeeded"),
            (7, "Processing step: DisplayName='Run echo secret'"),
            (7, "Starting the step."),
            (9, "Step result: Failed"),
        ] {
            t.process(&format!(
                "[1970-01-01 00:00:0{second}Z INFO StepsRunner] {msg}"
            ));
        }
        assert_eq!(t.at(2500), None);
        assert_eq!(t.at(6999).as_deref(), Some("Compile"));
        assert_eq!(t.at(7000).as_deref(), Some("Run script"));
        assert_eq!(t.at(9000), None);
        assert_eq!(
            display_name("Run actions/checkout@v5", false),
            "Run actions/checkout@v5"
        );
    }
}
