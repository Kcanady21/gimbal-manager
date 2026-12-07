// SPDX-License-Identifier: GPL-3.0-or-later
//! `computer.json` (gimbal-manager-prompts/M12-time-and-language.md, LT2):
//! what Settings → Time & language changes through gimbald, beside
//! `configuration.nix`, read by gimbal-nix's `computer.nix` over the
//! installer's lines (mkOverride 90):
//! - whether the time zone is set automatically (automatic-timezoned);
//! - the language (`LANG`) and the formats (`LC_TIME`, `LC_NUMERIC`,
//!   `LC_MONETARY`, `LC_PAPER`, `LC_MEASUREMENT`, …);
//! - the computer's name (`networking.hostName`).
//!
//! Each is optional: unset keeps what the installer wrote. The time zone
//! itself isn't here: timedated keeps it (LT2). No D-Bus, no GTK.

use serde::{Deserialize, Serialize};

use crate::locales;

pub const FILE_NAME: &str = "computer.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ComputerFile {
    pub version: u32,
    #[serde(
        rename = "automatic-time-zone",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub automatic_time_zone: Option<bool>,
    /// `de_DE.UTF-8`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// `en_GB.UTF-8`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formats: Option<String>,
    /// `kyles-laptop`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ComputerFile {
    pub const VERSION: u32 = 1;

    pub fn parse(text: &str) -> Result<ComputerFile, String> {
        let f: ComputerFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if f.version != Self::VERSION {
            return Err(format!("version {} isn't one Gimbal knows", f.version));
        }
        f.check()?;
        Ok(f)
    }

    pub fn to_json(&self) -> String {
        let mut f = self.clone();
        f.version = Self::VERSION;
        serde_json::to_string_pretty(&f).unwrap_or_default() + "\n"
    }

    /// The rules gimbal-nix relies on.
    pub fn check(&self) -> Result<(), String> {
        for (what, l) in [("language", &self.language), ("formats", &self.formats)] {
            if let Some(l) = l
                && !locales::id_ok(l)
            {
                return Err(format!("“{l}” isn't a {what} Gimbal can set."));
            }
        }
        if let Some(n) = &self.name {
            name_ok(n)?;
        }
        Ok(())
    }

    /// What changed, in words; `describe` names a locale ("German
    /// (Germany)").
    pub fn changes(
        old: &ComputerFile,
        new: &ComputerFile,
        describe: &mut dyn FnMut(&str) -> String,
    ) -> Vec<String> {
        let mut out = Vec::new();
        if old.automatic_time_zone != new.automatic_time_zone
            && let Some(a) = new.automatic_time_zone
        {
            out.push(if a {
                "Time zone set automatically".to_string()
            } else {
                "Time zone picked by hand".to_string()
            });
        }
        if old.language != new.language
            && let Some(l) = &new.language
        {
            out.push(format!("Language: {}", describe(l)));
        }
        if old.formats != new.formats
            && let Some(l) = &new.formats
        {
            out.push(format!("Formats: {}", describe(l)));
        }
        if old.name != new.name
            && let Some(n) = &new.name
        {
            out.push(format!("This computer's name: {n}"));
        }
        out
    }

    /// Whether the change only shows after logging in again.
    pub fn needs_login(old: &ComputerFile, new: &ComputerFile) -> bool {
        old.language != new.language || old.formats != new.formats
    }
}

/// What timedated and systemd say about the clock, for the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TimeState {
    /// "Europe/Paris".
    pub zone: String,
    /// Set from the internet (timesyncd).
    pub ntp: bool,
    pub synced: bool,
    /// automatic-timezoned is enabled.
    pub automatic: bool,
}

impl TimeState {
    /// The clock row's words (LT1, LT4).
    pub fn clock_words(&self) -> &'static str {
        match (self.ntp, self.synced) {
            (true, true) => "Set from the internet",
            (true, false) => "Set from the internet · not synced yet",
            (false, _) => "Not set from the internet",
        }
    }
}

/// `networking.hostName`'s rules (LT8): 1–63 lowercase letters, digits and
/// hyphens, not starting or ending with a hyphen.
pub fn name_ok(n: &str) -> Result<(), String> {
    if n.is_empty() {
        return Err("The name can't be empty.".into());
    }
    if n.len() > 63 {
        return Err("The name can be at most 63 characters.".into());
    }
    if !n
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("Use only lowercase letters, digits and hyphens.".into());
    }
    if n.starts_with('-') || n.ends_with('-') {
        return Err("The name can't start or end with a hyphen.".into());
    }
    Ok(())
}

/// A name from typed words: "Kyle's Laptop" → `kyles-laptop`.
pub fn suggest_name(text: &str) -> String {
    let folded = locales::fold(text);
    let mut out = String::new();
    for c in folded.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if c == '\'' || c == '’' {
            // "Kyle's" → "kyles".
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let mut out: String = out.trim_matches('-').chars().take(63).collect();
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_both_ways_and_its_checks() {
        let f = ComputerFile {
            version: 1,
            automatic_time_zone: Some(false),
            language: Some("de_DE.UTF-8".into()),
            formats: Some("en_GB.UTF-8".into()),
            name: Some("kyles-laptop".into()),
        };
        let text = f.to_json();
        assert!(text.contains("\"automatic-time-zone\": false"));
        assert_eq!(ComputerFile::parse(&text).unwrap(), f);
        // Only what's set is written.
        let empty = ComputerFile::default().to_json();
        assert_eq!(empty, "{\n  \"version\": 1\n}\n");
        assert_eq!(
            ComputerFile::parse(&empty).unwrap(),
            ComputerFile {
                version: 1,
                ..Default::default()
            }
        );
        assert!(ComputerFile::parse("{\"version\":2}").is_err());
        assert!(ComputerFile::parse("{\"version\":1,\"language\":\"de_DE\"}").is_err());
        assert!(
            ComputerFile::parse("{\"version\":1,\"formats\":\"../x.UTF-8\"}")
                .unwrap_err()
                .contains("formats")
        );
        assert!(ComputerFile::parse("{\"version\":1,\"name\":\"Kyle PC\"}").is_err());
    }

    #[test]
    fn changes_in_words() {
        let old = ComputerFile {
            version: 1,
            ..Default::default()
        };
        let new = ComputerFile {
            version: 1,
            automatic_time_zone: Some(true),
            language: Some("de_DE.UTF-8".into()),
            formats: Some("en_GB.UTF-8".into()),
            name: Some("den".into()),
        };
        let mut describe = |l: &str| format!("<{l}>");
        assert_eq!(
            ComputerFile::changes(&old, &new, &mut describe),
            vec![
                "Time zone set automatically",
                "Language: <de_DE.UTF-8>",
                "Formats: <en_GB.UTF-8>",
                "This computer's name: den",
            ]
        );
        assert!(ComputerFile::needs_login(&old, &new));
        let only_name = ComputerFile {
            name: Some("den".into()),
            ..old.clone()
        };
        assert!(!ComputerFile::needs_login(&old, &only_name));
        let by_hand = ComputerFile {
            automatic_time_zone: Some(false),
            ..new.clone()
        };
        assert_eq!(
            ComputerFile::changes(&new, &by_hand, &mut describe),
            vec!["Time zone picked by hand"]
        );
        assert!(ComputerFile::changes(&new, &new, &mut describe).is_empty());
    }

    #[test]
    fn names_are_checked_and_suggested() {
        assert!(name_ok("kyle-framework").is_ok());
        assert!(name_ok("a").is_ok());
        assert!(name_ok("").is_err());
        assert!(name_ok("-x").is_err());
        assert!(name_ok("x-").is_err());
        assert!(name_ok("Kyle").is_err());
        assert!(name_ok("kyle_pc").is_err());
        assert!(name_ok(&"a".repeat(64)).is_err());
        assert_eq!(suggest_name("Kyle's Laptop"), "kyles-laptop");
        assert_eq!(suggest_name("  Café  Desktop!! "), "cafe-desktop");
        assert_eq!(suggest_name("Den PC 2"), "den-pc-2");
        assert_eq!(suggest_name("---"), "");
        assert_eq!(suggest_name(&"ab ".repeat(40)).len(), 62);
    }

    #[test]
    fn the_clock_in_words() {
        let mut t = TimeState {
            ntp: true,
            synced: true,
            ..Default::default()
        };
        assert_eq!(t.clock_words(), "Set from the internet");
        t.synced = false;
        assert_eq!(t.clock_words(), "Set from the internet · not synced yet");
        t.ntp = false;
        assert_eq!(t.clock_words(), "Not set from the internet");
    }
}
