// SPDX-License-Identifier: GPL-3.0-or-later
//! "Most up to date" or "Stable" (gimbal-manager-prompts/M41-most-up-to-
//! date-or-stable.md; D19, "apps roll, the system doesn't"). No I/O.
//!
//! - The person's default: `~/.config/gimbal-manager/settings.json`,
//!   `{"version": 1, "installVersions": "latest" | "stable"}`. A missing,
//!   broken or newer file means "I want the most up to date" (decision 1).
//! - Each NixOS app and recipe with a package keeps its own track in
//!   `apps.json` (`gm_core::apps::Channel`); an entry with none is stable
//!   (decision 6).
//! - Held apps (decision 5): gimbald's `/etc/nixos/apps-held.json` names the
//!   apps whose newer version didn't build, kept at the version they had.
//! - The words: the UI never says "unstable" or "rolling".

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::apps::{Apps, Channel};
use crate::nixindex::Index;
use crate::packages::PackageList;

/// The schema this code reads and writes.
pub const SCHEMA: u32 = 1;

/// The person's settings file, in `~/.config/gimbal-manager`.
pub const FILE_NAME: &str = "settings.json";

/// gimbald's held apps, beside `apps.json`.
pub const HELD_FILE: &str = "apps-held.json";

/// Where installed systems keep it.
pub const HELD_PATH: &str = "/etc/nixos/apps-held.json";

/// The two choices, as the UI says them.
pub const LATEST: &str = "Most up to date";
pub const STABLE: &str = "Stable";

/// The Library's row for the person's default (B1).
pub const DEFAULT_TITLE: &str = "When you install an app";
pub const PREFER_LATEST: &str = "I want the most up to date";
pub const PREFER_STABLE: &str = "I prefer stable releases";
pub const DEFAULT_LINE: &str = "Most up to date gets new versions within a week or so. Stable gets only fixes until Gimbal OS's next big update.";

/// "Most up to date" / "Stable".
pub fn word(channel: Channel) -> &'static str {
    match channel {
        Channel::Latest => LATEST,
        Channel::Stable => STABLE,
    }
}

/// "I want the most up to date" / "I prefer stable releases".
pub fn preference(channel: Channel) -> &'static str {
    match channel {
        Channel::Latest => PREFER_LATEST,
        Channel::Stable => PREFER_STABLE,
    }
}

/// "Most up to date · 2.5.3".
pub fn track_label(channel: Channel, version: &str) -> String {
    if version.is_empty() {
        word(channel).to_string()
    } else {
        format!("{} · {version}", word(channel))
    }
}

/// The person's settings (decision 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub version: u32,
    /// The default for new installs.
    #[serde(default = "latest")]
    pub install_versions: Channel,
    /// The card for apps installed before M41 (decision 6): the apps it
    /// listed when the person chose "Not now". It comes back only when an
    /// app not in this list has a newer version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_now: Vec<String>,
    /// M50 B7: "Try the app before installing it": the screener's trial
    /// launch (on unless turned off).
    #[serde(default = "yes")]
    pub try_apps: bool,
}

fn yes() -> bool {
    true
}

fn latest() -> Channel {
    Channel::Latest
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            version: SCHEMA,
            install_versions: Channel::Latest,
            not_now: Vec::new(),
            try_apps: true,
        }
    }
}

impl Settings {
    /// Reads the file's text. Missing, unreadable or newer: the defaults
    /// ("I want the most up to date"), with the line to log when the file
    /// wasn't used.
    pub fn parse(text: Option<&str>) -> (Settings, Option<String>) {
        let Some(text) = text else {
            return (Settings::default(), None);
        };
        match serde_json::from_str::<Settings>(text) {
            Ok(s) if s.version > SCHEMA => (
                Settings::default(),
                Some(format!(
                    "{FILE_NAME} uses schema {}, newer than this Gimbal Manager understands; using the defaults",
                    s.version
                )),
            ),
            Ok(s) => (s, None),
            Err(e) => (
                Settings::default(),
                Some(format!(
                    "{FILE_NAME} can't be read ({e}); using the defaults"
                )),
            ),
        }
    }

    pub fn to_json(&self) -> String {
        let mut t = serde_json::to_string_pretty(self).expect("settings serialize");
        t.push('\n');
        t
    }
}

/// Nix's `builtins.compareVersions`: components are runs of digits or of
/// other characters, `.` and `-` separate; numbers compare as numbers and
/// sort after words, except that a missing part and "pre" sort first.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn parts(v: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let b = v.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'.' || b[i] == b'-' {
                i += 1;
                continue;
            }
            let start = i;
            let digit = b[i].is_ascii_digit();
            while i < b.len() && b[i] != b'.' && b[i] != b'-' && b[i].is_ascii_digit() == digit {
                i += 1;
            }
            out.push(&v[start..i]);
        }
        out
    }
    fn num(c: &str) -> Option<u128> {
        (!c.is_empty() && c.bytes().all(|b| b.is_ascii_digit()))
            .then(|| c.parse().ok())
            .flatten()
    }
    fn lt(c1: &str, c2: &str) -> bool {
        match (num(c1), num(c2)) {
            (Some(n1), Some(n2)) => n1 < n2,
            _ if c1.is_empty() && num(c2).is_some() => true,
            _ if c1 == "pre" && c2 != "pre" => true,
            _ if c2 == "pre" => false,
            (Some(_), None) => false,
            (None, Some(_)) => true,
            (None, None) => c1 < c2,
        }
    }
    let (pa, pb) = (parts(a), parts(b));
    for i in 0..pa.len().max(pb.len()) {
        let c1 = pa.get(i).copied().unwrap_or("");
        let c2 = pb.get(i).copied().unwrap_or("");
        if lt(c1, c2) {
            return Ordering::Less;
        }
        if lt(c2, c1) {
            return Ordering::Greater;
        }
    }
    Ordering::Equal
}

/// Whether `latest` is a newer version than `stable` (the rolling branch
/// can be behind a 26.11 backport: Mullvad Browser 16.0.4 against 16.0.3,
/// Dec 13, 2026).
pub fn newer(latest: &str, stable: &str) -> bool {
    !latest.is_empty()
        && !stable.is_empty()
        && compare_versions(latest, stable) == Ordering::Greater
}

/// An app's two versions, from the index or the package list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Versions {
    pub stable: String,
    /// Empty when the rolling builds don't have it (then only stable is
    /// offered).
    pub latest: String,
}

impl Versions {
    pub fn of(&self, channel: Channel) -> &str {
        match channel {
            Channel::Latest if !self.latest.is_empty() => &self.latest,
            _ => &self.stable,
        }
    }

    /// Whether the two differ, so both are offered side by side.
    pub fn differ(&self) -> bool {
        !self.latest.is_empty() && self.latest != self.stable
    }
}

/// The versions of a NixOS app (`attr`) or a recipe (`id`, by its
/// package), when it offers the choice at all: never for R (D18) or
/// recipes without a package (Docker, Tailscale, R, Maya: HANDOFF-21,
/// HANDOFF-16, HANDOFF-20). The hand lists' index first, then the package
/// list.
pub fn versions_for(
    id: &str,
    recipe: bool,
    index: &Index,
    packages: &PackageList,
) -> Option<Versions> {
    if recipe {
        let r = index.recipes.get(id)?;
        if r.package.is_empty() {
            return None;
        }
        return Some(Versions {
            stable: r.version.clone(),
            latest: r.latest_version.clone(),
        });
    }
    if index.no_choice.iter().any(|a| a == id) || id == "R" {
        return None;
    }
    if let Some(e) = index.by_attr(id) {
        return Some(Versions {
            stable: e.version.clone(),
            latest: if e.latest_version.is_empty() && index_predates(index) {
                packages.latest_version(id).unwrap_or_default()
            } else {
                e.latest_version.clone()
            },
        });
    }
    let p = packages.get(id)?;
    Some(Versions {
        stable: p.version.clone(),
        latest: packages.latest_version(id).unwrap_or_default(),
    })
}

/// An index written before M41 has no `noChoice` (and no latest versions).
fn index_predates(index: &Index) -> bool {
    index.no_choice.is_empty()
}

/// What an app page's NixOS row offers before installing (B2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// The choices in order, most up to date first: (track, its label).
    pub choices: Vec<(Channel, String)>,
    /// The person's default, preselected.
    pub preselected: Channel,
    /// The two versions are the same: the row shows the default's version
    /// and only a small "Version: Most up to date ▾" picker.
    pub same: bool,
}

pub fn offer(v: &Versions, default: Channel) -> Offer {
    let latest = if v.latest.is_empty() {
        &v.stable
    } else {
        &v.latest
    };
    Offer {
        choices: vec![
            (Channel::Latest, track_label(Channel::Latest, latest)),
            (Channel::Stable, track_label(Channel::Stable, &v.stable)),
        ],
        preselected: default,
        same: !v.differ(),
    }
}

/// "Version: Most up to date" for the small picker when both are the same.
pub fn picker_label(channel: Channel) -> String {
    format!("Version: {}", word(channel))
}

/// The Library row's subtitle part for an installed app's track (B3): only
/// when it differs from the person's default.
pub fn library_note(track: Channel, default: Channel) -> Option<&'static str> {
    (track != default).then(|| word(track))
}

/// "Switch to stable" / "Switch to most up to date" (B3).
pub fn switch_label(to: Channel) -> &'static str {
    match to {
        Channel::Latest => "Switch to most up to date",
        Channel::Stable => "Switch to stable",
    }
}

/// One app for the card (decision 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Newer {
    /// The attribute or recipe id.
    pub id: String,
    pub name: String,
    pub stable: String,
    pub latest: String,
}

/// The apps installed before M41 (no track in `apps.json`) whose most
/// up-to-date version is newer: the card's list, by name.
pub fn card_list(apps: &Apps, index: &Index, packages: &PackageList) -> Vec<Newer> {
    let mut out = Vec::new();
    let mut push = |id: &str, name: &str, recipe: bool| {
        if let Some(v) = versions_for(id, recipe, index, packages)
            && newer(&v.latest, &v.stable)
        {
            out.push(Newer {
                id: id.to_string(),
                name: name.to_string(),
                stable: v.stable,
                latest: v.latest,
            });
        }
    };
    for n in apps.nixpkgs.iter().filter(|n| n.channel.is_none()) {
        push(&n.attr, &n.name, false);
    }
    for r in apps.recipes.iter().filter(|r| r.channel.is_none()) {
        push(&r.id, &r.name, true);
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// Whether the card shows: there's something to switch, and "Not now"
/// wasn't chosen for exactly these apps (an app not in `not_now` brings it
/// back).
pub fn card_shows(list: &[Newer], not_now: &[String]) -> bool {
    !list.is_empty() && list.iter().any(|n| !not_now.contains(&n.id))
}

/// "5 apps have newer versions. Use the most up to date versions?"
pub fn card_title(n: usize) -> String {
    if n == 1 {
        "1 app has a newer version. Use the most up-to-date version?".into()
    } else {
        format!("{n} apps have newer versions. Use the most up to date versions?")
    }
}

/// "OrcaSlicer 2.4.2 → 2.5.3" for the card's list.
pub fn card_line(n: &Newer) -> String {
    format!("{} {} → {}", n.name, n.stable, n.latest)
}

/// One held app (decision 5), as gimbald writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldApp {
    /// The rolling revision it stays on, and its NAR hash (apps.nix
    /// fetches it purely).
    pub rev: String,
    pub nar_hash: String,
    /// The log line that said why.
    #[serde(default)]
    pub why: String,
    /// The app's name and the version it stays at, for the Library.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
}

/// `apps-held.json`: app (attribute or recipe id) -> where it stays.
pub type Held = BTreeMap<String, HeldApp>;

/// The held file's text; missing or unreadable is nothing held.
pub fn parse_held(text: Option<&str>) -> Held {
    text.and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default()
}

pub fn held_json(held: &Held) -> String {
    let mut t = serde_json::to_string_pretty(held).expect("held serialize");
    t.push('\n');
    t
}

/// "OrcaSlicer stays at 2.5.3 this week: the newer version didn't build".
pub fn held_notice(name: &str, h: &HeldApp) -> String {
    let name = if h.name.is_empty() { name } else { &h.name };
    if h.version.is_empty() {
        format!("{name} stays at the version it has this week: the newer version didn't build")
    } else {
        format!(
            "{name} stays at {} this week: the newer version didn't build",
            h.version
        )
    }
}

/// The derivation names a failed Nix build's log names (decision 5): every
/// builder that failed, and every derivation that couldn't be built because
/// one of its dependencies failed ("1 dependencies of derivation '…'
/// failed to build"), so a failure in an app's source fetch or library
/// still points at the app. Names without their hash, like
/// `orca-slicer-2.5.3`.
pub fn failed_names(log: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in log.lines() {
        for marker in [
            "Cannot build '",
            "builder for '",
            "dependencies of derivation '",
        ] {
            let Some(rest) = line.split(marker).nth(1) else {
                continue;
            };
            let Some(path) = rest.split('\'').next() else {
                continue;
            };
            let base = path.rsplit('/').next().unwrap_or("");
            let base = base.strip_suffix(".drv").unwrap_or(base);
            let name = if path.contains("/nix/store/") {
                base.split_once('-').map(|(_, n)| n).unwrap_or("")
            } else {
                base
            };
            if !name.is_empty() && !out.iter().any(|o| o == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

/// Whether a derivation name is a build of package `pname`
/// (`orca-slicer-2.5.3` for `orca-slicer`), not of another package that
/// only starts the same (`orca-slicer-data`).
fn is_build_of(name: &str, pname: &str) -> bool {
    if pname.is_empty() {
        return false;
    }
    if name == pname {
        return true;
    }
    name.strip_prefix(pname)
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|v| v.chars().next())
        .is_some_and(|c| c.is_ascii_digit())
}

/// The most-up-to-date apps a failed build's log blames (decision 5):
/// `candidates` as (id, pname). An app is blamed when a failed derivation
/// is a build of its package. Empty means the failure isn't a
/// most-up-to-date app's, and stays a failure.
pub fn culprits(log: &str, candidates: &[(String, String)]) -> Vec<String> {
    let names = failed_names(log);
    let mut out = Vec::new();
    for (id, pname) in candidates {
        if names
            .iter()
            .any(|n| is_build_of(n, pname) || is_build_of(n, id))
            && !out.contains(id)
        {
            out.push(id.clone());
        }
    }
    out
}

/// The most-up-to-date apps in `apps.json` with the package name a build
/// log calls them by: (id, pname). R never (D18).
pub fn latest_candidates(apps: &Apps, index: &Index) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for n in &apps.nixpkgs {
        if n.track() != Channel::Latest || n.attr == "R" {
            continue;
        }
        let pname = if !n.pname.is_empty() {
            n.pname.clone()
        } else {
            index
                .by_attr(&n.attr)
                .map(|e| e.pname.clone())
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| n.attr.clone())
        };
        out.push((n.attr.clone(), pname));
    }
    for r in &apps.recipes {
        if r.track() != Channel::Latest {
            continue;
        }
        if let Some(rec) = index.recipes.get(&r.id).filter(|x| !x.package.is_empty()) {
            let pname = if rec.pname.is_empty() {
                rec.package.clone()
            } else {
                rec.pname.clone()
            };
            out.push((r.id.clone(), pname));
        }
    }
    out
}

/// Held entries that still apply: the app is installed and most up to
/// date (a removed app, or one switched to stable, needs no hold).
pub fn still_held(held: &Held, apps: &Apps) -> Held {
    held.iter()
        .filter(|(id, _)| apps.channel_of(id) == Some(Channel::Latest))
        .map(|(id, h)| (id.clone(), h.clone()))
        .collect()
}

/// The first line of a failed build's log that says what failed, for the
/// held app's Details.
pub fn why_line(log: &str, pname: &str) -> String {
    log.lines()
        .find(|l| {
            (l.contains("Cannot build '")
                || l.contains("builder for '")
                || l.contains("dependencies of derivation '"))
                && l.contains(pname)
        })
        .or_else(|| log.lines().find(|l| l.contains("error:")))
        .unwrap_or("")
        .trim()
        .chars()
        .take(400)
        .collect()
}

/// The rolling revision an installed system's `flake.lock` pins for
/// Gimbal OS's "Most up to date" apps: the `gimbal` input's
/// `nixpkgs-unstable`, as (rev, narHash). A held app stays on it.
pub fn rolling_rev(lock: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(lock).ok()?;
    let nodes = v.get("nodes")?;
    let root = v.get("root").and_then(|r| r.as_str()).unwrap_or("root");
    let name_of = |node: &str, input: &str| {
        nodes
            .pointer(&format!("/{node}/inputs/{input}"))
            .and_then(|n| n.as_str())
            .map(str::to_string)
    };
    let gimbal = name_of(root, "gimbal").unwrap_or_else(|| "gimbal".into());
    // gimbal-nix's own lock (its checks) has the input at the root.
    let node =
        name_of(&gimbal, "nixpkgs-unstable").or_else(|| name_of(root, "nixpkgs-unstable"))?;
    let locked = nodes.get(&node)?.get("locked")?;
    let s = |k: &str| locked.get(k).and_then(|x| x.as_str()).map(str::to_string);
    Some((s("rev")?, s("narHash")?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{NixApp, RecipeApp};

    #[test]
    fn the_default_is_most_up_to_date_unless_the_file_says_otherwise() {
        let (s, log) = Settings::parse(None);
        assert_eq!(s.install_versions, Channel::Latest);
        assert!(log.is_none());
        let (s, log) = Settings::parse(Some("{broken"));
        assert_eq!(s.install_versions, Channel::Latest);
        assert!(log.unwrap().contains("can't be read"));
        let (s, log) = Settings::parse(Some(r#"{"version": 2, "installVersions": "stable"}"#));
        assert_eq!(
            s.install_versions,
            Channel::Latest,
            "newer schema: defaults"
        );
        assert!(log.unwrap().contains("newer"));
        let (s, _) = Settings::parse(Some(r#"{"version": 1, "installVersions": "stable"}"#));
        assert_eq!(s.install_versions, Channel::Stable);
        let (s, _) = Settings::parse(Some(r#"{"version": 1, "installVersions": "latest"}"#));
        assert_eq!(s.install_versions, Channel::Latest);
        let (s, _) = Settings::parse(Some(r#"{"version": 1}"#));
        assert_eq!(s.install_versions, Channel::Latest);
        let (s, log) = Settings::parse(Some(r#"{"version": 1, "installVersions": "unstable"}"#));
        assert_eq!(s.install_versions, Channel::Latest);
        assert!(log.is_some(), "an unknown value is a broken file");
        let back = Settings::parse(Some(&s.to_json())).0;
        assert_eq!(back, s);
        assert!(!Settings::default().to_json().contains("notNow"));
    }

    #[test]
    fn versions_compare_like_nix() {
        use Ordering::*;
        assert_eq!(compare_versions("2.5.3", "2.4.2"), Greater);
        assert_eq!(compare_versions("16.0.3", "16.0.4"), Less);
        assert_eq!(compare_versions("1.0.171", "1.0.168"), Greater);
        assert_eq!(compare_versions("3.10.0", "3.9.1"), Greater);
        assert_eq!(compare_versions("1.0", "1.0"), Equal);
        assert_eq!(compare_versions("1.0pre1", "1.0"), Less);
        assert_eq!(compare_versions("2.0", "2.0.1"), Less);
        assert_eq!(compare_versions("2.0a", "2.0"), Greater);
        assert_eq!(compare_versions("2.0", "2.0a"), Less);
        assert_eq!(
            compare_versions("0-unstable-2026-11-22", "0-unstable-2026-11-19"),
            Greater
        );
        assert!(newer("2.5.3", "2.4.2"));
        assert!(!newer("16.0.3", "16.0.4"));
        assert!(!newer("", "1"));
        assert!(!newer("1.0", "1.0"));
    }

    fn index() -> Index {
        Index::parse(Some(
            r#"{"version": 1, "noChoice": ["R"],
              "apps": {"orca-slicer": {"attr": "orca-slicer", "name": "OrcaSlicer", "version": "2.4.2", "latestVersion": "2.5.3", "pname": "orca-slicer"},
                       "zoom": {"attr": "zoom-us", "name": "Zoom", "version": "7.2.5", "latestVersion": "7.2.5", "pname": "zoom"},
                       "r-base": {"attr": "R", "name": "R", "version": "4.6.1", "latestVersion": "4.6.2", "pname": "R"},
                       "mb": {"attr": "mullvad-browser", "name": "Mullvad Browser", "version": "16.0.4", "latestVersion": "16.0.3"}},
              "recipes": {"ollama": {"name": "Ollama", "package": "ollama-vulkan", "version": "0.40.17", "latestVersion": "0.40.19", "pname": "ollama"},
                          "steam": {"name": "Steam", "package": "steam", "version": "1.0.0.87", "latestVersion": "1.0.0.87", "pname": "steam"},
                          "docker": {"name": "Docker"}}}"#,
        ))
    }

    fn packages() -> PackageList {
        PackageList::parse(Some(
            r#"{"version":1,"rev":"a","latestRev":"b","packages":{
"opencode":["opencode","2.3.0","","","opencode",0],
"uv":["uv","0.13.10","","","uv",0],
"discord":["discord","1.0.168","","","discord",1]},
"latest":{"opencode":"2.4.4","discord":"1.0.171"}}"#,
        ))
    }

    #[test]
    fn which_kinds_and_recipes_get_the_choice() {
        let (i, p) = (index(), packages());
        let v = versions_for("orca-slicer", false, &i, &p).unwrap();
        assert_eq!((v.stable.as_str(), v.latest.as_str()), ("2.4.2", "2.5.3"));
        assert!(v.differ());
        assert!(versions_for("R", false, &i, &p).is_none(), "R never (D18)");
        let v = versions_for("opencode", false, &i, &p).unwrap();
        assert_eq!(v.latest, "2.4.4");
        let v = versions_for("uv", false, &i, &p).unwrap();
        assert_eq!(v.latest, "0.13.10", "no entry in latest: the same version");
        assert!(!v.differ());
        assert!(versions_for("nothing", false, &i, &p).is_none());
        let v = versions_for("ollama", true, &i, &p).unwrap();
        assert_eq!(
            (v.stable.as_str(), v.latest.as_str()),
            ("0.40.17", "0.40.19")
        );
        assert!(
            versions_for("docker", true, &i, &p).is_none(),
            "always rolling"
        );
        assert!(versions_for("maya", true, &i, &p).is_none());
    }

    #[test]
    fn the_row_offers_both_when_they_differ_and_a_picker_when_not() {
        let v = Versions {
            stable: "2.4.2".into(),
            latest: "2.5.3".into(),
        };
        let o = offer(&v, Channel::Latest);
        assert!(!o.same);
        assert_eq!(
            o.choices,
            vec![
                (Channel::Latest, "Most up to date · 2.5.3".to_string()),
                (Channel::Stable, "Stable · 2.4.2".to_string())
            ]
        );
        assert_eq!(o.preselected, Channel::Latest);
        assert_eq!(offer(&v, Channel::Stable).preselected, Channel::Stable);
        let same = Versions {
            stable: "1.0".into(),
            latest: "1.0".into(),
        };
        let o = offer(&same, Channel::Stable);
        assert!(o.same);
        assert_eq!(o.preselected, Channel::Stable);
        assert_eq!(picker_label(Channel::Latest), "Version: Most up to date");
        assert_eq!(same.of(Channel::Latest), "1.0");
        let missing = Versions {
            stable: "1.0".into(),
            latest: String::new(),
        };
        assert!(!missing.differ());
        assert_eq!(missing.of(Channel::Latest), "1.0");
        for (_, label) in offer(&v, Channel::Latest).choices {
            let l = label.to_lowercase();
            assert!(!l.contains("unstable") && !l.contains("rolling"));
        }
        assert_eq!(
            library_note(Channel::Stable, Channel::Latest),
            Some("Stable")
        );
        assert_eq!(library_note(Channel::Latest, Channel::Latest), None);
        assert_eq!(
            library_note(Channel::Latest, Channel::Stable),
            Some("Most up to date")
        );
    }

    fn installed() -> Apps {
        let nix = |attr: &str, name: &str, channel: Option<Channel>| NixApp {
            attr: attr.into(),
            name: name.into(),
            channel,
            ..NixApp::default()
        };
        Apps {
            nixpkgs: vec![
                nix("R", "R", None),
                nix("discord", "Discord", None),
                nix("mullvad-browser", "Mullvad Browser", None),
                nix("opencode", "OpenCode", Some(Channel::Stable)),
                nix("orca-slicer", "OrcaSlicer", None),
                nix("uv", "uv", None),
                nix("zoom-us", "Zoom", None),
            ],
            recipes: vec![
                RecipeApp {
                    id: "ollama".into(),
                    name: "Ollama".into(),
                    users: vec!["kyle".into()],
                    instead_of: String::new(),
                    channel: None,
                },
                RecipeApp {
                    id: "docker".into(),
                    name: "Docker".into(),
                    users: vec!["kyle".into()],
                    instead_of: String::new(),
                    channel: None,
                },
            ],
            ..Apps::default()
        }
    }

    #[test]
    fn the_card_lists_only_untracked_apps_with_a_newer_version() {
        let list = card_list(&installed(), &index(), &packages());
        let ids: Vec<&str> = list.iter().map(|n| n.id.as_str()).collect();
        // Not R (D18), not Mullvad Browser (older on the rolling builds),
        // not OpenCode (already chosen), not uv or Zoom (the same), not
        // Docker (no choice).
        assert_eq!(ids, vec!["discord", "ollama", "orca-slicer"]);
        assert_eq!(card_line(&list[2]), "OrcaSlicer 2.4.2 → 2.5.3");
        assert_eq!(
            card_title(5),
            "5 apps have newer versions. Use the most up to date versions?"
        );
        assert!(card_title(1).starts_with("1 app has"));
        assert!(card_shows(&list, &[]));
        let seen: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        assert!(!card_shows(&list, &seen), "Not now hides it");
        assert!(
            card_shows(&list, &seen[..2]),
            "an app not in the list brings it back"
        );
        assert!(!card_shows(&[], &[]));
    }

    #[test]
    fn a_held_app_says_so_and_the_file_round_trips() {
        let text = r#"{"orca-slicer": {"rev": "abc", "narHash": "sha256-x", "why": "error: builder for 'x' failed", "name": "OrcaSlicer", "version": "2.5.3"}}"#;
        let held = parse_held(Some(text));
        let h = &held["orca-slicer"];
        assert_eq!(
            held_notice("orca-slicer", h),
            "OrcaSlicer stays at 2.5.3 this week: the newer version didn't build"
        );
        assert_eq!(parse_held(Some(&held_json(&held))), held);
        assert!(parse_held(Some("nope")).is_empty());
        assert!(parse_held(None).is_empty());
        let mut apps = installed();
        apps.set_channel("orca-slicer", Channel::Latest);
        assert_eq!(still_held(&held, &apps).len(), 1);
        apps.set_channel("orca-slicer", Channel::Stable);
        assert!(still_held(&held, &apps).is_empty(), "stable is never held");
    }

    #[test]
    fn a_failed_build_is_blamed_on_the_latest_apps_in_its_chain() {
        let log = "\
building '/nix/store/aaa-orca-slicer-2.5.3.drv'...
error: builder for '/nix/store/bbb-OrcaSlicer-src-2.5.3.tar.gz.drv' failed with exit code 1
error: 1 dependencies of derivation '/nix/store/ccc-orca-slicer-2.5.3.drv' failed to build
error: 1 dependencies of derivation '/nix/store/ddd-system-path.drv' failed to build
error: 1 dependencies of derivation '/nix/store/eee-nixos-system-gimbal-26.11.drv' failed to build";
        assert_eq!(
            failed_names(log),
            vec![
                "OrcaSlicer-src-2.5.3.tar.gz",
                "orca-slicer-2.5.3",
                "system-path",
                "nixos-system-gimbal-26.11"
            ]
        );
        let cands = vec![
            ("orca-slicer".to_string(), "orca-slicer".to_string()),
            ("opencode".to_string(), "opencode".to_string()),
            ("ollama".to_string(), "ollama".to_string()),
        ];
        assert_eq!(culprits(log, &cands), vec!["orca-slicer"]);
        // A failure in no latest app's chain stays a failure.
        assert!(
            culprits(
                "error: builder for '/nix/store/x-linux-7.3.drv' failed with exit code 2",
                &cands
            )
            .is_empty()
        );
        // Not an app whose name only starts the same.
        assert!(
            culprits(
                "error: builder for '/nix/store/x-orca-slicer-data-1.drv' failed",
                &cands
            )
            .is_empty()
        );
        // The tests' fake rebuild names bare derivations.
        assert_eq!(
            culprits(
                "error: builder for 'ollama-0.40.19' failed with exit code 1",
                &cands
            ),
            vec!["ollama"]
        );
        assert!(why_line(log, "orca-slicer").contains("orca-slicer-2.5.3"));
        // Nix 2.35's words for the same.
        let log = "\
error: Cannot build '/nix/store/bbb-OrcaSlicer-src-2.5.3.tar.gz.drv'.
       Reason: builder failed with exit code 1.
error: Cannot build '/nix/store/ccc-orca-slicer-2.5.3.drv'.
       Reason: 1 dependency failed.";
        assert_eq!(culprits(log, &cands), vec!["orca-slicer"]);
        assert!(why_line(log, "orca-slicer").contains("orca-slicer-2.5.3"));
    }

    #[test]
    fn the_rolling_revision_is_read_from_the_installed_lock() {
        let lock = r#"{"root": "root", "version": 7, "nodes": {
            "root": {"inputs": {"gimbal": "gimbal"}},
            "gimbal": {"inputs": {"nixpkgs": "nixpkgs", "nixpkgs-unstable": "nixpkgs-unstable_2"}, "locked": {"rev": "g"}},
            "nixpkgs-unstable_2": {"locked": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "rev": "f13cc22", "narHash": "sha256-M"}}}}"#;
        assert_eq!(
            rolling_rev(lock),
            Some(("f13cc22".to_string(), "sha256-M".to_string()))
        );
        assert_eq!(rolling_rev("{}"), None);
        assert_eq!(
            rolling_rev(
                r#"{"root": "root", "nodes": {"root": {"inputs": {"gimbal": "gimbal"}}, "gimbal": {"inputs": {}}}}"#
            ),
            None,
            "a Gimbal OS from before the rolling input"
        );
    }

    #[test]
    fn latest_candidates_use_each_apps_package_name() {
        let mut apps = installed();
        for id in ["zoom-us", "ollama", "docker", "R", "uv"] {
            apps.set_channel(id, Channel::Latest);
        }
        let c = latest_candidates(&apps, &index());
        assert_eq!(
            c,
            vec![
                ("uv".to_string(), "uv".to_string()),
                ("zoom-us".to_string(), "zoom".to_string()),
                ("ollama".to_string(), "ollama".to_string()),
            ]
        );
    }
}
