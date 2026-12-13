// SPDX-License-Identifier: GPL-3.0-or-later
//! Project Maya's setup (HANDOFF-17), as the user: the drives the models
//! could go on (`lsblk -J -b`, each NVMe's PCIe link from sysfs, whether the
//! person can write there), what a typed folder is on, and the folder
//! `gimbal-maya` has saved. The rules are gm-core's maya_setup. Everything
//! here blocks briefly: run it off the main thread.
//!
//! Maya's updates (HANDOFF-20): `gimbal-maya status --json` and `update`,
//! the clone that says Maya is set up, and the weekly run's record. The
//! rules are gm-core's maya_update.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gm_core::maya_setup::{self as ms, Drive};
use gm_core::maya_update as mu;

/// The columns `parse_lsblk` reads.
const LSBLK_COLUMNS: &str =
    "NAME,PATH,MOUNTPOINTS,FSAVAIL,ROTA,RM,HOTPLUG,TRAN,MODEL,LABEL,RO,UUID";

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

/// Maya's clone, where `gimbal-maya setup` put it.
pub fn clone_dir(data_home: &Path) -> PathBuf {
    data_home.join("gimbal-maya/project-maya")
}

/// The person's data folder (XDG_DATA_HOME, else ~/.local/share).
pub fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local/share"))
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Whether Maya is set up here: the command exists and the clone does.
pub fn set_up(program: &Path, data_home: &Path) -> bool {
    program.exists() && clone_dir(data_home).join(".git").exists()
}

/// The weekly run's record of Maya's updates (gm-core's
/// maya_update::Record), next to the other update caches.
pub fn record_path() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".cache"))
        .join("gimbal-manager/maya-update.json")
}

pub fn read_record(path: &Path) -> mu::Record {
    std::fs::read_to_string(path)
        .map(|t| mu::Record::parse(&t))
        .unwrap_or_default()
}

pub fn write_record(path: &Path, record: &mu::Record) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, record.to_json()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// `gimbal-maya status --json`: what's installed and the latest release.
/// Blocks for up to about ten seconds (it asks GitHub).
pub fn status(program: &Path) -> Result<mu::Status, String> {
    let out = Command::new(program)
        .args(["status", "--json"])
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("gimbal-maya couldn't run: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("gimbal-maya status failed")
            .trim()
            .to_string());
    }
    mu::Status::parse(&String::from_utf8_lossy(&out.stdout))
}

fn update_args(if_idle: bool) -> Vec<&'static str> {
    if if_idle {
        vec!["update", "--if-idle"]
    } else {
        vec!["update"]
    }
}

/// `gimbal-maya update [--if-idle]`, blocking (the weekly run): its exit
/// code and its lines.
pub fn update_blocking(program: &Path, if_idle: bool) -> (i32, String) {
    let out = Command::new(program)
        .args(update_args(if_idle))
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .output();
    match out {
        Ok(o) => {
            let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.code().unwrap_or(1), text)
        }
        Err(e) => (1, format!("gimbal-maya couldn't run: {e}")),
    }
}

/// `gimbal-maya update`, each line it prints to `on_line`, as the Library's
/// Update runs it. Returns its exit code and its last line (the reason
/// when it failed).
pub async fn update(
    program: &Path,
    mut on_line: impl FnMut(&str),
) -> Result<(i32, String), String> {
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
    );
    launcher.setenv("LC_ALL", "C.UTF-8", true);
    let mut argv: Vec<&std::ffi::OsStr> = vec![program.as_os_str()];
    argv.extend(update_args(false).into_iter().map(std::ffi::OsStr::new));
    let child = launcher
        .spawn(&argv)
        .map_err(|e| format!("gimbal-maya couldn't run: {e}"))?;
    let mut last = String::new();
    if let Some(stdout) = child.stdout_pipe() {
        use gio::prelude::*;
        let lines = gio::DataInputStream::new(&stdout);
        while let Ok(Some(bytes)) = lines.read_line_future(glib::Priority::DEFAULT).await {
            let text = String::from_utf8_lossy(&bytes);
            let text = text.trim_end();
            on_line(text);
            if !text.trim().is_empty() {
                last = text.trim().to_string();
            }
        }
    }
    let _ = child.wait_future().await;
    let code = if child.has_exited() {
        child.exit_status()
    } else {
        1
    };
    Ok((code, last))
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

    #[test]
    fn status_and_update_run_the_command() {
        let t = std::env::temp_dir().join(format!("gimbal-maya-update-{}", std::process::id()));
        std::fs::create_dir_all(&t).unwrap();
        let program = t.join("gimbal-maya");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\necho \"$*\" >> {calls}\ncase \"$1\" in\n  status) echo '{{\"installed\": \"v1.2.11\", \"latest\": \"v1.2.14\", \"newer\": true}}' ;;\n  update) echo 'Maya is answering; not updated now.' >&2; exit 4 ;;\nesac\n",
                calls = t.join("calls").display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let s = status(&program).unwrap();
        assert_eq!(s.waiting(), Some(("v1.2.11", "v1.2.14")));
        let (code, text) = update_blocking(&program, true);
        assert_eq!(code, 4);
        assert_eq!(text.trim(), "Maya is answering; not updated now.");
        assert_eq!(
            std::fs::read_to_string(t.join("calls")).unwrap(),
            "status --json\nupdate --if-idle\n"
        );
        let data = t.join("data");
        assert!(!set_up(&program, &data));
        std::fs::create_dir_all(clone_dir(&data).join(".git")).unwrap();
        assert!(set_up(&program, &data));
        let rec = t.join("cache/maya-update.json");
        assert_eq!(read_record(&rec), mu::Record::default());
        let r = mu::Record {
            waiting_week: Some(7),
            ..Default::default()
        };
        write_record(&rec, &r);
        assert_eq!(read_record(&rec), r);
        std::fs::remove_dir_all(&t).unwrap();
    }
}
