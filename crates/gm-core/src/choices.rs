// SPDX-License-Identifier: GPL-3.0-or-later
//! Saved choices (gimbal-manager-prompts/P6c3c-saved-choices.md): what the
//! user settled an install script's line with, kept so the same line in any
//! script is settled again without asking.
//!
//! A line is settled with packages (programs on the system), libraries
//! (for prebuilt programs, through nix-ld) or Gimbal's recipes, ticked in
//! the review after the assistant suggested them or the user chose them
//! (C1, C5). Lines match by `translate::line_key` (C2): `sudo`, `sh -c`,
//! quotes and an `apt-get install`'s options and package order don't
//! matter; anything else must be the same.
//!
//! The file is `~/.local/share/gimbal-manager/choices.json`, the user's own
//! (C6). Schema 1: `{ "schema": 1, "choices": [ { "line", "picks": [
//! { "action": "package" | "library" | "recipe", "value" } ], "from",
//! "saved" } ] }`.

use serde::{Deserialize, Serialize};

use crate::translate::line_key;

pub const FILE_NAME: &str = "choices.json";
pub const SCHEMA: u32 = 1;

/// What one pick installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A nixpkgs package installed on the system (value: its attribute).
    Package,
    /// A nixpkgs package whose libraries go to nix-ld (value: attribute).
    Library,
    /// One of Gimbal's verified recipes (value: its id).
    Recipe,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    pub action: Kind,
    pub value: String,
}

impl Pick {
    pub fn new(action: Kind, value: &str) -> Pick {
        Pick {
            action,
            value: value.to_string(),
        }
    }

    /// "nginx (program)", in plain words.
    pub fn describe(&self) -> String {
        match self.action {
            Kind::Package => format!("{} (program)", self.value),
            Kind::Library => format!("{} (libraries for prebuilt programs)", self.value),
            Kind::Recipe => format!("{} (Gimbal recipe)", self.value),
        }
    }
}

/// "nginx (program), libfoo (libraries for prebuilt programs)".
pub fn describe(picks: &[Pick]) -> String {
    picks
        .iter()
        .map(Pick::describe)
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    /// The line as the script's run recorded it, for showing.
    pub line: String,
    pub picks: Vec<Pick>,
    /// The install link it was chosen for.
    #[serde(default)]
    pub from: String,
    /// The day it was saved, `YYYY-MM-DD`.
    #[serde(default)]
    pub saved: String,
}

impl Choice {
    pub fn key(&self) -> String {
        line_key(&self.line)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choices {
    pub schema: u32,
    pub choices: Vec<Choice>,
}

impl Default for Choices {
    fn default() -> Self {
        Choices {
            schema: SCHEMA,
            choices: Vec::new(),
        }
    }
}

impl Choices {
    /// A missing file is an empty list.
    pub fn parse(text: Option<&str>) -> Result<Choices, String> {
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
            return Ok(Choices::default());
        };
        let c: Choices = serde_json::from_str(text)
            .map_err(|e| format!("Gimbal's saved choices can't be read: {e}"))?;
        if c.schema != SCHEMA {
            return Err(format!(
                "Gimbal's saved choices are from a newer Gimbal Manager (schema {}).",
                c.schema
            ));
        }
        Ok(c)
    }

    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("plain data");
        s.push('\n');
        s
    }

    pub fn is_empty(&self) -> bool {
        self.choices.is_empty()
    }

    pub fn len(&self) -> usize {
        self.choices.len()
    }

    /// The choice saved for a line with the same words, if any.
    pub fn find(&self, line: &str) -> Option<&Choice> {
        let key = line_key(line);
        self.choices.iter().find(|c| c.key() == key)
    }

    /// Saves a choice; a newer one for the same line replaces the old
    /// (C6). Saving the same picks again keeps the day they were first
    /// chosen.
    pub fn upsert(&mut self, choice: Choice) {
        let key = choice.key();
        match self.choices.iter_mut().find(|c| c.key() == key) {
            Some(old) if old.picks == choice.picks => {
                if old.from.is_empty() {
                    old.from = choice.from;
                }
            }
            Some(old) => *old = choice,
            None => self.choices.push(choice),
        }
    }

    /// Forgets the choice for a line (C7).
    pub fn forget(&mut self, line: &str) -> Option<Choice> {
        let key = line_key(line);
        let i = self.choices.iter().position(|c| c.key() == key)?;
        Some(self.choices.remove(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(line: &str, picks: Vec<Pick>, saved: &str) -> Choice {
        Choice {
            line: line.into(),
            picks,
            from: "demo.example/install.sh".into(),
            saved: saved.into(),
        }
    }

    #[test]
    fn the_file_round_trips_and_refuses_a_newer_schema() {
        let mut c = Choices::default();
        c.upsert(choice(
            "sudo apt-get install -y libvips42",
            vec![Pick::new(Kind::Library, "vips")],
            "2026-12-05",
        ));
        let text = c.to_json();
        assert!(text.contains(r#""action": "library""#));
        assert_eq!(Choices::parse(Some(&text)).unwrap(), c);
        assert_eq!(Choices::parse(None).unwrap(), Choices::default());
        assert_eq!(Choices::parse(Some("  ")).unwrap(), Choices::default());
        assert!(
            Choices::parse(Some(r#"{"schema":2,"choices":[]}"#))
                .unwrap_err()
                .contains("newer")
        );
    }

    #[test]
    fn lines_match_by_their_words_not_their_wrapping() {
        let mut c = Choices::default();
        c.upsert(choice(
            "sudo apt-get install -y libvips42 libheif1",
            vec![
                Pick::new(Kind::Library, "vips"),
                Pick::new(Kind::Library, "libheif"),
            ],
            "2026-12-05",
        ));
        for same in [
            "apt-get install libvips42 libheif1",
            "sudo -E sh -c 'DEBIAN_FRONTEND=noninteractive apt-get -y -qq install libheif1 libvips42 >/dev/null'",
            "sudo apt install --no-install-recommends libvips42 libheif1",
        ] {
            assert!(c.find(same).is_some(), "{same}");
        }
        for different in [
            "sudo apt-get install -y libvips42",
            "sudo apt-get install -y libvips42 libheif1 nginx",
            "sudo apt-get remove libvips42 libheif1",
        ] {
            assert!(c.find(different).is_none(), "{different}");
        }
        // Other lines keep their options.
        c.upsert(choice(
            "sudo mv demo /usr/local/bin/demo",
            vec![Pick::new(Kind::Package, "demo")],
            "2026-12-05",
        ));
        assert!(
            c.find("sudo -E sh -c 'mv demo /usr/local/bin/demo'")
                .is_some()
        );
        assert!(c.find("sudo mv -f demo /usr/local/bin/demo").is_none());
    }

    #[test]
    fn a_newer_choice_replaces_and_the_same_one_keeps_its_day() {
        let mut c = Choices::default();
        let line = "sudo apt-get install -y libvips42";
        c.upsert(choice(
            line,
            vec![Pick::new(Kind::Library, "vips")],
            "2026-12-01",
        ));
        c.upsert(choice(
            "apt-get install libvips42",
            vec![Pick::new(Kind::Library, "vips")],
            "2026-12-05",
        ));
        assert_eq!(c.len(), 1);
        assert_eq!(c.choices[0].saved, "2026-12-01");
        c.upsert(choice(
            line,
            vec![Pick::new(Kind::Package, "vips")],
            "2026-12-06",
        ));
        assert_eq!(c.len(), 1);
        assert_eq!(c.choices[0].saved, "2026-12-06");
        assert_eq!(c.choices[0].picks[0].action, Kind::Package);
        assert!(c.forget("apt install libvips42").is_some());
        assert!(c.is_empty());
        assert!(c.forget(line).is_none());
    }

    #[test]
    fn picks_read_plainly() {
        assert_eq!(
            describe(&[
                Pick::new(Kind::Package, "nginx"),
                Pick::new(Kind::Library, "libfoo"),
                Pick::new(Kind::Recipe, "docker"),
            ]),
            "nginx (program), libfoo (libraries for prebuilt programs), docker (Gimbal recipe)"
        );
    }
}
