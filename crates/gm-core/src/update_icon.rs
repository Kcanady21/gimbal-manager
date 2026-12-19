// SPDX-License-Identifier: GPL-3.0-or-later
//! M38: the update icon in the bar's tray (gimbal-manager-prompts/
//! M38-update-indicator.md). What it says, when it asks for attention and
//! how long "Remind me tomorrow" hides it. The icon and the Saturday notice
//! read the same [`Waiting`], so they never disagree.

use crate::sysupdate::{self as su, Prepared};

/// Everything waiting, as the icon and the Saturday notice both count it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Waiting {
    /// A newer Gimbal OS's commit.
    pub newer: Option<String>,
    /// Installed apps with an update waiting.
    pub apps: usize,
    /// Devices with a firmware update.
    pub firmware: usize,
    /// The nightly prepare stopped for space for `newer`, and it's still
    /// short (M37).
    pub needs_space: bool,
    /// What Gimbal OS's line says, when there's a newer one.
    pub os: Option<OsLine>,
}

/// Gimbal OS's state, in one line under the tooltip's title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OsLine {
    /// Prepared overnight: installing takes about a minute.
    Prepared,
    /// Not prepared yet: it downloads and builds when it's installed.
    NotPrepared,
    /// The prepare's own message: space (M37), the kernel guard, a skip
    /// (U3) or builds that failed.
    Message { text: String, attention: bool },
}

impl OsLine {
    /// What the newer Gimbal OS's prepare says. `record` is the prepare's
    /// record when it's for `newer`; `space` the M37 message while it's
    /// still short; `kernel` the guard's message.
    pub fn from_record(
        record: Option<&Prepared>,
        space: Option<String>,
        kernel: Option<String>,
    ) -> OsLine {
        if let Some(text) = space {
            return OsLine::Message {
                text,
                attention: true,
            };
        }
        if let Some(text) = kernel {
            return OsLine::Message {
                text,
                attention: true,
            };
        }
        match record {
            Some(p) if p.ok => OsLine::Prepared,
            Some(p) if p.skipped.is_some() => OsLine::Message {
                text: su::skipped_message(p.skipped.unwrap_or(su::Skipped::Other)),
                attention: false,
            },
            Some(p) if !p.failed.is_empty() && !p.message.is_empty() => OsLine::Message {
                text: p.message.clone(),
                attention: true,
            },
            _ => OsLine::NotPrepared,
        }
    }

    pub fn words(&self) -> &str {
        match self {
            OsLine::Prepared => "Gimbal OS: ready to install (about a minute).",
            OsLine::NotPrepared => "Gimbal OS: downloads and builds when you install it.",
            OsLine::Message { text, .. } => text,
        }
    }
}

impl Waiting {
    /// "Updates are ready: Gimbal OS and 2 apps.", or nothing waiting.
    pub fn title(&self) -> Option<String> {
        su::ready_text(self.newer.is_some(), self.apps, self.firmware)
    }

    /// The tooltip's second line: Gimbal OS's state, when it's waiting.
    pub fn body(&self) -> Option<&str> {
        self.newer.as_ref()?;
        self.os.as_ref().map(OsLine::words)
    }

    /// The icon asks for attention: Gimbal OS needs space or failed to
    /// prepare.
    pub fn attention(&self) -> bool {
        self.newer.is_some()
            && (self.needs_space
                || matches!(
                    self.os,
                    Some(OsLine::Message {
                        attention: true,
                        ..
                    })
                ))
    }
}

/// "Remind me tomorrow": hidden until 06:00 the next morning, in local time
/// (`utc_offset` seconds east of UTC). Before 03:00 that's the same day's
/// 06:00: it's still the night before, to a person.
pub fn remind_until(now: i64, utc_offset: i64) -> i64 {
    const DAY: i64 = 24 * 3600;
    let local = now + utc_offset;
    let midnight = local.div_euclid(DAY) * DAY;
    let since = local - midnight;
    let day = if since < 3 * 3600 {
        midnight
    } else {
        midnight + DAY
    };
    day + 6 * 3600 - utc_offset
}

/// Still hidden by "Remind me tomorrow".
pub fn hidden(now: i64, until: Option<i64>) -> bool {
    until.is_some_and(|u| now < u)
}

/// The file under `~/.config/gimbal-manager/` that turns the icon off
/// (U6). Its user service doesn't start while it's there.
pub const OFF_FILE: &str = "update-icon-off";

/// The file under `~/.cache/gimbal-manager/` with "Remind me tomorrow"'s
/// time.
pub const HIDDEN_FILE: &str = "update-icon-hidden-until";

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: &str = "bbbbbbb2222222222222222222222222222222222";

    #[test]
    fn the_icon_and_the_notice_say_the_same() {
        let nothing = Waiting::default();
        assert_eq!(nothing.title(), None);
        assert_eq!(nothing.body(), None);
        let w = Waiting {
            newer: Some(NEW.into()),
            apps: 2,
            os: Some(OsLine::NotPrepared),
            ..Default::default()
        };
        assert_eq!(
            w.title().as_deref(),
            Some("Updates are ready: Gimbal OS and 2 apps.")
        );
        assert_eq!(
            w.title(),
            su::ready_text(true, 2, 0),
            "the Saturday notice's words"
        );
        assert_eq!(
            w.body(),
            Some("Gimbal OS: downloads and builds when you install it.")
        );
        assert!(!w.attention());
        // Apps alone: no Gimbal OS line.
        let apps = Waiting {
            apps: 1,
            firmware: 1,
            ..Default::default()
        };
        assert_eq!(
            apps.title().as_deref(),
            Some("Updates are ready: 1 app and firmware for 1 device.")
        );
        assert_eq!(apps.body(), None);
    }

    #[test]
    fn gimbal_os_line_from_the_prepare() {
        let ok = Prepared {
            rev: NEW.into(),
            ok: true,
            ..Default::default()
        };
        assert_eq!(OsLine::from_record(Some(&ok), None, None), OsLine::Prepared);
        assert_eq!(
            OsLine::Prepared.words(),
            "Gimbal OS: ready to install (about a minute)."
        );
        assert_eq!(OsLine::from_record(None, None, None), OsLine::NotPrepared);
        let battery = Prepared {
            rev: NEW.into(),
            skipped: Some(su::Skipped::Battery),
            ..Default::default()
        };
        let line = OsLine::from_record(Some(&battery), None, None);
        assert_eq!(
            line.words(),
            "Not prepared last night: the computer was on battery. It tries again tonight, or install it now."
        );
        let w = Waiting {
            newer: Some(NEW.into()),
            os: Some(line),
            ..Default::default()
        };
        assert!(!w.attention(), "a skip isn't a problem");
        let space = OsLine::from_record(
            Some(&battery),
            Some("Not enough free space to get the next Gimbal OS ready.".into()),
            None,
        );
        let w = Waiting {
            newer: Some(NEW.into()),
            needs_space: true,
            os: Some(space),
            ..Default::default()
        };
        assert!(w.attention());
        assert_eq!(
            w.body(),
            Some("Not enough free space to get the next Gimbal OS ready.")
        );
        let failed = Prepared {
            rev: NEW.into(),
            failed: vec!["zoom-7.2.5".into()],
            message: "These didn't build with the next Gimbal OS: zoom-7.2.5.".into(),
            ..Default::default()
        };
        let w = Waiting {
            newer: Some(NEW.into()),
            os: Some(OsLine::from_record(Some(&failed), None, None)),
            ..Default::default()
        };
        assert!(w.attention());
        let kernel = OsLine::from_record(None, None, Some("This update needs Linux 7.3.7".into()));
        assert!(matches!(
            kernel,
            OsLine::Message {
                attention: true,
                ..
            }
        ));
    }

    #[test]
    fn remind_me_tomorrow_is_six_the_next_morning() {
        // Fri Dec 18 2026 21:30 UTC.
        let fri_2130 = 1_797_629_400;
        assert_eq!(remind_until(fri_2130, 0), 1_797_660_000, "Sat 06:00");
        // Same moment in New York (UTC-5): 16:30 local → Sat 06:00 local.
        assert_eq!(remind_until(fri_2130, -5 * 3600), 1_797_660_000 + 5 * 3600);
        // 01:00 is still the night before: 06:00 the same day.
        let sat_0100 = 1_797_642_000;
        assert_eq!(remind_until(sat_0100, 0), 1_797_660_000);
        // 03:00 is the morning: the next day's.
        let sat_0300 = 1_797_649_200;
        assert_eq!(remind_until(sat_0300, 0), 1_797_660_000 + 24 * 3600);
        assert!(hidden(fri_2130, Some(1_797_660_000)));
        assert!(!hidden(1_797_660_000, Some(1_797_660_000)));
        assert!(!hidden(fri_2130, None));
    }
}
