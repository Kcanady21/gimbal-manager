// SPDX-License-Identifier: GPL-3.0-or-later
//! The main keyboard layout (gimbal-manager-prompts/M6-keyboard.md, KB2,
//! KB4): `SetKeyboard` checks the layout against xkeyboard-config's list,
//! writes `keyboard.json` beside `configuration.nix` and rebuilds, so the
//! disk password at boot, the console and the login screen use it as well
//! as the desktop. A failed rebuild puts the old file back. H1 records the
//! change and keeps a copy of the file.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gm_core::keyboard::{self as kb, KeyboardFile};

use crate::Config;
use crate::service::{Job, rebuild};

fn path(c: &Config) -> PathBuf {
    c.config_dir.join(kb::FILE_NAME)
}

fn read(c: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path(c)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read keyboard.json: {e}")),
    }
}

/// Through a temporary file, readable by everyone (as `drives.json`).
fn write(c: &Config, text: Option<&str>) -> Result<(), String> {
    let p = path(c);
    let Some(text) = text else {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove keyboard.json: {e}")),
        };
    };
    let tmp = c.config_dir.join(".keyboard.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write keyboard.json: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("couldn't write keyboard.json: {e}"))
}

const UNKNOWN: &str = "That isn't a keyboard layout this computer knows.";

/// `SetKeyboard` (KB4). The names are checked here, never trusted.
pub async fn set(job: &mut Job, layout: &str, variant: &str) -> Result<String, String> {
    let c = job.config().clone();
    if layout.is_empty() || !kb::valid_name(layout) || !kb::valid_name(variant) {
        return Err(UNKNOWN.into());
    }
    let list = std::fs::read_to_string(&c.evdev_lst)
        .map(|t| kb::parse_evdev(&t))
        .map_err(|e| format!("couldn't read the list of keyboard layouts: {e}"))?;
    if !kb::known(&list, layout, variant) {
        return Err(UNKNOWN.into());
    }
    let name = kb::describe(&list, layout, variant);
    let old = read(&c)?;
    let new = KeyboardFile::new(layout, variant);
    if old
        .as_deref()
        .and_then(|t| KeyboardFile::parse(t).ok())
        .is_some_and(|f| f == new)
    {
        job.log("keyboard.json already says so; rebuilding to make sure");
    }
    job.progress(0.05, "Saving the layout");
    write(&c, Some(&new.to_json()))?;
    job.log(&format!("keyboard.json: {layout} {variant}"));
    if !rebuild(job).await? {
        write(&c, old.as_deref())?;
        return Err(format!(
            "Couldn't change the keyboard layout to {name}. Nothing was changed. The build log is under Details."
        ));
    }
    Ok(format!(
        "Keyboard layout: {name}. The disk password at start, the login screen and the desktop use it."
    ))
}
