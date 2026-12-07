// SPDX-License-Identifier: GPL-3.0-or-later
//! Sharing (gimbal-manager-prompts/M21-sharing.md, SR3, SR5):
//! - `SetSharing` checks the JSON, writes `sharing.json` beside
//!   `configuration.nix` and rebuilds, so gimbal-nix's `sharing.nix` turns
//!   remote login, shared folders and remote desktop on or off. A failed
//!   rebuild puts the old file back. H1 records the change.
//! - `SetSharingPassword` sets the caller's Samba password (shared folders
//!   can't use the login password) with `smbpasswd -s -a` on standard input.
//!   The password comes on a file descriptor: never in argv, a log or a
//!   file. Only for the caller, and only with shared folders on.

use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gm_core::sharing::{self as sh, SharingFile};

use crate::service::{Job, rebuild};
use crate::{Config, run};

fn path(c: &Config) -> PathBuf {
    c.config_dir.join(sh::FILE_NAME)
}

fn read(c: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path(c)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read sharing.json: {e}")),
    }
}

/// Through a temporary file, readable by everyone (the page reads it).
fn write(c: &Config, text: Option<&str>) -> Result<(), String> {
    let p = path(c);
    let Some(text) = text else {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove sharing.json: {e}")),
        };
    };
    let tmp = c.config_dir.join(".sharing.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write sharing.json: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("couldn't write sharing.json: {e}"))
}

/// `SetSharing` (SR3). The JSON is checked here, never trusted, and written
/// again from what was read.
pub async fn set(job: &mut Job, json: &str) -> Result<String, String> {
    let c = job.config().clone();
    let new = SharingFile::parse(json)
        .map_err(|e| format!("That isn't a sharing setting Gimbal knows ({e})."))?;
    let old = read(&c)?;
    job.progress(0.05, "Saving the sharing settings");
    write(&c, Some(&new.to_json()))?;
    job.log(&format!("sharing.json: {}", new.words()));
    if !rebuild(job).await? {
        write(&c, old.as_deref())?;
        return Err(
            "Couldn't change sharing. Nothing was changed. The build log is under Details.".into(),
        );
    }
    let mut w = new.words();
    if let Some(first) = w.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    Ok(format!("Sharing: {w}."))
}

/// The password from the descriptor: one line, not empty, no control
/// characters, at most 128 characters.
fn password(fd: OwnedFd) -> Result<String, String> {
    let mut text = String::new();
    std::fs::File::from(fd)
        .take(4096)
        .read_to_string(&mut text)
        .map_err(|_| "Couldn't read the password.".to_string())?;
    let pw = text.strip_suffix('\n').unwrap_or(&text).to_string();
    if pw.is_empty() {
        return Err("The sharing password is empty.".into());
    }
    if pw.chars().count() > 128 || pw.chars().any(char::is_control) {
        return Err(
            "The sharing password can't have line breaks or be over 128 characters.".into(),
        );
    }
    Ok(pw)
}

/// `SetSharingPassword` (SR5): for `caller` only (from the bus, never an
/// argument).
pub async fn set_password(
    job: &mut Job,
    fd: Option<OwnedFd>,
    caller: &str,
) -> Result<String, String> {
    let c = job.config().clone();
    if caller.is_empty() {
        return Err("Couldn't tell which account is asking.".into());
    }
    let on = read(&c)?
        .and_then(|t| SharingFile::parse(&t).ok())
        .and_then(|f| f.folders)
        == Some(true);
    if !on {
        return Err("Turn shared folders on first.".into());
    }
    let Some(fd) = fd else {
        return Err("No password was given.".into());
    };
    let pw = password(fd)?;
    job.progress(0.3, "Setting the sharing password");
    let input = format!("{pw}\n{pw}\n");
    let out = run::with_input(&[&c.smbpasswd, "-s", "-a", caller], &input).await?;
    if !out.ok {
        job.log(&format!("smbpasswd: {}", out.stderr.trim()));
        return Err("Couldn't set the sharing password. The details are under Details.".into());
    }
    job.log(&format!("sharing password set for {caller}"));
    Ok("Your sharing password is set.".into())
}
