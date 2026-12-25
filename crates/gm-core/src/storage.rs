// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Storage (gimbal-manager-prompts/M16-storage.md): what fills
//! the system drive, and the rules and words for freeing space.
//!
//! - The parts (ST1) from `du -sb`'s output, the snapshot tool's
//!   `space.json` and the free space.
//! - Earlier systems (ST2): which generations may go, keeping the newest N,
//!   the one in use, the booted one and those marked as known good (M55).
//! - Unused system files (ST4): `nix-store --gc`'s summary line.
//! - Caches and build folders (ST5) by name.
//! - Home snapshots' findings (ST7) in words, as `gimbal snapshots show`
//!   says them.
//! - Flatpak's unused runtimes (ST8) from `flatpak uninstall --unused`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::drives::size_label;
use crate::generations::{self, Generation, Mark};

/// The parts of the system drive, in the page's order.
pub const PARTS: [(&str, &str); 8] = [
    ("system", "Gimbal OS and apps"),
    ("snapshots", "Home snapshots"),
    ("flatpak", "Flatpak apps"),
    ("caches", "Caches and build folders"),
    ("trash", "Trash"),
    ("files", "Your files"),
    ("logs", "Logs"),
    ("other", "Other system files"),
];

/// `du -sb PATH`'s first number.
pub fn du_bytes(output: &str) -> Option<u64> {
    output.split_whitespace().next()?.parse().ok()
}

/// The parts' shares of the drive for the bar: (id, fraction), free last.
/// Parts the drive's used total can't hold (btrfs compression, sharing) are
/// scaled down together so the bar never overflows.
pub fn shares(parts: &[(&str, u64)], size: u64, free: u64) -> Vec<(String, f64)> {
    if size == 0 {
        return Vec::new();
    }
    let used = size.saturating_sub(free) as f64;
    let total: f64 = parts.iter().map(|(_, b)| *b as f64).sum();
    let scale = if total > used && total > 0.0 {
        used / total
    } else {
        1.0
    };
    let mut out: Vec<(String, f64)> = parts
        .iter()
        .map(|(id, b)| (id.to_string(), *b as f64 * scale / size as f64))
        .collect();
    out.push(("free".into(), free as f64 / size as f64));
    out
}

/// "412 GB free of 1.0 TB".
pub fn drive_words(size: u64, free: u64) -> String {
    format!("{} free of {}", size_label(free), size_label(size))
}

/// The snapshot tool's `/var/lib/gimbal-snapshots/space.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SnapshotSpace {
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub snapshots: u32,
    #[serde(default)]
    pub measured: bool,
    #[serde(default)]
    pub time: i64,
}

/// One of the snapshot tool's findings (`user-UID/check.json`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub folder: String,
    #[serde(default, rename = "keptBytes")]
    pub kept_bytes: u64,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub models: bool,
    #[serde(default)]
    pub time: i64,
}

/// `check.json`'s findings from the last week (the tool's own window).
pub fn findings(check_json: &str, now: i64) -> Vec<Finding> {
    #[derive(Deserialize)]
    struct Check {
        #[serde(default)]
        findings: Vec<Finding>,
    }
    serde_json::from_str::<Check>(check_json)
        .map(|c| c.findings)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.time >= now - 7 * 86_400)
        .collect()
}

/// A finding in words, as `gimbal snapshots show` says it.
pub fn finding_words(f: &Finding) -> (String, String) {
    let folder = if f.folder.is_empty() {
        "your home folder".to_string()
    } else {
        f.folder.clone()
    };
    match f.kind.as_str() {
        "growth" | "snapshot" => {
            let head = if f.kind == "growth" {
                format!("Snapshots grew by {}", size_label(f.bytes))
            } else {
                format!(
                    "The snapshot from {} holds {} of its own",
                    f.date,
                    size_label(f.bytes)
                )
            };
            let body = if f.kept_bytes > 0 {
                format!(
                    "Mostly from {folder}: {} of deleted or replaced files the snapshots are still keeping.",
                    size_label(f.kept_bytes)
                )
            } else {
                "Gimbal couldn't tell which folder caused it.".to_string()
            };
            (head, body)
        }
        _ => {
            let what = if f.models {
                "model files"
            } else {
                "large files"
            };
            (
                format!("{} of new {what}", size_label(f.bytes)),
                format!(
                    "In {folder}. They can probably be downloaded again, so they don't need snapshots."
                ),
            )
        }
    }
}

/// Whether Free… is offered: snapshots keep files from a known folder.
pub fn can_free(f: &Finding) -> bool {
    matches!(f.kind.as_str(), "growth" | "snapshot") && !f.folder.is_empty()
}

/// Free…'s question (the tool's own warning).
pub fn free_question(folder: &str) -> String {
    format!(
        "This deletes the snapshots that keep deleted or changed files from {folder}. \
         Everything else those snapshots hold goes too, so you can't get files back from those times anymore."
    )
}

/// The keep choices for Remove earlier systems (ST2): 12 is the boot menu's.
pub const KEEP_CHOICES: [usize; 3] = [3, 5, 12];
pub const KEEP_DEFAULT: usize = 12;

/// The generations that go when keeping the newest `keep`: never the one in
/// use, never the booted one (`booted` is its system's store path), never
/// one marked as known good (M55).
pub fn to_remove(
    gens: &[Generation],
    current: u32,
    booted: Option<&Path>,
    keep: usize,
    marks: &[Mark],
) -> Vec<u32> {
    past(gens, keep)
        .filter(|g| g.number != current)
        .filter(|g| booted.is_none_or(|b| g.system != b))
        .filter(|g| generations::marked(marks, &g.system).is_none())
        .map(|g| g.number)
        .collect()
}

/// Everything but the newest `keep`, newest first.
fn past(gens: &[Generation], keep: usize) -> impl Iterator<Item = &Generation> {
    let mut newest: Vec<&Generation> = gens.iter().collect();
    newest.sort_by_key(|g| std::cmp::Reverse(g.number));
    newest.into_iter().skip(keep.max(1))
}

/// How many marks keep a system that isn't among the newest `keep`.
pub fn marked_past(gens: &[Generation], keep: usize, marks: &[Mark]) -> usize {
    marks
        .iter()
        .filter(|m| past(gens, keep).any(|g| g.number == m.number))
        .count()
}

/// The earlier systems, not counting the one in use.
pub fn earlier(gens: &[Generation], current: u32) -> Vec<&Generation> {
    gens.iter().filter(|g| g.number != current).collect()
}

fn day(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{} {d}", months[(m - 1) as usize])
}

/// "259 earlier systems, the oldest from Nov 28", "1 earlier system, from
/// Dec 6", "No earlier systems".
pub fn systems_words(gens: &[Generation], current: u32) -> String {
    let e = earlier(gens, current);
    let oldest = e.iter().map(|g| g.time).filter(|t| *t > 0).min();
    match (e.len(), oldest) {
        (0, _) => "No earlier systems".to_string(),
        (1, Some(t)) => format!("1 earlier system, from {}", day(t)),
        (1, None) => "1 earlier system".to_string(),
        (n, Some(t)) => format!("{n} earlier systems, the oldest from {}", day(t)),
        (n, None) => format!("{n} earlier systems"),
    }
}

/// The question before removing (ST2). `marked` systems stay although they
/// aren't among the newest (M55).
pub fn remove_question(going: usize, keep: usize, marked: usize) -> String {
    let and_marked = match marked {
        0 => String::new(),
        1 => " and the one you marked as known good".to_string(),
        n => format!(" and the {n} you marked as known good"),
    };
    match going {
        0 if marked > 0 => format!(
            "Besides the newest {keep}{and_marked}, there are no earlier systems, so nothing would be removed."
        ),
        0 => format!("There are no more than {keep} earlier systems, so nothing would be removed."),
        1 => format!(
            "1 earlier system will be removed. Settings → History and the boot menu can then only go back to the newest {keep}{and_marked}."
        ),
        n => format!(
            "{n} earlier systems will be removed. Settings → History and the boot menu can then only go back to the newest {keep}{and_marked}."
        ),
    }
}

/// The marked systems' row (M55): "2 systems, from Dec 1 and Dec 8. They
/// take 5.6 GB…". `dates` are the systems' own; `bytes` is what only they
/// use, `None` while it's being measured.
pub fn marked_words(dates: &[String], bytes: Option<u64>) -> String {
    let which = match dates {
        [] => return "None".to_string(),
        [one] => format!("1 system, from {one}. It"),
        [most @ .., last] => format!(
            "{} systems, from {} and {last}. They",
            dates.len(),
            most.join(", ")
        ),
    };
    let one = dates.len() == 1;
    let room = match bytes {
        None => String::new(),
        Some(b) if b < 1_000_000 => format!(
            " {} no space of {} own yet, and",
            if one { "takes" } else { "take" },
            if one { "its" } else { "their" }
        ),
        Some(b) => format!(
            " {} {} that nothing else needs, and",
            if one { "takes" } else { "take" },
            size_label(b)
        ),
    };
    format!(
        "{which}{room} {} until you remove the mark.",
        if one { "stays" } else { "stay" }
    )
}

/// `nix-store --gc`'s last line ("449 store paths deleted, 2.8 GiB freed")
/// in bytes.
pub fn gc_freed(output: &str) -> Option<u64> {
    let line = output.lines().rev().find(|l| l.contains(" freed"))?;
    let before = line.split(" freed").next()?;
    let mut words = before.split_whitespace().rev();
    let unit = words.next()?;
    let n: f64 = words.next()?.trim_end_matches(',').parse().ok()?;
    let mult = match unit {
        "B" | "bytes" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0_f64.powi(4),
        _ => return None,
    };
    Some((n * mult) as u64)
}

/// "Freed 2.8 GB." / "Nothing was left to free."
pub fn freed_words(bytes: u64) -> String {
    if bytes < 1_000_000 {
        "Nothing was left to free.".to_string()
    } else {
        format!("Freed {}.", size_label(bytes))
    }
}

/// The unused system files' row (ST4): "Up to 3.4 GB can be freed". Nix
/// counts files before btrfs's compression and deduplication, so the
/// drive gains less (the build VM: 2.5 GB estimated, 902 MB gained).
pub fn unused_words(bytes: Option<u64>) -> String {
    match bytes {
        None => "Measuring…".to_string(),
        Some(b) if b < 1_000_000 => "Nothing to free right now".to_string(),
        Some(b) => format!("Up to {} can be freed", size_label(b)),
    }
}

/// A cache or build folder (ST5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cache {
    pub path: PathBuf,
    pub bytes: u64,
}

/// Folders smaller than this are grouped as "Other caches".
pub const SMALL_CACHE: u64 = 10_000_000;

/// Known app names for `~/.cache/<folder>`.
fn app_name(folder: &str) -> Option<&'static str> {
    Some(match folder {
        "zen" => "Zen Browser",
        "BraveSoftware" => "Brave",
        "mozilla" => "Firefox",
        "google-chrome" => "Google Chrome",
        "chromium" => "Chromium",
        "thumbnails" => "Thumbnails",
        "fontconfig" => "Font cache",
        "mesa_shader_cache" | "mesa_shader_cache_db" | "radv_builtin_shaders" => {
            "Graphics shader cache"
        }
        "nix" => "Nix",
        "pip" => "Python packages (pip)",
        "flatpak" => "Flatpak",
        "gimbal-manager" => "Gimbal Manager",
        "gimbal-files" => "Gimbal Files",
        "spotify" => "Spotify",
        "go-build" => "Go builds",
        "yarn" => "Yarn",
        "electron" => "Electron",
        _ => return None,
    })
}

/// A cache's title and subtitle: "Zen Browser" / "~/.cache/zen", "Rust
/// build folder: gimbal-manager" / "~/Code/gimbal-manager/target".
pub fn cache_words(c: &Cache, home: &Path) -> (String, String) {
    let shown = match c.path.strip_prefix(home) {
        Ok(rel) => format!("~/{}", rel.display()),
        Err(_) => c.path.display().to_string(),
    };
    let name = c
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = c.path.parent();
    let title = if parent == Some(&home.join(".cache")) {
        app_name(&name).map(str::to_string).unwrap_or(name)
    } else if name == "target" && parent.is_some_and(|p| p.join("Cargo.toml").exists()) {
        let project = parent
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("Rust build folder: {project}")
    } else if name == "registry" && parent.is_some_and(|p| p.ends_with(".cargo")) {
        "Rust's downloaded crates".to_string()
    } else {
        let project = parent
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if project.is_empty() {
            name
        } else {
            format!("{name} in {project}")
        }
    };
    (title, format!("{shown} · {}", size_label(c.bytes)))
}

/// Clear's question (ST5): `shown` is the folder as the row shows it
/// ("~/gm-src/target").
pub fn clear_question(shown: &str, in_cache: bool) -> String {
    let close = if in_cache {
        " Close the app first if it's open."
    } else {
        ""
    };
    format!(
        "Everything in {shown} is deleted. It isn't moved to the Trash, so the space is freed now. The app or build makes it again when it needs it.{close}"
    )
}

/// Big files in Downloads (ST6): files over this are listed.
pub const BIG_DOWNLOAD: u64 = 100_000_000;

/// One unused runtime: its id and branch (`flatpak uninstall --unused`
/// prints no architecture).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unused {
    pub id: String,
    pub branch: String,
}

/// What `flatpak uninstall --unused` lists before its question (answered
/// "n"): " 1.\t   \tID\tBRANCH\tr" lines (Flatpak 1.18.4 in the build VM).
pub fn flatpak_unused(output: &str) -> Vec<Unused> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line
                .split('\t')
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .collect();
            let n = fields.first()?.strip_suffix('.')?;
            n.parse::<u32>().ok()?;
            let id = fields.get(1)?;
            id.contains('.').then(|| Unused {
                id: id.to_string(),
                branch: fields.get(2).map(|b| b.to_string()).unwrap_or_default(),
            })
        })
        .collect()
}

/// "462.0 MB" (Flatpak's sizes, with a no-break space) in bytes.
pub fn flatpak_size(text: &str) -> Option<u64> {
    let t = text.replace('\u{a0}', " ");
    let mut w = t.split_whitespace();
    let n: f64 = w.next()?.parse().ok()?;
    let mult = match w.next()? {
        "bytes" | "B" => 1.0,
        "kB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((n * mult) as u64)
}

/// The size of an unused runtime from `flatpak list --columns=ref,size`'s
/// "ID/ARCH/BRANCH\tSIZE" lines.
pub fn unused_size(list: &str, u: &Unused) -> Option<u64> {
    list.lines().find_map(|l| {
        let (r, size) = l.split_once('\t')?;
        let mut parts = r.split('/');
        let id = parts.next()?;
        let _arch = parts.next()?;
        let branch = parts.next()?;
        (id == u.id && branch == u.branch)
            .then(|| flatpak_size(size))
            .flatten()
    })
}

/// "2 unused runtimes" / "No unused runtimes".
pub fn unused_runtimes_words(n: usize) -> String {
    match n {
        0 => "No unused runtimes".to_string(),
        1 => "1 unused runtime".to_string(),
        n => format!("{n} unused runtimes"),
    }
}

/// An unused Flatpak runtime with its size and installation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UnusedRuntime {
    pub id: String,
    pub branch: String,
    #[serde(default)]
    pub size: Option<u64>,
    /// The person's own installation (`--user`), not the system's.
    #[serde(default)]
    pub user: bool,
}

/// Another drive: where it's mounted, its size and free space.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OtherDrive {
    pub mount: String,
    pub size: u64,
    pub free: u64,
}

/// Everything the page shows, read once (also the tests' stand-in,
/// `storage-state.json`). `None` parts are still being measured.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StorageState {
    pub size: u64,
    pub free: u64,
    #[serde(default)]
    pub parts: std::collections::BTreeMap<String, u64>,
    #[serde(default)]
    pub unused: Option<u64>,
    #[serde(default)]
    pub systems: Vec<Generation>,
    /// The ones marked as known good (M55), their dates as History shows
    /// them, and what only they use.
    #[serde(default)]
    pub marks: Vec<Mark>,
    #[serde(default)]
    pub mark_dates: Vec<String>,
    #[serde(default)]
    pub marked_bytes: Option<u64>,
    #[serde(default)]
    pub current: u32,
    #[serde(default)]
    pub booted: Option<PathBuf>,
    #[serde(default)]
    pub caches: Vec<Cache>,
    #[serde(default)]
    pub downloads: Vec<(PathBuf, u64)>,
    #[serde(default)]
    pub flatpak: Vec<UnusedRuntime>,
    #[serde(default)]
    pub snapshots: Option<SnapshotSpace>,
    #[serde(default)]
    pub findings: Vec<Finding>,
    #[serde(default)]
    pub other_drives: Vec<OtherDrive>,
}

/// "Other system files": what the drive uses that no part measured (the
/// swap file, `/var`, other accounts' homes). Zero when the parts cover it.
pub fn other_bytes(size: u64, free: u64, parts: &std::collections::BTreeMap<String, u64>) -> u64 {
    let counted: u64 = parts
        .iter()
        .filter(|(id, _)| id.as_str() != "other")
        .map(|(_, b)| *b)
        .sum();
    size.saturating_sub(free).saturating_sub(counted)
}

/// "Your files" = the home folder less its caches and Trash (they're in
/// home too, and have their own rows).
pub fn your_files(home: u64, caches_in_home: u64, trash: u64) -> u64 {
    home.saturating_sub(caches_in_home).saturating_sub(trash)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(n: u32, time: i64, system: &str) -> Generation {
        Generation {
            number: n,
            system: PathBuf::from(system),
            time,
        }
    }

    #[test]
    fn sizes_and_shares() {
        assert_eq!(your_files(10_000, 3_000, 500), 6_500);
        assert_eq!(your_files(100, 300, 0), 0);
        let mut p = std::collections::BTreeMap::new();
        p.insert("system".to_string(), 48u64);
        p.insert("files".to_string(), 8u64);
        assert_eq!(other_bytes(85, 17, &p), 12, "the VM: 68 used, 56 counted");
        p.insert("other".to_string(), 99u64);
        assert_eq!(other_bytes(85, 17, &p), 12, "its own value isn't counted");
        assert_eq!(other_bytes(10, 9, &p), 0);
        assert_eq!(du_bytes("9164863062\t/nix/store\n"), Some(9_164_863_062));
        assert_eq!(du_bytes(""), None);
        let s = shares(&[("system", 300), ("files", 100)], 1000, 600);
        assert_eq!(s.len(), 3);
        assert!((s[0].1 - 0.3).abs() < 1e-9 && (s[2].1 - 0.6).abs() < 1e-9);
        // More than the drive's used space (shared extents): scaled down.
        let s = shares(&[("system", 600), ("files", 200)], 1000, 600);
        let used: f64 = s[..2].iter().map(|x| x.1).sum();
        assert!((used - 0.4).abs() < 1e-9);
        assert!(shares(&[], 0, 0).is_empty());
        assert_eq!(
            drive_words(999_129_350_144, 920_155_578_368),
            "920 GB free of 999 GB"
        );
    }

    #[test]
    fn which_systems_go() {
        let gens: Vec<Generation> = (1..=20)
            .map(|n| {
                g(
                    n,
                    1_796_300_000 + i64::from(n) * 3600,
                    &format!("/nix/store/s{n}"),
                )
            })
            .collect();
        // Keep 12: 1–8 go.
        assert_eq!(
            to_remove(&gens, 20, None, 12, &[]),
            (1..=8).rev().collect::<Vec<_>>()
        );
        // The one in use is never removed, even when old (gone back to 3).
        let r = to_remove(&gens, 3, None, 5, &[]);
        assert!(!r.contains(&3) && r.contains(&4) && !r.contains(&16));
        // Nor the booted one.
        let r = to_remove(&gens, 20, Some(Path::new("/nix/store/s2")), 12, &[]);
        assert!(!r.contains(&2) && r.contains(&1));
        // Never fewer than 1 kept; nothing when there are few.
        assert_eq!(to_remove(&gens[..3], 3, None, 12, &[]), Vec::<u32>::new());
        assert_eq!(to_remove(&gens, 20, None, 0, &[]).len(), 19);
        // Nor a marked one (M55): 4 is old, 18 is among the newest anyway.
        let marks: Vec<Mark> = [4, 18]
            .map(|n| Mark {
                number: n,
                system: PathBuf::from(format!("/nix/store/s{n}")),
                time: 0,
            })
            .to_vec();
        assert_eq!(
            to_remove(&gens, 20, None, 12, &marks),
            vec![8, 7, 6, 5, 3, 2, 1]
        );
        assert_eq!(marked_past(&gens, 12, &marks), 1);
        assert_eq!(marked_past(&gens, 1, &marks), 2);
        assert_eq!(marked_past(&gens, 12, &[]), 0);
    }

    #[test]
    fn marked_systems_in_words() {
        let d = |n: usize| {
            ["Dec 1, 08:25", "Dec 8, 09:10", "Dec 24, 11:53"][..n]
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(marked_words(&[], None), "None");
        assert_eq!(
            marked_words(&d(1), None),
            "1 system, from Dec 1, 08:25. It stays until you remove the mark."
        );
        assert_eq!(
            marked_words(&d(1), Some(5_600_000_000)),
            "1 system, from Dec 1, 08:25. It takes 5.6 GB that nothing else needs, and stays until you remove the mark."
        );
        assert_eq!(
            marked_words(&d(3), Some(10)),
            "3 systems, from Dec 1, 08:25, Dec 8, 09:10 and Dec 24, 11:53. They take no space of their own yet, and stay until you remove the mark."
        );
        assert_eq!(
            remove_question(3, 12, 1),
            "3 earlier systems will be removed. Settings → History and the boot menu can then only go back to the newest 12 and the one you marked as known good."
        );
        assert_eq!(
            remove_question(0, 12, 2),
            "Besides the newest 12 and the 2 you marked as known good, there are no earlier systems, so nothing would be removed."
        );
    }

    #[test]
    fn systems_in_words() {
        let gens = vec![
            g(1, 1_795_900_000, "/a"), // Nov 28, 2026
            g(2, 1_796_000_000, "/b"),
            g(3, 1_796_100_000, "/c"),
        ];
        assert_eq!(
            systems_words(&gens, 3),
            "2 earlier systems, the oldest from Nov 28"
        );
        assert_eq!(
            systems_words(&gens[..2], 2),
            "1 earlier system, from Nov 28"
        );
        assert_eq!(systems_words(&gens[..1], 1), "No earlier systems");
        assert_eq!(
            remove_question(247, 12, 0),
            "247 earlier systems will be removed. Settings → History and the boot menu can then only go back to the newest 12."
        );
        assert!(remove_question(0, 12, 0).contains("nothing would be removed"));
    }

    #[test]
    fn garbage_collection_lines() {
        assert_eq!(
            gc_freed(
                "deleting unused links...\nnote: hard linking is currently saving 1.0 GiB\n449 store paths deleted, 2.8 GiB freed\n"
            ),
            Some((2.8 * 1024.0 * 1024.0 * 1024.0) as u64)
        );
        assert_eq!(gc_freed("0 store paths deleted, 0.0 MiB freed"), Some(0));
        assert_eq!(gc_freed("nothing"), None);
        assert_eq!(freed_words(3_006_477_107), "Freed 3.0 GB.");
        assert_eq!(freed_words(0), "Nothing was left to free.");
        assert_eq!(unused_words(None), "Measuring…");
        assert_eq!(
            unused_words(Some(3_400_000_000)),
            "Up to 3.4 GB can be freed"
        );
        assert_eq!(unused_words(Some(10)), "Nothing to free right now");
    }

    #[test]
    fn caches_by_name() {
        let dir = std::env::temp_dir().join(format!("gm-storage-test-{}", std::process::id()));
        let home = dir.join("home");
        let proj = home.join("Code/gimbal-manager");
        std::fs::create_dir_all(proj.join("target")).unwrap();
        std::fs::write(proj.join("Cargo.toml"), "").unwrap();
        let c = |p: PathBuf, b| Cache { path: p, bytes: b };
        assert_eq!(
            cache_words(&c(home.join(".cache/zen"), 818_077_891), &home),
            (
                "Zen Browser".to_string(),
                "~/.cache/zen · 818 MB".to_string()
            )
        );
        assert_eq!(
            cache_words(&c(proj.join("target"), 109_000_000_000), &home).0,
            "Rust build folder: gimbal-manager"
        );
        assert_eq!(
            cache_words(&c(home.join(".cargo/registry"), 67_000_000), &home).0,
            "Rust's downloaded crates"
        );
        assert_eq!(
            cache_words(&c(home.join(".cache/some-app"), 1), &home).0,
            "some-app"
        );
        assert_eq!(
            cache_words(&c(home.join("proj/.build-cache"), 1), &home).0,
            ".build-cache in proj"
        );
        assert!(
            clear_question("~/.cache/zen", true).ends_with("Close the app first if it's open.")
        );
        assert!(
            clear_question("~/gm-src/target", false)
                .starts_with("Everything in ~/gm-src/target is deleted.")
        );
        assert!(!clear_question("~/gm-src/target", false).contains("Close"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flatpaks_unused_runtimes() {
        // The build VM, Dec 7: Flatseal removed, its runtime left.
        let out = "\n\n 1.\t   \torg.freedesktop.Platform.GL.default\t25.08\tr\n 2.\t   \torg.freedesktop.Platform.GL.default\t25.08-extra\tr\n 3.\t   \torg.gnome.Platform\t50\tr\n\nProceed with these changes to the system installation? [Y/n]: n\n";
        let u = flatpak_unused(out);
        assert_eq!(u.len(), 3);
        assert_eq!(
            u[1],
            Unused {
                id: "org.freedesktop.Platform.GL.default".into(),
                branch: "25.08-extra".into()
            }
        );
        assert!(flatpak_unused("Nothing unused to uninstall\n").is_empty());
        let list = "org.freedesktop.Platform.GL.default/x86_64/25.08\t462.0\u{a0}MB\norg.freedesktop.Platform.GL.default/x86_64/25.08-extra\t462.1\u{a0}MB\norg.gnome.Platform/x86_64/50\t1.1\u{a0}GB\n";
        assert_eq!(unused_size(list, &u[0]), Some(462_000_000));
        assert_eq!(unused_size(list, &u[2]), Some(1_100_000_000));
        assert_eq!(flatpak_size("1.4\u{a0}MB"), Some(1_400_000));
        assert_eq!(unused_runtimes_words(3), "3 unused runtimes");
    }

    #[test]
    fn snapshot_findings_in_words() {
        let now = 1_796_650_000;
        let json = r#"{"findings":[
          {"id":"growth-1","kind":"growth","bytes":12000000000,"limit":1,"folder":"models","keptBytes":11000000000,"time":1796640000},
          {"id":"large-x","kind":"large","bytes":4000000000,"folder":"Downloads/iso","models":false,"time":1796640000},
          {"id":"old","kind":"growth","bytes":1,"folder":"x","keptBytes":0,"time":1700000000}
        ]}"#;
        let f = findings(json, now);
        assert_eq!(f.len(), 2, "the week-old one is left out");
        assert_eq!(
            finding_words(&f[0]),
            (
                "Snapshots grew by 12 GB".to_string(),
                "Mostly from models: 11 GB of deleted or replaced files the snapshots are still keeping.".to_string()
            )
        );
        assert!(can_free(&f[0]) && !can_free(&f[1]));
        assert_eq!(finding_words(&f[1]).0, "4.0 GB of new large files");
        assert!(free_question("models").contains("can't get files back"));
        assert!(findings("not json", now).is_empty());
    }
}
