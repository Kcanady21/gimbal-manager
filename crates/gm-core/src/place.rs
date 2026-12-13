// SPDX-License-Identifier: GPL-3.0-or-later
//! Where things go (gimbal-manager-prompts/SCOPE-AI.md, AI-D12): the drive
//! first, then the folder, both prefilled. The drive is the one used last
//! time, the first time the main drive (the home folder's); the folder is
//! the models folder used on that drive before, else a new `Models` at its
//! top (`~/Models` on the main drive). Room is checked against the engine's
//! own minimum. A new folder in the home folder on Btrfs is made as a
//! subvolume of its own, so the hourly snapshots skip it.
//!
//! Project Maya's question (`maya_setup`, HANDOFF-17) is one use of these
//! rules, with Maya's own needs. The drives come from `lsblk -J`. No I/O.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// A new models folder's name (AI-D12, Kyle Dec 12).
pub const FOLDER: &str = "Models";

/// Which drive is offered the first time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstPick {
    /// The main drive (AI-D12).
    MainDrive,
    /// The roomiest NVMe that isn't the main drive, then the main drive
    /// (Maya's, HANDOFF-17: its files are 70–260 GB).
    RoomiestNvmeOffMain,
}

/// What an engine's files need from a drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Need {
    /// "Maya", in "too slow for Maya".
    pub engine: &'static str,
    /// "Maya's models", in "Choose a folder for Maya's models."
    pub whose: &'static str,
    /// Less free space than this and a drive can't be chosen.
    pub min_free: u64,
    pub hard_disk_ok: bool,
    pub first: FirstPick,
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// Whether a new models folder is made as a Btrfs subvolume of its own: it
/// doesn't exist yet, it's inside the home folder (not the home folder
/// itself), and the home folder is on Btrfs. The hourly home snapshots then
/// skip it, and deleting a model frees its space at once. (gimbal-maya's
/// `make_big_folder` applies the same rule to Maya's folder.)
pub fn as_subvolume(folder: &Path, home: &Path, exists: bool, home_on_btrfs: bool) -> bool {
    !exists && home_on_btrfs && folder.starts_with(home) && folder != home
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Nvme,
    Ssd,
    HardDisk,
    Usb,
}

/// A drive the models could go on: one mounted filesystem.
#[derive(Debug, Clone, PartialEq)]
pub struct Drive {
    /// The drive's model, or its device when it has none.
    pub model: String,
    /// The filesystem's label, if it has one.
    pub label: String,
    /// Where it's mounted (every place, for matching a typed folder).
    pub mounts: Vec<PathBuf>,
    /// Where a models folder goes: the home folder on the system drive, the
    /// mount point elsewhere.
    pub base: PathBuf,
    /// It holds the home folder (and the system).
    pub system: bool,
    pub kind: Kind,
    pub free: u64,
    pub read_only: bool,
    /// Whether the person can write to `base` (set by gm-system).
    pub writable: bool,
    /// The NVMe's PCIe link in GB/s, when known (set by gm-system).
    pub link: Option<f64>,
    /// The filesystem's UUID, when it has one (the drive used last, and the
    /// models folder per drive, are kept by it).
    pub uuid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Lsblk {
    blockdevices: Vec<Dev>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct Dev {
    name: String,
    path: Option<String>,
    mountpoints: Vec<Option<String>>,
    fsavail: Option<u64>,
    rota: Option<bool>,
    rm: Option<bool>,
    hotplug: Option<bool>,
    tran: Option<String>,
    model: Option<String>,
    label: Option<String>,
    ro: Option<bool>,
    uuid: Option<String>,
    children: Vec<Dev>,
}

/// Mount points that are part of the system, never a place for models.
fn system_mount(m: &Path) -> bool {
    let s = m.to_string_lossy();
    s == "[SWAP]"
        || s == "/"
        || s == "/home"
        || s == "/efi"
        || s.starts_with("/boot")
        || s.starts_with("/nix")
        || s.starts_with("/var")
        || s.starts_with("/usr")
        || s.starts_with("/tmp")
        || s.starts_with("/run/credentials")
}

/// The drives in `lsblk -J -b -o NAME,PATH,MOUNTPOINTS,FSAVAIL,ROTA,RM,
/// HOTPLUG,TRAN,MODEL,LABEL,RO,UUID` output: each mounted filesystem the models
/// could go on. The one holding `home` is the system drive, with `home` as
/// its base. `links` are the NVMe drives' link speeds by disk name.
pub fn parse_lsblk(json: &str, home: &Path, links: &HashMap<String, f64>) -> Vec<Drive> {
    let Ok(l) = serde_json::from_str::<Lsblk>(json) else {
        return Vec::new();
    };
    // Which mount point holds the home folder: the longest that's a prefix.
    let mut all: Vec<PathBuf> = Vec::new();
    fn mounts_of(d: &Dev, out: &mut Vec<PathBuf>) {
        out.extend(d.mountpoints.iter().flatten().map(PathBuf::from));
        for c in &d.children {
            mounts_of(c, out);
        }
    }
    for d in &l.blockdevices {
        mounts_of(d, &mut all);
    }
    let home_mount = all
        .iter()
        .filter(|m| home.starts_with(m))
        .max_by_key(|m| m.as_os_str().len())
        .cloned();
    let mut out = Vec::new();
    for disk in &l.blockdevices {
        walk(disk, disk, home, home_mount.as_deref(), links, &mut out);
    }
    out
}

fn walk(
    disk: &Dev,
    d: &Dev,
    home: &Path,
    home_mount: Option<&Path>,
    links: &HashMap<String, f64>,
    out: &mut Vec<Drive>,
) {
    let mounts: Vec<PathBuf> = d.mountpoints.iter().flatten().map(PathBuf::from).collect();
    if let Some(free) = d.fsavail
        && !mounts.is_empty()
    {
        let system = home_mount.is_some_and(|h| mounts.iter().any(|m| m == h));
        let base = if system {
            Some(home.to_path_buf())
        } else {
            mounts.iter().find(|m| !system_mount(m)).cloned()
        };
        if let Some(base) = base {
            let tran = disk.tran.as_deref().unwrap_or("");
            let removable = disk.rm.unwrap_or(false) || disk.hotplug.unwrap_or(false);
            let kind = if tran == "usb" || (removable && tran != "nvme") {
                Kind::Usb
            } else if tran == "nvme" {
                Kind::Nvme
            } else if disk.rota.unwrap_or(false) || d.rota.unwrap_or(false) {
                Kind::HardDisk
            } else {
                Kind::Ssd
            };
            let model = disk
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_string)
                .or_else(|| d.path.clone())
                .unwrap_or_else(|| d.name.clone());
            out.push(Drive {
                model,
                label: d.label.clone().unwrap_or_default(),
                mounts,
                base,
                system,
                kind,
                free,
                read_only: d.ro.unwrap_or(false) || disk.ro.unwrap_or(false),
                writable: true,
                link: links.get(&disk.name).copied(),
                uuid: d.uuid.clone(),
            });
        }
    }
    for c in &d.children {
        walk(disk, c, home, home_mount, links, out);
    }
}

/// A PCIe link's speed in GB/s from sysfs' current_link_speed ("16.0 GT/s
/// PCIe") and current_link_width ("4"), after line encoding.
pub fn link_gbps(speed: &str, width: &str) -> Option<f64> {
    let gt: f64 = speed.split_whitespace().next()?.parse().ok()?;
    let lanes: f64 = width.trim().parse().ok()?;
    // PCIe 1 and 2 use 8b/10b, 3 and later 128b/130b.
    let enc = if gt <= 5.0 { 0.8 } else { 128.0 / 130.0 };
    Some(gt * enc / 8.0 * lanes)
}

/// Sizes the way the question shows them: whole GB, or TB with one place.
pub fn size_words(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1000.0 {
        format!("{:.1} TB", gb / 1000.0)
    } else {
        format!("{} GB", gb.floor() as u64)
    }
}

/// Why `d` can't hold `need`'s files, or None.
pub fn problem(d: &Drive, need: &Need) -> Option<String> {
    if d.kind == Kind::HardDisk && !need.hard_disk_ok {
        return Some(format!("A hard disk is too slow for {}.", need.whose));
    }
    if d.read_only {
        return Some("This drive is read-only.".into());
    }
    if !d.writable {
        return Some("You can't write to this drive.".into());
    }
    if d.free < need.min_free {
        return Some(format!(
            "Only {} free. {} need at least {}.",
            size_words(d.free),
            capital(need.whose),
            size_words(need.min_free)
        ));
    }
    None
}

/// One row of the question.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub drive: Drive,
    /// The folder the row stands for.
    pub folder: PathBuf,
    /// "SanDisk Ultra II 240GB" or its label.
    pub title: String,
    /// "Fastest · NVMe · 336 GB free".
    pub subtitle: String,
    pub problem: Option<String>,
}

fn kind_words(d: &Drive, fastest: bool, need: &Need) -> String {
    let mut w = match d.kind {
        Kind::Nvme if fastest => "Fastest · NVMe".to_string(),
        Kind::Nvme => "NVMe".to_string(),
        Kind::Ssd => "SSD".to_string(),
        Kind::Usb => "USB drive, not recommended".to_string(),
        Kind::HardDisk if need.hard_disk_ok => "Hard disk".to_string(),
        Kind::HardDisk => format!("Hard disk, too slow for {}", need.engine),
    };
    if d.system {
        w.push_str(" · This computer's main drive");
    }
    w
}

fn rank(k: Kind) -> u8 {
    match k {
        Kind::Nvme => 0,
        Kind::Ssd => 1,
        Kind::Usb => 2,
        Kind::HardDisk => 3,
    }
}

/// The question's rows: drives that can hold the files first (NVMe, then
/// SSDs, then USB; faster links and more free space first), the others
/// after them with the reason. Each row's folder is the models folder used
/// on that drive before (`folder_for`), else a new `Models` at its top
/// (`~/Models` on the main drive).
pub fn choices(
    drives: &[Drive],
    need: &Need,
    folder_for: &dyn Fn(&Drive) -> Option<PathBuf>,
) -> Vec<Choice> {
    let best_link = drives
        .iter()
        .filter(|d| d.kind == Kind::Nvme)
        .filter_map(|d| d.link)
        .fold(None, |a: Option<f64>, l| Some(a.map_or(l, |a| a.max(l))));
    // "Fastest" only when the links differ: it says something then.
    let links_differ = {
        let ls: Vec<f64> = drives
            .iter()
            .filter(|d| d.kind == Kind::Nvme)
            .filter_map(|d| d.link)
            .collect();
        ls.iter().any(|l| (l - ls[0]).abs() > 0.01)
    };
    let mut out: Vec<Choice> = drives
        .iter()
        .map(|d| {
            let fastest =
                links_differ && d.kind == Kind::Nvme && d.link.is_some() && d.link == best_link;
            let title = if !d.label.is_empty() && !d.system {
                format!("{} ({})", d.label, d.model)
            } else {
                d.model.clone()
            };
            Choice {
                folder: folder_for(d).unwrap_or_else(|| d.base.join(FOLDER)),
                title,
                subtitle: format!(
                    "{} · {} free",
                    kind_words(d, fastest, need),
                    size_words(d.free)
                ),
                problem: problem(d, need),
                drive: d.clone(),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        a.problem
            .is_some()
            .cmp(&b.problem.is_some())
            .then(rank(a.drive.kind).cmp(&rank(b.drive.kind)))
            .then(
                b.drive
                    .link
                    .unwrap_or(0.0)
                    .total_cmp(&a.drive.link.unwrap_or(0.0)),
            )
            .then(b.drive.free.cmp(&a.drive.free))
    });
    out
}

/// The row offered first: the folder the engine has saved, when it's one
/// of the rows; else the drive used last time (`last_drive`, by UUID);
/// else `first`'s rule; else any drive that can hold the files.
pub fn preselect(
    choices: &[Choice],
    saved: Option<&Path>,
    last_drive: Option<&str>,
    first: FirstPick,
) -> Option<usize> {
    if let Some(s) = saved {
        return choices.iter().position(|c| c.folder == s);
    }
    let usable = |c: &&Choice| c.problem.is_none();
    if let Some(u) = last_drive
        && let Some(i) = choices
            .iter()
            .position(|c| usable(&c) && c.drive.uuid.as_deref() == Some(u))
    {
        return Some(i);
    }
    let most_free = |pred: &dyn Fn(&Choice) -> bool| {
        choices
            .iter()
            .enumerate()
            .filter(|(_, c)| usable(c) && pred(c))
            .max_by_key(|(_, c)| c.drive.free)
            .map(|(i, _)| i)
    };
    match first {
        // The system drive holds the OS and the home folder's snapshots,
        // so Maya's huge files go elsewhere when they can (HANDOFF-17).
        FirstPick::RoomiestNvmeOffMain => {
            most_free(&|c| c.drive.kind == Kind::Nvme && !c.drive.system)
                .or_else(|| most_free(&|c| c.drive.system))
        }
        // AI-D12: the first time, the main drive.
        FirstPick::MainDrive => most_free(&|c| c.drive.system),
    }
    .or_else(|| most_free(&|_| true))
}

/// The drive a folder is on: the one whose mount point is the longest
/// prefix of it.
pub fn drive_for<'a>(folder: &Path, drives: &'a [Drive]) -> Option<&'a Drive> {
    drives
        .iter()
        .flat_map(|d| d.mounts.iter().map(move |m| (d, m)))
        .filter(|(_, m)| folder.starts_with(m))
        .max_by_key(|(_, m)| m.as_os_str().len())
        .map(|(d, _)| d)
}

/// The folder a typed answer means: `~` and `~/…` are the home folder, a
/// relative name is in the home folder, an absolute path is itself.
pub fn resolve(text: &str, home: &Path, need: &Need) -> Result<PathBuf, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(format!("Choose a folder for {}.", need.whose));
    }
    let path = if t == "~" {
        home.to_path_buf()
    } else if let Some(rest) = t.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(t).is_absolute() {
        PathBuf::from(t)
    } else {
        home.join(t)
    };
    let path = normalize(&path);
    if path == home || path == Path::new("/") {
        return Err(format!("Choose a folder of its own for {}.", need.whose));
    }
    Ok(path)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Why a typed or chosen folder can't hold the files, from its drive's
/// rules, or from what gm-system found for a folder on no listed drive
/// (`fs` is statfs' type name, e.g. "nfs").
pub fn folder_problem(
    folder: &Path,
    drives: &[Drive],
    fs: &str,
    writable: bool,
    free: u64,
    need: &Need,
) -> Option<String> {
    if matches!(
        fs,
        "nfs" | "nfs4" | "cifs" | "smb2" | "smb3" | "fuse.sshfs" | "9p"
    ) {
        return Some(format!(
            "That folder is on a network drive, which is too slow for {}.",
            need.whose
        ));
    }
    if !writable {
        return Some("You can't write to that folder.".into());
    }
    match drive_for(folder, drives) {
        Some(d) => problem(
            &Drive {
                writable,
                free,
                ..d.clone()
            },
            need,
        ),
        None if free < need.min_free => Some(format!(
            "Only {} free there. {} need at least {}.",
            size_words(free),
            capital(need.whose),
            size_words(need.min_free)
        )),
        None => None,
    }
}

/// How a folder is shown: `~/Models` for one in the home folder.
pub fn shown(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRIVES: &str = r#"{"blockdevices": [
      {"name": "nvme1n1", "tran": "nvme", "model": "WDC SN530", "children": [
        {"name": "nvme1n1p1", "mountpoints": ["/run/media/k/Nvme-Storage-1"], "fsavail": 336300000000,
         "label": "Nvme-Storage-1", "uuid": "aa11"}]},
      {"name": "sdb", "tran": "sata", "model": "Barracuda", "rota": true, "children": [
        {"name": "sdb1", "mountpoints": ["/run/media/k/Big"], "fsavail": 2000000000000, "uuid": "bb22"}]},
      {"name": "nvme0n1", "tran": "nvme", "model": "Samsung SSD 990 EVO 1TB", "children": [
        {"name": "nvme0n1p2", "mountpoints": ["/home", "/"], "fsavail": 322800000000,
         "label": "gimbal", "uuid": "6db7"}]}
    ]}"#;

    const ANY: Need = Need {
        engine: "Strata",
        whose: "Strata's models",
        min_free: 25_000_000_000,
        hard_disk_ok: false,
        first: FirstPick::MainDrive,
    };

    fn drives() -> Vec<Drive> {
        parse_lsblk(DRIVES, Path::new("/home/k"), &HashMap::new())
    }

    #[test]
    fn each_drive_offers_its_own_models_folder_else_models() {
        let d = drives();
        assert_eq!(d[0].uuid.as_deref(), Some("aa11"));
        let per_drive = |dr: &Drive| {
            (dr.uuid.as_deref() == Some("aa11"))
                .then(|| PathBuf::from("/run/media/k/Nvme-Storage-1/AI"))
        };
        let c = choices(&d, &ANY, &per_drive);
        let folder = |uuid: &str| {
            c.iter()
                .find(|c| c.drive.uuid.as_deref() == Some(uuid))
                .unwrap()
                .folder
                .clone()
        };
        assert_eq!(folder("aa11"), Path::new("/run/media/k/Nvme-Storage-1/AI"));
        assert_eq!(folder("6db7"), Path::new("/home/k/Models"));
        assert_eq!(folder("bb22"), Path::new("/run/media/k/Big/Models"));
    }

    #[test]
    fn the_first_time_the_main_drive_then_the_drive_used_last() {
        let c = choices(&drives(), &ANY, &|_| None);
        let i = preselect(&c, None, None, FirstPick::MainDrive).unwrap();
        assert!(c[i].drive.system);
        let i = preselect(&c, None, Some("aa11"), FirstPick::MainDrive).unwrap();
        assert_eq!(c[i].drive.uuid.as_deref(), Some("aa11"));
        // A drive used last that can't hold them now isn't offered.
        let i = preselect(&c, None, Some("bb22"), FirstPick::MainDrive).unwrap();
        assert!(c[i].drive.system);
        // The engine's own saved folder wins (Maya's ~/Maya-models stays).
        let mut c2 = c.clone();
        c2[0].folder = PathBuf::from("/home/k/Maya-models");
        assert_eq!(
            preselect(
                &c2,
                Some(Path::new("/home/k/Maya-models")),
                Some("aa11"),
                FirstPick::MainDrive
            ),
            Some(0)
        );
    }

    #[test]
    fn room_is_checked_against_each_engines_own_minimum() {
        let small = Drive {
            free: 20_000_000_000,
            ..drives()[0].clone()
        };
        assert_eq!(
            problem(&small, &ANY).unwrap(),
            "Only 20 GB free. Strata's models need at least 25 GB."
        );
        let hdd = drives()[1].clone();
        assert_eq!(
            problem(&hdd, &ANY).unwrap(),
            "A hard disk is too slow for Strata's models."
        );
        let roomy = Need {
            hard_disk_ok: true,
            ..ANY
        };
        assert_eq!(problem(&hdd, &roomy), None);
        let c = choices(&[hdd], &roomy, &|_| None);
        assert_eq!(c[0].subtitle, "Hard disk · 2.0 TB free");
        assert_eq!(
            resolve("", Path::new("/home/k"), &ANY).unwrap_err(),
            "Choose a folder for Strata's models."
        );
    }

    #[test]
    fn a_new_folder_in_the_home_folder_on_btrfs_is_its_own_subvolume() {
        let home = Path::new("/home/k");
        assert!(as_subvolume(Path::new("/home/k/Models"), home, false, true));
        assert!(
            !as_subvolume(Path::new("/home/k/Models"), home, true, true),
            "exists: used as it is"
        );
        assert!(
            !as_subvolume(Path::new("/home/k/Models"), home, false, false),
            "not Btrfs"
        );
        assert!(
            !as_subvolume(Path::new("/run/media/k/Big/Models"), home, false, true),
            "another drive"
        );
        assert!(!as_subvolume(home, home, false, true));
    }
}
