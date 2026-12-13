// SPDX-License-Identifier: GPL-3.0-or-later
//! Project Maya's updates (gimbal-nix-prompts/HANDOFF-20): Maya follows
//! its developer's latest published release. `gimbal-maya status --json`
//! says what's installed and what's latest; `gimbal-maya update` brings it
//! there (a running Maya updates itself after the answer it's writing);
//! `update --if-idle` is the weekly window's, and exits 4 when Maya is
//! answering. This is what the Library and the weekly run say and decide.
//! No I/O.

use serde::{Deserialize, Serialize};

/// `gimbal-maya update --if-idle`'s exit code when Maya was answering and
/// was left alone.
pub const SKIPPED: i32 = 4;

/// The Library's name for it.
pub const NAME: &str = "Project Maya";

/// `gimbal-maya status --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// The release in the clone (`v1.2.11`), or none before setup.
    #[serde(default)]
    pub installed: Option<String>,
    /// The latest published release, when GitHub answered.
    #[serde(default)]
    pub latest: Option<String>,
    #[serde(default)]
    pub newer: bool,
    #[serde(default)]
    pub running: bool,
    /// Why the latest couldn't be found, in plain words.
    #[serde(default)]
    pub error: Option<String>,
    /// The newer release's first sentence.
    #[serde(default)]
    pub summary: Option<String>,
}

impl Status {
    pub fn parse(json: &str) -> Result<Status, String> {
        serde_json::from_str(json.trim())
            .map_err(|e| format!("gimbal-maya's status couldn't be read: {e}"))
    }

    /// The update waiting, if any: (installed, latest), both as tags.
    pub fn waiting(&self) -> Option<(&str, &str)> {
        match (&self.installed, &self.latest) {
            (Some(i), Some(l)) if self.newer && self.error.is_none() => Some((i, l)),
            _ => None,
        }
    }
}

/// `v1.2.14` -> `1.2.14`.
pub fn plain(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// The Library row's line under "Project Maya" while an update waits.
pub fn row_subtitle(s: &Status) -> Option<String> {
    let (from, to) = s.waiting()?;
    let mut parts = vec![format!("{} → {}", plain(from), plain(to))];
    if let Some(summary) = s.summary.as_deref().filter(|t| !t.trim().is_empty()) {
        parts.push(summary.trim().to_string());
    }
    parts.push(when_line(s.running).to_string());
    Some(parts.join(" · "))
}

/// What happens when it's pressed, by whether Maya is running.
pub fn when_line(running: bool) -> &'static str {
    if running {
        "Maya updates after the answer it's writing, then starts again; rebuilding its engine can take a few minutes"
    } else {
        "The first start after the update rebuilds Maya's engine, which can take a few minutes"
    }
}

/// What a finished update says.
pub fn done_text(to: &str, running: bool) -> String {
    if running {
        format!(
            "{NAME} is updated to version {} and answering again.",
            plain(to)
        )
    } else {
        format!(
            "{NAME} is updated to version {}. Its engine is rebuilt the next time it starts, which can take a few minutes.",
            plain(to)
        )
    }
}

/// The weekly notification's line after an automatic update.
pub fn updated_line(to: &str) -> String {
    format!(
        "{NAME} is updated to {}. Its engine is rebuilt the next time it starts.",
        plain(to)
    )
}

/// What `update --if-idle` (or `update`) ended as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ran {
    /// Updated, or already the latest.
    Done,
    /// Maya was answering: try again later.
    Skipped,
    Failed,
}

pub fn ran(exit_code: i32) -> Ran {
    match exit_code {
        0 => Ran::Done,
        SKIPPED => Ran::Skipped,
        _ => Ran::Failed,
    }
}

/// The weekly run's record (its cache): the last status, the week Maya was
/// left waiting because it was answering, and an automatic update the
/// notification hasn't told about yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    pub status: Option<Status>,
    /// The week (its Saturday 01:00, Unix seconds) whose run found Maya
    /// answering; the hourly runs retry Maya alone in that week.
    #[serde(default)]
    pub waiting_week: Option<u64>,
    /// The release the window installed, until the notification says so.
    #[serde(default)]
    pub updated_to: Option<String>,
}

impl Record {
    pub fn parse(json: &str) -> Record {
        serde_json::from_str(json).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    /// Whether this hour's run retries Maya alone: it was answering during
    /// this week's run and the week hasn't ended (a new week's run asks
    /// again anyway). The caller checks the window's conditions.
    pub fn retry_due(&self, week_start: u64) -> bool {
        self.waiting_week == Some(week_start)
    }

    /// An update is waiting by the last status.
    pub fn newer(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.waiting().is_some())
    }
}

/// Whether this hour's run retries Maya alone: Maya was answering during
/// this week's run, and the window's conditions hold now (on AC power, not
/// metered, 2 GB free, the night window or 15 idle minutes), as for the
/// weekly run itself, which already ran.
pub fn retry_go(record: &Record, m: &crate::deb_update::Moment) -> bool {
    record.retry_due(m.week_start)
        && crate::deb_update::weekly_go(&crate::deb_update::Moment { last_run: 0, ..*m }).is_ok()
}

/// The weekly notification's text: `ready` is the usual "Updates are
/// ready: …" (None when nothing waits); `updated_to`, a release the window
/// installed. One notification: Maya's line joins the body, or is the
/// summary when nothing else waits. Returns (summary, extra body line).
pub fn notification(ready: Option<String>, updated_to: Option<&str>) -> Option<(String, String)> {
    let line = updated_to.map(updated_line);
    match (ready, line) {
        (Some(r), Some(l)) => Some((r, l)),
        (Some(r), None) => Some((r, String::new())),
        (None, Some(l)) => Some((l, String::new())),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEWER: &str = r#"{"installed": "v1.2.11", "latest": "v1.2.14", "newer": true,
        "running": false, "error": null, "summary": "Faster starts for everyone."}"#;
    const UP_TO_DATE: &str = r#"{"installed": "v1.2.14", "latest": "v1.2.14", "newer": false,
        "running": false, "error": null, "summary": null}"#;
    const ERROR: &str = r#"{"installed": "v1.2.11", "latest": null, "newer": false,
        "running": false, "error": "GitHub couldn't be reached (timeout)", "summary": null}"#;
    const RUNNING: &str = r#"{"installed": "v1.2.11", "latest": "v1.2.14", "newer": true,
        "running": true, "error": null, "summary": null}"#;

    #[test]
    fn a_newer_release_is_an_update_with_its_summary() {
        let s = Status::parse(NEWER).unwrap();
        assert_eq!(s.waiting(), Some(("v1.2.11", "v1.2.14")));
        assert_eq!(
            row_subtitle(&s).unwrap(),
            "1.2.11 → 1.2.14 · Faster starts for everyone. · The first start after the update rebuilds Maya's engine, which can take a few minutes"
        );
    }

    #[test]
    fn up_to_date_or_unknown_is_no_update() {
        for json in [UP_TO_DATE, ERROR] {
            let s = Status::parse(json).unwrap();
            assert_eq!(s.waiting(), None, "{json}");
            assert_eq!(row_subtitle(&s), None);
        }
        assert!(Status::parse("gimbal-maya: no").is_err());
    }

    #[test]
    fn a_running_maya_says_it_updates_after_its_answer() {
        let s = Status::parse(RUNNING).unwrap();
        assert_eq!(
            row_subtitle(&s).unwrap(),
            "1.2.11 → 1.2.14 · Maya updates after the answer it's writing, then starts again; rebuilding its engine can take a few minutes"
        );
        assert_eq!(
            done_text("v1.2.14", true),
            "Project Maya is updated to version 1.2.14 and answering again."
        );
        assert!(done_text("v1.2.14", false).contains("can take a few minutes"));
    }

    #[test]
    fn exit_codes() {
        assert_eq!(ran(0), Ran::Done);
        assert_eq!(ran(4), Ran::Skipped);
        assert_eq!(ran(1), Ran::Failed);
    }

    #[test]
    fn the_hourly_runs_retry_only_in_the_week_maya_was_busy() {
        let r = Record {
            waiting_week: Some(100),
            ..Default::default()
        };
        assert!(r.retry_due(100));
        assert!(!r.retry_due(100 + 7 * 86400));
        assert!(!Record::default().retry_due(100));
        let back = Record::parse(&r.to_json());
        assert_eq!(back, r);
        assert_eq!(Record::parse("not json"), Record::default());
    }

    #[test]
    fn the_retry_waits_for_the_windows_conditions() {
        use crate::deb_update::{Moment, WEEK};
        let quiet = Moment {
            now: 10 * WEEK,
            last_run: 10 * WEEK - 3600,
            week_start: 10 * WEEK - 7200,
            hour: 3,
            on_ac: true,
            metered: false,
            free_bytes: 5_000_000_000,
            idle_seconds: None,
        };
        let busy_this_week = Record {
            waiting_week: Some(quiet.week_start),
            ..Default::default()
        };
        assert!(retry_go(&busy_this_week, &quiet));
        assert!(!retry_go(&Record::default(), &quiet), "nothing waits");
        let battery = Moment {
            on_ac: false,
            ..quiet
        };
        assert!(!retry_go(&busy_this_week, &battery));
        let in_use = Moment {
            hour: 14,
            idle_seconds: Some(60),
            ..quiet
        };
        assert!(!retry_go(&busy_this_week, &in_use));
        let next_week = Moment {
            week_start: quiet.week_start + WEEK,
            ..quiet
        };
        assert!(!retry_go(&busy_this_week, &next_week));
    }

    #[test]
    fn one_notification_says_maya_was_updated() {
        assert_eq!(
            notification(Some("Updates are ready: 1 app.".into()), Some("v1.2.14")),
            Some((
                "Updates are ready: 1 app.".into(),
                "Project Maya is updated to 1.2.14. Its engine is rebuilt the next time it starts."
                    .into()
            ))
        );
        assert_eq!(
            notification(None, Some("v1.2.14")).unwrap().0,
            "Project Maya is updated to 1.2.14. Its engine is rebuilt the next time it starts."
        );
        assert_eq!(notification(None, None), None);
    }
}
