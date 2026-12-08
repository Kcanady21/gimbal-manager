// SPDX-License-Identifier: GPL-3.0-or-later
//! The person's firewall openings (gimbal-manager-prompts/M26-firewall.md,
//! FW3): `SetFirewall` checks the JSON, writes `firewall.json` beside
//! `configuration.nix` and rebuilds; gimbal-nix's `firewall.nix` turns each
//! opening into firewalld's default zone (every network) or the home zone.
//! A failed rebuild puts the old file back. H1 records it and keeps a copy.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gm_core::firewall::{self as fw, FirewallFile};

use crate::Config;
use crate::service::{Job, rebuild};

fn path(c: &Config) -> PathBuf {
    c.config_dir.join(fw::FILE_NAME)
}

fn read(c: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path(c)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read firewall.json: {e}")),
    }
}

/// Through a temporary file, readable by everyone (the page reads it).
fn write(c: &Config, text: Option<&str>) -> Result<(), String> {
    let p = path(c);
    let Some(text) = text else {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove firewall.json: {e}")),
        };
    };
    let tmp = c.config_dir.join(".firewall.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write firewall.json: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("couldn't write firewall.json: {e}"))
}

/// `SetFirewall` (FW3). The JSON is checked here, never trusted, and
/// written again from what was read.
pub async fn set(job: &mut Job, json: &str) -> Result<String, String> {
    let c = job.config().clone();
    let new = FirewallFile::parse(json)
        .map_err(|e| format!("That isn't a firewall setting Gimbal knows ({e})."))?;
    let old_text = read(&c)?;
    let old = old_text
        .as_deref()
        .and_then(|t| FirewallFile::parse(t).ok())
        .unwrap_or_default();
    if old_text.is_some() && old == new {
        return Ok("Nothing to change.".into());
    }
    job.progress(0.05, "Saving the firewall openings");
    write(&c, Some(&new.to_json()))?;
    job.log(&format!("firewall.json: {}", new.words()));
    if !rebuild(job).await? {
        write(&c, old_text.as_deref())?;
        return Err(
            "Couldn't change the firewall. Nothing was changed. The build log is under Details."
                .into(),
        );
    }
    let mut w = new.words();
    if let Some(first) = w.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    Ok(format!("Firewall: {w}."))
}
