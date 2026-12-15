// SPDX-License-Identifier: GPL-3.0-or-later
//! "Most up to date" or "Stable" (gimbal-manager-prompts/M41-most-up-to-
//! date-or-stable.md): `SetChannels`, and holding back a most-up-to-date
//! app that doesn't build (decision 5, D19's hold-back per app and per
//! computer). The rules are gm-core's `versions`; this writes
//! `apps-held.json` beside `apps.json`, which only gimbald writes and
//! gimbal-nix's apps.nix reads.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gm_core::apps::{Apps, Channel};
use gm_core::nixindex::Index;
use gm_core::packages::PackageList;
use gm_core::versions::{self as v, Held, HeldApp};

use crate::Config;
use crate::service::{Job, read_apps, rebuild, write_apps};

pub fn path(c: &Config) -> PathBuf {
    c.config_dir.join(v::HELD_FILE)
}

pub fn read(c: &Config) -> Held {
    v::parse_held(std::fs::read_to_string(path(c)).ok().as_deref())
}

/// Writes the held apps (none: no file), whole.
pub fn write(c: &Config, held: &Held) -> Result<(), String> {
    write_in(&c.config_dir, held)
}

/// The same, into another copy of the configuration (the prepare's).
pub fn write_in(dir: &std::path::Path, held: &Held) -> Result<(), String> {
    let file = dir.join(v::HELD_FILE);
    if held.is_empty() {
        return match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove {}: {e}", v::HELD_FILE)),
        };
    }
    let tmp = dir.join(format!(".{}.tmp", v::HELD_FILE));
    std::fs::write(&tmp, v::held_json(held))
        .map_err(|e| format!("couldn't write {}: {e}", v::HELD_FILE))?;
    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
    std::fs::rename(&tmp, &file).map_err(|e| format!("couldn't write {}: {e}", v::HELD_FILE))
}

fn index(c: &Config) -> Index {
    Index::parse(std::fs::read_to_string(&c.nix_index).ok().as_deref())
}

fn packages(c: &Config) -> PackageList {
    PackageList::parse(std::fs::read_to_string(&c.nix_packages).ok().as_deref())
}

/// The name an app has in `apps.json`.
fn name_of(apps: &Apps, id: &str) -> String {
    apps.nix(id)
        .map(|n| n.name.clone())
        .or_else(|| apps.recipe(id).map(|r| r.name.clone()))
        .unwrap_or_else(|| id.to_string())
}

/// "Discord, OpenCode and OrcaSlicer".
fn names(apps: &Apps, ids: &[String]) -> String {
    let list: Vec<String> = ids.iter().map(|id| name_of(apps, id)).collect();
    gm_core::auto_update::and_list(&list)
}

/// The held line for each app, for the job's message.
pub fn notices(held: &Held, apps: &Apps) -> String {
    held.iter()
        .map(|(id, h)| format!("{}.", v::held_notice(&name_of(apps, id), h)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// M45: pinned apps are never held (a pin beats a hold).
pub fn still_held(c: &Config, held: &Held, apps: &Apps) -> Held {
    let pinned = crate::pinned::read(c);
    let mut out = v::still_held(held, apps);
    out.retain(|id, _| !pinned.contains_key(id));
    out
}

/// `SetChannels` (B3, decision 6): each app's track in `apps.json`. Only
/// installed NixOS apps and recipes that offer the choice. With `apply`
/// the system is rebuilt (undone when it fails); without, the next Gimbal
/// OS update installs them.
pub async fn set_channels(
    job: &mut Job,
    wanted: Vec<(String, Channel)>,
    apply: bool,
) -> Result<String, String> {
    let c = job.config().clone();
    if wanted.is_empty() {
        return Err("No apps were named.".into());
    }
    let (index, packages) = (index(&c), packages(&c));
    let old_text = read_apps(&c)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    let mut changed: Vec<String> = Vec::new();
    for (id, channel) in &wanted {
        let recipe = list.nix(id).is_none() && list.recipe(id).is_some();
        if list.nix(id).is_none() && !recipe {
            return Err(format!("“{id}” isn't installed."));
        }
        let Some(versions) = v::versions_for(id, recipe, &index, &packages) else {
            return Err(format!("{} has no choice of version.", name_of(&list, id)));
        };
        if list.channel_of(id) == Some(*channel)
            && (list.nix(id).is_some_and(|n| n.channel.is_some())
                || list.recipe(id).is_some_and(|r| r.channel.is_some()))
        {
            continue;
        }
        list.set_channel(id, *channel);
        if let Some(n) = list.nixpkgs.iter_mut().find(|n| &n.attr == id) {
            n.version = versions.of(*channel).to_string();
        }
        job.log(&format!(
            "{}: {}",
            name_of(&list, id),
            v::track_label(*channel, versions.of(*channel))
        ));
        changed.push(id.clone());
    }
    if changed.is_empty() {
        return Ok("Nothing to change: the apps already have those versions.".into());
    }
    let words = names(&list, &changed);
    let to = wanted[0].1;
    let all_same = wanted.iter().all(|(_, c)| *c == to);
    write_apps(&c, Some(&list.to_json()))?;
    if !apply {
        return Ok(if all_same && to == Channel::Latest {
            format!("{words} will be most up to date after the next Gimbal OS update.")
        } else {
            format!("{words} change versions with the next Gimbal OS update.")
        });
    }
    // A switch to stable needs no hold any more.
    let held_before = read(&c);
    let held_now = still_held(&c, &held_before, &list);
    write(&c, &held_now)?;
    if rebuild(job).await? {
        return Ok(if all_same {
            format!(
                "{words} now {} {}.",
                if changed.len() == 1 { "is" } else { "are" },
                match to {
                    Channel::Latest => "most up to date",
                    Channel::Stable => "stable",
                }
            )
        } else {
            format!("{words} changed versions.")
        });
    }
    write_apps(&c, old_text.as_deref())?;
    write(&c, &held_before)?;
    Err(format!(
        "Couldn't switch {words}. Nothing was changed. The build log is under Details."
    ))
}

/// Where the holds start for a build of the next system (decision 5):
/// the apps already held stay held when the rolling revision didn't move;
/// when it did, each one is tried once without its hold.
pub fn starting_holds(
    held: &Held,
    apps: &Apps,
    rolling_moved: bool,
    pinned: &std::collections::BTreeSet<String>,
) -> Held {
    let mut out = if rolling_moved {
        Held::new()
    } else {
        v::still_held(held, apps)
    };
    out.retain(|id, _| !pinned.contains(id));
    out
}

/// After a failed build: the most-up-to-date apps it blames that aren't
/// held yet, each held at the version it had (its earlier hold, or the
/// installed system's rolling revision). `None` when the failure isn't a
/// most-up-to-date app's: it stays a failure.
pub fn hold_culprits(
    c: &Config,
    log: &str,
    apps: &Apps,
    holds: &Held,
    earlier: &Held,
    installed_rolling: Option<&(String, String)>,
) -> Option<Held> {
    let index = index(c);
    let packages = packages(c);
    let pinned = crate::pinned::read(c);
    let candidates: Vec<(String, String)> = v::latest_candidates(apps, &index)
        .into_iter()
        .filter(|(id, _)| !holds.contains_key(id) && !pinned.contains_key(id))
        .collect();
    let blamed = v::culprits(log, &candidates);
    if blamed.is_empty() {
        return None;
    }
    let mut out = holds.clone();
    for id in &blamed {
        let pname = candidates
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        let entry = match earlier.get(id) {
            Some(h) => HeldApp {
                why: v::why_line(log, &pname),
                ..h.clone()
            },
            None => {
                let (rev, nar_hash) = installed_rolling?.clone();
                let recipe = apps.nix(id).is_none();
                // The installed system's index gives the version the
                // rolling revision it was built from has.
                let version = v::versions_for(id, recipe, &index, &packages)
                    .map(|x| x.latest)
                    .unwrap_or_default();
                HeldApp {
                    rev,
                    nar_hash,
                    why: v::why_line(log, &pname),
                    name: name_of(apps, id),
                    version,
                }
            }
        };
        out.insert(id.clone(), entry);
    }
    Some(out)
}
