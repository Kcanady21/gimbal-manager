// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Startup apps (M19), as the person: the autostart folders,
//! the person's files and delay drop-ins written, `systemctl --user
//! daemon-reload` so systemd's autostart generator sees them, which units
//! are running, and the installed apps for Add. Blocking: run off the main
//! thread.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gio::prelude::*;
use gm_core::startup as su;

/// The folders, as the page reads them.
#[derive(Debug, Clone)]
pub struct Folders {
    /// `~/.config/autostart`.
    pub person: PathBuf,
    /// Every `$XDG_CONFIG_DIRS/autostart`, first wins.
    pub system: Vec<PathBuf>,
    /// `~/.config/systemd/user`, for drop-ins.
    pub units: PathBuf,
}

impl Folders {
    pub fn real() -> Folders {
        let mut system: Vec<PathBuf> = glib::system_config_dirs()
            .into_iter()
            .map(|d| d.join("autostart"))
            .collect();
        for extra in [
            "/run/current-system/sw/etc/xdg/autostart",
            "/etc/xdg/autostart",
        ] {
            let p = PathBuf::from(extra);
            if !system.contains(&p) {
                system.push(p);
            }
        }
        Folders {
            person: glib::user_config_dir().join("autostart"),
            system,
            units: glib::user_config_dir().join("systemd").join("user"),
        }
    }
}

fn desktop_files(dir: &Path) -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".desktop") {
                return None;
            }
            std::fs::read_to_string(e.path()).ok().map(|t| (name, t))
        })
        .collect();
    out.sort();
    out
}

/// `.desktop` files by name, with their text.
pub type Files = Vec<(String, String)>;

/// The person's files and the system's (first folder wins by name).
pub fn read(f: &Folders) -> (Files, Files) {
    let person = desktop_files(&f.person);
    let mut system: Vec<(String, String)> = Vec::new();
    for d in &f.system {
        for (n, t) in desktop_files(d) {
            if !system.iter().any(|(x, _)| *x == n) {
                system.push((n, t));
            }
        }
    }
    (person, system)
}

/// The drop-in's path for a file's unit.
pub fn dropin_path(f: &Folders, file: &str) -> PathBuf {
    f.units
        .join(format!("{}.d", su::unit(file)))
        .join(su::DROPIN)
}

/// A file's delay from its drop-in (0 without one).
pub fn delay(f: &Folders, file: &str) -> u32 {
    std::fs::read_to_string(dropin_path(f, file))
        .ok()
        .and_then(|t| su::dropin_delay(&t))
        .unwrap_or(0)
}

/// Sets or removes a file's delay.
pub fn set_delay(f: &Folders, file: &str, seconds: u32) -> Result<(), String> {
    let p = dropin_path(f, file);
    if seconds == 0 {
        let _ = std::fs::remove_file(&p);
        if let Some(dir) = p.parent() {
            let _ = std::fs::remove_dir(dir);
        }
        return Ok(());
    }
    crate::keyboard::write_whole(&p, &su::dropin(seconds), "the start delay")
}

/// Writes one of the person's files whole.
pub fn write_person(f: &Folders, file: &str, text: &str) -> Result<(), String> {
    crate::keyboard::write_whole(&f.person.join(file), text, "the startup app")
}

/// Removes one of the person's files.
pub fn remove_person(f: &Folders, file: &str) -> Result<(), String> {
    match std::fs::remove_file(f.person.join(file)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Couldn't remove it: {e}")),
    }
}

fn systemctl(args: &[&str]) -> Option<String> {
    let out = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// So systemd's autostart generator sees the change.
pub fn reload() {
    let _ = systemctl(&["daemon-reload"]);
}

/// Which of these units are running (`systemctl --user is-active`).
pub fn running(units: &[String]) -> Vec<String> {
    if units.is_empty() {
        return Vec::new();
    }
    let mut args = vec!["is-active"];
    args.extend(units.iter().map(String::as_str));
    let out = systemctl(&args).unwrap_or_default();
    units
        .iter()
        .zip(out.lines())
        .filter(|(_, s)| s.trim() == "active")
        .map(|(u, _)| u.clone())
        .collect()
}

/// An installed app for Add: its id (the `.desktop` file name), name and
/// the file's text.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    pub text: String,
}

/// The apps shown in the app menu, with their files (searched in the data
/// folders, as GIO does).
pub fn apps() -> Vec<App> {
    let mut dirs: Vec<PathBuf> = vec![glib::user_data_dir().join("applications")];
    dirs.extend(
        glib::system_data_dirs()
            .into_iter()
            .map(|d| d.join("applications")),
    );
    let mut out: Vec<App> = gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .filter_map(|a| {
            let id = a.id()?.to_string();
            let text = dirs
                .iter()
                .find_map(|d| std::fs::read_to_string(d.join(&id)).ok())?;
            Some(App {
                id,
                name: a.display_name().to_string(),
                text,
            })
        })
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.id == b.id);
    out
}
