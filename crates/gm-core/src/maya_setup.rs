// SPDX-License-Identifier: GPL-3.0-or-later
//! Project Maya's setup (gimbal-nix-prompts/HANDOFF-17, Phase 2): the Maya
//! recipe ("maya") installs the tools; then "Where should Maya keep its
//! models?" with the computer's drives, and `gimbal-maya setup --models DIR`
//! as the person (it opens Maya's own setup in a terminal). The question is
//! AI-D12's drive-then-folder one (`place`), with Maya's needs: 100 GB free,
//! no hard disks, and the roomiest NVMe off the main drive offered first.
//! No I/O.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::place::{self, FirstPick, Need};
pub use crate::place::{Choice, Drive, FOLDER, Kind, drive_for, link_gbps, shown, size_words};

/// The Maya recipe's id (gimbal-nix `recipes/index.nix`).
pub const RECIPE: &str = "maya";

/// The command that sets Maya up, from the installed system (a fresh
/// rebuild puts it there before Gimbal Manager's PATH knows it).
pub const GIMBAL_MAYA: &str = "/run/current-system/sw/bin/gimbal-maya";

pub const QUESTION: &str = "Where should Maya keep its models?";

pub const EXPLAIN: &str =
    "Models are 70–260 GB each. Maya's setup shows the exact size before it downloads anything.";

/// The same question for Local AI's recommended Maya model (AI7b): Maya
/// picks the version and downloads it at once, with no question of its own.
pub const EXPLAIN_PICK: &str = "Maya picks the version that fits this computer and starts downloading it as soon as you choose. You can follow it in Downloads.";

/// Less free space than this and a drive can't be chosen (Maya's smallest
/// models are about 70 GB; gimbal-maya's MIN_FREE_GB).
pub const MIN_FREE: u64 = 100_000_000_000;

/// What Maya's models need from a drive.
pub const NEED: Need = Need {
    engine: "Maya",
    whose: "Maya's models",
    min_free: MIN_FREE,
    hard_disk_ok: false,
    first: FirstPick::RoomiestNvmeOffMain,
};

/// The drives in `lsblk -J` output (see `place::parse_lsblk`).
pub fn parse_lsblk(json: &str, home: &Path, links: &HashMap<String, f64>) -> Vec<Drive> {
    place::parse_lsblk(json, home, links)
}

/// Why `d` can't hold Maya's models, or None.
pub fn problem(d: &Drive) -> Option<String> {
    place::problem(d, &NEED)
}

/// The question's rows, each drive's folder the one used there before
/// (`folder_for`), else `Models` at its top.
pub fn choices_with(
    drives: &[Drive],
    folder_for: &dyn Fn(&Drive) -> Option<PathBuf>,
) -> Vec<Choice> {
    place::choices(drives, &NEED, folder_for)
}

/// The question's rows with `Models` on every drive.
pub fn choices(drives: &[Drive]) -> Vec<Choice> {
    choices_with(drives, &|_| None)
}

/// The row offered first: the folder chosen before, else the drive used
/// last, else the roomiest NVMe that isn't the system drive.
pub fn preselect(choices: &[Choice], saved: Option<&Path>) -> Option<usize> {
    place::preselect(choices, saved, None, NEED.first)
}

pub fn resolve(text: &str, home: &Path) -> Result<PathBuf, String> {
    place::resolve(text, home, &NEED)
}

pub fn folder_problem(
    folder: &Path,
    drives: &[Drive],
    fs: &str,
    writable: bool,
    free: u64,
) -> Option<String> {
    place::folder_problem(folder, drives, fs, writable, free, &NEED)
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
        assert_eq!(c[0].folder, Path::new("/home/kyle/Models"));
        assert_eq!(c[2].folder, Path::new("/mnt/Nvme-Storage-1/Models"));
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
        assert_eq!(c[i].folder, Path::new("/mnt/Nvme-Storage-1/Models"));
        // A folder chosen before wins.
        let i = preselect(&c, Some(Path::new("/home/kyle/Models"))).unwrap();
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
            resolve("~/Models", home).unwrap(),
            Path::new("/home/kyle/Models")
        );
        assert_eq!(
            resolve(" AI/Maya ", home).unwrap(),
            Path::new("/home/kyle/AI/Maya")
        );
        assert_eq!(
            resolve("/mnt/NVME_3/a/../Models", home).unwrap(),
            Path::new("/mnt/NVME_3/Models")
        );
        assert!(resolve("", home).is_err());
        assert!(resolve("~", home).is_err());
        assert!(resolve("/", home).is_err());
        assert_eq!(shown(Path::new("/home/kyle/Models"), home), "~/Models");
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
