// SPDX-License-Identifier: GPL-3.0-or-later
//! Pinned Library apps (gimbal-manager-prompts/M45-pin-any-library-app.md).
//! gimbald writes `apps-pinned.json` beside `apps.json`; gimbal-nix's
//! `apps.nix` reads it. Pinning and unpinning cause no rebuild and ask no
//! password (a polkit rule lets wheel members do it); R4's Update rewrites
//! one entry and rebuilds with the usual password and rollback.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use gm_core::apps::Apps;
use gm_core::nixindex::Index;
use gm_core::pinned::{self as pin, Pinned, PinnedApp};

use crate::Config;
use crate::service::{Job, read_apps, rebuild, write_apps};

pub fn path(c: &Config) -> PathBuf {
    c.config_dir.join(pin::FILE_NAME)
}

pub fn read(c: &Config) -> Pinned {
    pin::parse(std::fs::read_to_string(path(c)).ok().as_deref())
}

fn read_text(c: &Config) -> Option<String> {
    std::fs::read_to_string(path(c)).ok()
}

/// Writes the pinned apps (none: no file), whole, 0644.
pub fn write(c: &Config, pinned: &Pinned) -> Result<(), String> {
    write_in(&c.config_dir, pinned)
}

pub fn write_in(dir: &Path, pinned: &Pinned) -> Result<(), String> {
    let file = dir.join(pin::FILE_NAME);
    if pinned.is_empty() {
        return match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove {}: {e}", pin::FILE_NAME)),
        };
    }
    let tmp = dir.join(format!(".{}.tmp", pin::FILE_NAME));
    std::fs::write(&tmp, pin::to_json(pinned))
        .map_err(|e| format!("couldn't write {}: {e}", pin::FILE_NAME))?;
    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
    std::fs::rename(&tmp, &file).map_err(|e| format!("couldn't write {}: {e}", pin::FILE_NAME))
}

fn restore(c: &Config, pinned: &Option<String>) {
    match pinned {
        Some(t) => {
            let _ = std::fs::write(path(c), t);
        }
        None => {
            let _ = std::fs::remove_file(path(c));
        }
    }
}

fn index(c: &Config) -> Index {
    Index::parse(std::fs::read_to_string(&c.nix_index).ok().as_deref())
}

/// The current package sets: the installed lock first, the index's own
/// `inputs` when the lock has none (tests and older files).
pub fn inputs(c: &Config) -> std::collections::BTreeMap<String, pin::Source> {
    let lock = std::fs::read_to_string(c.config_dir.join("flake.lock")).unwrap_or_default();
    let mut out = pin::parse_inputs(&lock);
    if out.is_empty() {
        out = index(c).inputs;
    }
    out
}

fn name_of(apps: &Apps, id: &str) -> String {
    apps.nix(id)
        .map(|n| n.name.clone())
        .or_else(|| apps.recipe(id).map(|r| r.name.clone()))
        .or_else(|| apps.translated(id).map(|t| t.name.clone()))
        .or_else(|| {
            apps.deb(id)
                .map(|d| d.summary.clone())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| apps.appimage(id).map(|a| a.name.clone()))
        .unwrap_or_else(|| id.to_string())
}

fn installed(apps: &Apps, id: &str) -> bool {
    apps.nix(id).is_some()
        || apps.recipe(id).is_some()
        || apps.translated(id).is_some()
        || apps.deb(id).is_some()
        || apps.appimage(id).is_some()
}

/// The ids in `apps-pinned.json`.
pub fn ids(c: &Config) -> Vec<String> {
    pin::ids(&read(c))
}

/// `SetPinned`: writes or removes the entries; nothing is rebuilt.
pub async fn set_pinned(job: &mut Job, wanted: Vec<(String, bool)>) -> Result<String, String> {
    let c = job.config().clone();
    if wanted.is_empty() {
        return Err("No app was named.".into());
    }
    let apps = Apps::parse(read_apps(&c)?.as_deref())?;
    let index = index(&c);
    let inputs = inputs(&c);
    let old_pinned = read_text(&c);
    let held_before = crate::held::read(&c);
    let mut pinned = read(&c);
    let mut held = held_before.clone();
    let mut done: Vec<(String, bool)> = Vec::new();
    for (id, want_pinned) in &wanted {
        if !installed(&apps, id) {
            return Err(format!("“{id}” isn't installed."));
        }
        let name = name_of(&apps, id);
        if *want_pinned {
            let entry = pin::entry_for(&apps, &index, &inputs, id)?;
            pinned.insert(id.clone(), entry);
            held.remove(id);
            done.push((name, true));
        } else {
            pinned.remove(id);
            done.push((name, false));
        }
    }
    if let Err(e) = write(&c, &pinned) {
        restore(&c, &old_pinned);
        return Err(e);
    }
    if held != held_before
        && let Err(e) = crate::held::write(&c, &held)
    {
        restore(&c, &old_pinned);
        let _ = crate::held::write(&c, &held_before);
        return Err(e);
    }
    // Log the change; the UI already asked the person.
    for (name, on) in &done {
        job.log(&format!(
            "{} {name}",
            if *on { "Pinned" } else { "Unpinned" }
        ));
    }
    let names: Vec<String> = done.iter().map(|(n, _)| n.clone()).collect();
    let words = gm_core::auto_update::and_list(&names);
    let all_pin = done.iter().all(|(_, p)| *p);
    let all_unpin = done.iter().all(|(_, p)| !*p);
    if all_pin {
        Ok(format!("{words} pinned."))
    } else if all_unpin {
        Ok(format!("{words} unpinned."))
    } else {
        Ok("The pinned apps changed.".into())
    }
}

/// `UpdatePinned` (R4/B5): rewrites one pinned app's package set, rebuilds
/// and switches with the password, and puts everything back if it fails.
/// The app stays pinned at the new version.
pub async fn update_pinned(
    job: &mut Job,
    id: &str,
    rev: &str,
    nar_hash: &str,
    version: &str,
) -> Result<String, String> {
    let c = job.config().clone();
    if !pin::valid_pin(rev, nar_hash) {
        return Err("That update's package set doesn't look right.".into());
    }
    let old_apps = read_apps(&c)?;
    let mut apps = Apps::parse(old_apps.as_deref())?;
    if !installed(&apps, id) {
        return Err(format!("“{id}” isn't installed."));
    }
    let old_pinned = read_text(&c);
    let mut pinned = read(&c);
    if !pinned.contains_key(id) {
        return Err(format!("{} isn't pinned.", name_of(&apps, id)));
    }
    let held_before = crate::held::read(&c);
    let mut held = held_before.clone();
    held.remove(id);
    pinned.insert(
        id.to_string(),
        PinnedApp {
            rev: rev.to_string(),
            nar_hash: nar_hash.to_string(),
            version: version.to_string(),
        },
    );
    let apps_changed = if let Some(n) = apps.nixpkgs.iter_mut().find(|n| n.attr == id) {
        let changed = n.version != version;
        n.version = version.to_string();
        changed
    } else {
        false
    };
    let name = name_of(&apps, id);
    job.log(&format!(
        "Updating {name} to {}{}",
        if version.is_empty() {
            "the newer version"
        } else {
            version
        },
        ", still pinned"
    ));
    if apps_changed {
        write_apps(&c, Some(&apps.to_json()))?;
    }
    if let Err(e) = write(&c, &pinned) {
        let _ = write_apps(&c, old_apps.as_deref());
        return Err(e);
    }
    if held != held_before {
        let _ = crate::held::write(&c, &held);
    }
    if rebuild(job).await? {
        return Ok(if version.is_empty() {
            format!("{name} is updated and still pinned.")
        } else {
            format!("{name} is updated to version {version} and still pinned.")
        });
    }
    let _ = write_apps(&c, old_apps.as_deref());
    restore(&c, &old_pinned);
    if held != held_before {
        let _ = crate::held::write(&c, &held_before);
    }
    Err(format!(
        "Couldn't update {name}. Nothing was changed. The build log is under Details."
    ))
}

/// After a `.deb` or AppImage update installed through the usual jobs: if
/// it's pinned, its pin entry's version follows it (the app stays pinned).
pub fn mark_version(c: &Config, id: &str, version: &str) {
    let mut pinned = read(c);
    let Some(entry) = pinned.get_mut(id) else {
        return;
    };
    if entry.version == version {
        return;
    }
    entry.version = version.to_string();
    let _ = write(c, &pinned);
}

/// After an app is removed: its pin entry goes too.
pub fn remove_entry(c: &Config, id: &str) {
    let mut pinned = read(c);
    if pinned.remove(id).is_some() {
        let _ = write(c, &pinned);
    }
}
