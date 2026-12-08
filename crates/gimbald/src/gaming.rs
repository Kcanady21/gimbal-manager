// SPDX-License-Identifier: GPL-3.0-or-later
//! The person's gaming switches (gimbal-manager-prompts/M28-graphics-and-gaming.md,
//! GG4–GG6): `SetGaming` checks the JSON, writes `gaming.json` beside
//! `configuration.nix` and rebuilds; gimbal-nix's `gaming.nix` reads it.
//! A failed rebuild puts the old file back. H1 records it and keeps a copy.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gm_core::graphics::{self as gr, GamingFile};

use crate::Config;
use crate::service::{Job, rebuild};

fn path(c: &Config) -> PathBuf {
    c.config_dir.join(gr::GAMING_FILE)
}

fn read(c: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path(c)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read gaming.json: {e}")),
    }
}

/// Through a temporary file, readable by everyone (the page reads it).
fn write(c: &Config, text: Option<&str>) -> Result<(), String> {
    let p = path(c);
    let Some(text) = text else {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove gaming.json: {e}")),
        };
    };
    let tmp = c.config_dir.join(".gaming.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write gaming.json: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("couldn't write gaming.json: {e}"))
}

/// `SetGaming` (GG4). The JSON is checked here, never trusted, and written
/// again from what was read.
pub async fn set(job: &mut Job, json: &str) -> Result<String, String> {
    let c = job.config().clone();
    let new = GamingFile::parse(json)
        .map_err(|e| format!("That isn't a gaming setting Gimbal knows ({e})."))?;
    let old_text = read(&c)?;
    let old = old_text
        .as_deref()
        .and_then(|t| GamingFile::parse(t).ok())
        .unwrap_or(GamingFile {
            version: GamingFile::VERSION,
            ..GamingFile::default()
        });
    let words = GamingFile::changes(&old, &new);
    if old_text.is_some() && old == new {
        return Ok("Nothing to change.".into());
    }
    job.progress(0.05, "Saving the gaming settings");
    write(&c, Some(&new.to_json()))?;
    job.log(&format!("gaming.json: {}", words.join(", ")));
    if !rebuild(job).await? {
        write(&c, old_text.as_deref())?;
        return Err(
            "Couldn't change the gaming settings. Nothing was changed. The build log is under Details."
                .into(),
        );
    }
    if words.is_empty() {
        return Ok("Saved.".into());
    }
    let mut w = words.join(", ");
    if let Some(first) = w.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    Ok(format!("{w}."))
}
