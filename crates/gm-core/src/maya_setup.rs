// SPDX-License-Identifier: GPL-3.0-or-later
//! Project Maya's setup (gimbal-nix-prompts/HANDOFF-17, Phase 2): the Maya
//! recipe ("maya") installs the tools; then "Where should Maya keep its
//! models?" with the computer's drives, and `gimbal-maya setup --models DIR`
//! as the person (it opens Maya's own setup in a terminal). This is the
//! question's rules: the drives from `lsblk -J`, what each row says, which
//! ones can hold models and which one is offered first. No I/O.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The Maya recipe's id (gimbal-nix `recipes/index.nix`).
pub const RECIPE: &str = "maya";

/// The command that sets Maya up, from the installed system (a fresh
/// rebuild puts it there before Gimbal Manager's PATH knows it).
pub const GIMBAL_MAYA: &str = "/run/current-system/sw/bin/gimbal-maya";

pub const QUESTION: &str = "Where should Maya keep its models?";

pub const EXPLAIN: &str =
    "Models are 70–260 GB each. Maya's setup shows the exact size before it downloads anything.";

/// The folder made on the chosen drive.
pub const FOLDER: &str = "Maya-models";

/// Less free space than this and a drive can't be chosen (Maya's smallest
/// models are about 70 GB; gimbal-maya's MIN_FREE_GB).
pub const MIN_FREE: u64 = 100_000_000_000;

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
    /// Where Maya's folder goes: the home folder on the system drive, the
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
/// HOTPLUG,TRAN,MODEL,LABEL,RO` output: each mounted filesystem the models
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

/// Why `d` can't hold Maya's models, or None.
pub fn problem(d: &Drive) -> Option<String> {
    if d.kind == Kind::HardDisk {
        return Some("A hard disk is too slow for Maya's models.".into());
    }
    if d.read_only {
        return Some("This drive is read-only.".into());
    }
    if !d.writable {
        return Some("You can't write to this drive.".into());
    }
    if d.free < MIN_FREE {
        return Some(format!(
            "Only {} free. Maya's models need at least {}.",
            size_words(d.free),
            size_words(MIN_FREE)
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

fn kind_words(d: &Drive, fastest: bool) -> String {
    let mut w = match d.kind {
        Kind::Nvme if fastest => "Fastest · NVMe".to_string(),
        Kind::Nvme => "NVMe".to_string(),
        Kind::Ssd => "SSD".to_string(),
        Kind::Usb => "USB drive, not recommended".to_string(),
        Kind::HardDisk => "Hard disk, too slow for Maya".to_string(),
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

/// The question's rows: drives that can hold the models first (NVMe, then
/// SSDs, then USB; faster links and more free space first), the others
/// after them with the reason.
pub fn choices(drives: &[Drive]) -> Vec<Choice> {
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
                folder: d.base.join(FOLDER),
                title,
                subtitle: format!("{} · {} free", kind_words(d, fastest), size_words(d.free)),
                problem: problem(d),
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

/// The row offered first: the folder chosen before, when it's one of the
/// rows; else the NVMe drive with the most free space that isn't the
/// system drive (the system drive holds the OS and the home folder's
/// snapshots), then the system drive, then any drive that can hold them.
pub fn preselect(choices: &[Choice], saved: Option<&Path>) -> Option<usize> {
    if let Some(s) = saved {
        return choices.iter().position(|c| c.folder == s);
    }
    let usable = |c: &&Choice| c.problem.is_none();
    let most_free = |pred: &dyn Fn(&Choice) -> bool| {
        choices
            .iter()
            .enumerate()
            .filter(|(_, c)| usable(c) && pred(c))
            .max_by_key(|(_, c)| c.drive.free)
            .map(|(i, _)| i)
    };
    most_free(&|c| c.drive.kind == Kind::Nvme && !c.drive.system)
        .or_else(|| most_free(&|c| c.drive.system))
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
pub fn resolve(text: &str, home: &Path) -> Result<PathBuf, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("Choose a folder for Maya's models.".into());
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
        return Err("Choose a folder of its own for Maya's models.".into());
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

/// Why a typed or chosen folder can't hold the models, from its drive's
/// rules, or from what gm-system found for a folder on no listed drive
/// (`fs` is statfs' type name, e.g. "nfs").
pub fn folder_problem(
    folder: &Path,
    drives: &[Drive],
    fs: &str,
    writable: bool,
    free: u64,
) -> Option<String> {
    if matches!(
        fs,
        "nfs" | "nfs4" | "cifs" | "smb2" | "smb3" | "fuse.sshfs" | "9p"
    ) {
        return Some(
            "That folder is on a network drive, which is too slow for Maya's models.".into(),
        );
    }
    if !writable {
        return Some("You can't write to that folder.".into());
    }
    match drive_for(folder, drives) {
        Some(d) => problem(&Drive {
            writable,
            free,
            ..d.clone()
        }),
        None if free < MIN_FREE => Some(format!(
            "Only {} free there. Maya's models need at least {}.",
            size_words(free),
            size_words(MIN_FREE)
        )),
        None => None,
    }
}

/// How a folder is shown: `~/Maya-models` for one in the home folder.
pub fn shown(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// `gimbal-maya`'s arguments to set Maya up with this folder.
pub fn setup_args(path: &Path) -> Vec<String> {
    vec![
        "setup".into(),
        "--models".into(),
        path.display().to_string(),
    ]
}

/// `gimbal-maya`'s arguments to move the models to this folder.
pub fn move_args(path: &Path) -> Vec<String> {
    vec!["move".into(), "--models".into(), path.display().to_string()]
}

/// The last line `gimbal-maya` printed, as the reason it stopped.
pub fn failure_line(output: &str) -> String {
    output
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(|l| l.trim_start_matches("gimbal-maya: ").to_string())
        .unwrap_or_else(|| "Maya's setup stopped.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kyle's desktop on Dec 10, 2026 (lsblk -J -b), shortened.
    const KYLE: &str = r#"{"blockdevices": [
      {"name": "sda", "path": "/dev/sda", "mountpoints": [null], "rota": false, "rm": false, "hotplug": false,
       "tran": "sata", "model": "SanDisk Ultra II 240GB", "ro": false, "children": [
        {"name": "sda1", "path": "/dev/sda1", "mountpoints": ["/mnt/Sata-224"], "fsavail": 207800000000,
         "rota": false, "label": "Sata-224", "ro": false}]},
      {"name": "sdb", "path": "/dev/sdb", "mountpoints": [null], "rota": false, "tran": "sata",
       "model": "SanDisk SDSSDA120G", "children": [
        {"name": "sdb1", "path": "/dev/sdb1", "mountpoints": ["/mnt/Drive-ba1c9dcf"], "fsavail": 103900000000}]},
      {"name": "sdc", "path": "/dev/sdc", "mountpoints": [null], "rota": false, "tran": "sata",
       "model": "WD Blue SA510 2.5 1000GB", "children": [
        {"name": "sdc1", "path": "/dev/sdc1", "mountpoints": ["/mnt/WD-Blue-SSD"], "fsavail": 670100000000,
         "label": "WD-Blue-SSD"}]},
      {"name": "zram0", "path": "/dev/zram0", "mountpoints": ["[SWAP]"]},
      {"name": "nvme1n1", "path": "/dev/nvme1n1", "mountpoints": [null], "tran": "nvme",
       "model": "WDC PC SN530 SDBPNPZ-256G-1114", "children": [
        {"name": "nvme1n1p1", "mountpoints": ["/mnt/NVME_3"], "fsavail": 221700000000, "label": "NVME 3"}]},
      {"name": "nvme2n1", "path": "/dev/nvme2n1", "mountpoints": [null], "tran": "nvme",
       "model": "WDC PC SN530 SDBPNPZ-512G-1032", "children": [
        {"name": "nvme2n1p1", "mountpoints": ["/mnt/Nvme-Storage-1"], "fsavail": 336300000000,
         "label": "Nvme-Storage-1"},
        {"name": "nvme2n1p2", "mountpoints": ["[SWAP]"]}]},
      {"name": "nvme0n1", "path": "/dev/nvme0n1", "mountpoints": [null], "tran": "nvme",
       "model": "Samsung SSD 990 EVO 1TB", "children": [
        {"name": "nvme0n1p1", "mountpoints": ["/boot"], "fsavail": 1018000000, "label": "GIMBALEFI"},
        {"name": "nvme0n1p2", "mountpoints": ["/home", "/nix/store", "/nix", "/var/log", "/"],
         "fsavail": 322800000000, "label": "gimbal"}]}
    ]}"#;

    fn kyle() -> Vec<Drive> {
        let links = HashMap::from([
            (
                "nvme0n1".to_string(),
                link_gbps("32.0 GT/s PCIe", "2").unwrap(),
            ),
            (
                "nvme1n1".to_string(),
                link_gbps("8.0 GT/s PCIe", "4").unwrap(),
            ),
            (
                "nvme2n1".to_string(),
                link_gbps("8.0 GT/s PCIe", "2").unwrap(),
            ),
        ]);
        parse_lsblk(KYLE, Path::new("/home/kyle"), &links)
    }

    #[test]
    fn kyles_drives_are_read_with_the_home_folder_on_the_system_drive() {
        let d = kyle();
        let bases: Vec<&str> = d.iter().map(|d| d.base.to_str().unwrap()).collect();
        assert_eq!(
            bases,
            [
                "/mnt/Sata-224",
                "/mnt/Drive-ba1c9dcf",
                "/mnt/WD-Blue-SSD",
                "/mnt/NVME_3",
                "/mnt/Nvme-Storage-1",
                "/home/kyle"
            ]
        );
        let evo = d.iter().find(|d| d.system).unwrap();
        assert_eq!(evo.model, "Samsung SSD 990 EVO 1TB");
        assert_eq!(evo.kind, Kind::Nvme);
        assert!(evo.mounts.contains(&PathBuf::from("/")));
        assert_eq!(d[0].kind, Kind::Ssd);
        assert_eq!(d[0].label, "Sata-224");
        assert!(d.iter().all(|d| !d.base.starts_with("/boot")));
    }

    #[test]
    fn link_speeds_after_encoding() {
        assert!((link_gbps("32.0 GT/s PCIe", "2").unwrap() - 7.877).abs() < 0.01);
        assert!((link_gbps("8.0 GT/s PCIe", "4").unwrap() - 3.938).abs() < 0.01);
        assert!((link_gbps("5.0 GT/s", "1").unwrap() - 0.5).abs() < 0.01);
        assert_eq!(link_gbps("Unknown", "4"), None);
    }

    #[test]
    fn rows_put_fast_usable_drives_first_and_say_why_others_cant() {
        let c = choices(&kyle());
        let titles: Vec<&str> = c.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Samsung SSD 990 EVO 1TB",
                "NVME 3 (WDC PC SN530 SDBPNPZ-256G-1114)",
                "Nvme-Storage-1 (WDC PC SN530 SDBPNPZ-512G-1032)",
                "WD-Blue-SSD (WD Blue SA510 2.5 1000GB)",
                "Sata-224 (SanDisk Ultra II 240GB)",
                "SanDisk SDSSDA120G",
            ]
        );
        assert_eq!(
            c[0].subtitle,
            "Fastest · NVMe · This computer's main drive · 322 GB free"
        );
        assert_eq!(c[2].subtitle, "NVMe · 336 GB free");
        assert_eq!(c[3].subtitle, "SSD · 670 GB free");
        assert_eq!(c[0].folder, Path::new("/home/kyle/Maya-models"));
        assert_eq!(c[2].folder, Path::new("/mnt/Nvme-Storage-1/Maya-models"));
        // The 120 GB SanDisk still has 103 GB free: enough.
        assert!(c.iter().all(|c| c.problem.is_none()));
    }

    #[test]
    fn small_slow_read_only_and_unwritable_drives_are_refused() {
        let base = kyle()[0].clone();
        let small = Drive {
            free: 60_000_000_000,
            ..base.clone()
        };
        assert_eq!(
            problem(&small).unwrap(),
            "Only 60 GB free. Maya's models need at least 100 GB."
        );
        let hdd = Drive {
            kind: Kind::HardDisk,
            ..base.clone()
        };
        assert_eq!(
            problem(&hdd).unwrap(),
            "A hard disk is too slow for Maya's models."
        );
        let ro = Drive {
            read_only: true,
            ..base.clone()
        };
        assert_eq!(problem(&ro).unwrap(), "This drive is read-only.");
        let locked = Drive {
            writable: false,
            ..base.clone()
        };
        assert_eq!(problem(&locked).unwrap(), "You can't write to this drive.");
        let c = choices(&[hdd.clone(), base.clone()]);
        assert_eq!(c[1].subtitle, "Hard disk, too slow for Maya · 207 GB free");
        assert!(c[1].problem.is_some());
    }

    #[test]
    fn usb_and_spinning_drives_are_told_apart() {
        let json = r#"{"blockdevices": [
          {"name": "sdd", "tran": "usb", "model": "Stick", "rm": true, "children": [
            {"name": "sdd1", "mountpoints": ["/run/media/kyle/STICK"], "fsavail": 500000000000}]},
          {"name": "sde", "tran": "sata", "model": "Barracuda", "rota": true, "children": [
            {"name": "sde1", "mountpoints": ["/run/media/kyle/Big"], "fsavail": 2000000000000}]},
          {"name": "nvme3n1", "tran": "usb", "model": "NVMe in a case", "children": [
            {"name": "nvme3n1p1", "mountpoints": ["/run/media/kyle/Case"], "fsavail": 500000000000}]}
        ]}"#;
        let d = parse_lsblk(json, Path::new("/home/kyle"), &HashMap::new());
        let kinds: Vec<Kind> = d.iter().map(|d| d.kind).collect();
        assert_eq!(kinds, [Kind::Usb, Kind::HardDisk, Kind::Usb]);
        let c = choices(&d);
        assert_eq!(c[0].subtitle, "USB drive, not recommended · 500 GB free");
        assert_eq!(c.last().unwrap().drive.kind, Kind::HardDisk);
        assert_eq!(size_words(2_000_000_000_000), "2.0 TB");
    }

    #[test]
    fn the_first_offer_is_the_roomiest_nvme_that_isnt_the_system_drive() {
        let c = choices(&kyle());
        let i = preselect(&c, None).unwrap();
        assert_eq!(c[i].folder, Path::new("/mnt/Nvme-Storage-1/Maya-models"));
        // A folder chosen before wins.
        let i = preselect(&c, Some(Path::new("/home/kyle/Maya-models"))).unwrap();
        assert!(c[i].drive.system);
        assert_eq!(preselect(&c, Some(Path::new("/srv/elsewhere"))), None);
        // Only the system drive and an SSD: the system drive.
        let only: Vec<Drive> = kyle()
            .into_iter()
            .filter(|d| d.system || d.base == Path::new("/mnt/WD-Blue-SSD"))
            .collect();
        let c = choices(&only);
        assert!(c[preselect(&c, None).unwrap()].drive.system);
        // Nothing usable: nothing offered.
        let full: Vec<Drive> = kyle().into_iter().map(|d| Drive { free: 1, ..d }).collect();
        assert_eq!(preselect(&choices(&full), None), None);
    }

    #[test]
    fn typed_folders_follow_their_drive_and_network_drives_are_refused() {
        let d = kyle();
        assert_eq!(
            drive_for(Path::new("/mnt/WD-Blue-SSD/AI/Maya"), &d)
                .unwrap()
                .label,
            "WD-Blue-SSD"
        );
        assert!(drive_for(Path::new("/srv/x"), &d).unwrap().system);
        assert_eq!(
            folder_problem(
                Path::new("/mnt/WD-Blue-SSD/AI"),
                &d,
                "btrfs",
                true,
                600_000_000_000
            ),
            None
        );
        assert_eq!(
            folder_problem(
                Path::new("/mnt/Sata-224/x"),
                &d,
                "ext4",
                true,
                5_000_000_000
            )
            .unwrap(),
            "Only 5 GB free. Maya's models need at least 100 GB."
        );
        assert_eq!(
            folder_problem(Path::new("/net/share"), &[], "nfs4", true, u64::MAX).unwrap(),
            "That folder is on a network drive, which is too slow for Maya's models."
        );
        assert_eq!(
            folder_problem(Path::new("/opt/x"), &[], "ext4", false, u64::MAX).unwrap(),
            "You can't write to that folder."
        );
        assert_eq!(
            folder_problem(Path::new("/opt/x"), &[], "ext4", true, 1).unwrap(),
            "Only 0 GB free there. Maya's models need at least 100 GB."
        );
    }

    #[test]
    fn answers_become_folders() {
        let home = Path::new("/home/kyle");
        assert_eq!(
            resolve("~/Maya-models", home).unwrap(),
            Path::new("/home/kyle/Maya-models")
        );
        assert_eq!(
            resolve(" AI/Maya ", home).unwrap(),
            Path::new("/home/kyle/AI/Maya")
        );
        assert_eq!(
            resolve("/mnt/NVME_3/a/../Maya-models", home).unwrap(),
            Path::new("/mnt/NVME_3/Maya-models")
        );
        assert!(resolve("", home).is_err());
        assert!(resolve("~", home).is_err());
        assert!(resolve("/", home).is_err());
        assert_eq!(
            shown(Path::new("/home/kyle/Maya-models"), home),
            "~/Maya-models"
        );
        assert_eq!(shown(Path::new("/mnt/x"), home), "/mnt/x");
    }

    #[test]
    fn gimbal_maya_is_called_with_the_folder() {
        assert_eq!(
            setup_args(Path::new("/home/kyle/AI models")),
            ["setup", "--models", "/home/kyle/AI models"]
        );
        assert_eq!(
            move_args(Path::new("/mnt/x")),
            ["move", "--models", "/mnt/x"]
        );
        assert_eq!(
            failure_line(
                "Copying…\ngimbal-maya: the models take 300 GB and that drive has 200 GB free.\n"
            ),
            "the models take 300 GB and that drive has 200 GB free."
        );
        assert_eq!(failure_line(""), "Maya's setup stopped.");
    }
}
