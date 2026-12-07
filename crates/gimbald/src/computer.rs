// SPDX-License-Identifier: GPL-3.0-or-later
//! The automatic time zone, the language, the formats and the computer's
//! name (gimbal-manager-prompts/M12-time-and-language.md, LT2):
//! `SetComputer` checks the JSON (and that each locale is one glibc has,
//! when `GIMBALD_I18N` names its folder), writes `computer.json` beside
//! `configuration.nix` and rebuilds. A failed rebuild puts the old file
//! back. H1 records the change and keeps a copy.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gm_core::computer::{self as cm, ComputerFile};
use gm_core::locales::{self, Reader};

use crate::Config;
use crate::service::{Job, rebuild};

fn path(c: &Config) -> PathBuf {
    c.config_dir.join(cm::FILE_NAME)
}

fn read(c: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path(c)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read computer.json: {e}")),
    }
}

/// Through a temporary file, readable by everyone (the page reads it).
fn write(c: &Config, text: Option<&str>) -> Result<(), String> {
    let p = path(c);
    let Some(text) = text else {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove computer.json: {e}")),
        };
    };
    let tmp = c.config_dir.join(".computer.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write computer.json: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("couldn't write computer.json: {e}"))
}

/// `SetComputer` (LT2). The JSON is checked here, never trusted, and
/// written again from what was read.
pub async fn set(job: &mut Job, json: &str) -> Result<String, String> {
    let c = job.config().clone();
    let new = ComputerFile::parse(json)
        .map_err(|e| format!("That isn't a setting Gimbal knows ({e})."))?;
    let mut reader = c.i18n.as_deref().map(Reader::new);
    if let Some(r) = reader.as_mut() {
        for l in [&new.language, &new.formats].into_iter().flatten() {
            if r.locale(locales::base(l)).is_none() {
                return Err(format!(
                    "“{l}” isn't a language or format this computer has."
                ));
            }
        }
    }
    let old_text = read(&c)?;
    let old = old_text
        .as_deref()
        .and_then(|t| ComputerFile::parse(t).ok())
        .unwrap_or(ComputerFile {
            version: ComputerFile::VERSION,
            ..ComputerFile::default()
        });
    let words = ComputerFile::changes(&old, &new, &mut |l| match reader.as_mut() {
        Some(r) => r.describe(l),
        None => l.to_string(),
    });
    if old_text.is_some() && old == new {
        return Ok("Nothing to change.".into());
    }
    job.progress(0.05, "Saving the settings");
    write(&c, Some(&new.to_json()))?;
    job.log(&format!("computer.json: {}", words.join("; ")));
    if !rebuild(job).await? {
        write(&c, old_text.as_deref())?;
        return Err(
            "Couldn't change these settings. Nothing was changed. The build log is under Details."
                .into(),
        );
    }
    let mut message = if words.is_empty() {
        "Saved.".to_string()
    } else {
        format!("{}.", words.join(". "))
    };
    if ComputerFile::needs_login(&old, &new) {
        message.push_str(" Apps use the new language and formats after the computer restarts.");
    }
    Ok(message)
}
