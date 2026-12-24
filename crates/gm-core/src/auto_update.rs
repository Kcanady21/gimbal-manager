// SPDX-License-Identifier: GPL-3.0-or-later
//! Apps that update by themselves in the weekly window, with a switch per
//! app (gimbal-manager-prompts/M40-auto-update-switch.md). No I/O.
//!
//! - The person's choices: `~/.config/gimbal-manager/auto-update.json`,
//!   `{"version": 1, "on": ["maya"], "off": ["org.example.App"]}`. An app
//!   in neither list gets its kind's default ([`default_on`]): on, except
//!   Project Maya (D1). The one-time carry-over keeps Maya on where it was
//!   already set up before M40 (D2).
//! - The week's record (the weekly run's cache, `auto-updates.json`): what
//!   the window updated and what failed, for the notification (D5) and the
//!   Library's rows (D4).
//! - Part C: `.deb` and AppImage updates handed to gimbald, kept in
//!   `/var/lib/gimbal/prepared/staged.json` until the next Gimbal OS update
//!   installs them ([`Staged`]), and merged into `apps.json` the same way by
//!   the nightly prepare and by "Update now" ([`merge`]).

use serde::{Deserialize, Serialize};

use crate::apps::{AppImageApp, Apps, DebApp};

/// The schema this code reads and writes.
pub const SCHEMA: u32 = 1;

/// The file name, in `~/.config/gimbal-manager`.
pub const FILE_NAME: &str = "auto-update.json";

/// The week's record's file name, in the cache folder.
pub const WEEK_FILE: &str = "auto-updates.json";

/// The staged updates' file name, in gimbald's `prepared` folder.
pub const STAGED_FILE: &str = "staged.json";

/// Project Maya's id: its recipe's (the Library's id for it).
pub const MAYA: &str = crate::maya_setup::RECIPE;

/// A `.deb` or AppImage update built into the next Gimbal OS (D3 (a)).
pub const READY_TEXT: &str = "Ready: installs with the next Gimbal OS update";

/// Kept for old callers: core pieces (not Library apps) still update with
/// Gimbal OS. No Library app uses this line any more (M45).
pub const WITH_OS_TEXT: &str = "Updates with Gimbal OS";

/// The switch's title on an app's page.
pub const SWITCH_TITLE: &str = "Update automatically";

/// The kinds of Library app, each with the switch (M45, R1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Flatpak,
    Maya,
    Deb,
    AppImage,
    Nix,
    Recipe,
    Translated,
    /// M49: an app from its project's own flake.
    Flake,
}

impl Switch {
    /// What the switch's row says the window does for this kind.
    pub fn subtitle(self) -> &'static str {
        match self {
            Switch::Flatpak | Switch::Maya => {
                "Installs its updates by itself once a week, from early Saturday, while the computer is plugged in and not in use."
            }
            Switch::Deb | Switch::AppImage => {
                "Downloads its updates once a week, from early Saturday; they install with your next Gimbal OS update."
            }
            Switch::Flake => {
                "Looks for new commits of its project once a week, from early Saturday, and builds them here; they install with your next Gimbal OS update. When off, it stays at the commit it has until you update it."
            }
            Switch::Nix | Switch::Recipe | Switch::Translated => {
                "Gets new versions with Gimbal OS updates. When off, it stays at the version it has until you update it."
            }
        }
    }
}

/// The defaults, in one table (D1): on, except Project Maya, whose updates
/// run new code from GitHub with no password.
pub fn default_on(kind: Switch) -> bool {
    !matches!(kind, Switch::Maya)
}

/// Every Library app's kind has the switch (M45, R1): Flatpaks, `.deb`s,
/// AppImages, NixOS apps, recipes (Maya has its own) and install-command
/// packages. Core pieces are not Library apps and have none.
pub fn switch_for(kind: crate::page::Kind, id: &str) -> Option<Switch> {
    use crate::page::Kind;
    match kind {
        Kind::Flatpak => Some(Switch::Flatpak),
        Kind::Deb => Some(Switch::Deb),
        Kind::AppImage => Some(Switch::AppImage),
        Kind::Tar => None,
        Kind::Recipe if id == MAYA => Some(Switch::Maya),
        Kind::Recipe => Some(Switch::Recipe),
        Kind::Nix => Some(Switch::Nix),
        Kind::Translated => Some(Switch::Translated),
        Kind::Flake => Some(Switch::Flake),
    }
}

/// The pinned row's words (R7).
pub fn pinned_text(version: &str) -> String {
    let v = version.trim();
    if v.is_empty() {
        "Pinned. It won't get updates, including security fixes, until you update it.".into()
    } else {
        format!(
            "Pinned at {v}. It won't get updates, including security fixes, until you update it."
        )
    }
}

/// The pinned row's words for an install command (M45 F4): its packages
/// each have a version, so the row says "Pinned at its current versions
/// (ripgrep 14.1.1, jq 1.7.1). …" and keeps R7's sentence.
pub fn pinned_text_translated(versions: &str) -> String {
    let v = versions.trim();
    if v.is_empty() {
        "Pinned at its current versions. It won't get updates, including security fixes, until you update it.".into()
    } else {
        format!(
            "Pinned at its current versions ({v}). It won't get updates, including security fixes, until you update it."
        )
    }
}

/// Whether an app is pinned: its switch is off (R2, R6).
pub fn is_pinned(choices: &Choices, kind: Switch, id: &str) -> bool {
    !choices.is_on(kind, id)
}

/// Whether `id` is pinned for any of the Library kinds it's installed as.
pub fn id_pinned(choices: &Choices, kind: Switch, id: &str) -> bool {
    is_pinned(choices, kind, id)
}

/// The ids that take part in checks, Update all, the weekly window and the
/// notification: every one whose switch is on. Pinned apps are skipped
/// entirely (M45, R2/B3/B6).
pub fn unpinned(choices: &Choices, kind: Switch, ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| choices.is_on(kind, id))
        .cloned()
        .collect()
}

/// The person's choices (D2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choices {
    pub version: u32,
    /// Apps switched on by hand (or by the Maya carry-over).
    #[serde(default)]
    pub on: Vec<String>,
    /// Apps switched off by hand.
    #[serde(default)]
    pub off: Vec<String>,
    /// The Maya carry-over ran on this computer, so it never runs again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maya_carried: bool,
}

impl Default for Choices {
    fn default() -> Choices {
        Choices {
            version: SCHEMA,
            on: Vec::new(),
            off: Vec::new(),
            maya_carried: false,
        }
    }
}

impl Choices {
    /// Reads the file's text. A missing or unreadable file means every app
    /// gets its default; so does a newer schema, read as the defaults. The
    /// second value is the line to log when the file wasn't used.
    pub fn parse(text: Option<&str>) -> (Choices, Option<String>) {
        let Some(text) = text else {
            return (Choices::default(), None);
        };
        match serde_json::from_str::<Choices>(text) {
            Ok(c) if c.version > SCHEMA => (
                Choices::default(),
                Some(format!(
                    "{FILE_NAME} uses schema {}, newer than this Gimbal Manager understands; every app gets its default",
                    c.version
                )),
            ),
            Ok(c) => (c, None),
            Err(e) => (
                Choices::default(),
                Some(format!(
                    "{FILE_NAME} can't be read ({e}); every app gets its default"
                )),
            ),
        }
    }

    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into());
        text.push('\n');
        text
    }

    /// Whether `id` updates by itself in the window.
    pub fn is_on(&self, kind: Switch, id: &str) -> bool {
        if self.off.iter().any(|o| o == id) {
            false
        } else if self.on.iter().any(|o| o == id) {
            true
        } else {
            default_on(kind)
        }
    }

    /// The person's choice for `id`, kept as theirs (a later default
    /// doesn't change it).
    pub fn set(&mut self, id: &str, on: bool) {
        self.on.retain(|o| o != id);
        self.off.retain(|o| o != id);
        if on {
            self.on.push(id.to_string());
        } else {
            self.off.push(id.to_string());
        }
    }

    /// D2's carry-over, the first time M40 runs: Maya was already set up
    /// (its clone exists), so HANDOFF-20 updated it by itself, and it stays
    /// on. Runs once: a Maya set up after this starts off. True when the
    /// choices changed (to be written).
    pub fn carry_over_maya(&mut self, maya_cloned: bool) -> bool {
        if self.maya_carried {
            return false;
        }
        self.maya_carried = true;
        if maya_cloned && !self.off.iter().any(|o| o == MAYA) && !self.on.iter().any(|o| o == MAYA)
        {
            self.on.push(MAYA.to_string());
        }
        true
    }
}

/// An automatic update that failed (D4), by app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub id: String,
    pub name: String,
    /// In plain words.
    pub reason: String,
}

/// The weekly window's record (its cache): what it updated, for the
/// notification, and what failed, for the notification and the Library.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Week {
    /// The week (its Saturday 01:00, Unix seconds).
    #[serde(default)]
    pub week_start: u64,
    /// Apps updated by the window, by name, until the notification says so.
    #[serde(default)]
    pub updated: Vec<String>,
    /// This week's failures, retried next week (never in a loop).
    #[serde(default)]
    pub failed: Vec<Failure>,
}

impl Week {
    pub fn parse(text: &str) -> Week {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    /// The record for `week_start`: this week's, or a fresh one (last
    /// week's failures are tried again; what was updated and not told yet
    /// is kept for the notification).
    pub fn for_week(self, week_start: u64) -> Week {
        if self.week_start == week_start {
            self
        } else {
            Week {
                week_start,
                updated: self.updated,
                failed: Vec::new(),
            }
        }
    }

    pub fn updated(&mut self, name: &str) {
        if !self.updated.iter().any(|u| u == name) {
            self.updated.push(name.to_string());
        }
        self.failed.retain(|f| f.name != name);
    }

    pub fn failed(&mut self, id: &str, name: &str, reason: &str) {
        self.failed.retain(|f| f.id != id);
        self.failed.push(Failure {
            id: id.into(),
            name: name.into(),
            reason: reason.into(),
        });
    }

    /// The reason `id`'s automatic update failed this week.
    pub fn failure(&self, id: &str) -> Option<&str> {
        self.failed
            .iter()
            .find(|f| f.id == id)
            .map(|f| f.reason.as_str())
    }
}

/// "A, B and C".
pub fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The Library row's words for a failed automatic update (D4).
pub fn failed_text(reason: &str) -> String {
    let reason = reason.trim().trim_end_matches('.');
    format!("The automatic update didn't work: {reason}. It's tried again next week.")
}

/// The notification's line (D5): what the window updated, what failed and
/// what installs with the next Gimbal OS update, in one line. `ready` names
/// what's ready ("Gimbal OS", then the apps built into it).
pub fn week_line(updated: &[String], failed: &[String], ready: &[String]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if !updated.is_empty() {
        parts.push(format!("Updated this week: {}.", and_list(updated)));
    }
    if !failed.is_empty() {
        parts.push(format!(
            "Couldn't update: {} (see Library).",
            and_list(failed)
        ));
    }
    if !ready.is_empty() {
        parts.push(format!("Ready to install: {}.", and_list(ready)));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The weekly notification (S6 with D5): `ready` is the usual "Updates are
/// ready: …" summary (None when nothing waits), `line` the week's line. One
/// notification: the line opens the body, or is the summary when nothing
/// waits. Returns (summary, body's first line).
pub fn notification(ready: Option<String>, line: Option<String>) -> Option<(String, String)> {
    match (ready, line) {
        (Some(r), Some(l)) => Some((r, l)),
        (Some(r), None) => Some((r, String::new())),
        (None, Some(l)) => Some((l, String::new())),
        (None, None) => None,
    }
}

// ---- Part C: ready for the next Gimbal OS update ---------------------------

/// `.deb` and AppImage updates gimbald received from the weekly run and
/// added to the store (each with a GC root `staged-ID`), as the entries
/// `apps.json` gets when they install (`prepared/staged.json`, root's,
/// readable by everyone).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Staged {
    #[serde(default)]
    pub debs: Vec<DebApp>,
    #[serde(default)]
    pub appimages: Vec<AppImageApp>,
    /// M49 D2: flake apps at a newer commit, built by the weekly run as the
    /// user first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flakes: Vec<crate::apps::FlakeApp>,
}

/// An app update the prepared system includes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadyApp {
    pub id: String,
    pub name: String,
    pub version: String,
}

/// An app update the prepare left out because it didn't build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub id: String,
    pub name: String,
    pub version: String,
    pub reason: String,
}

fn deb_name(d: &DebApp) -> String {
    if d.summary.is_empty() {
        d.id.clone()
    } else {
        d.summary.clone()
    }
}

fn appimage_newer(new: &str, installed: &str) -> bool {
    match crate::nixindex::compare(new, installed) {
        Some(o) => o == std::cmp::Ordering::Greater,
        None => new != installed,
    }
}

impl Staged {
    pub fn parse(text: &str) -> Staged {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into());
        text.push('\n');
        text
    }

    pub fn is_empty(&self) -> bool {
        self.debs.is_empty() && self.appimages.is_empty() && self.flakes.is_empty()
    }

    /// Every staged id.
    pub fn ids(&self) -> Vec<String> {
        self.debs
            .iter()
            .map(|d| d.id.clone())
            .chain(self.appimages.iter().map(|a| a.id.clone()))
            .chain(self.flakes.iter().map(|f| f.id.clone()))
            .collect()
    }

    /// Adds or replaces a flake app's update (M49 D2).
    pub fn put_flake(&mut self, app: crate::apps::FlakeApp) {
        self.flakes.retain(|f| f.id != app.id);
        self.flakes.push(app);
    }

    /// Adds or replaces a `.deb` update.
    pub fn put_deb(&mut self, app: DebApp) {
        self.debs.retain(|d| d.id != app.id);
        self.debs.push(app);
    }

    /// Adds or replaces an AppImage update.
    pub fn put_appimage(&mut self, app: AppImageApp) {
        self.appimages.retain(|a| a.id != app.id);
        self.appimages.push(app);
    }

    /// Whether `id`'s update is a file (a `.deb` or an AppImage), kept in
    /// the store by a root of its own. A flake's is only a commit.
    pub fn is_file(&self, id: &str) -> bool {
        self.debs.iter().any(|d| d.id == id) || self.appimages.iter().any(|a| a.id == id)
    }

    pub fn remove(&mut self, id: &str) {
        self.debs.retain(|d| d.id != id);
        self.appimages.retain(|a| a.id != id);
        self.flakes.retain(|f| f.id != id);
    }

    /// Only what's still an update of an installed app: an app removed or
    /// updated by its own Update since drops out.
    pub fn still_newer(&self, apps: &Apps) -> Staged {
        Staged {
            debs: self
                .debs
                .iter()
                .filter(|s| {
                    apps.deb(&s.id)
                        .is_some_and(|d| crate::debver::is_newer(&s.version, &d.version))
                })
                .cloned()
                .collect(),
            appimages: self
                .appimages
                .iter()
                .filter(|s| {
                    apps.appimage(&s.id)
                        .is_some_and(|a| appimage_newer(&s.version, &a.version))
                })
                .cloned()
                .collect(),
            flakes: self
                .flakes
                .iter()
                .filter(|s| apps.flake(&s.id).is_some_and(|f| flake_newer(s, f)))
                .cloned()
                .collect(),
        }
    }

    /// Only the updates in `ready` (the prepared system's), at the same
    /// version: "Update now" installs what was built and tried.
    pub fn only(&self, ready: &[ReadyApp]) -> Staged {
        let has =
            |id: &str, version: &str| ready.iter().any(|r| r.id == id && r.version == version);
        Staged {
            debs: self
                .debs
                .iter()
                .filter(|d| has(&d.id, &d.version))
                .cloned()
                .collect(),
            appimages: self
                .appimages
                .iter()
                .filter(|a| has(&a.id, &a.version))
                .cloned()
                .collect(),
            flakes: self
                .flakes
                .iter()
                .filter(|f| has(&f.id, &f.version()))
                .cloned()
                .collect(),
        }
    }
}

/// A flake app's staged update is still one (M49 D1): the same flake and
/// package, another commit, and a later one by its commit time (a commit
/// that isn't later reads as a rewritten history, never taken by itself).
pub fn flake_newer(new: &crate::apps::FlakeApp, installed: &crate::apps::FlakeApp) -> bool {
    new.url == installed.url
        && new.attr == installed.attr
        && new.rev != installed.rev
        && new.last_modified > installed.last_modified
}

/// Puts the staged updates into `apps` as an app's own Update would (the
/// mode the person chose and who updates it are kept), and returns them.
/// Only updates of installed apps go in, and only newer ones. Pinned apps
/// (M45, R2) are left exactly as they are.
pub fn merge(apps: &mut Apps, staged: &Staged, pinned: &[String]) -> Vec<ReadyApp> {
    let pinned_set = |id: &str| pinned.iter().any(|p| p == id);
    let staged = staged.still_newer(apps);
    let mut ready = Vec::new();
    for s in staged.debs.iter().filter(|d| !pinned_set(&d.id)) {
        let Some(old) = apps.deb(&s.id).cloned() else {
            continue;
        };
        let mut new = s.clone();
        if old.mode_chosen {
            new.mode = old.mode;
            new.mode_chosen = true;
        } else {
            new.mode = old.mode;
        }
        new.updated_by = old.updated_by.clone();
        if new.url.is_none() {
            new.url = old.url.clone();
        }
        ready.push(ReadyApp {
            id: new.id.clone(),
            name: deb_name(&new),
            version: new.version.clone(),
        });
        apps.upsert(new);
    }
    for s in staged.appimages.iter().filter(|a| !pinned_set(&a.id)) {
        let Some(old) = apps.appimage(&s.id).cloned() else {
            continue;
        };
        let mut new = s.clone();
        if new.url.is_none() {
            new.url = old.url.clone();
        }
        ready.push(ReadyApp {
            id: new.id.clone(),
            name: new.name.clone(),
            version: new.version.clone(),
        });
        apps.upsert_appimage(new);
    }
    // M49 D2: the new commit, with the installed entry's name, menu and
    // branch kept.
    for s in staged.flakes.iter().filter(|f| !pinned_set(&f.id)) {
        let Some(old) = apps.flake(&s.id).cloned() else {
            continue;
        };
        let new = crate::apps::FlakeApp {
            rev: s.rev.clone(),
            nar_hash: s.nar_hash.clone(),
            last_modified: s.last_modified,
            ..old
        };
        ready.push(ReadyApp {
            id: new.id.clone(),
            name: new.name.clone(),
            version: new.version(),
        });
        apps.upsert_flake(new);
    }
    ready
}

/// Whether a failed build is a flake app's: `failed` is every derivation
/// that failed or needed one that did (`versions::failed_names`). They're
/// named after the project's own `package` (`pengvin-0.3.1`), not the app's
/// id; gimbal-nix adds `-room`, and names the menu entry after the id.
pub fn flake_failed(failed: &[String], id: &str, package: Option<&str>) -> bool {
    failed.iter().any(|f| {
        f.strip_suffix(".desktop") == Some(id)
            || package.is_some_and(|p| f == p || f.strip_suffix("-room") == Some(p))
    })
}

/// The staged update that a failed build's derivation name belongs to
/// (`zoom-7.2.5` for the `.deb` `zoom` at 7.2.5).
pub fn staged_for<'a>(failed: &str, ready: &'a [ReadyApp]) -> Option<&'a ReadyApp> {
    ready
        .iter()
        .find(|r| failed == r.id || failed.starts_with(&format!("{}-", r.id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Mode;
    use crate::page::Kind;

    // M49 D2: a flake app's staged commit goes in with its menu and
    // branch kept; an earlier one, another package, or a pinned app don't.
    #[test]
    fn a_staged_flake_commit_is_merged_like_an_update() {
        use crate::apps::{FlakeApp, FlakeMenu};
        let app = |rev: &str, when: u64| FlakeApp {
            id: "flake-x".into(),
            name: "X".into(),
            url: "github:o/x".into(),
            r#ref: "unstable".into(),
            rev: rev.into(),
            nar_hash: "sha256-8bL1LAQNq3B2I1f8jW4zVi+q2+T+by00DWG73eTKMdY=".into(),
            last_modified: when,
            attr: "x".into(),
            menu: Some(FlakeMenu {
                name: "X".into(),
                program: "x".into(),
                args: vec![],
                icon: String::new(),
            }),
            instead_of: String::new(),
        };
        let old = "1111111111111111111111111111111111111111";
        let new = "2222222222222222222222222222222222222222";
        let mut apps = Apps {
            flakes: vec![app(old, 10)],
            ..Default::default()
        };
        let mut staged = Staged::default();
        let mut s = app(new, 20);
        s.menu = None;
        s.r#ref = String::new();
        staged.put_flake(s);
        assert!(merge(&mut apps.clone(), &staged, &["flake-x".into()]).is_empty());
        let ready = merge(&mut apps, &staged, &[]);
        assert_eq!(ready[0].version, "2222222");
        let f = apps.flake("flake-x").unwrap();
        assert_eq!((f.rev.as_str(), f.r#ref.as_str()), (new, "unstable"));
        assert!(f.menu.is_some(), "the installed entry's menu stays");
        assert_eq!(staged.only(&ready).flakes.len(), 1);
        // Not later, or another package: not an update.
        assert!(!flake_newer(&app(new, 5), &app(old, 10)));
        let mut other = app(new, 20);
        other.attr = "y".into();
        assert!(!flake_newer(&other, &app(old, 10)));
    }

    #[test]
    fn a_missing_or_broken_file_means_the_defaults() {
        let (c, log) = Choices::parse(None);
        assert_eq!(c, Choices::default());
        assert!(log.is_none());
        let (c, log) = Choices::parse(Some("{not json"));
        assert_eq!(c, Choices::default());
        assert!(log.unwrap().contains("can't be read"));
        let (c, log) = Choices::parse(Some(r#"{"version": 2, "off": ["org.x.App"]}"#));
        assert_eq!(
            c,
            Choices::default(),
            "a newer schema is read as the defaults"
        );
        assert!(log.unwrap().contains("schema 2"));
        assert!(c.is_on(Switch::Flatpak, "org.x.App"));
    }

    #[test]
    fn maya_is_off_by_default_and_the_rest_on() {
        let c = Choices::default();
        assert!(c.is_on(Switch::Flatpak, "org.mozilla.firefox"));
        assert!(c.is_on(Switch::Deb, "zoom"));
        assert!(c.is_on(Switch::AppImage, "obsidian"));
        assert!(!c.is_on(Switch::Maya, MAYA));
    }

    #[test]
    fn choices_are_kept_by_id_and_written_whole() {
        let (mut c, _) = Choices::parse(Some(
            r#"{"version": 1, "on": ["maya"], "off": ["org.example.App"]}"#,
        ));
        assert!(c.is_on(Switch::Maya, MAYA));
        assert!(!c.is_on(Switch::Flatpak, "org.example.App"));
        c.set("org.example.App", true);
        c.set("zoom", false);
        c.set("zoom", false);
        assert!(c.is_on(Switch::Flatpak, "org.example.App"));
        assert!(!c.is_on(Switch::Deb, "zoom"));
        assert_eq!(c.off, ["zoom"], "once");
        let (back, log) = Choices::parse(Some(&c.to_json()));
        assert!(log.is_none());
        assert_eq!(back, c);
    }

    #[test]
    fn mayas_carry_over_runs_once() {
        // An existing clone: switched on, once.
        let mut c = Choices::default();
        assert!(c.carry_over_maya(true));
        assert!(c.is_on(Switch::Maya, MAYA) && c.maya_carried);
        assert!(!c.carry_over_maya(true), "runs once");
        // A later switch-off stays off.
        c.set(MAYA, false);
        assert!(!c.carry_over_maya(true));
        assert!(!c.is_on(Switch::Maya, MAYA));
        // No clone yet: it only marks the carry-over as done, so a Maya
        // set up later starts off.
        let mut c = Choices::default();
        assert!(c.carry_over_maya(false));
        assert!(!c.is_on(Switch::Maya, MAYA));
        assert!(!c.carry_over_maya(true), "a new setup starts off");
        assert!(!c.is_on(Switch::Maya, MAYA));
        // Survives the file.
        let (back, _) = Choices::parse(Some(&c.to_json()));
        assert!(back.maya_carried);
    }

    #[test]
    fn which_kinds_have_the_switch() {
        // M45, R1: every Library kind has the switch.
        assert_eq!(switch_for(Kind::Flatpak, "org.x"), Some(Switch::Flatpak));
        assert_eq!(switch_for(Kind::Deb, "zoom"), Some(Switch::Deb));
        assert_eq!(switch_for(Kind::AppImage, "o"), Some(Switch::AppImage));
        assert_eq!(switch_for(Kind::Recipe, MAYA), Some(Switch::Maya));
        assert_eq!(switch_for(Kind::Recipe, "docker"), Some(Switch::Recipe));
        assert_eq!(switch_for(Kind::Nix, "firefox"), Some(Switch::Nix));
        assert_eq!(
            switch_for(Kind::Translated, "command-x"),
            Some(Switch::Translated)
        );
        assert!(Switch::Nix.subtitle().contains("stays at the version"));
        assert_eq!(
            pinned_text("2.4.2"),
            "Pinned at 2.4.2. It won't get updates, including security fixes, until you update it."
        );
        assert_eq!(
            pinned_text_translated("ripgrep 14.1.1, jq 1.7.1"),
            "Pinned at its current versions (ripgrep 14.1.1, jq 1.7.1). It won't get updates, including security fixes, until you update it."
        );
        // Off means pinned; unpinned skips nothing that is on.
        let mut c = Choices::default();
        c.set("zoom", false);
        assert!(is_pinned(&c, Switch::Deb, "zoom"));
        assert!(!is_pinned(&c, Switch::Deb, "slack"));
        assert_eq!(
            unpinned(&c, Switch::Deb, &names(&["zoom", "slack"])),
            ["slack"]
        );
        assert_eq!(
            unpinned(&c, Switch::Flatpak, &names(&["org.gimp.GIMP", "slack"])),
            ["org.gimp.GIMP", "slack"]
        );
        // M40's saved off choice carries over as pinned (R6).
        let (old, _) = Choices::parse(Some(
            r#"{"version":1,"on":["maya"],"off":["zoom"],"maya_carried":true}"#,
        ));
        assert!(is_pinned(&old, Switch::Deb, "zoom"));
        assert!(!is_pinned(&old, Switch::Maya, MAYA));
    }

    #[test]
    fn pinned_apps_are_excluded_from_checks_update_all_merge_and_the_notification() {
        let mut c = Choices::default();
        c.set("zoom", false);
        c.set("org.x.Pinned", false);
        c.set("maya", false);
        let all = names(&["zoom", "slack", "org.x.Pinned", "org.gimp.GIMP"]);
        // Check-all, Update all and the notification all use `unpinned`:
        // pinned ids never appear.
        assert_eq!(unpinned(&c, Switch::Deb, &all), ["slack", "org.gimp.GIMP"]);
        assert_eq!(
            unpinned(&c, Switch::Flatpak, &all),
            ["slack", "org.gimp.GIMP"]
        );
        assert_eq!(
            unpinned(&c, Switch::Maya, &names(&[MAYA])),
            Vec::<String>::new()
        );
        // The staged merge skips pinned apps too.
        let mut apps = Apps::parse(None).unwrap();
        apps.upsert(deb("zoom", "1.0"));
        let mut staged = Staged::default();
        staged.put_deb(deb("zoom", "2.0"));
        let ready = merge(&mut apps, &staged, &names(&["zoom"]));
        assert!(ready.is_empty());
        assert_eq!(apps.deb("zoom").unwrap().version, "1.0");
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_notification_line_in_every_mix() {
        let none: Vec<String> = Vec::new();
        assert_eq!(week_line(&none, &none, &none), None);
        assert_eq!(
            week_line(
                &names(&["Firefox", "Project Maya"]),
                &none,
                &names(&["Gimbal OS"])
            )
            .unwrap(),
            "Updated this week: Firefox and Project Maya. Ready to install: Gimbal OS."
        );
        assert_eq!(
            week_line(&names(&["Firefox"]), &none, &none).unwrap(),
            "Updated this week: Firefox."
        );
        assert_eq!(
            week_line(&none, &names(&["Zoom"]), &none).unwrap(),
            "Couldn't update: Zoom (see Library)."
        );
        assert_eq!(
            week_line(
                &names(&["A", "B", "C"]),
                &names(&["Zoom", "Slack"]),
                &names(&["Gimbal OS", "Obsidian"])
            )
            .unwrap(),
            "Updated this week: A, B and C. Couldn't update: Zoom and Slack (see Library). Ready to install: Gimbal OS and Obsidian."
        );
        assert_eq!(
            week_line(&none, &none, &names(&["Obsidian"])).unwrap(),
            "Ready to install: Obsidian."
        );
        // Waiting (the summary) with and without the line.
        let ready = Some("Updates are ready: 2 apps.".to_string());
        assert_eq!(
            notification(ready.clone(), Some("Updated this week: Firefox.".into())),
            Some((
                "Updates are ready: 2 apps.".into(),
                "Updated this week: Firefox.".into()
            ))
        );
        assert_eq!(
            notification(ready, None),
            Some(("Updates are ready: 2 apps.".into(), String::new()))
        );
        assert_eq!(
            notification(None, Some("Updated this week: Firefox.".into())),
            Some(("Updated this week: Firefox.".into(), String::new()))
        );
        assert_eq!(notification(None, None), None);
    }

    #[test]
    fn the_week_keeps_failures_for_the_week_and_news_until_told() {
        let mut w = Week::default().for_week(100);
        w.failed("zoom", "Zoom", "Flathub couldn't be reached");
        w.updated("Firefox");
        w.updated("Firefox");
        assert_eq!(w.updated, ["Firefox"]);
        assert_eq!(w.failure("zoom"), Some("Flathub couldn't be reached"));
        let same = w.clone().for_week(100);
        assert_eq!(same, w);
        let next = w.for_week(200);
        assert!(next.failed.is_empty(), "tried again next week");
        assert_eq!(next.updated, ["Firefox"], "until the notification says so");
        assert_eq!(
            failed_text("Flathub couldn't be reached."),
            "The automatic update didn't work: Flathub couldn't be reached. It's tried again next week."
        );
    }

    fn deb(id: &str, version: &str) -> DebApp {
        DebApp {
            id: id.into(),
            version: version.into(),
            summary: format!("{id} app"),
            file: format!("{id}_{version}_amd64.deb"),
            sha256: "ab".into(),
            ..DebApp::default()
        }
    }

    fn image(id: &str, version: &str) -> AppImageApp {
        AppImageApp {
            id: id.into(),
            name: id.to_uppercase(),
            version: version.into(),
            publisher: "P".into(),
            summary: String::new(),
            file: format!("{id}-{version}.AppImage"),
            sha256: "cd".into(),
            size: 1,
            url: None,
            update_info: None,
        }
    }

    #[test]
    fn merging_keeps_the_chosen_mode_and_takes_only_newer_updates_of_installed_apps() {
        let mut apps = Apps::parse(None).unwrap();
        let mut zoom = deb("zoom", "6.0");
        zoom.mode = Mode::Fhs;
        zoom.mode_chosen = true;
        zoom.url = Some("https://zoom.us/zoom.deb".into());
        apps.upsert(zoom);
        apps.upsert(deb("slack", "4.40"));
        apps.upsert_appimage(image("obsidian", "1.8.0"));
        let mut staged = Staged::default();
        staged.put_deb(deb("zoom", "6.1"));
        staged.put_deb(deb("slack", "4.40")); // not newer
        staged.put_deb(deb("gone", "2.0")); // not installed
        staged.put_appimage(image("obsidian", "1.9.0"));
        staged.put_deb(deb("zoom", "6.2")); // replaces 6.1
        let ready = merge(&mut apps, &staged, &[]);
        assert_eq!(
            ready,
            vec![
                ReadyApp {
                    id: "zoom".into(),
                    name: "zoom app".into(),
                    version: "6.2".into()
                },
                ReadyApp {
                    id: "obsidian".into(),
                    name: "OBSIDIAN".into(),
                    version: "1.9.0".into()
                }
            ]
        );
        let z = apps.deb("zoom").unwrap();
        assert_eq!(z.version, "6.2");
        assert_eq!(z.mode, Mode::Fhs);
        assert!(z.mode_chosen);
        assert_eq!(z.url.as_deref(), Some("https://zoom.us/zoom.deb"));
        assert_eq!(apps.deb("slack").unwrap().version, "4.40");
        assert!(apps.deb("gone").is_none());
        assert_eq!(apps.appimage("obsidian").unwrap().version, "1.9.0");
        // Merged once, nothing is newer any more.
        assert!(staged.still_newer(&apps).is_empty());
        // M45: a pinned app is excluded from the staged merge.
        let mut apps2 = Apps::parse(None).unwrap();
        apps2.upsert(deb("zoom", "6.0"));
        apps2.upsert_appimage(image("obsidian", "1.8.0"));
        let mut staged2 = Staged::default();
        staged2.put_deb(deb("zoom", "6.2"));
        staged2.put_appimage(image("obsidian", "1.9.0"));
        let ready2 = merge(&mut apps2, &staged2, &names(&["zoom"]));
        assert_eq!(
            ready2.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["obsidian"]
        );
        assert_eq!(
            apps2.deb("zoom").unwrap().version,
            "6.0",
            "pinned zoom kept"
        );
        assert_eq!(apps2.appimage("obsidian").unwrap().version, "1.9.0");
        // Only what was prepared, at its version.
        let only = staged.only(&ready[1..]);
        assert_eq!(only.ids(), ["obsidian"]);
        assert_eq!(
            staged_for("zoom-6.2", &ready).map(|r| r.id.as_str()),
            Some("zoom")
        );
        assert_eq!(staged_for("zoomer-1", &ready), None);
        // A flake app's builds are named after the project's package.
        let failed = names(&["pengvin-rust", "pengvin-0.3.1", "pengvin-0.3.1-room"]);
        assert!(flake_failed(&failed, "flake-x", Some("pengvin-0.3.1")));
        assert!(flake_failed(
            &names(&["tool-1-room"]),
            "flake-x",
            Some("tool-1")
        ));
        assert!(!flake_failed(&failed, "flake-x", Some("pengvin-0.3")));
        assert!(!flake_failed(&failed, "flake-x", None));
        assert!(flake_failed(&names(&["flake-x.desktop"]), "flake-x", None));
    }

    #[test]
    fn the_staged_file_round_trips() {
        let mut s = Staged::default();
        s.put_deb(deb("zoom", "6.1"));
        s.put_appimage(image("obsidian", "1.9.0"));
        assert_eq!(Staged::parse(&s.to_json()), s);
        s.remove("zoom");
        assert_eq!(s.ids(), ["obsidian"]);
        assert!(Staged::parse("junk").is_empty());
    }
}
