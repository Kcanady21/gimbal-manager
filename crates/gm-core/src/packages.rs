// SPDX-License-Identifier: GPL-3.0-or-later
//! The NixOS package list Gimbal Manager's search uses (gimbal-manager-
//! prompts/P5b-flatpaks-and-search.md, F11), built by gimbal-nix's
//! `lib/nixpkgs-packages.nix` from the channel's own list for the pinned
//! nixpkgs: top-level x86_64-linux packages only, as
//! `attr -> [pname, version, description, homepage, mainProgram, unfree]`.
//! gimbald also reads it: since F14 it's what `InstallNixpkgs` accepts
//! beyond gimbal-nix's hand lists.

use std::collections::BTreeMap;

use serde::Deserialize;

pub const PATH: &str = "/run/current-system/sw/share/gimbal/nixpkgs-packages.json";

/// One package.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub attr: String,
    pub pname: String,
    pub version: String,
    pub description: String,
    pub homepage: String,
    pub main_program: String,
    pub unfree: bool,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    rev: String,
    #[serde(default)]
    packages: BTreeMap<String, (String, String, String, String, String, u8)>,
    #[serde(default, rename = "latestRev")]
    latest_rev: String,
    #[serde(default)]
    latest: BTreeMap<String, String>,
}

/// The whole list, sorted by attribute.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackageList {
    pub rev: String,
    pub packages: Vec<Package>,
    /// M41: the rolling builds' revision, and their version of each package
    /// whose version there differs (a package missing here has the same
    /// version on both).
    pub latest_rev: String,
    pub latest: BTreeMap<String, String>,
}

impl PackageList {
    /// The list's text; a missing or unreadable list is empty.
    pub fn parse(text: Option<&str>) -> PackageList {
        let Some(raw) = text.and_then(|t| serde_json::from_str::<Raw>(t).ok()) else {
            return PackageList::default();
        };
        PackageList {
            rev: raw.rev,
            latest_rev: raw.latest_rev,
            latest: raw.latest,
            packages: raw
                .packages
                .into_iter()
                // Top-level only, whatever the file says (F14).
                .filter(|(attr, _)| top_level(attr))
                .map(
                    |(attr, (pname, version, description, homepage, main_program, unfree))| {
                        Package {
                            attr,
                            pname,
                            version,
                            description,
                            homepage,
                            main_program,
                            unfree: unfree != 0,
                        }
                    },
                )
                .collect(),
        }
    }

    /// M41: the package's version on NixOS's rolling builds: its own
    /// version when the list names no other (or predates M41).
    pub fn latest_version(&self, attr: &str) -> Option<String> {
        let p = self.get(attr)?;
        Some(
            self.latest
                .get(attr)
                .cloned()
                .unwrap_or_else(|| p.version.clone()),
        )
    }

    /// The package with this attribute.
    pub fn get(&self, attr: &str) -> Option<&Package> {
        self.packages
            .binary_search_by(|p| p.attr.as_str().cmp(attr))
            .ok()
            .map(|i| &self.packages[i])
    }
}

/// A top-level nixpkgs attribute: no dots, nothing a shell or Nix would
/// read as more than a name.
pub fn top_level(attr: &str) -> bool {
    !attr.is_empty()
        && attr.len() <= 100
        && attr
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '+')
        && !attr.starts_with('-')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real rows from the list built for nixpkgs 8ce6465 (Dec 4, 2026).
    pub const SAMPLE: &str = r#"{"version":1,"rev":"8ce6465c7afa9179ae4f6d785e1f06dc1a5a6862","packages":{
"localsend":["localsend","1.18.0","Open source cross-platform alternative to AirDrop","https://localsend.org/","localsend_app",0],
"moonlight-qt":["moonlight-qt","6.2.0","Play your PC games on almost any device","https://moonlight-stream.org","moonlight",0],
"obsidian":["obsidian","1.15.1","Powerful knowledge base that works on top of a local folder of plain text Markdown files","https://obsidian.md","obsidian",1],
"zoom-us":["zoom","7.2.5.6661","zoom.us video conferencing application","https://zoom.us/","zoom",1],
"kdePackages.bad":["bad","1","nested","","",0],
"rm -rf":["x","1","","","",0]
}}"#;

    #[test]
    fn rows_are_read_and_nested_or_odd_ones_dropped() {
        let l = PackageList::parse(Some(SAMPLE));
        assert_eq!(l.rev, "8ce6465c7afa9179ae4f6d785e1f06dc1a5a6862");
        assert_eq!(l.packages.len(), 4);
        let z = l.get("zoom-us").unwrap();
        assert_eq!(z.pname, "zoom");
        assert!(z.unfree);
        assert_eq!(z.main_program, "zoom");
        assert!(!l.get("localsend").unwrap().unfree);
        assert!(l.get("kdePackages.bad").is_none());
        assert!(l.get("nothing").is_none());
        assert_eq!(PackageList::parse(None), PackageList::default());
        assert_eq!(PackageList::parse(Some("not json")).packages.len(), 0);
    }

    #[test]
    fn top_level_names() {
        assert!(top_level("zoom-us"));
        assert!(top_level("_1password-gui"));
        assert!(top_level("gtk+3"));
        assert!(!top_level("kdePackages.okular"));
        assert!(!top_level("hello; rm -rf /"));
        assert!(!top_level("-x"));
        assert!(!top_level(""));
    }
}
