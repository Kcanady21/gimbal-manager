// SPDX-License-Identifier: GPL-3.0-or-later
//! The automatic-update switch's file and the week's record, as the person
//! (gimbal-manager-prompts/M40-auto-update-switch.md, D2). The rules are
//! gm-core's `auto_update`; this reads and writes the files, always whole
//! (a temporary file, then a rename).

use std::path::{Path, PathBuf};

use gm_core::auto_update::{self as au, Choices, Staged, Week};
use gm_core::pinned::{self as pin, Pinned};

/// `~/.config/gimbal-manager/auto-update.json` (XDG_CONFIG_HOME's).
pub fn path() -> PathBuf {
    glib::user_config_dir()
        .join("gimbal-manager")
        .join(au::FILE_NAME)
}

/// The week's record, beside the other update caches.
pub fn week_path() -> PathBuf {
    glib::user_cache_dir()
        .join("gimbal-manager")
        .join(au::WEEK_FILE)
}

/// gimbald's staged updates (Part C), readable by everyone.
pub const STAGED: &str = "/var/lib/gimbal/prepared/staged.json";

/// Writes `text` to `path` through a temporary file beside it.
pub fn write_whole(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Couldn't save {}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("Couldn't save the setting: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("Couldn't save the setting: {e}"))
}

/// The person's choices. A file that can't be used means the defaults,
/// with a line in the log.
pub fn read(path: &Path) -> Choices {
    let text = std::fs::read_to_string(path).ok();
    let (choices, log) = Choices::parse(text.as_deref());
    if let Some(line) = log {
        eprintln!("gimbal-manager: {line}");
    }
    choices
}

/// The choices, after D2's one-time Maya carry-over (written when it ran).
/// `maya_cloned`: Maya's clone exists (`~/.local/share/gimbal-maya/
/// project-maya/.git`).
pub fn load(path: &Path, maya_cloned: bool) -> Choices {
    let mut choices = read(path);
    // Only a file this code understands is rewritten.
    let readable = std::fs::read_to_string(path)
        .ok()
        .is_none_or(|t| Choices::parse(Some(&t)).1.is_none());
    if readable
        && choices.carry_over_maya(maya_cloned)
        && let Err(e) = write_whole(path, &choices.to_json())
    {
        eprintln!("gimbal-manager: {e}");
    }
    choices
}

/// Sets one app's switch and writes the file.
pub fn set(path: &Path, choices: &mut Choices, id: &str, on: bool) -> Result<(), String> {
    choices.set(id, on);
    write_whole(path, &choices.to_json())
}

/// Maya's clone, under the person's data folder.
pub fn maya_cloned(data_home: &Path) -> bool {
    crate::maya::clone_dir(data_home).join(".git").exists()
}

pub fn read_week(path: &Path) -> Week {
    std::fs::read_to_string(path)
        .map(|t| Week::parse(&t))
        .unwrap_or_default()
}

pub fn write_week(path: &Path, week: &Week) {
    if let Err(e) = write_whole(path, &week.to_json()) {
        eprintln!("gimbal-manager: {e}");
    }
}

/// gimbald's staged updates, as anyone may read them.
pub fn read_staged(path: &Path) -> Staged {
    std::fs::read_to_string(path)
        .map(|t| Staged::parse(&t))
        .unwrap_or_default()
}

/// gimbald's pinned apps (M45), as anyone may read them.
pub fn read_pinned(path: &Path) -> Pinned {
    let text = std::fs::read_to_string(path).ok();
    let (pinned, log) = pin::parse_checked(text.as_deref());
    if let Some(line) = log {
        eprintln!("gimbal-manager: {line}");
    }
    pinned
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::auto_update::{MAYA, Switch};

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "gimbal-auto-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_file_is_written_whole_and_the_carry_over_saved_once() {
        let d = scratch("file");
        let path = d.join("gimbal-manager").join(au::FILE_NAME);
        let data = d.join("data");
        std::fs::create_dir_all(crate::maya::clone_dir(&data).join(".git")).unwrap();
        assert!(maya_cloned(&data));
        let mut c = load(&path, maya_cloned(&data));
        assert!(c.is_on(Switch::Maya, MAYA), "Maya was set up: kept on");
        assert!(path.exists(), "the carry-over is saved");
        set(&path, &mut c, MAYA, false).unwrap();
        set(&path, &mut c, "org.x.App", false).unwrap();
        let again = load(&path, true);
        assert!(!again.is_on(Switch::Maya, MAYA), "switched off stays off");
        assert!(!again.is_on(Switch::Flatpak, "org.x.App"));
        assert!(!path.with_extension("json.tmp").exists());
        // A file from a newer Gimbal Manager is left as it is.
        std::fs::write(&path, r#"{"version": 9, "off": ["a"]}"#).unwrap();
        let newer = load(&path, true);
        assert!(newer.is_on(Switch::Flatpak, "a"));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("\"version\": 9")
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_export_takes_the_file() {
        // M24: everything in the home folder goes, except ALWAYS_LEFT_OUT.
        assert!(!gm_core::export::always_left_out(
            ".config/gimbal-manager/auto-update.json"
        ));
        assert!(gm_core::export::always_left_out(
            ".cache/gimbal-manager/auto-updates.json"
        ));
    }
}
