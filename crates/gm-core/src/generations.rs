// SPDX-License-Identifier: GPL-3.0-or-later
//! Earlier systems and going back to them (gimbal-manager-prompts/
//! H1-go-back-and-history.md). gimbald writes a record for each system
//! generation it switched to; Gimbal Manager and `gimbal back` read them,
//! with the profile's `system-N-link`s, as the user. This is the logic
//! without the commands: listing, "previous", the boot-menu check (H4),
//! pruning, and the import files a record keeps alive (H2).
//!
//! M55 (M55-known-good-systems.md): systems the person marked as known good.
//! A mark is a system profile of its own, `system-profiles/known-good-N`: a
//! garbage-collector root whose only generation no cleanup removes, and which
//! nixpkgs' boot menu script lists. `kept` joins them with the profile's own
//! generations, since the weekly cleanup removes a marked system's
//! `system-N-link` like any other.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The system profile: a link to `system-N-link`, the generation in use.
pub const PROFILE: &str = "/nix/var/nix/profiles/system";
/// The system the computer started.
pub const BOOTED: &str = "/run/booted-system";
/// The system in use now.
pub const CURRENT: &str = "/run/current-system";
/// gimbald's state folder; the records are in `generations/` under it.
pub const STATE_DIR: &str = "/var/lib/gimbal";
/// The records' folder name under the state folder.
pub const RECORDS: &str = "generations";
/// D2's history: a bare Git repo whose work tree is the config folder.
pub const HISTORY: &str = "history.git";
/// History is on while this file exists (H8).
pub const HISTORY_ON: &str = "history-on";
/// The files gimbald writes in the config folder; a record keeps a copy of
/// each, and going back puts them back (H1, H3; `drives.json`, M3 DR7;
/// `keyboard.json`, M6 KB4; `power.json`, M9 PW2; `users.json`, M11 UA2;
/// `sharing.json`, M21 SR3; `firewall.json`, M26 FW3; `gaming.json`, M28 GG6;
/// `apps-held.json`, M41, since Dec 24, 2026).
pub const FILES: [&str; 13] = [
    "flake.lock",
    "apps.json",
    "apps-pinned.json",
    "kernel-skip.json",
    "drives.json",
    "keyboard.json",
    "power.json",
    "users.json",
    "computer.json",
    "sharing.json",
    "firewall.json",
    "gaming.json",
    crate::versions::HELD_FILE,
];
/// The longest list of undone changes a confirmation shows.
pub const UNDONE_SHOWN: usize = 8;
/// The folder of the marks' profiles, beside the system profile (M55).
/// nixpkgs' boot menu script lists every profile in it.
pub const MARK_FOLDER: &str = "system-profiles";
/// A mark's profile: `known-good-N`, N being the marked system's number.
pub const MARK_PREFIX: &str = "known-good-";
/// gimbald's own copy of each marked system's record, a folder beside
/// `RECORDS`. After going back to a marked system the gimbald there may be
/// from before marks: it removes the records of systems with no
/// `system-N-link`, and would take a marked one's settings files with them.
pub const MARKED_RECORDS: &str = "known-good";
/// The most systems marked at a time (KG5): each can keep its own Linux on
/// the small start partition.
pub const MAX_MARKS: usize = 3;

/// What gimbald knew about one generation.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub version: u32,
    pub generation: u32,
    /// Seconds since 1970, when the record was written.
    pub time: i64,
    /// The generation's system (a store path).
    pub system: String,
    /// What the jobs that made it did, in plain words.
    #[serde(default)]
    pub what: Vec<String>,
    /// The Gimbal OS commit in its `flake.lock`, if it has one.
    #[serde(default)]
    pub rev: Option<String>,
    /// The account that asked.
    #[serde(default)]
    pub user: String,
    /// The history commit made after it (H6), if history was on.
    #[serde(default)]
    pub history: Option<String>,
    /// Which of FILES existed then (their copies are beside the record).
    /// Empty with `files_known` false: a go-back to a generation with no
    /// record (H3), whose files nobody knows.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub files_known: bool,
    /// The FILES gimbald looked for, there or not. Empty in records from
    /// before `apps-held.json` was one of them.
    #[serde(default)]
    pub looked_for: Vec<String>,
    /// A go-back: the generation whose system this one uses again.
    #[serde(default)]
    pub back_to: Option<u32>,
}

impl Record {
    pub const VERSION: u32 = 1;

    pub fn parse(text: &str) -> Option<Record> {
        serde_json::from_str(text).ok()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// Whether that system had no `name`: only a file gimbald looked for
    /// can be known to be missing.
    pub fn had_none(&self, name: &str) -> bool {
        let looked = if self.looked_for.is_empty() {
            name != crate::versions::HELD_FILE
        } else {
            self.looked_for.iter().any(|f| f == name)
        };
        looked && !self.files.iter().any(|f| f == name)
    }
}

/// One generation in the profile folder.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Generation {
    pub number: u32,
    /// Where its link points: the system's store path.
    pub system: PathBuf,
    /// The link's time, seconds since 1970: when it was made.
    pub time: i64,
}

/// `system-41-link` -> 41, for a profile named `system`.
fn number_of(profile_name: &str, link: &str) -> Option<u32> {
    link.strip_prefix(profile_name)?
        .strip_prefix('-')?
        .strip_suffix("-link")?
        .parse()
        .ok()
}

fn link_time(path: &Path) -> i64 {
    std::fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

/// Every generation beside `profile`, oldest first.
pub fn list(profile: &Path) -> Vec<Generation> {
    let (Some(dir), Some(name)) = (profile.parent(), profile.file_name()) else {
        return Vec::new();
    };
    let name = name.to_string_lossy();
    let mut out: Vec<Generation> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| {
                    let file = e.file_name();
                    let number = number_of(&name, &file.to_string_lossy())?;
                    let path = e.path();
                    let target = std::fs::read_link(&path).ok()?;
                    Some(Generation {
                        number,
                        system: target,
                        time: link_time(&path),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|g| g.number);
    out
}

/// A system marked as known good (M55).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// The number History shows for it.
    pub number: u32,
    pub system: PathBuf,
    /// When it was marked, seconds since 1970.
    pub time: i64,
}

/// The profile that keeps system `number` marked.
pub fn mark_profile(profile: &Path, number: u32) -> PathBuf {
    profile
        .with_file_name(MARK_FOLDER)
        .join(format!("{MARK_PREFIX}{number}"))
}

/// The marked systems, the oldest system first.
pub fn marks(profile: &Path) -> Vec<Mark> {
    let dir = profile.with_file_name(MARK_FOLDER);
    let mut out: Vec<Mark> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| {
                    let file = e.file_name();
                    // Not `known-good-N-1-link`, the profile's generation.
                    let number = file.to_str()?.strip_prefix(MARK_PREFIX)?.parse().ok()?;
                    let own = dir.join(std::fs::read_link(e.path()).ok()?);
                    Some(Mark {
                        number,
                        system: std::fs::read_link(&own).ok()?,
                        time: link_time(&own),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|m| m.number);
    out
}

/// Whether `system` is marked. By its store path: going back to a marked
/// system gives the same system a new number.
pub fn marked<'a>(marks: &'a [Mark], system: &Path) -> Option<&'a Mark> {
    marks.iter().find(|m| m.system == system)
}

/// The profile's generations and the marked systems whose own link is gone,
/// each number once, oldest first.
pub fn join(mut gens: Vec<Generation>, marks: &[Mark]) -> Vec<Generation> {
    for m in marks {
        if !gens.iter().any(|g| g.number == m.number) {
            gens.push(Generation {
                number: m.number,
                system: m.system.clone(),
                time: m.time,
            });
        }
    }
    gens.sort_by_key(|g| g.number);
    gens
}

/// Every system that can be gone back to.
pub fn kept(profile: &Path) -> Vec<Generation> {
    join(list(profile), &marks(profile))
}

/// Whether only its mark keeps a system: none of the profile's `own`
/// generations has it (any number: a go-back has its system too).
pub fn only_marked(own: &[Generation], mark: &Mark) -> bool {
    !own.iter().any(|g| g.system == mark.system)
}

/// The mark a new one takes the place of when there are MAX_MARKS (KG5): the
/// oldest system's.
pub fn gives_up(marks: &[Mark]) -> Option<&Mark> {
    marks
        .iter()
        .min_by_key(|m| m.number)
        .filter(|_| marks.len() >= MAX_MARKS)
}

/// How gimbald's answer starts when a new mark needs an old one's place and
/// nobody said which.
pub const MARKS_FULL_START: &str = "Three systems are marked as known good already";

/// That answer. `oldest` is the date of the one that would give way.
pub fn marks_full(oldest: &str) -> String {
    format!(
        "{MARKS_FULL_START}, which is the most there can be. Remove a mark first; the oldest is on the system from {oldest}."
    )
}

/// The system "you have now" (KG4), which an update offers to mark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Having {
    /// The one in use.
    InUse(u32),
    /// The one the computer started with. The one in use brought another
    /// Linux and hasn't been started yet, so nobody knows whether it works.
    Started(u32),
}

impl Having {
    pub fn number(self) -> u32 {
        match self {
            Having::InUse(n) | Having::Started(n) => n,
        }
    }
}

/// KG4. `booted` and `running` are the systems the computer started with and
/// runs now, `restart` whether their Linux differs. `None` when that system
/// isn't in the list, so it can't be marked.
pub fn having(
    gens: &[Generation],
    current: Option<u32>,
    booted: Option<&Path>,
    running: Option<&Path>,
    restart: bool,
) -> Option<Having> {
    // The number in use when that's this system, else the newest with it.
    let number = |system: &Path| {
        gens.iter()
            .filter(|g| g.system == system)
            .map(|g| g.number)
            .max_by_key(|n| (Some(*n) == current, *n))
    };
    if restart {
        booted.and_then(number).map(Having::Started)
    } else {
        running.and_then(number).map(Having::InUse)
    }
}

/// What an update offers before it starts (KG3 to KG5): the window's dialog
/// and `gimbal update` both read it, so they can't disagree.
#[derive(Debug, Clone, PartialEq)]
pub enum Offer {
    /// The system you have now is marked already.
    Already,
    /// It isn't in the list, so it can't be marked.
    NotKept,
    Mark {
        system: Having,
        /// The mark that would give way, when there are three.
        instead: Option<u32>,
    },
}

pub fn offer(gens: &[Generation], marks: &[Mark], have: Option<Having>) -> Offer {
    let Some(system) = have else {
        return Offer::NotKept;
    };
    if gens
        .iter()
        .find(|g| g.number == system.number())
        .is_some_and(|g| marked(marks, &g.system).is_some())
    {
        return Offer::Already;
    }
    Offer::Mark {
        system,
        instead: gives_up(marks).map(|m| m.number),
    }
}

/// The sentence for a system the computer has been running although another
/// is in use (KG4). `date` is that system's.
pub fn started_words(date: &str) -> String {
    format!(
        "You haven't restarted since the last update, so this marks the system from {date}, the one you've been running."
    )
}

/// What marking a fourth does (KG5). `date` is the one's that gives way;
/// `kept` whether it's still there without its mark.
pub fn gives_way_words(date: &str, kept: bool) -> String {
    if kept {
        format!("Three are marked already, so the oldest, from {date}, loses its mark.")
    } else {
        format!(
            "Three are marked already, so the oldest, from {date}, loses its mark and is no longer kept."
        )
    }
}

/// Whether two systems start different kernels or start files (H10): a
/// switch between them needs a restart to finish.
pub fn other_linux(a: &Path, b: &Path) -> bool {
    ["kernel", "initrd"]
        .iter()
        .any(|part| system_of(&a.join(part)) != system_of(&b.join(part)))
}

/// `gimbal back --good`: the newest marked system that isn't the one in use.
pub fn newest_marked(gens: &[Generation], current: u32, marks: &[Mark]) -> Option<u32> {
    let now = gens.iter().find(|g| g.number == current);
    marks
        .iter()
        .filter(|m| now.is_none_or(|g| g.system != m.system))
        .map(|m| m.number)
        .max()
}

/// The generation the profile points at.
pub fn current(profile: &Path) -> Option<u32> {
    let name = profile.file_name()?.to_string_lossy().into_owned();
    let link = std::fs::read_link(profile).ok()?;
    number_of(&name, &link.file_name()?.to_string_lossy())
}

/// A system link (`/run/booted-system`) resolved to its store path.
pub fn system_of(link: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(link).ok()
}

/// The records under `dir` (gimbald's `generations/`), by generation, and
/// for a marked system that has none there, the mark's own copy (M55).
pub fn records(dir: &Path) -> BTreeMap<u32, Record> {
    let mut out = records_in(&dir.with_file_name(MARKED_RECORDS));
    out.extend(records_in(dir));
    out
}

/// Where record `n` and its copies of the settings files are: in `dir`, or
/// with its mark.
pub fn record_folder(dir: &Path, n: u32) -> PathBuf {
    let own = dir.join(n.to_string());
    let with_mark = dir.with_file_name(MARKED_RECORDS).join(n.to_string());
    if !own.join("record.json").exists() && with_mark.join("record.json").exists() {
        with_mark
    } else {
        own
    }
}

fn records_in(dir: &Path) -> BTreeMap<u32, Record> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| {
                    let n: u32 = e.file_name().to_str()?.parse().ok()?;
                    let text = std::fs::read_to_string(e.path().join("record.json")).ok()?;
                    let r = Record::parse(&text)?;
                    Some((n, r))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Where a generation stands in time: a go-back counts as the system it
/// went back to, followed through chains of go-backs. Also the record that
/// says what a go-back's system really is.
pub fn origin(number: u32, records: &BTreeMap<u32, Record>) -> u32 {
    let mut n = number;
    for _ in 0..64 {
        match records.get(&n).and_then(|r| r.back_to) {
            Some(b) if b < n => n = b,
            _ => break,
        }
    }
    n
}

/// Whose record and date say what system `n` is: its origin's while that is
/// still known, else its own. A marked system can outlive the one it went
/// back to.
pub fn told_by(n: u32, gens: &[Generation], records: &BTreeMap<u32, Record>) -> u32 {
    let from = origin(n, records);
    if records.contains_key(&from) || gens.iter().any(|g| g.number == from) {
        from
    } else {
        n
    }
}

/// "Go back to the previous system": the newest generation older than the
/// one in use (a go-back counts as the system it went back to, so going
/// back twice goes further back) whose system is a different one.
pub fn previous(gens: &[Generation], current: u32, records: &BTreeMap<u32, Record>) -> Option<u32> {
    let now = gens.iter().find(|g| g.number == current)?;
    let pos = origin(current, records);
    gens.iter()
        .rev()
        .find(|g| g.number < pos && g.system != now.system)
        .map(|g| g.number)
}

/// H4: the computer was started on an older generation from the boot menu,
/// and nothing has switched since. Returns that generation (the newest
/// with the booted system).
pub fn booted_older(
    gens: &[Generation],
    current: u32,
    booted: &Path,
    running: &Path,
) -> Option<u32> {
    let now = gens.iter().find(|g| g.number == current)?;
    if booted != running || now.system == booted {
        return None;
    }
    gens.iter()
        .rev()
        .find(|g| g.system == booted && g.number < current)
        .map(|g| g.number)
}

/// The imported `.deb`s and AppImages an `apps.json` builds from (H2), by
/// id. Each one's file is in the store under gimbald's GC root of that id.
pub fn import_ids(apps_json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(apps_json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for list in ["debs", "appimages", "tars"] {
        for app in v.get(list).and_then(|l| l.as_array()).into_iter().flatten() {
            if let Some(id) = app.get("id").and_then(|s| s.as_str())
                && plain_id(id)
            {
                out.push(id.to_string());
            }
        }
    }
    out
}

/// The store file name `apps.json` gives the import `id` (`debs`,
/// `appimages`, or `tars`).
pub fn import_file_name(apps_json: &str, id: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(apps_json).ok()?;
    ["debs", "appimages", "tars"].iter().find_map(|list| {
        v.get(list)?
            .as_array()?
            .iter()
            .find(|a| a.get("id").and_then(|i| i.as_str()) == Some(id))?
            .get("file")?
            .as_str()
            .map(str::to_string)
    })
}

/// An id that can be a file name.
fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.contains('/')
        && !id.chars().any(char::is_control)
}

/// Records whose generation no longer exists (the weekly cleanup removed
/// it): they and their GC roots go (H1).
pub fn stale(records: &BTreeMap<u32, Record>, gens: &[Generation]) -> Vec<u32> {
    records
        .keys()
        .filter(|n| !gens.iter().any(|g| g.number == **n))
        .copied()
        .collect()
}

/// A go-back's `what` line. `date` is the date of the system gone back to
/// (its origin's); `target` its origin's record.
pub fn go_back_what(date: &str, target: Option<&Record>) -> String {
    match target
        .filter(|r| r.back_to.is_none())
        .and_then(|r| r.what.last())
    {
        Some(what) => format!(
            "Went back to the system from {date} (after: {}).",
            what.trim_end_matches('.')
        ),
        None => format!("Went back to the system from {date}."),
    }
}

/// What going back to `target` undoes: the `what` lines of the newer
/// generations up to the one in use, newest first, at most UNDONE_SHOWN,
/// then "and N more changes". Generations with no record add nothing. When
/// the cleanup removed some in between (a marked `target` is older than the
/// rest), the last line says that the list isn't everything.
pub fn undone(
    gens: &[Generation],
    records: &BTreeMap<u32, Record>,
    target: u32,
    current: u32,
) -> Vec<String> {
    let mut lines: Vec<String> = gens
        .iter()
        .rev()
        .filter(|g| g.number > target && g.number <= current)
        .filter_map(|g| records.get(&g.number))
        .flat_map(|r| r.what.iter().rev().cloned())
        .collect();
    let gone = (target.saturating_add(1)..=current).any(|n| !gens.iter().any(|g| g.number == n));
    if lines.len() > UNDONE_SHOWN {
        let more = lines.len() - UNDONE_SHOWN + 1;
        lines.truncate(UNDONE_SHOWN - 1);
        lines.push(if gone {
            format!("and at least {more} more changes")
        } else {
            format!("and {more} more changes")
        });
    } else if gone {
        lines.push("and older changes that History no longer lists".into());
    }
    lines
}

/// The Gimbal OS commit in a `flake.lock`'s `gimbal` input.
pub fn gimbal_rev(lock: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(lock).ok()?;
    let root = v.get("root")?.as_str()?;
    let input = v.get("nodes")?.get(root)?.get("inputs")?.get("gimbal")?;
    let node = input.as_str()?;
    let rev = v
        .get("nodes")?
        .get(node)?
        .get("locked")?
        .get("rev")?
        .as_str()?;
    Some(rev.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(number: u32, system: &str) -> Generation {
        Generation {
            number,
            system: PathBuf::from(system),
            time: i64::from(number) * 100,
        }
    }

    fn rec(n: u32, what: &str, back_to: Option<u32>) -> (u32, Record) {
        (
            n,
            Record {
                version: 1,
                generation: n,
                what: vec![what.to_string()],
                back_to,
                files_known: true,
                ..Record::default()
            },
        )
    }

    #[test]
    fn generations_are_listed_with_the_one_in_use() {
        let dir = std::env::temp_dir().join(format!("gm-gen-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (n, s) in [
            (3, "/nix/store/c"),
            (1, "/nix/store/a"),
            (12, "/nix/store/d"),
        ] {
            std::os::unix::fs::symlink(s, dir.join(format!("system-{n}-link"))).unwrap();
        }
        std::os::unix::fs::symlink("/x", dir.join("system-x-link")).unwrap();
        std::os::unix::fs::symlink("/x", dir.join("other-2-link")).unwrap();
        std::os::unix::fs::symlink("system-12-link", dir.join("system")).unwrap();
        let profile = dir.join("system");
        let gens = list(&profile);
        assert_eq!(
            gens.iter().map(|g| g.number).collect::<Vec<_>>(),
            vec![1, 3, 12]
        );
        assert_eq!(gens[1].system, PathBuf::from("/nix/store/c"));
        assert!(gens[0].time > 0);
        assert_eq!(current(&profile), Some(12));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn previous_skips_the_same_system_and_follows_go_backs() {
        let gens = vec![
            g(1, "/s/a"),
            g(2, "/s/b"),
            g(3, "/s/b"),
            g(4, "/s/c"),
            g(5, "/s/b"),
        ];
        let none = BTreeMap::new();
        assert_eq!(previous(&gens, 4, &none), Some(3));
        // 3 has 2's system: the previous different one is 1.
        assert_eq!(previous(&gens, 3, &none), Some(1));
        // 5 went back to 3: the previous is older than 3, not 4.
        let records: BTreeMap<u32, Record> = [rec(5, "Went back", Some(3))].into();
        assert_eq!(previous(&gens, 5, &records), Some(1));
        assert_eq!(origin(5, &records), 3);
        assert_eq!(origin(4, &records), 4);
        assert_eq!(previous(&gens, 1, &none), None);
        assert_eq!(previous(&gens, 9, &none), None);
    }

    #[test]
    fn the_boot_menu_case_is_found() {
        let gens = vec![g(1, "/s/a"), g(2, "/s/b"), g(3, "/s/c")];
        let p = |s: &str| PathBuf::from(s);
        // Started 2 from the menu, nothing switched since: offer 2.
        assert_eq!(booted_older(&gens, 3, &p("/s/b"), &p("/s/b")), Some(2));
        // Started the newest: nothing.
        assert_eq!(booted_older(&gens, 3, &p("/s/c"), &p("/s/c")), None);
        // Started 2, then switched (an update since): nothing.
        assert_eq!(booted_older(&gens, 3, &p("/s/b"), &p("/s/c")), None);
        // Started a system no generation has: nothing.
        assert_eq!(booted_older(&gens, 3, &p("/s/z"), &p("/s/z")), None);
    }

    #[test]
    fn import_ids_are_read_from_apps_json() {
        let json = r#"{"version":1,
          "debs":[{"id":"zoom","file":"aa-zoom.deb"},{"id":"../x"},{"file":"no-id"}],
          "appimages":[{"id":"org.app","file":"bb-app.AppImage"}],
          "nixpkgs":[{"attr":"hello"}]}"#;
        assert_eq!(import_ids(json), vec!["zoom", "org.app"]);
        assert!(import_ids("not json").is_empty());
        assert_eq!(
            import_file_name(json, "org.app").as_deref(),
            Some("bb-app.AppImage")
        );
        assert_eq!(import_file_name(json, "nope"), None);
    }

    #[test]
    fn records_without_a_generation_are_stale() {
        let gens = vec![g(4, "/s/a"), g(5, "/s/b")];
        let records: BTreeMap<u32, Record> =
            [rec(2, "a", None), rec(4, "b", None), rec(5, "c", None)].into();
        assert_eq!(stale(&records, &gens), vec![2]);
    }

    #[test]
    fn going_back_says_what_it_undoes() {
        assert_eq!(
            go_back_what(
                "Dec 5, 14:02",
                Some(&rec(3, "Installed Zoom, version 6.2.", None).1)
            ),
            "Went back to the system from Dec 5, 14:02 (after: Installed Zoom, version 6.2)."
        );
        assert_eq!(
            go_back_what("Dec 5, 14:02", None),
            "Went back to the system from Dec 5, 14:02."
        );
        // A go-back's own line is never nested in another's.
        assert_eq!(
            go_back_what("Dec 5, 14:02", Some(&rec(4, "Went back to x.", Some(3)).1)),
            "Went back to the system from Dec 5, 14:02."
        );
        let gens: Vec<Generation> = (1..=12).map(|n| g(n, &format!("/s/{n}"))).collect();
        let records: BTreeMap<u32, Record> = (2..=12)
            .map(|n| rec(n, &format!("change {n}"), None))
            .collect();
        assert_eq!(
            undone(&gens, &records, 9, 11),
            vec!["change 11", "change 10"]
        );
        let long = undone(&gens, &records, 1, 12);
        assert_eq!(long.len(), UNDONE_SHOWN);
        assert_eq!(long[0], "change 12");
        assert_eq!(long.last().unwrap(), "and 4 more changes");
        // A marked system is older than the ones the cleanup left: the list
        // says it isn't everything.
        let left: Vec<Generation> = [2, 11, 12].map(|n| g(n, &format!("/s/{n}"))).to_vec();
        assert_eq!(
            undone(&left, &records, 2, 12),
            vec![
                "change 12",
                "change 11",
                "and older changes that History no longer lists"
            ]
        );
        let left: Vec<Generation> = gens.iter().filter(|x| x.number != 3).cloned().collect();
        assert_eq!(
            undone(&left, &records, 1, 12).last().unwrap(),
            "and at least 3 more changes"
        );
    }

    /// A profile folder as gimbald leaves it: `systems` as `system-N-link`,
    /// the last one in use, and `marked` as their own profiles.
    fn profile(name: &str, systems: &[u32], marked: &[u32]) -> PathBuf {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("gm-gen-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(MARK_FOLDER)).unwrap();
        for n in systems {
            symlink(format!("/s/{n}"), dir.join(format!("system-{n}-link"))).unwrap();
        }
        symlink(
            format!("system-{}-link", systems.last().unwrap()),
            dir.join("system"),
        )
        .unwrap();
        let profile = dir.join("system");
        for n in marked {
            let own = mark_profile(&profile, *n);
            let link = format!("{MARK_PREFIX}{n}-1-link");
            symlink(format!("/s/{n}"), own.with_file_name(&link)).unwrap();
            symlink(&link, own).unwrap();
        }
        profile
    }

    fn numbers(gens: &[Generation]) -> Vec<u32> {
        gens.iter().map(|g| g.number).collect()
    }

    #[test]
    fn marked_systems_stay_in_the_list_when_their_link_is_gone() {
        use std::os::unix::fs::symlink;
        // 4 still has its own link; the cleanup took 2's.
        let p = profile("marks", &[4, 9, 10], &[4, 2]);
        // What isn't a mark: another profile, a broken one, odd names.
        let dir = p.with_file_name(MARK_FOLDER);
        symlink("/s/7", dir.join("test-1-link")).unwrap();
        symlink("test-1-link", dir.join("test")).unwrap();
        symlink("known-good-8-1-link", dir.join("known-good-8")).unwrap();
        symlink("/s/1", dir.join("known-good-x")).unwrap();
        let m = marks(&p);
        assert_eq!(
            m.iter()
                .map(|m| (m.number, m.system.to_str().unwrap()))
                .collect::<Vec<_>>(),
            vec![(2, "/s/2"), (4, "/s/4")]
        );
        assert!(m[0].time > 0);
        assert_eq!(numbers(&list(&p)), vec![4, 9, 10]);
        let all = kept(&p);
        assert_eq!(numbers(&all), vec![2, 4, 9, 10], "each once");
        assert_eq!(all[0].system, PathBuf::from("/s/2"));
        assert!(only_marked(&list(&p), &m[0]) && !only_marked(&list(&p), &m[1]));
        assert_eq!(marked(&m, Path::new("/s/4")).map(|m| m.number), Some(4));
        assert_eq!(marked(&m, Path::new("/s/9")), None);
        // Records of marked systems aren't stale, so nothing removes them.
        let records: BTreeMap<u32, Record> =
            [rec(2, "a", None), rec(3, "b", None), rec(9, "c", None)].into();
        assert_eq!(stale(&records, &all), vec![3]);
        // Back to it from the boot menu, and by "previous".
        let two = Path::new("/s/2");
        assert_eq!(booted_older(&all, 10, two, two), Some(2));
        assert_eq!(previous(&all, 4, &records), Some(2));
        // No folder: no marks, and nothing breaks.
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(marks(&p).is_empty());
        assert_eq!(numbers(&kept(&p)), vec![4, 9, 10]);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    fn mark(number: u32) -> Mark {
        Mark {
            number,
            system: PathBuf::from(format!("/s/{number}")),
            time: 0,
        }
    }

    #[test]
    fn a_fourth_mark_takes_the_oldest_systems_place() {
        assert_eq!(gives_up(&[]), None);
        assert_eq!(gives_up(&[mark(3), mark(8)]), None);
        // The oldest system, whenever it was marked.
        let three = [mark(8), mark(3), mark(5)];
        assert_eq!(gives_up(&three).map(|m| m.number), Some(3));
    }

    #[test]
    fn the_system_you_have_now_is_the_one_you_have_been_running() {
        // 5 went back to 2: the same system under two numbers.
        let gens = vec![g(1, "/s/a"), g(2, "/s/b"), g(4, "/s/c"), g(5, "/s/b")];
        let have = |current, booted: &str, running: &str, restart| {
            having(
                &gens,
                Some(current),
                Some(Path::new(booted)),
                Some(Path::new(running)),
                restart,
            )
        };
        assert_eq!(have(4, "/s/c", "/s/c", false), Some(Having::InUse(4)));
        // Installed apps since the start: the one in use.
        assert_eq!(have(4, "/s/a", "/s/c", false), Some(Having::InUse(4)));
        // The number in use, not another with the same system.
        assert_eq!(have(5, "/s/b", "/s/b", false), Some(Having::InUse(5)));
        assert_eq!(have(2, "/s/b", "/s/b", false), Some(Having::InUse(2)));
        // Started 1 from the boot menu while 4 is the default.
        assert_eq!(have(4, "/s/a", "/s/a", false), Some(Having::InUse(1)));
        // An update brought a new Linux and nothing has started it yet.
        assert_eq!(have(4, "/s/a", "/s/c", true), Some(Having::Started(1)));
        // One that's no longer kept, or that no generation has: no offer.
        assert_eq!(have(4, "/s/gone", "/s/c", true), None);
        assert_eq!(have(4, "/s/x", "/s/x", false), None);
        assert_eq!(having(&gens, Some(4), None, None, false), None);
        assert_eq!(Having::Started(7).number(), 7);
    }

    #[test]
    fn an_update_offers_a_mark_unless_theres_one() {
        let gens = vec![g(2, "/s/2"), g(5, "/s/5"), g(7, "/s/7"), g(9, "/s/5")];
        let now = |n| Some(Having::InUse(n));
        assert_eq!(offer(&gens, &[], None), Offer::NotKept);
        assert_eq!(
            offer(&gens, &[mark(2)], now(7)),
            Offer::Mark {
                system: Having::InUse(7),
                instead: None
            }
        );
        // 9 is 5's system again.
        assert_eq!(offer(&gens, &[mark(5)], now(9)), Offer::Already);
        let three = [mark(2), mark(3), mark(5)];
        assert_eq!(
            offer(&gens, &three, Some(Having::Started(7))),
            Offer::Mark {
                system: Having::Started(7),
                instead: Some(2)
            }
        );
        assert_eq!(offer(&gens, &three, now(5)), Offer::Already);
    }

    #[test]
    fn back_to_the_newest_marked_system_that_isnt_in_use() {
        let gens = vec![g(2, "/s/2"), g(5, "/s/5"), g(7, "/s/7"), g(9, "/s/5")];
        let m = [mark(2), mark(5)];
        assert_eq!(newest_marked(&gens, 7, &m), Some(5));
        // 9 is 5's system again: the next one.
        assert_eq!(newest_marked(&gens, 9, &m), Some(2));
        assert_eq!(newest_marked(&gens, 5, &[mark(5)]), None);
        assert_eq!(newest_marked(&gens, 7, &[]), None);
    }

    #[test]
    fn a_marked_go_back_is_told_by_itself_once_its_origin_is_gone() {
        let records: BTreeMap<u32, Record> = [rec(9, "Went back", Some(4))].into();
        let gens = vec![g(4, "/s/4"), g(9, "/s/4")];
        assert_eq!(told_by(9, &gens, &records), 4, "its link is still there");
        assert_eq!(told_by(9, &gens[1..], &records), 9);
        assert_eq!(told_by(4, &gens, &records), 4);
    }

    #[test]
    fn a_marks_own_record_is_used_when_the_other_is_gone() {
        let dir = std::env::temp_dir().join(format!("gm-gen-marked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let save = |folder: &str, (n, r): (u32, Record)| {
            let d = dir.join(folder).join(n.to_string());
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("record.json"), r.to_json()).unwrap();
        };
        save(RECORDS, rec(4, "now", None));
        save(MARKED_RECORDS, rec(4, "when marked", None));
        save(MARKED_RECORDS, rec(2, "marked", None));
        let own = dir.join(RECORDS);
        let all = records(&own);
        assert_eq!(all.keys().copied().collect::<Vec<_>>(), vec![2, 4]);
        assert_eq!(all[&4].what, vec!["now"]);
        assert_eq!(all[&2].what, vec!["marked"]);
        assert_eq!(record_folder(&own, 4), own.join("4"));
        assert_eq!(record_folder(&own, 2), dir.join(MARKED_RECORDS).join("2"));
        assert_eq!(record_folder(&own, 9), own.join("9"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_different_kernel_or_initrd_needs_a_restart() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("gm-gen-linux-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for f in ["k1", "k2", "i1", "i2"] {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(f), "").unwrap();
        }
        for (s, k, i) in [
            ("a", "k1", "i1"),
            ("b", "k1", "i1"),
            ("c", "k2", "i1"),
            ("d", "k1", "i2"),
        ] {
            std::fs::create_dir_all(dir.join(s)).unwrap();
            symlink(dir.join(k), dir.join(s).join("kernel")).unwrap();
            symlink(dir.join(i), dir.join(s).join("initrd")).unwrap();
        }
        let other = |x: &str| other_linux(&dir.join("a"), &dir.join(x));
        assert!(!other("b"));
        assert!(other("c"));
        assert!(other("d"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_record_round_trips_and_reads_the_gimbal_rev() {
        let (_, mut r) = rec(7, "Installed hello.", None);
        r.files = vec!["flake.lock".into(), "apps.json".into()];
        r.history = Some("abc".into());
        let back = Record::parse(&r.to_json()).unwrap();
        assert_eq!(back, r);
        assert!(r.to_json().contains("\"filesKnown\": true"));
        let lock = r#"{"nodes":{"root":{"inputs":{"gimbal":"gimbal_2"}},
          "gimbal_2":{"locked":{"rev":"4e96434abc"}}},"root":"root","version":7}"#;
        assert_eq!(gimbal_rev(lock).as_deref(), Some("4e96434abc"));
        assert_eq!(gimbal_rev("{}"), None);
    }

    #[test]
    fn records_are_read_from_their_folders() {
        let dir = std::env::temp_dir().join(format!("gm-gen-records-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (n, r) in [rec(3, "a", None), rec(4, "b", Some(3))] {
            std::fs::create_dir_all(dir.join(n.to_string())).unwrap();
            std::fs::write(dir.join(n.to_string()).join("record.json"), r.to_json()).unwrap();
        }
        std::fs::create_dir_all(dir.join("junk")).unwrap();
        let all = records(&dir);
        assert_eq!(all.keys().copied().collect::<Vec<_>>(), vec![3, 4]);
        assert_eq!(all[&4].back_to, Some(3));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
