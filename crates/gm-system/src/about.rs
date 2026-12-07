// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → About (M15 AF1): reads what the page shows, as the user.
//! DMI from `/sys/class/dmi/id` (never the serial files, which are root's
//! anyway), `/proc`, `/sys/block`, `/etc/os-release`, the installed
//! `flake.lock`, `lspci -mm`, and `mango -v` and Noctalia's store path for
//! the desktop's versions. Blocking: run it off the main thread.

use std::path::Path;
use std::process::{Command, Stdio};

use gio::prelude::*;
use gm_core::about::{self as ab, Details, Disk, Dmi};

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// DMI's names (`/sys/class/dmi/id`).
pub fn dmi() -> Dmi {
    let f = |name: &str| read(Path::new("/sys/class/dmi/id").join(name));
    Dmi {
        sys_vendor: f("sys_vendor"),
        product_name: f("product_name"),
        product_version: f("product_version"),
        board_vendor: f("board_vendor"),
        board_name: f("board_name"),
        bios_vendor: f("bios_vendor"),
        bios_version: f("bios_version"),
        bios_date: f("bios_date"),
    }
}

/// A command's standard output, or nothing.
fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A program on `PATH`, resolved to its real file (the store path).
fn which(program: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(program))
        .find(|p| p.is_file())
        .and_then(|p| std::fs::canonicalize(p).ok())
        .map(|p| p.to_string_lossy().into_owned())
}

/// The block devices (`/sys/block`), with free space on the drive holding `/`.
pub fn disks() -> Vec<Disk> {
    let root_disk = root_disk();
    let free = free_on_root();
    let Ok(entries) = std::fs::read_dir("/sys/block") else {
        return Vec::new();
    };
    let mut out: Vec<Disk> = entries
        .flatten()
        .map(|e| {
            let dev = e.file_name().to_string_lossy().into_owned();
            let base = e.path();
            let real = std::fs::canonicalize(&base)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let sectors: u64 = read(base.join("size")).parse().unwrap_or(0);
            let system = root_disk.as_deref() == Some(dev.as_str());
            Disk {
                model: read(base.join("device/model")),
                bytes: sectors * 512,
                removable: read(base.join("removable")) == "1",
                usb: real.contains("/usb"),
                system,
                free: if system { free } else { None },
                device: dev,
            }
        })
        .collect();
    out.sort_by(|a, b| (!a.system, &a.device).cmp(&(!b.system, &b.device)));
    out
}

/// The whole drive under `/` (through partitions and device-mapper:
/// `/sys/class/block/X/slaves` and the partition's parent). The mount's
/// source device is used, since btrfs gives `/` a virtual device number
/// (the build VM's `/dev/vda2`, Dec 7).
fn root_disk() -> Option<String> {
    let mounts = read("/proc/self/mountinfo");
    let line = mounts
        .lines()
        .rev()
        .find(|l| l.split_whitespace().nth(4) == Some("/"))?;
    let source = line
        .split_once(" - ")
        .and_then(|(_, rest)| rest.split_whitespace().nth(1))
        .filter(|s| s.starts_with("/dev/"));
    let mut name = match source {
        Some(dev) => std::fs::canonicalize(dev)
            .ok()?
            .file_name()?
            .to_string_lossy()
            .into_owned(),
        None => {
            let dev = line.split_whitespace().nth(2)?;
            std::fs::canonicalize(format!("/sys/dev/block/{dev}"))
                .ok()?
                .file_name()?
                .to_string_lossy()
                .into_owned()
        }
    };
    for _ in 0..8 {
        let here = Path::new("/sys/class/block").join(&name);
        if let Some(slave) = std::fs::read_dir(here.join("slaves"))
            .ok()
            .and_then(|mut d| d.next())
            .and_then(|e| e.ok())
        {
            name = slave.file_name().to_string_lossy().into_owned();
            continue;
        }
        if here.join("partition").exists() {
            let parent = std::fs::canonicalize(&here).ok()?;
            name = parent.parent()?.file_name()?.to_string_lossy().into_owned();
            continue;
        }
        return Some(name);
    }
    None
}

fn free_on_root() -> Option<u64> {
    let info = gio::File::for_path("/")
        .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
        .ok()?;
    Some(info.attribute_uint64("filesystem::free"))
}

/// Everything the page shows. `lock` is the installed `flake.lock`;
/// `name` the computer's name.
pub fn read_details(lock: &Path, name: String, manager: &str) -> Details {
    let d = dmi();
    let cpu = ab::cpu(&read("/proc/cpuinfo"));
    let memory = ab::mem_total_kb(&read("/proc/meminfo"))
        .map(ab::memory_words)
        .unwrap_or_default();
    let graphics = output("lspci", &["-mm"])
        .map(|o| ab::graphics(&o))
        .unwrap_or_default();
    let locked = std::fs::read_to_string(lock)
        .ok()
        .and_then(|t| gm_core::sysupdate::parse_lock(&t));
    let mango = output("mango", &["-v"])
        .or_else(|| {
            // mango prints its version on stderr in some builds.
            Command::new("mango")
                .arg("-v")
                .stdin(Stdio::null())
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
        })
        .and_then(|o| ab::mango_version(&o))
        .or_else(|| which("mango").and_then(|p| ab::store_version(&p)));
    let noctalia = which("noctalia")
        .or_else(|| which("noctalia-shell"))
        .and_then(|p| ab::store_version(&p));
    Details {
        name,
        model: ab::model_name(&d),
        bios: ab::bios_words(&d),
        cpu: ab::cpu_words(&cpu),
        memory,
        graphics,
        disks: disks(),
        gimbal: ab::gimbal_words(locked.as_ref()),
        nixos: ab::nixos_words(&read("/etc/os-release")),
        kernel: read("/proc/sys/kernel/osrelease"),
        mango,
        noctalia,
        manager: manager.to_string(),
    }
}
