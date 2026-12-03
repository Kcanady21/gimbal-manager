// SPDX-License-Identifier: GPL-3.0-or-later
//! The NixOS-version check (SCOPE-APPS.md, A10): gimbal-nix's index of
//! `.deb` packages that nixpkgs also has, with each one's attribute,
//! version, description and whether it's unfree, read from Gimbal's own
//! pinned nixpkgs at build time. Installed at
//! `/run/current-system/sw/share/gimbal/nixpkgs-apps.json`; nothing is
//! looked up online.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::Deserialize;

/// Where gimbal-nix installs the index.
pub const PATH: &str = "/run/current-system/sw/share/gimbal/nixpkgs-apps.json";

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Entry {
    /// The nixpkgs attribute path.
    pub attr: String,
    /// The app's name, for the screen.
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub unfree: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
pub struct Index {
    #[serde(default)]
    pub version: u32,
    /// `.deb` package name -> the nixpkgs app.
    #[serde(default)]
    pub apps: BTreeMap<String, Entry>,
}

impl Index {
    /// The index's text; an unreadable or missing index is empty (the check
    /// is then skipped, never an error).
    pub fn parse(text: Option<&str>) -> Index {
        text.and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or_default()
    }

    /// The nixpkgs app for a `.deb` package name.
    pub fn for_deb(&self, package: &str) -> Option<&Entry> {
        self.apps.get(package)
    }

    /// The entry with this attribute (gimbald accepts only these).
    pub fn by_attr(&self, attr: &str) -> Option<&Entry> {
        self.apps.values().find(|e| e.attr == attr)
    }
}

/// The leading run of dotted numbers in a version, after a Debian epoch
/// (`1:`): `1:1.96.0-1700000` -> [1, 96, 0].
fn numbers(version: &str) -> Vec<u64> {
    let v = version
        .split_once(':')
        .map_or(version, |(epoch, rest)| {
            if epoch.chars().all(|c| c.is_ascii_digit()) {
                rest
            } else {
                version
            }
        })
        .trim_start_matches(['v', 'V']);
    let mut out = Vec::new();
    for part in v.split('.') {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            break;
        }
        out.push(digits.parse().unwrap_or(0));
        if digits.len() != part.len() {
            break;
        }
    }
    out
}

/// Compares two versions by their leading dotted numbers; `None` when
/// either has none.
pub fn compare(a: &str, b: &str) -> Option<Ordering> {
    let (x, y) = (numbers(a), numbers(b));
    if x.is_empty() || y.is_empty() {
        return None;
    }
    let n = x.len().max(y.len());
    let pad = |v: &Vec<u64>, i: usize| v.get(i).copied().unwrap_or(0);
    Some(
        (0..n)
            .map(|i| pad(&x, i).cmp(&pad(&y, i)))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal),
    )
}

/// The line under the two choices.
pub fn comparison_line(deb_version: &str, nix_version: &str) -> &'static str {
    match compare(deb_version, nix_version) {
        Some(Ordering::Greater) => "The .deb is newer.",
        Some(_) => "The NixOS version is as new or newer.",
        None => "Can't compare the versions.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = r#"{
      "version": 1,
      "apps": {
        "code": { "attr": "vscode", "name": "Visual Studio Code", "version": "1.95.3",
                  "description": "Code editor", "unfree": true },
        "signal-desktop": { "attr": "signal-desktop", "name": "Signal", "version": "7.30.0" }
      }
    }"#;

    #[test]
    fn the_index_finds_by_deb_name_and_attribute() {
        let index = Index::parse(Some(INDEX));
        assert_eq!(index.for_deb("code").unwrap().attr, "vscode");
        assert!(index.for_deb("code").unwrap().unfree);
        assert!(!index.for_deb("signal-desktop").unwrap().unfree);
        assert_eq!(index.by_attr("vscode").unwrap().name, "Visual Studio Code");
        assert!(index.for_deb("claude-desktop").is_none());
        assert!(index.by_attr("hello").is_none());
        assert_eq!(Index::parse(None), Index::default());
        assert_eq!(Index::parse(Some("{")), Index::default());
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert_eq!(compare("1.96.0-1700000", "1.95.3"), Some(Ordering::Greater));
        assert_eq!(compare("1:7.30.0", "7.30"), Some(Ordering::Equal));
        assert_eq!(compare("6.2", "6.10"), Some(Ordering::Less));
        assert_eq!(compare("v2.0.1", "2.0.0"), Some(Ordering::Greater));
        assert_eq!(compare("2024.05~beta", "2024.4"), Some(Ordering::Greater));
        assert_eq!(compare("latest", "1.0"), None);
        assert_eq!(comparison_line("1.96.0", "1.95.3"), "The .deb is newer.");
        assert_eq!(
            comparison_line("1.95.3", "1.95.3"),
            "The NixOS version is as new or newer."
        );
        assert_eq!(
            comparison_line("nightly", "1.0"),
            "Can't compare the versions."
        );
    }
}
