// SPDX-License-Identifier: GPL-3.0-or-later
//! The screener's results, kept per app (M50 Part F1):
//! `~/.local/share/gimbal-manager/screened.json`, keyed by `kind:id`,
//! written whole. Beside `commands.json` rather than in `apps.json`, which
//! is root's and checked field by field by gimbald: the results are the
//! person's own record, not system settings.

use gm_core::screen::Saved;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "screened.json";

pub fn path(data: &Path) -> PathBuf {
    data.join(FILE_NAME)
}

/// Every kept result (a missing or unreadable file: none).
pub fn load(path: &Path) -> BTreeMap<String, Saved> {
    fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Keeps one app's result.
pub fn save(path: &Path, key: &str, saved: Saved) -> Result<(), String> {
    let mut all = load(path);
    all.insert(key.to_string(), saved);
    write(path, &all)
}

/// Forgets one app's result (it was removed).
pub fn forget(path: &Path, key: &str) {
    let mut all = load(path);
    if all.remove(key).is_some() {
        let _ = write(path, &all);
    }
}

fn write(path: &Path, all: &BTreeMap<String, Saved>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Couldn't save the check's result: {e}"))?;
    }
    let tmp = path.with_extension("json.new");
    let mut text = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
    text.push('\n');
    fs::write(&tmp, text).map_err(|e| format!("Couldn't save the check's result: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("Couldn't save the check's result: {e}"))
}

/// Whether a downloaded GitHub release file has the SHA-256 its release
/// publishes (Part C1): `None` when the link isn't a release's, GitHub
/// can't be reached, or the release publishes none. Blocking.
pub fn github_published(url: Option<&str>, file: &Path) -> Option<bool> {
    let (api, name) = gm_core::screen::release_api(url?)?;
    let release = crate::appimage_update::fetch(&api, None).ok()?;
    let want = gm_core::screen::asset_sha256(&release, &name)?;
    let out = std::process::Command::new("sha256sum")
        .arg(file)
        .output()
        .ok()?;
    let have = String::from_utf8_lossy(&out.stdout);
    let have = have.split_whitespace().next()?.trim_start_matches('\\');
    Some(have == want)
}
