// SPDX-License-Identifier: GPL-3.0-or-later
//! Project Maya's setup (HANDOFF-17), as the user: the drives the models
//! could go on (`lsblk -J -b`, each NVMe's PCIe link from sysfs, whether the
//! person can write there), what a typed folder is on, and the folder
//! `gimbal-maya` has saved. The rules are gm-core's maya_setup. Everything
//! here blocks briefly: run it off the main thread.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gm_core::maya_setup::{self as ms, Drive};

/// The columns `parse_lsblk` reads.
const LSBLK_COLUMNS: &str = "NAME,PATH,MOUNTPOINTS,FSAVAIL,ROTA,RM,HOTPLUG,TRAN,MODEL,LABEL,RO";

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
}

/// Each NVMe drive's PCIe link (GB/s) by disk name (`nvme0n1`), from
/// /sys/block/<disk>/device/device/current_link_{speed,width}.
fn nvme_links(sys_block: &Path) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    let Ok(dir) = std::fs::read_dir(sys_block) else {
        return out;
    };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("nvme") {
            continue;
        }
        let pci = e.path().join("device/device");
        if let (Some(s), Some(w)) = (
            read(&pci.join("current_link_speed")),
            read(&pci.join("current_link_width")),
        ) && let Some(l) = ms::link_gbps(&s, &w)
        {
            out.insert(name, l);
        }
    }
    out
}

/// Whether the person can write to `path` (or, when it doesn't exist yet,
/// to the nearest folder above it that does).
pub fn writable(path: &Path) -> bool {
    let existing = existing_parent(path);
    rustix::fs::access(&existing, rustix::fs::Access::WRITE_OK).is_ok()
}

fn existing_parent(path: &Path) -> PathBuf {
    let mut p = path.to_path_buf();
    while !p.exists() {
        match p.parent() {
            Some(q) => p = q.to_path_buf(),
            None => break,
        }
    }
    p
}

/// The drives the models could go on.
pub fn drives(home: &Path) -> Vec<Drive> {
    let Some(json) = output("lsblk", &["-J", "-b", "-o", LSBLK_COLUMNS]) else {
        return Vec::new();
    };
    let mut d = ms::parse_lsblk(&json, home, &nvme_links(Path::new("/sys/block")));
    for drive in &mut d {
        drive.writable = writable(&drive.base);
    }
    d
}

/// What gm-core's folder_problem needs about a folder: its filesystem's
/// kind ("nfs", "cifs", "9p" for network ones, else "local"), whether it's
/// writable and the free space there. Syscalls only: cheap enough for each
/// keystroke.
pub fn folder_facts(path: &Path) -> (String, bool, u64) {
    let existing = existing_parent(path);
    let (fs, free) = match rustix::fs::statfs(&existing) {
        Ok(s) => {
            let kind = match s.f_type as u64 {
                0x6969 => "nfs",
                0xff53_4d42 | 0xfe53_4d42 | 0x517b => "cifs",
                0x0102_1997 => "9p",
                _ => "local",
            };
            let free = rustix::fs::statvfs(&existing)
                .map(|v| v.f_bavail.saturating_mul(v.f_frsize))
                .unwrap_or(0);
            (kind.to_string(), free)
        }
        Err(_) => ("local".to_string(), 0),
    };
    (fs, writable(path), free)
}

/// The folder `gimbal-maya` has saved (its settings.json), if any.
pub fn saved_folder(config_dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(config_dir.join("gimbal-maya/settings.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("models")?.as_str().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_read_from_sysfs() {
        let t = std::env::temp_dir().join(format!("gimbal-maya-links-{}", std::process::id()));
        let pci = t.join("nvme0n1/device/device");
        std::fs::create_dir_all(&pci).unwrap();
        std::fs::write(pci.join("current_link_speed"), "32.0 GT/s PCIe\n").unwrap();
        std::fs::write(pci.join("current_link_width"), "2\n").unwrap();
        std::fs::create_dir_all(t.join("sda/device")).unwrap();
        let l = nvme_links(&t);
        assert_eq!(l.len(), 1);
        assert!((l["nvme0n1"] - 7.877).abs() < 0.01);
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn the_saved_folder_comes_from_gimbal_mayas_settings() {
        let t = std::env::temp_dir().join(format!("gimbal-maya-saved-{}", std::process::id()));
        std::fs::create_dir_all(t.join("gimbal-maya")).unwrap();
        assert_eq!(saved_folder(&t), None);
        std::fs::write(
            t.join("gimbal-maya/settings.json"),
            r#"{"models": "/home/kyle/Maya-models", "version": "v1.2.11"}"#,
        )
        .unwrap();
        assert_eq!(
            saved_folder(&t),
            Some(PathBuf::from("/home/kyle/Maya-models"))
        );
        assert!(writable(&t.join("not/yet")));
        std::fs::remove_dir_all(&t).unwrap();
    }
}
