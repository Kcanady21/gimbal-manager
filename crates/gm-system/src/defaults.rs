// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Default apps' links (gimbal-manager-prompts/M14-default-apps.md):
//! GIO's apps and defaults read into a [`Snapshot`], a person's choices set
//! and reset through GIO (`~/.config/mimeapps.list`, DA2), and
//! `~/.config/mango-mimeapps.list` kept from winning over them.
//!
//! No password: everything here is the person's own file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use gio::prelude::*;
use gm_core::defaults::{App, MimeApps, Snapshot, remove_defaults};

/// The desktop's own list, read before the person's while
/// `XDG_CURRENT_DESKTOP` is `mango`.
pub const DESKTOP_FILE: &str = "mango-mimeapps.list";
pub const PERSON_FILE: &str = "mimeapps.list";

pub fn config_dir() -> PathBuf {
    glib::user_config_dir()
}

fn read_list(p: PathBuf) -> MimeApps {
    std::fs::read_to_string(p)
        .map(|t| MimeApps::parse(&t))
        .unwrap_or_default()
}

/// Gimbal's choices: the first system config folder's list for each type
/// (`/etc/xdg/mimeapps.list` on Gimbal OS), the desktop's own list first.
pub fn system_lists() -> MimeApps {
    let mut out = MimeApps::default();
    for dir in glib::system_config_dirs() {
        for f in [DESKTOP_FILE, PERSON_FILE] {
            let m = read_list(dir.join(f));
            for (t, apps) in m.defaults {
                out.defaults.entry(t).or_insert(apps);
            }
        }
    }
    out
}

/// Everything the page shows, from GIO.
pub fn read() -> Snapshot {
    let infos = gio::AppInfo::all();
    let mut apps: Vec<App> = Vec::new();
    for i in &infos {
        let Some(id) = i.id() else { continue };
        apps.push(App {
            id: id.to_string(),
            name: i.display_name().to_string(),
            shown: i.should_show(),
            types: i.supported_types().iter().map(|t| t.to_string()).collect(),
        });
    }
    let system = system_lists();
    let person = read_list(config_dir().join(PERSON_FILE));
    let desktop = read_list(config_dir().join(DESKTOP_FILE));
    let types: BTreeSet<String> = Snapshot::known_types(&apps, &system, &person, &desktop);
    let mut candidates = BTreeMap::new();
    let mut current = BTreeMap::new();
    let mut descriptions = BTreeMap::new();
    for t in &types {
        let can: Vec<String> = gio::AppInfo::all_for_type(t)
            .iter()
            .filter_map(|a| a.id().map(|i| i.to_string()))
            .collect();
        if !can.is_empty() {
            candidates.insert(t.clone(), can);
        }
        if let Some(d) = gio::AppInfo::default_for_type(t, false).and_then(|a| a.id()) {
            current.insert(t.clone(), d.to_string());
        }
        descriptions.insert(t.clone(), gio::content_type_get_description(t).to_string());
    }
    Snapshot {
        apps: apps.into_iter().map(|a| (a.id.clone(), a)).collect(),
        candidates,
        current,
        system,
        person,
        desktop,
        descriptions,
    }
}

fn find(app: &str) -> Option<gio::AppInfo> {
    gio::AppInfo::all()
        .into_iter()
        .find(|a| a.id().is_some_and(|i| i == app))
}

/// Takes these types out of the desktop's list, where they'd win over the
/// person's choice (DA2).
fn clear_desktop(types: &[String]) -> Result<(), String> {
    let p = config_dir().join(DESKTOP_FILE);
    let Ok(text) = std::fs::read_to_string(&p) else {
        return Ok(());
    };
    let new = remove_defaults(&text, types);
    if new == text {
        return Ok(());
    }
    std::fs::write(&p, new).map_err(|e| format!("Couldn't change {}: {e}", p.display()))
}

/// Makes `app` the person's default for these types.
pub fn set(app: &str, types: &[String]) -> Result<(), String> {
    let info = find(app).ok_or_else(|| "That app isn't installed any more.".to_string())?;
    for t in types {
        info.set_as_default_for_type(t)
            .map_err(|e| format!("Couldn't save the choice: {}", e.message()))?;
    }
    clear_desktop(types)
}

/// Back to Gimbal's choice for these types.
pub fn reset(types: &[String]) -> Result<(), String> {
    for t in types {
        gio::AppInfo::reset_type_associations(t);
    }
    clear_desktop(types)
}
