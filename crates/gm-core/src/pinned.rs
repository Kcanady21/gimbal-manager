// SPDX-License-Identifier: GPL-3.0-or-later
//! Pinned Library apps (gimbal-manager-prompts/M45-pin-any-library-app.md).
//! No I/O.
//!
//! `apps-pinned.json` sits beside `apps.json` and `apps-held.json`, written
//! by gimbald and read by gimbal-nix's `apps.nix`:
//! `{ "<attr or recipe id>": { "rev", "narHash", "version" } }`.
//!
//! - A NixOS app or a recipe takes its package from the revision the app
//!   was built from when it was pinned: Gimbal OS's `nixpkgs`, the rolling
//!   `nixpkgs-unstable`, or the recipe's own input (`nixpkgs-docker`,
//!   `nixpkgs-tailscale`, `nixpkgs-r`).
//! - An install command's translated packages are pinned together under
//!   the command's id.
//! - `.deb`s, AppImages, Maya and Flatpaks keep an entry too when pinned;
//!   their `rev` and `narHash` are empty (they have no NixOS package).
//!   gimbald skips pinned `.deb`s and AppImages in the staged merge, and
//!   the weekly run and Gimbal Manager skip every pinned app.
//!
//! Turning the switch back on removes the entry. Pinning causes no rebuild
//! and no download: the entry names the package set the app already came
//! from.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::apps::{Apps, Channel};
use crate::nixindex::Index;

/// The file's name, beside `apps.json`.
pub const FILE_NAME: &str = "apps-pinned.json";

/// Where installed systems keep it.
pub const PATH: &str = "/etc/nixos/apps-pinned.json";

/// The inputs whose package sets Gimbal OS uses, in `apps-pinned.json` and
/// the index's `inputs`.
pub const INPUT_NIXPKGS: &str = "nixpkgs";
pub const INPUT_UNSTABLE: &str = "nixpkgs-unstable";
pub const INPUT_DOCKER: &str = "nixpkgs-docker";
pub const INPUT_TAILSCALE: &str = "nixpkgs-tailscale";
pub const INPUT_R: &str = "nixpkgs-r";

/// One input's locked revision, as a flake.lock and the index carry it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    #[serde(default)]
    pub rev: String,
    #[serde(default, rename = "narHash")]
    pub nar_hash: String,
}

/// One pinned app's entry in `apps-pinned.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedApp {
    #[serde(default)]
    pub rev: String,
    #[serde(default, rename = "narHash")]
    pub nar_hash: String,
    #[serde(default)]
    pub version: String,
}

impl PinnedApp {
    /// Whether this entry names a NixOS package set (not a marker for a
    /// `.deb`, AppImage, Flatpak or Maya).
    pub fn has_source(&self) -> bool {
        !self.rev.is_empty() && !self.nar_hash.is_empty()
    }
}

/// `apps-pinned.json`: app id -> its pinned package set and version.
pub type Pinned = BTreeMap<String, PinnedApp>;

/// The file's text; missing or unreadable is nothing pinned.
pub fn parse(text: Option<&str>) -> Pinned {
    text.and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default()
}

/// Reads the text, keeping an unreadable-file line when it was broken.
pub fn parse_checked(text: Option<&str>) -> (Pinned, Option<String>) {
    let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
        return (Pinned::new(), None);
    };
    match serde_json::from_str::<Pinned>(text) {
        Ok(p) => (p, None),
        Err(e) => (
            Pinned::new(),
            Some(format!(
                "{FILE_NAME} can't be read ({e}); no app is treated as pinned"
            )),
        ),
    }
}

pub fn to_json(pinned: &Pinned) -> String {
    let mut text = serde_json::to_string_pretty(pinned).unwrap_or_else(|_| "{}".into());
    text.push('\n');
    text
}

/// The app ids in the pinned file.
pub fn ids(pinned: &Pinned) -> Vec<String> {
    pinned.keys().cloned().collect()
}

/// Whether `id` is pinned.
pub fn is_pinned(pinned: &Pinned, id: &str) -> bool {
    pinned.contains_key(id)
}

/// The revisions of the inputs Gimbal OS pins, read from an installed
/// system's or gimbal-nix's `flake.lock`.
pub fn parse_inputs(lock: &str) -> BTreeMap<String, Source> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(lock) else {
        return BTreeMap::new();
    };
    let Some(nodes) = v.get("nodes") else {
        return BTreeMap::new();
    };
    let root = v.get("root").and_then(|r| r.as_str()).unwrap_or("root");
    // An installed system's lock has root -> gimbal -> the inputs;
    // gimbal-nix's own lock has them at the root.
    let gimbal = nodes
        .pointer(&format!("/{root}/inputs/gimbal"))
        .and_then(|g| g.as_str())
        .unwrap_or(root);
    let mut out = BTreeMap::new();
    for input in [
        INPUT_NIXPKGS,
        INPUT_UNSTABLE,
        INPUT_DOCKER,
        INPUT_TAILSCALE,
        INPUT_R,
    ] {
        let name = input_node(nodes, gimbal, input).or_else(|| input_node(nodes, root, input));
        let Some(name) = name else {
            continue;
        };
        let Some(locked) = nodes.get(&name).and_then(|n| n.get("locked")) else {
            continue;
        };
        let s = |k: &str| {
            locked
                .get(k)
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .unwrap_or_default()
        };
        let source = Source {
            rev: s("rev"),
            nar_hash: s("narHash"),
        };
        if !source.rev.is_empty() && !source.nar_hash.is_empty() {
            out.insert(input.to_string(), source);
        }
    }
    out
}

fn input_node(nodes: &serde_json::Value, node: &str, input: &str) -> Option<String> {
    let value = nodes.pointer(&format!("/{node}/inputs/{input}"))?;
    value.as_str().map(str::to_string).or_else(|| {
        value
            .as_array()?
            .first()
            .and_then(|x| x.as_str())
            .map(str::to_string)
    })
}

/// The input an app's package comes from, from `apps.json` and the index.
/// `None` for a `.deb`, AppImage or anything without a NixOS package set.
pub fn input_for(apps: &Apps, id: &str, _index: &Index) -> Option<&'static str> {
    if let Some(n) = apps.nix(id) {
        return Some(if n.track() == Channel::Latest {
            INPUT_UNSTABLE
        } else {
            INPUT_NIXPKGS
        });
    }
    if let Some(r) = apps.recipe(id) {
        return Some(match r.id.as_str() {
            "docker" => INPUT_DOCKER,
            "tailscale" => INPUT_TAILSCALE,
            "r" => INPUT_R,
            _ if r.track() == Channel::Latest => INPUT_UNSTABLE,
            _ => INPUT_NIXPKGS,
        });
    }
    if apps.translated(id).is_some() {
        return Some(INPUT_NIXPKGS);
    }
    None
}

/// Splits a nixpkgs package name with its version (`git-2.51.0`) into
/// ("git", "2.51.0"). Names with no version part keep an empty version.
pub fn split_package_name(name: &str) -> (String, String) {
    let bytes = name.as_bytes();
    for (i, c) in name.char_indices().skip(1) {
        if c == '-' && bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit()) {
            return (name[..i].to_string(), name[i + 1..].to_string());
        }
    }
    (name.to_string(), String::new())
}

/// The packages an install command's translation names, with their
/// versions, from the index: `(name, version)`, sorted by name.
pub fn translated_packages(
    index: &Index,
    app: &crate::apps::TranslatedApp,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for name in &app.debs {
        match index.deb_packages.get(name) {
            Some(d) if d.kind == "base" => continue,
            Some(d) if !d.packages.is_empty() => {
                for p in &d.packages {
                    if !p.name.is_empty() {
                        out.push((p.name.clone(), p.version.clone()));
                    }
                }
            }
            Some(d) => {
                for p in &d.provides {
                    out.push(split_package_name(p));
                }
            }
            None => out.push((name.clone(), String::new())),
        }
    }
    for attr in app.packages.iter().chain(app.libraries.iter()) {
        if let Some(e) = index.by_attr(attr) {
            let name = if e.pname.is_empty() {
                attr.clone()
            } else {
                e.pname.clone()
            };
            out.push((name, e.version.clone()));
        } else {
            out.push((attr.clone(), String::new()));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// "jq 1.7.1, ripgrep 14.1.1": what an install command's translated packages
/// are at, for `version` in `apps-pinned.json` and the per-app check.
pub fn translated_version(index: &Index, app: &crate::apps::TranslatedApp) -> String {
    format_packages(&translated_packages(index, app))
}

/// "jq 1.7.1, ripgrep 14.1.1" from (name, version) pairs; a package with no
/// known version shows just its name.
pub fn format_packages(pkgs: &[(String, String)]) -> String {
    pkgs.iter()
        .map(|(name, version)| {
            let v = version.trim();
            if v.is_empty() {
                name.clone()
            } else {
                format!("{name} {v}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Reads back either the current "ripgrep 14.1.1, jq 1.7.1" form or an
/// older "ripgrep-14.1.1" one.
pub fn parse_package_versions(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for part in text.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, version) = match part.split_once(char::is_whitespace) {
            Some((n, v)) => (n.trim().to_string(), v.trim().to_string()),
            None => split_package_name(part),
        };
        if !name.is_empty() {
            out.insert(name, version);
        }
    }
    out
}

/// The version an installed NixOS app or recipe has, from the index's
/// package sets for its track (`version` for stable, `latestVersion` for
/// most up to date).
pub fn index_version(index: &Index, apps: &Apps, id: &str) -> String {
    if let Some(n) = apps.nix(id) {
        let v = index.by_attr(&n.attr).map(|e| {
            if n.track() == Channel::Latest && !e.latest_version.is_empty() {
                e.latest_version.clone()
            } else {
                e.version.clone()
            }
        });
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            return v;
        }
        return n.version.clone();
    }
    if let Some(r) = apps.recipe(id) {
        if let Some(rec) = index.recipes.get(id) {
            let v = if r.track() == Channel::Latest && !rec.latest_version.is_empty() {
                &rec.latest_version
            } else {
                &rec.version
            };
            if !v.is_empty() {
                return v.clone();
            }
        }
        return String::new();
    }
    if let Some(t) = apps.translated(id) {
        return translated_version(index, t);
    }
    if let Some(d) = apps.deb(id) {
        return d.version.clone();
    }
    if let Some(a) = apps.appimage(id) {
        return a.version.clone();
    }
    String::new()
}

/// The newest version in `newest` for an installed app or recipe, and the
/// input it comes from: (input, version).
pub fn newest_for(newest: &Index, apps: &Apps, id: &str) -> Option<(&'static str, String)> {
    if let Some(n) = apps.nix(id) {
        let e = newest.by_attr(&n.attr)?;
        let (input, version) = if n.track() == Channel::Latest {
            (INPUT_UNSTABLE, &e.latest_version)
        } else {
            (INPUT_NIXPKGS, &e.version)
        };
        let version = if version.is_empty() {
            if n.track() == Channel::Latest {
                e.version.clone()
            } else {
                e.latest_version.clone()
            }
        } else {
            version.clone()
        };
        return Some((input, version));
    }
    if let Some(r) = apps.recipe(id) {
        let rec = newest.recipes.get(id)?;
        let input = match r.id.as_str() {
            "docker" => INPUT_DOCKER,
            "tailscale" => INPUT_TAILSCALE,
            "r" => INPUT_R,
            _ if r.track() == Channel::Latest => INPUT_UNSTABLE,
            _ => INPUT_NIXPKGS,
        };
        let version = if r.id == "docker" || r.id == "tailscale" || r.id == "r" {
            rec.version.clone()
        } else if r.track() == Channel::Latest && !rec.latest_version.is_empty() {
            rec.latest_version.clone()
        } else {
            rec.version.clone()
        };
        return Some((input, version));
    }
    if let Some(t) = apps.translated(id) {
        return Some((INPUT_NIXPKGS, translated_version(newest, t)));
    }
    None
}

/// Makes the pin entry for an installed app from `inputs` and `held`:
/// `Err` when its input isn't in the lock (the app can't be pinned safely).
/// A held app is pinned at the revision it's held on, so pinning keeps the
/// build it already has instead of moving it to the revision that failed.
pub fn entry_for(
    apps: &Apps,
    index: &Index,
    inputs: &BTreeMap<String, Source>,
    held: &crate::versions::Held,
    id: &str,
) -> Result<PinnedApp, String> {
    let mut version = index_version(index, apps, id);
    if let Some(h) = held
        .get(id)
        .filter(|h| !h.rev.is_empty() && !h.nar_hash.is_empty())
    {
        if !h.version.is_empty() {
            version = h.version.clone();
        }
        return Ok(PinnedApp {
            rev: h.rev.clone(),
            nar_hash: h.nar_hash.clone(),
            version,
        });
    }
    if let Some(input) = input_for(apps, id, index) {
        let Some(src) = inputs.get(input) else {
            return Err(format!(
                "This computer's Gimbal OS lock file doesn't name the package set {id} comes from."
            ));
        };
        return Ok(PinnedApp {
            rev: src.rev.clone(),
            nar_hash: src.nar_hash.clone(),
            version,
        });
    }
    // A `.deb`, AppImage or other user-managed app: a marker, no package
    // set to fetch.
    if apps.deb(id).is_some() || apps.appimage(id).is_some() || apps.recipe(id).is_some() {
        return Ok(PinnedApp {
            rev: String::new(),
            nar_hash: String::new(),
            version,
        });
    }
    Err(format!("“{id}” isn't an installed app."))
}

/// Reads a source from an older pinned entry; `None` unless both fields
/// are there.
pub fn source_of(p: &PinnedApp) -> Option<Source> {
    p.has_source().then(|| Source {
        rev: p.rev.clone(),
        nar_hash: p.nar_hash.clone(),
    })
}

/// Whether `rev` and `narHash` look like a NixOS flake revision (never an
/// arbitrary string from a caller of `UpdatePinned`).
pub fn valid_pin(rev: &str, nar_hash: &str) -> bool {
    rev.len() >= 7
        && rev.len() <= 64
        && rev.chars().all(|c| c.is_ascii_hexdigit())
        && nar_hash.starts_with("sha256-")
        && nar_hash.len() >= 20
        && nar_hash.len() <= 128
        && nar_hash
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=-_".contains(c))
}

/// What a pinned row's check says (R3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinnedCheck {
    /// A newer version was found; `next` is the pin entry to install it
    /// with (for a NixOS package or recipe, the newest Gimbal OS's package
    /// set; for the others, just the version).
    Available {
        from: String,
        to: String,
        next: Option<PinnedApp>,
    },
    UpToDate {
        version: String,
    },
    Failed(String),
}

impl PinnedCheck {
    /// "Update available: 2.4.2 → 2.5.3" or "Up to date (2.4.2)".
    pub fn line(&self) -> String {
        match self {
            PinnedCheck::Available { from, to, .. } => {
                format!("Update available: {from} → {to}")
            }
            PinnedCheck::UpToDate { version } if version.is_empty() => "Up to date".into(),
            PinnedCheck::UpToDate { version } => format!("Up to date ({version})"),
            PinnedCheck::Failed(why) => format!("Couldn't check for an update: {why}"),
        }
    }

    pub fn available(&self) -> bool {
        matches!(self, PinnedCheck::Available { .. })
    }
}

/// The check's answer when both versions are already known: `available` is
/// the newer version the source found (`None` means it's up to date).
pub fn check_known(from: &str, available: Option<String>, next: Option<PinnedApp>) -> PinnedCheck {
    match available.filter(|to| !to.is_empty() && to != from) {
        Some(to) => PinnedCheck::Available {
            from: from.to_string(),
            to,
            next,
        },
        None => PinnedCheck::UpToDate {
            version: from.to_string(),
        },
    }
}

/// Whether `new` is newer than `old` for a NixOS app's version strings.
pub fn newer_version(new: &str, old: &str) -> bool {
    if new.is_empty() || old.is_empty() || new == old {
        return false;
    }
    crate::versions::compare_versions(new, old) == std::cmp::Ordering::Greater
}

/// The per-app check for a NixOS app, recipe or install command: compare
/// the pinned version with the newest Gimbal OS's index, and name the
/// newest package set for R4's Update.
pub fn check_system(installed: &str, newest: &Index, apps: &Apps, id: &str) -> PinnedCheck {
    if let Some(t) = apps.translated(id) {
        return check_translated(installed, newest, t);
    }
    let Some((input, target)) = newest_for(newest, apps, id) else {
        return PinnedCheck::Failed("Gimbal doesn't know this app's newest version.".into());
    };
    let source = newest
        .inputs
        .get(input)
        .filter(|s| valid_pin(&s.rev, &s.nar_hash))
        .map(|s| PinnedApp {
            rev: s.rev.clone(),
            nar_hash: s.nar_hash.clone(),
            version: target.clone(),
        });
    if newer_version(&target, installed) {
        PinnedCheck::Available {
            from: installed.to_string(),
            to: target,
            next: source,
        }
    } else {
        PinnedCheck::UpToDate {
            version: installed.to_string(),
        }
    }
}

/// An install command's check (M45 F4): compare each package's version
/// with the newest Gimbal OS's set, naming only the packages that are newer.
fn check_translated(
    installed: &str,
    newest: &Index,
    app: &crate::apps::TranslatedApp,
) -> PinnedCheck {
    let target_pkgs = translated_packages(newest, app);
    let target = format_packages(&target_pkgs);
    let old_pkgs = parse_package_versions(installed);
    let mut changes: Vec<(String, String, String)> = Vec::new();
    for (name, new_v) in &target_pkgs {
        let Some(old_v) = old_pkgs.get(name) else {
            continue;
        };
        if newer_version(new_v, old_v) {
            changes.push((name.clone(), old_v.clone(), new_v.clone()));
        }
    }
    if !changes.is_empty() {
        let (from, to) = if changes.len() == 1 {
            let (name, old_v, new_v) = &changes[0];
            (format!("{name} {old_v}"), new_v.clone())
        } else {
            (
                changes
                    .iter()
                    .map(|(n, o, _)| format!("{n} {o}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                changes
                    .iter()
                    .map(|(n, _, v)| format!("{n} {v}"))
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        };
        let source = newest
            .inputs
            .get(INPUT_NIXPKGS)
            .filter(|s| valid_pin(&s.rev, &s.nar_hash))
            .map(|s| PinnedApp {
                rev: s.rev.clone(),
                nar_hash: s.nar_hash.clone(),
                version: target,
            });
        PinnedCheck::Available {
            from,
            to,
            next: source,
        }
    } else {
        PinnedCheck::UpToDate {
            version: installed.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{DebApp, NixApp, RecipeApp, TranslatedApp};
    use crate::nixindex::{Entry, Recipe};

    #[test]
    fn the_file_round_trips_and_keeps_its_schema() {
        let mut p = Pinned::new();
        p.insert(
            "discord".into(),
            PinnedApp {
                rev: "a349d4b3ce421fa2a68b233bf13609665ebf0884".into(),
                nar_hash: "sha256-CiN1yJeCXmymj87irCF6TEvUCqZU7dRwN0C91bQ5t/Y=".into(),
                version: "1.0.171".into(),
            },
        );
        p.insert(
            "zoom".into(),
            PinnedApp {
                rev: String::new(),
                nar_hash: String::new(),
                version: "7.2.5".into(),
            },
        );
        let text = to_json(&p);
        assert!(text.contains("\"narHash\""));
        assert_eq!(parse(Some(&text)), p);
        assert!(parse(Some("junk")).is_empty());
        let (back, log) = parse_checked(Some("not json"));
        assert!(back.is_empty());
        assert!(log.unwrap().contains(FILE_NAME));
        assert!(p["discord"].has_source());
        assert!(!p["zoom"].has_source());
    }

    #[test]
    fn the_lock_gives_each_input_and_the_index_wins() {
        let lock = r#"{"root":"root","nodes":{
          "root":{"inputs":{"gimbal":"gimbal"}},
          "gimbal":{"inputs":{"nixpkgs":"nixpkgs","nixpkgs-unstable":"nixpkgs-unstable_2","nixpkgs-docker":"nixpkgs-docker","nixpkgs-tailscale":"nixpkgs-tailscale","nixpkgs-r":"nixpkgs-r"}},
          "nixpkgs":{"locked":{"rev":"58ac2f0","narHash":"sha256-n"}},
          "nixpkgs-unstable_2":{"locked":{"rev":"a349d4b","narHash":"sha256-u"}},
          "nixpkgs-docker":{"locked":{"rev":"a349d4b","narHash":"sha256-d"}},
          "nixpkgs-tailscale":{"locked":{"rev":"a349d4b","narHash":"sha256-t"}},
          "nixpkgs-r":{"locked":{"rev":"9215894","narHash":"sha256-r"}}}}"#;
        let inputs = parse_inputs(lock);
        assert_eq!(inputs["nixpkgs"].rev, "58ac2f0");
        assert_eq!(inputs["nixpkgs-unstable"].nar_hash, "sha256-u");
        assert_eq!(inputs["nixpkgs-docker"].nar_hash, "sha256-d");
        assert_eq!(inputs["nixpkgs-tailscale"].nar_hash, "sha256-t");
        assert_eq!(inputs["nixpkgs-r"].rev, "9215894");
        assert!(parse_inputs("junk").is_empty());
    }

    fn sample_apps() -> Apps {
        Apps {
            version: 1,
            nixpkgs: vec![
                NixApp {
                    attr: "discord".into(),
                    name: "Discord".into(),
                    version: "1.0.168".into(),
                    channel: Some(Channel::Latest),
                    ..NixApp::default()
                },
                NixApp {
                    attr: "uv".into(),
                    name: "uv".into(),
                    version: "0.13.10".into(),
                    ..NixApp::default()
                },
            ],
            recipes: vec![
                RecipeApp {
                    id: "docker".into(),
                    name: "Docker".into(),
                    users: vec!["kyle".into()],
                    instead_of: String::new(),
                    channel: None,
                },
                RecipeApp {
                    id: "ollama".into(),
                    name: "Ollama".into(),
                    users: vec!["kyle".into()],
                    instead_of: String::new(),
                    channel: Some(Channel::Latest),
                },
            ],
            debs: vec![DebApp {
                id: "zoom".into(),
                version: "7.2.5".into(),
                ..DebApp::default()
            }],
            translated: vec![TranslatedApp {
                id: "command-test".into(),
                name: "Test".into(),
                instead_of: String::new(),
                debs: vec!["jq".into(), "ripgrep".into()],
                packages: vec![],
                libraries: vec![],
            }],
            ..Apps::default()
        }
    }

    fn sample_index() -> Index {
        Index {
            version: 1,
            apps: BTreeMap::from([
                (
                    "discord".to_string(),
                    Entry {
                        attr: "discord".into(),
                        name: "Discord".into(),
                        version: "1.0.168".into(),
                        latest_version: "1.0.171".into(),
                        ..Entry::default()
                    },
                ),
                (
                    "uv".to_string(),
                    Entry {
                        attr: "uv".into(),
                        name: "uv".into(),
                        version: "0.13.10".into(),
                        latest_version: "0.13.10".into(),
                        ..Entry::default()
                    },
                ),
            ]),
            recipes: BTreeMap::from([
                (
                    "docker".to_string(),
                    Recipe {
                        name: "Docker".into(),
                        version: "29.9.3".into(),
                        ..Recipe::default()
                    },
                ),
                (
                    "ollama".to_string(),
                    Recipe {
                        name: "Ollama".into(),
                        package: "ollama-vulkan".into(),
                        version: "0.40.17".into(),
                        latest_version: "0.40.19".into(),
                        ..Recipe::default()
                    },
                ),
            ]),
            deb_packages: BTreeMap::from([
                (
                    "jq".to_string(),
                    crate::nixindex::DebPackage {
                        kind: "program".into(),
                        provides: vec!["jq-1.7.1".into()],
                        ..Default::default()
                    },
                ),
                (
                    "ripgrep".to_string(),
                    crate::nixindex::DebPackage {
                        kind: "program".into(),
                        provides: vec!["ripgrep-14.1.1".into()],
                        packages: vec![crate::nixindex::PackageVersion {
                            name: "ripgrep".into(),
                            version: "14.1.1".into(),
                        }],
                    },
                ),
            ]),
            inputs: BTreeMap::from([
                (
                    INPUT_UNSTABLE.to_string(),
                    Source {
                        rev: "a349d4b3ce421fa2a68b233bf13609665ebf0884".into(),
                        nar_hash: "sha256-CiN1yJeCXmymj87irCF6TEvUCqZU7dRwN0C91bQ5t/Y=".into(),
                    },
                ),
                (
                    INPUT_NIXPKGS.to_string(),
                    Source {
                        rev: "58ac2f0e900fb9d4929b18f4e4c5864aeabeb978".into(),
                        nar_hash: "sha256-cYyke1a3amlesLdu33moyhg7741pkxk5mSHfta6kYyo=".into(),
                    },
                ),
            ]),
            ..Index::default()
        }
    }

    #[test]
    fn each_kind_takes_its_own_input() {
        let apps = sample_apps();
        let index = sample_index();
        assert_eq!(input_for(&apps, "discord", &index), Some(INPUT_UNSTABLE));
        assert_eq!(input_for(&apps, "uv", &index), Some(INPUT_NIXPKGS));
        assert_eq!(input_for(&apps, "docker", &index), Some(INPUT_DOCKER));
        assert_eq!(input_for(&apps, "ollama", &index), Some(INPUT_UNSTABLE));
        assert_eq!(
            input_for(&apps, "command-test", &index),
            Some(INPUT_NIXPKGS)
        );
        assert_eq!(input_for(&apps, "zoom", &index), None);
        let inputs = BTreeMap::from([
            (
                INPUT_UNSTABLE.to_string(),
                Source {
                    rev: "aaa".into(),
                    nar_hash: "sha256-u".into(),
                },
            ),
            (
                INPUT_NIXPKGS.to_string(),
                Source {
                    rev: "bbb".into(),
                    nar_hash: "sha256-n".into(),
                },
            ),
        ]);
        let no_held = crate::versions::Held::new();
        let e = entry_for(&apps, &index, &inputs, &no_held, "discord").unwrap();
        assert_eq!((e.rev.as_str(), e.version.as_str()), ("aaa", "1.0.171"));
        let e = entry_for(&apps, &index, &inputs, &no_held, "zoom").unwrap();
        assert_eq!((e.rev.as_str(), e.version.as_str()), ("", "7.2.5"));
        assert!(
            entry_for(&apps, &index, &inputs, &no_held, "docker").is_err(),
            "no docker input in this lock"
        );
    }

    #[test]
    fn a_held_app_pins_to_its_held_revision_and_version() {
        let apps = sample_apps();
        let index = sample_index();
        let inputs = BTreeMap::from([
            (
                INPUT_UNSTABLE.to_string(),
                Source {
                    rev: "a349d4b3ce421fa2a68b233bf13609665ebf0884".into(),
                    nar_hash: "sha256-CiN1yJeCXmymj87irCF6TEvUCqZU7dRwN0C91bQ5t/Y=".into(),
                },
            ),
            (
                INPUT_NIXPKGS.to_string(),
                Source {
                    rev: "58ac2f0e900fb9d4929b18f4e4c5864aeabeb978".into(),
                    nar_hash: "sha256-cYyke1a3amlesLdu33moyhg7741pkxk5mSHfta6kYyo=".into(),
                },
            ),
        ]);
        let mut held = crate::versions::Held::new();
        held.insert(
            "discord".into(),
            crate::versions::HeldApp {
                rev: "3333333333333333333333333333333333333333".into(),
                nar_hash: "sha256-held".into(),
                why: "x".into(),
                name: "Discord".into(),
                version: "1.0.160".into(),
            },
        );
        let e = entry_for(&apps, &index, &inputs, &held, "discord").unwrap();
        assert_eq!(
            (e.rev.as_str(), e.nar_hash.as_str(), e.version.as_str()),
            (
                "3333333333333333333333333333333333333333",
                "sha256-held",
                "1.0.160"
            ),
            "a held app keeps the revision and version it was running"
        );
        // A stable app isn't affected by another app's hold.
        let e = entry_for(&apps, &index, &inputs, &held, "command-test").unwrap();
        assert_eq!(e.rev, "58ac2f0e900fb9d4929b18f4e4c5864aeabeb978");
    }

    #[test]
    fn the_system_check_finds_a_newer_version_and_its_source() {
        let apps = sample_apps();
        let index = sample_index();
        let c = check_system("1.0.168", &index, &apps, "discord");
        match &c {
            PinnedCheck::Available { from, to, next } => {
                assert_eq!((from.as_str(), to.as_str()), ("1.0.168", "1.0.171"));
                let next = next.as_ref().unwrap();
                assert_eq!(next.rev, "a349d4b3ce421fa2a68b233bf13609665ebf0884");
                assert_eq!(next.version, "1.0.171");
                assert!(valid_pin(&next.rev, &next.nar_hash));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(c.line(), "Update available: 1.0.168 → 1.0.171");
        let up = check_system("1.0.171", &index, &apps, "discord");
        assert_eq!(up.line(), "Up to date (1.0.171)");
        let r = check_system("0.40.17", &index, &apps, "ollama");
        assert!(r.available());
        let t = check_system("jq 1.7.0, ripgrep 14.1.1", &index, &apps, "command-test");
        assert_eq!(t.line(), "Update available: jq 1.7.0 → 1.7.1");
        let up = check_system("jq 1.7.1, ripgrep 14.1.1", &index, &apps, "command-test");
        assert_eq!(up.line(), "Up to date (jq 1.7.1, ripgrep 14.1.1)");
        // The legacy name-with-hyphen form still reads.
        let legacy = check_system("jq-1.7.0, ripgrep-14.1.1", &index, &apps, "command-test");
        assert_eq!(legacy.line(), "Update available: jq 1.7.0 → 1.7.1");
        assert!(!valid_pin("abc", "sha256-x"));
        assert!(!valid_pin("a349d4b3", "not-a-hash"));
    }

    #[test]
    fn translated_versions_use_names_and_versions_and_name_what_changed() {
        let apps = sample_apps();
        let mut newest = sample_index();
        newest.deb_packages.get_mut("ripgrep").unwrap().packages =
            vec![crate::nixindex::PackageVersion {
                name: "ripgrep".into(),
                version: "14.2.0".into(),
            }];
        let t = apps.translated("command-test").unwrap();
        assert_eq!(translated_version(&newest, t), "jq 1.7.1, ripgrep 14.2.0");
        let c = check_system("jq 1.7.1, ripgrep 14.1.1", &newest, &apps, "command-test");
        assert_eq!(c.line(), "Update available: ripgrep 14.1.1 → 14.2.0");
        match &c {
            PinnedCheck::Available { next, .. } => {
                let next = next.as_ref().expect("the newest nixpkgs set");
                assert_eq!(next.version, "jq 1.7.1, ripgrep 14.2.0");
                assert_eq!(next.rev, "58ac2f0e900fb9d4929b18f4e4c5864aeabeb978");
            }
            other => panic!("{other:?}"),
        }
        // Both newer: each one is named.
        newest.deb_packages.get_mut("jq").unwrap().provides = vec!["jq-1.8.0".into()];
        newest.deb_packages.get_mut("jq").unwrap().packages =
            vec![crate::nixindex::PackageVersion {
                name: "jq".into(),
                version: "1.8.0".into(),
            }];
        let both = check_system("jq 1.7.1, ripgrep 14.1.1", &newest, &apps, "command-test");
        assert_eq!(
            both.line(),
            "Update available: jq 1.7.1, ripgrep 14.1.1 → jq 1.8.0, ripgrep 14.2.0"
        );
        assert_eq!(
            parse_package_versions("jq 1.7.1, ripgrep 14.1.1")["jq"],
            "1.7.1"
        );
        assert_eq!(parse_package_versions("jq-1.7.1")["jq"], "1.7.1");
    }
}
