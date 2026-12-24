// SPDX-License-Identifier: GPL-3.0-or-later
//! Earlier systems and going back to them (gimbal-manager-prompts/
//! H1-go-back-and-history.md). gimbald writes a record for each system
//! generation it switched to; Gimbal Manager and `gimbal back` read them,
//! with the profile's `system-N-link`s, as the user. This is the logic
//! without the commands: listing, "previous", the boot-menu check (H4),
//! pruning, and the import files a record keeps alive (H2).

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

/// The records under `dir` (gimbald's `generations/`), by generation.
pub fn records(dir: &Path) -> BTreeMap<u32, Record> {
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
/// then "and N more changes". Generations with no record add nothing.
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
    if lines.len() > UNDONE_SHOWN {
        let more = lines.len() - UNDONE_SHOWN + 1;
        lines.truncate(UNDONE_SHOWN - 1);
        lines.push(format!("and {more} more changes"));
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
