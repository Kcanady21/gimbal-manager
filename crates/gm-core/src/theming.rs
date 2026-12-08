// SPDX-License-Identifier: GPL-3.0-or-later
//! Flatpak apps follow Noctalia's style (M25).
//!
//! Noctalia's GTK templates write `noctalia.css` into `~/.config/gtk-3.0`
//! and `~/.config/gtk-4.0` and import it from `gtk.css`. Flatpak apps can't
//! see those folders, so they keep Adwaita's colours. The person's global
//! Flatpak override (`~/.local/share/flatpak/overrides/global`) lets every
//! app read the two folders, read-only (TH2). Only those two entries are
//! ever added or removed; everything else in the file stays as it is.
//!
//! The switch lives in `~/.config/gimbal/theming.json`; no file means on
//! (TH4).

use serde::{Deserialize, Serialize};

/// Gimbal Manager's file for the switch, in `~/.config/gimbal`.
pub const FILE_NAME: &str = "theming.json";

/// The entries this feature owns in the override's `filesystems` key.
pub const ENTRIES: [&str; 2] = ["xdg-config/gtk-3.0:ro", "xdg-config/gtk-4.0:ro"];

/// The page's words.
pub const FLATPAK_TITLE: &str = "Flatpak apps use this style";
pub const FLATPAK_NOTE: &str = "GTK apps from Flathub follow Noctalia's colors. Apps already open change when they start again.";

const SECTION: &str = "[Context]";
const KEY: &str = "filesystems=";

/// The person's choices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theming {
    /// Flatpak apps may read Noctalia's GTK colours.
    pub flatpak: bool,
}

impl Default for Theming {
    fn default() -> Self {
        Theming { flatpak: true }
    }
}

impl Theming {
    /// Reads `theming.json`; anything unreadable counts as the defaults.
    pub fn parse(text: &str) -> Theming {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }
}

/// An entry's path: `!xdg-config/gtk-3.0:ro` → `xdg-config/gtk-3.0`.
fn path_of(entry: &str) -> &str {
    let e = entry.trim().trim_start_matches('!');
    e.split(':').next().unwrap_or(e)
}

/// Where the `[Context]` section starts and ends (line indexes, the end
/// exclusive), if there is one.
fn context(lines: &[String]) -> Option<(usize, usize)> {
    let start = lines.iter().position(|l| l.trim() == SECTION)?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map_or(lines.len(), |i| start + 1 + i);
    Some((start, end))
}

fn entries_of(line: &str) -> Vec<String> {
    line.trim()
        .trim_start_matches(KEY)
        .split(';')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_string)
        .collect()
}

/// The override file's text with this feature's entries on or off.
///
/// On: each entry is added unless the file already names its folder in any
/// way (the person's own `!xdg-config/gtk-3.0` blocks it on purpose, and a
/// read-write entry already gives more). Off: only the exact entries go.
/// An emptied `filesystems` line and an emptied `[Context]` section go too.
pub fn with_entries(text: &str, on: bool) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let found = context(&lines);
    let key_at =
        found.and_then(|(s, e)| (s + 1..e).find(|&i| lines[i].trim_start().starts_with(KEY)));
    let mut list = key_at.map(|i| entries_of(&lines[i])).unwrap_or_default();
    let before = list.clone();
    if on {
        for ours in ENTRIES {
            if !list.iter().any(|e| path_of(e) == path_of(ours)) {
                list.push(ours.to_string());
            }
        }
    } else {
        list.retain(|e| !ENTRIES.contains(&e.as_str()));
    }
    if list == before {
        return text.to_string();
    }
    let line = format!("{KEY}{};", list.join(";"));
    match (found, key_at) {
        (Some(_), Some(i)) if list.is_empty() => {
            lines.remove(i);
            // The section, now with nothing in it, goes as well.
            if let Some((s, e)) = context(&lines)
                && lines[s + 1..e].iter().all(|l| l.trim().is_empty())
            {
                lines.drain(s..e);
                while lines.last().is_some_and(|l| l.trim().is_empty()) {
                    lines.pop();
                }
            }
        }
        (Some(_), Some(i)) => lines[i] = line,
        (Some((s, _)), None) => lines.insert(s + 1, line),
        (None, _) => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(SECTION.to_string());
            lines.push(line);
        }
    }
    if lines.iter().all(|l| l.trim().is_empty()) {
        return String::new();
    }
    lines.join("\n") + "\n"
}

/// Whether both entries (or the person's own wider ones) are in the file.
pub fn has_entries(text: &str) -> bool {
    with_entries(text, true) == text
}

/// The folders the person blocked for every Flatpak app themselves
/// (`!xdg-config/gtk-4.0`), which this feature leaves alone.
pub fn blocked(text: &str) -> Vec<String> {
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let Some((s, e)) = context(&lines) else {
        return Vec::new();
    };
    let Some(line) = lines[s + 1..e]
        .iter()
        .find(|l| l.trim_start().starts_with(KEY))
    else {
        return Vec::new();
    };
    entries_of(line)
        .into_iter()
        .filter(|x| x.starts_with('!') && ENTRIES.iter().any(|o| path_of(o) == path_of(x)))
        .map(|x| path_of(&x).to_string())
        .collect()
}

/// The switch row's subtitle.
pub fn flatpak_words(on: bool, blocked: &[String]) -> String {
    if on && !blocked.is_empty() {
        format!(
            "You blocked {} for all Flatpak apps, so some apps keep their own look.",
            blocked
                .iter()
                .map(|b| format!("~/.config/{}", b.trim_start_matches("xdg-config/")))
                .collect::<Vec<_>>()
                .join(" and ")
        )
    } else {
        FLATPAK_NOTE.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OURS: &str = "[Context]\nfilesystems=xdg-config/gtk-3.0:ro;xdg-config/gtk-4.0:ro;\n";

    #[test]
    fn an_empty_file_gets_both_and_loses_them_again() {
        let on = with_entries("", true);
        assert_eq!(on, OURS);
        assert!(has_entries(&on));
        assert_eq!(with_entries(&on, false), "");
        assert!(!has_entries(""));
    }

    #[test]
    fn others_entries_and_sections_stay_in_order() {
        let text =
            "[Context]\nshared=network;\nfilesystems=home;!xdg-download;\n\n[Environment]\nFOO=1\n";
        let on = with_entries(text, true);
        assert_eq!(
            on,
            "[Context]\nshared=network;\nfilesystems=home;!xdg-download;xdg-config/gtk-3.0:ro;xdg-config/gtk-4.0:ro;\n\n[Environment]\nFOO=1\n"
        );
        assert_eq!(
            with_entries(&on, false),
            "[Context]\nshared=network;\nfilesystems=home;!xdg-download;\n\n[Environment]\nFOO=1\n"
        );
    }

    #[test]
    fn a_context_without_filesystems_gets_the_key() {
        let text = "[Context]\nsockets=wayland;\n";
        let on = with_entries(text, true);
        assert_eq!(
            on,
            "[Context]\nfilesystems=xdg-config/gtk-3.0:ro;xdg-config/gtk-4.0:ro;\nsockets=wayland;\n"
        );
        assert_eq!(with_entries(&on, false), "[Context]\nsockets=wayland;\n");
    }

    #[test]
    fn a_file_without_context_gets_a_section_at_the_end() {
        let text = "[Environment]\nFOO=1";
        let on = with_entries(text, true);
        assert_eq!(on, format!("[Environment]\nFOO=1\n\n{OURS}"));
        assert_eq!(with_entries(&on, false), "[Environment]\nFOO=1\n");
    }

    #[test]
    fn the_persons_own_entries_for_the_folders_win() {
        let text = "[Context]\nfilesystems=!xdg-config/gtk-4.0;xdg-config/gtk-3.0;\n";
        assert_eq!(with_entries(text, true), text);
        assert!(has_entries(text));
        assert_eq!(with_entries(text, false), text);
        assert_eq!(blocked(text), vec!["xdg-config/gtk-4.0".to_string()]);
        assert!(flatpak_words(true, &blocked(text)).contains("~/.config/gtk-4.0"));
        assert_eq!(flatpak_words(false, &blocked(text)), FLATPAK_NOTE);
    }

    #[test]
    fn already_on_is_unchanged() {
        assert_eq!(with_entries(OURS, true), OURS);
        assert!(blocked(OURS).is_empty());
    }

    #[test]
    fn the_switch_file_defaults_to_on() {
        assert!(Theming::parse("").flatpak);
        assert!(Theming::parse("{}").flatpak);
        assert!(!Theming::parse("{\"flatpak\": false}").flatpak);
        let t = Theming { flatpak: false };
        assert_eq!(Theming::parse(&t.to_json()), t);
    }
}
