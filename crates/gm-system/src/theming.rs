// SPDX-License-Identifier: GPL-3.0-or-later
//! Flatpak apps follow Noctalia's style (M25), as the person: the switch in
//! `~/.config/gimbal/theming.json` and the person's global Flatpak override
//! `~/.local/share/flatpak/overrides/global`, where only gm-core's two
//! read-only entries are added or removed. Flatpak reads the override each
//! time an app starts. No password.

use std::path::{Path, PathBuf};

use gm_core::theming::{self as th, Theming};

/// Gimbal Manager's file for the switch.
pub fn settings_path() -> PathBuf {
    glib::user_config_dir().join("gimbal").join(th::FILE_NAME)
}

/// The person's global Flatpak override.
pub fn override_path() -> PathBuf {
    glib::user_data_dir()
        .join("flatpak")
        .join("overrides")
        .join("global")
}

fn read(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("Couldn't read {}: {e}", path.display())),
    }
}

/// The switch; no file (or an unreadable one) is on.
pub fn read_settings(path: &Path) -> Theming {
    Theming::parse(&read(path).unwrap_or_default())
}

pub fn write_settings(path: &Path, t: &Theming) -> Result<(), String> {
    crate::keyboard::write_whole(path, &t.to_json(), "the theming setting")
}

/// The override's text now ("" when there's none).
pub fn read_override(path: &Path) -> String {
    read(path).unwrap_or_default()
}

/// Puts the entries in or takes them out. `Ok(true)` when the file changed.
/// A file left with nothing in it is removed.
pub fn apply(path: &Path, on: bool) -> Result<bool, String> {
    let old = read(path)?;
    let new = th::with_entries(&old, on);
    if new == old {
        return Ok(false);
    }
    if new.is_empty() {
        crate::appearance::remove_file(path)?;
    } else {
        crate::keyboard::write_whole(path, &new, "the Flatpak override")?;
    }
    Ok(true)
}

/// `gimbal-manager --apply-theming` (TH5): the override as the switch says.
pub fn apply_theming(settings: &Path, override_file: &Path) -> Result<bool, String> {
    apply(override_file, read_settings(settings).flatpak)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_follows_the_switch_and_keeps_others() {
        let dir = std::env::temp_dir().join(format!("gm-theming-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let settings = dir.join("gimbal").join(th::FILE_NAME);
        let global = dir.join("flatpak").join("overrides").join("global");

        // No switch file: on; no override yet: written.
        assert_eq!(apply_theming(&settings, &global), Ok(true));
        assert!(th::has_entries(&read_override(&global)));
        assert_eq!(apply_theming(&settings, &global), Ok(false));

        // Off: the file had only ours, so it goes.
        write_settings(&settings, &Theming { flatpak: false }).unwrap();
        assert_eq!(apply_theming(&settings, &global), Ok(true));
        assert!(!global.exists());

        // Someone else's entry stays through on and off.
        std::fs::write(&global, "[Context]\nfilesystems=home;\n").unwrap();
        write_settings(&settings, &Theming { flatpak: true }).unwrap();
        assert_eq!(apply_theming(&settings, &global), Ok(true));
        assert_eq!(
            read_override(&global),
            "[Context]\nfilesystems=home;xdg-config/gtk-3.0:ro;xdg-config/gtk-4.0:ro;\n"
        );
        assert_eq!(apply(&global, false), Ok(true));
        assert_eq!(read_override(&global), "[Context]\nfilesystems=home;\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
