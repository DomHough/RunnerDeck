//! Job activity read from the runner's own log lines.
use super::activity::Link;
use serde::{Deserialize, Serialize};

const KEEP: usize = 100;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, Hash)]
pub struct Finished {
    pub at: String,
    pub name: String,
    pub result: String,
    #[serde(default)]
    pub started: Option<String>,
    #[serde(default)]
    pub link: Option<Link>,
}
impl Finished {
    /// Tells jobs of one runner apart. A job keeps it when it finishes.
    pub fn key(&self) -> &str {
        self.started.as_deref().unwrap_or(&self.at)
    }
}
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct History {
    pub current: Option<String>,
    #[serde(default)]
    pub started: Option<String>,
    #[serde(default)]
    pub link: Option<Link>,
    pub recent: Vec<Finished>,
}
#[derive(Debug, PartialEq)]
pub enum Event {
    Listening,
    Started(String),
    Finished { name: String, result: String },
}

/// Listener diagnostics (`_diag/Runner_*.log`) wrap the same activity in trace lines.
/// They are the source on Windows and Linux, the listener's console output is on macOS.
pub fn parse(line: &str, diagnostics: bool) -> Option<(String, Event)> {
    let line = line.trim_end();
    // Most log lines are diagnostics. Allocate a timestamp only for an event.
    let at = line
        .trim_start_matches(['[', '\u{feff}'])
        .get(..20)
        .unwrap_or_default();
    if !at.is_ascii() || !at.ends_with('Z') || !at.starts_with(|c: char| c.is_ascii_digit()) {
        // Lines without a timestamp are still counted when they report a result.
        return finished(line, diagnostics).map(|event| (String::new(), event));
    }
    if let Some(event) = finished(line, diagnostics) {
        return Some((at.to_owned(), event));
    }
    if diagnostics && !line.contains("] WRITE LINE: ") {
        return None;
    }
    if line.ends_with("Z: Listening for Jobs") {
        return Some((at.to_owned(), Event::Listening));
    }
    let (_, name) = line.split_once("Z: Running job: ")?;
    Some((at.to_owned(), Event::Started(name.trim().to_owned())))
}
fn finished(line: &str, diagnostics: bool) -> Option<Event> {
    let (name, result) = if diagnostics {
        let (_, rest) = line.split_once("finish job request for job ")?;
        // Diagnostics identify the job by GUID. The name comes from the line that started it.
        (String::new(), rest.rsplit_once(" with result: ")?.1)
    } else {
        let (_, rest) = line.split_once(": Job ")?;
        let (name, result) = rest.rsplit_once(" completed with result: ")?;
        (name.to_owned(), result)
    };
    Some(Event::Finished {
        name,
        result: result.trim().to_owned(),
    })
}

/// Count every completion, but avoid retaining the entire backlog just to
/// rebuild the last KEEP jobs. Files can arrive out of chronological order.
#[derive(Default)]
pub struct Events {
    pending: Vec<(String, Event)>,
    finishes: usize,
}
impl Events {
    pub fn read(&mut self, text: &str, diagnostic: bool) -> u64 {
        let mut count = 0;
        for (at, event) in text.lines().filter_map(|line| parse(line, diagnostic)) {
            if matches!(event, Event::Finished { .. }) {
                self.finishes += 1;
                count += 1;
            }
            self.pending.push((at, event));
            if self.finishes == KEEP * 2 {
                self.pending.sort_by(|a, b| a.0.cmp(&b.0));
                // Keep one preceding finish to reset the current job and its
                // link. Earlier events can no longer affect a retained job.
                let (boundary, _) = self
                    .pending
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, (_, e))| matches!(e, Event::Finished { .. }))
                    .nth(KEEP)
                    .unwrap();
                self.pending.drain(..boundary);
                self.finishes = KEEP + 1;
            }
        }
        count
    }

    pub fn apply_to(self, history: &mut History) {
        history.apply(self.pending);
    }
}

impl History {
    pub fn clear_current(&mut self) {
        self.current = None;
        self.started = None;
        self.link = None;
    }
    /// Notes where a job is on GitHub, whether it is still running or finished meanwhile.
    pub fn set_link(&mut self, key: &str, link: Link) {
        if self.started.as_deref() == Some(key) {
            self.link = Some(link);
        } else if let Some(job) = self.recent.iter_mut().rev().find(|job| job.key() == key) {
            job.link = Some(link);
        }
    }
    /// Events can come from several files, so they are put in time order first.
    pub fn apply(&mut self, mut events: Vec<(String, Event)>) {
        events.sort_by(|a, b| a.0.cmp(&b.0));
        for (at, event) in events {
            match event {
                Event::Listening => self.clear_current(),
                Event::Started(name) => {
                    self.clear_current();
                    self.current = Some(name);
                    self.started = Some(at);
                }
                Event::Finished { name, result } => {
                    let started = self.current.take();
                    let name = if name.is_empty() {
                        started.unwrap_or_default()
                    } else {
                        name
                    };
                    self.recent.push(Finished {
                        at,
                        name,
                        result,
                        started: self.started.take(),
                        link: self.link.take(),
                    });
                }
            }
        }
        let extra = self.recent.len().saturating_sub(KEEP);
        self.recent.drain(..extra);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_console_output() {
        let mut history = History::default();
        let read =
            |text: &str| -> Vec<_> { text.lines().filter_map(|l| parse(l, false)).collect() };
        history.apply(read(
            "√ Connected to GitHub\n2026-12-29 07:58:12Z: Listening for Jobs\n2026-12-29 08:04:31Z: Running job: build / ios (16)\n",
        ));
        assert_eq!(history.current.as_deref(), Some("build / ios (16)"));
        history.apply(read(
            "2026-12-29 08:16:02Z: Job build / ios (16) completed with result: Failed\n2026-12-29 08:16:02Z: Running job: next\n",
        ));
        assert_eq!(history.current.as_deref(), Some("next"));
        assert_eq!(history.recent[0].name, "build / ios (16)");
        assert_eq!(history.recent[0].result, "Failed");
        // A restarted listener is not still running the job it was killed in.
        history.apply(read("2026-12-29 09:00:00Z: Listening for Jobs\n"));
        assert_eq!(history.current, None);
        assert_eq!(history.recent.len(), 1);
    }

    #[test]
    fn follows_listener_diagnostics() {
        let mut history = History::default();
        let text = "[2026-12-29 08:04:31Z INFO Terminal] WRITE LINE: 2026-12-29 08:04:31Z: Running job: build\n\
            [2026-12-29 08:05:31Z INFO JobDispatcher] finish job request for job 0f-1 with result: Succeeded\n\
            [2026-12-29 08:05:31Z INFO Terminal] WRITE LINE: 2026-12-29 08:05:31Z: Job build completed with result: Succeeded\n";
        history.apply(text.lines().filter_map(|l| parse(l, true)).collect());
        assert_eq!(history.current, None);
        assert_eq!(
            history.recent,
            [Finished {
                at: "2026-12-29 08:05:31Z".into(),
                name: "build".into(),
                result: "Succeeded".into(),
                started: Some("2026-12-29 08:04:31Z".into()),
                link: None,
            }]
        );
    }

    #[test]
    fn a_link_stays_with_its_job() {
        let link = |id: u32| Link {
            url: format!("https://github.com/o/r/actions/runs/1/job/{id}"),
            workflow: "CI".into(),
            branch: "main".into(),
            queued: None,
        };
        let mut history = History::default();
        let read = |history: &mut History, line: &str| {
            history.apply(parse(line, false).into_iter().collect())
        };
        read(&mut history, "2026-12-29 08:00:00Z: Running job: a");
        history.set_link("2026-12-29 08:00:00Z", link(1));
        read(
            &mut history,
            "2026-12-29 08:01:00Z: Job a completed with result: Succeeded",
        );
        read(&mut history, "2026-12-29 08:02:00Z: Running job: b");
        assert_eq!(history.link, None);
        read(
            &mut history,
            "2026-12-29 08:03:00Z: Job b completed with result: Failed",
        );
        // GitHub answered only after the job had finished.
        history.set_link("2026-12-29 08:02:00Z", link(2));
        let links: Vec<_> = history.recent.iter().map(|job| job.link.clone()).collect();
        assert_eq!(links, [Some(link(1)), Some(link(2))]);
    }

    #[test]
    fn large_out_of_order_backlog_matches_a_full_stable_sort() {
        let mut compact = Events::default();
        let mut all = Vec::new();
        let mut count = 0;
        // Read newer files first, with overlapping timestamps and same-second
        // starts and finishes. A final start must still belong to the next job.
        for part in (0..8).rev() {
            let mut text = String::new();
            for i in 0..300 {
                let minute = (part * 120 + i) / 2;
                let at = format!("2026-12-29 {:02}:{:02}:00Z", minute / 60, minute % 60);
                text.push_str(&format!("{at}: Running job: job-{part}-{i}\n"));
                text.push_str(&format!(
                    "{at}: Job job-{part}-{i} completed with result: Succeeded\n"
                ));
            }
            if part == 7 {
                text.push_str("2026-12-29 23:15:35Z: Running job: still running\n");
            }
            all.extend(text.lines().filter_map(|line| parse(line, false)));
            count += compact.read(&text, false);
            assert!(compact.pending.len() <= 4 * KEEP);
        }
        let mut expected = History {
            link: Some(Link {
                url: "https://github.com/a/b/actions/runs/1/job/1".into(),
                workflow: "old".into(),
                branch: "main".into(),
                queued: None,
            }),
            ..Default::default()
        };
        let mut actual = expected.clone();
        expected.apply(all);
        compact.apply_to(&mut actual);
        assert_eq!(count, 2400);
        assert_eq!(actual, expected);
        assert_eq!(actual.current.as_deref(), Some("still running"));
        assert_eq!(actual.recent.len(), KEEP);
        assert!(actual
            .recent
            .iter()
            .all(|job| job.link.is_none() && job.started.is_some()));
    }

    #[test]
    fn orders_files_and_keeps_the_latest() {
        let mut history = History::default();
        let done = |minute: u32| {
            let line = format!(
                "2026-12-29 {:02}:{:02}:00Z: Job j{minute} completed with result: Succeeded",
                minute / 60,
                minute % 60
            );
            parse(&line, false).unwrap()
        };
        history.apply((0..110).rev().map(done).collect());
        assert_eq!(history.recent.len(), KEEP);
        assert_eq!(history.recent[0].name, "j10");
        assert_eq!(history.recent[KEEP - 1].name, "j109");
    }
}
