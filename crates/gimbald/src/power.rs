// SPDX-License-Identifier: GPL-3.0-or-later
//! What the lid, the power button and a long sleep do
//! (gimbal-manager-prompts/M9-power.md, PW2): `SetPower` checks the JSON,
//! writes `power.json` beside `configuration.nix` and rebuilds, so logind
//! (and, for the power menu, Mango's config) follow it. A failed rebuild
//! puts the old file back. H1 records the change and keeps a copy.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gm_core::power::{self as pw, PowerFile};

use crate::Config;
use crate::service::{Job, rebuild};

fn path(c: &Config) -> PathBuf {
    c.config_dir.join(pw::FILE_NAME)
}

fn read(c: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path(c)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read power.json: {e}")),
    }
}

/// Through a temporary file, readable by everyone (the page reads it).
fn write(c: &Config, text: Option<&str>) -> Result<(), String> {
    let p = path(c);
    let Some(text) = text else {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove power.json: {e}")),
        };
    };
    let tmp = c.config_dir.join(".power.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write power.json: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("couldn't write power.json: {e}"))
}

/// `SetPower` (PW2). The JSON is checked here, never trusted, and written
/// again from what was read, so nothing else in it reaches the file.
pub async fn set(job: &mut Job, json: &str) -> Result<String, String> {
    let c = job.config().clone();
    let new = PowerFile::parse(json)
        .map_err(|e| format!("That isn't a power setting Gimbal knows ({e})."))?;
    let old = read(&c)?;
    job.progress(0.05, "Saving the power settings");
    write(&c, Some(&new.to_json()))?;
    job.log(&format!("power.json: {}", new.words()));
    if !rebuild(job).await? {
        write(&c, old.as_deref())?;
        return Err(
            "Couldn't change the power settings. Nothing was changed. The build log is under Details."
                .into(),
        );
    }
    let mut w = new.words();
    if let Some(first) = w.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    Ok(format!("Power: {w}."))
}
