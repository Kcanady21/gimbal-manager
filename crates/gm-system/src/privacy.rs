// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Privacy (M18), as the person, no password:
//! - Flatpak apps' permissions (`flatpak info --show-permissions`) and the
//!   person's overrides (`flatpak override --user`);
//! - the portal's permission store (session bus) for location and running
//!   in the background;
//! - GNOME's privacy keys through GSettings (GTK reads its recent-files
//!   settings from them);
//! - `recently-used.xbel` emptied;
//! - the Trash cleanup's rules for systemd's user cleanup.
//!
//! The Flatpak and file calls block: run them off the main thread.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gio::prelude::*;
use gm_core::privacy as pv;

fn flatpak(args: &[&str]) -> Result<String, String> {
    let out = Command::new("flatpak")
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run Flatpak: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(gm_core::flatpak::plain_error(&String::from_utf8_lossy(
            &out.stderr,
        )))
    }
}

/// An app's permissions now, with the person's overrides applied.
pub fn permissions(app: &str) -> Result<String, String> {
    flatpak(&["info", "--show-permissions", app])
}

/// One switch, for this person only.
pub fn set_override(app: &str, args: &[&str]) -> Result<(), String> {
    let mut a = vec!["override", "--user"];
    a.extend(args);
    a.push(app);
    flatpak(&a).map(|_| ())
}

/// Back to the app's own permissions (the person's overrides removed).
pub fn reset_overrides(app: &str) -> Result<(), String> {
    flatpak(&["override", "--user", "--reset", app]).map(|_| ())
}

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const STORE_PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";

/// A store table's entry for `id`: app id → its values. Empty when the
/// table or entry doesn't exist yet.
pub async fn store_lookup(
    table: &str,
    id: &str,
) -> std::collections::BTreeMap<String, Vec<String>> {
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
        return Default::default();
    };
    let reply = bus
        .call_future(
            Some(STORE),
            STORE_PATH,
            STORE,
            "Lookup",
            Some(&(table, id).to_variant()),
            Some(glib::VariantTy::new("(a{sas}v)").expect("type")),
            gio::DBusCallFlags::NONE,
            10_000,
        )
        .await;
    match reply {
        Ok(v) => v
            .child_value(0)
            .get::<std::collections::HashMap<String, Vec<String>>>()
            .unwrap_or_default()
            .into_iter()
            .collect(),
        Err(_) => Default::default(),
    }
}

/// Sets an app's entry (`SetPermission`, making the table if needed).
pub async fn store_set(table: &str, id: &str, app: &str, value: &[String]) -> Result<(), String> {
    let bus = gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(|e| e.to_string())?;
    bus.call_future(
        Some(STORE),
        STORE_PATH,
        STORE,
        "SetPermission",
        Some(&(table, true, id, app, value.to_vec()).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        10_000,
    )
    .await
    .map(|_| ())
    .map_err(|e| format!("Couldn't save the permission: {}", e.message()))
}

/// Removes an app's entry; nothing to remove is fine.
pub async fn store_delete(table: &str, id: &str, app: &str) {
    if let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await {
        let _ = bus
            .call_future(
                Some(STORE),
                STORE_PATH,
                STORE,
                "DeletePermission",
                Some(&(table, id, app).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                10_000,
            )
            .await;
    }
}

const PRIVACY: &str = "org.gnome.desktop.privacy";

fn privacy_settings() -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    source.lookup(PRIVACY, true)?;
    Some(gio::Settings::new(PRIVACY))
}

/// GNOME's privacy keys the page uses.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Keys {
    pub remember_recent: bool,
    pub recent_age: i32,
}

impl Default for Keys {
    fn default() -> Keys {
        Keys {
            remember_recent: true,
            recent_age: -1,
        }
    }
}

pub fn read_keys() -> Keys {
    match privacy_settings() {
        Some(s) => Keys {
            remember_recent: s.boolean("remember-recent-files"),
            recent_age: s.int("recent-files-max-age"),
        },
        None => Keys::default(),
    }
}

pub fn write_keys(k: &Keys) -> Result<(), String> {
    let s = privacy_settings().ok_or("GNOME's privacy settings aren't installed.")?;
    let fail = |e: glib::BoolError| format!("Couldn't save the setting: {e}");
    s.set_boolean("remember-recent-files", k.remember_recent)
        .map_err(fail)?;
    s.set_int("recent-files-max-age", k.recent_age)
        .map_err(fail)?;
    gio::Settings::sync();
    Ok(())
}

/// GNOME's Trash keys, kept in step with Gimbal's rules (PR4).
pub fn write_trash_keys(days: Option<u32>) {
    if let Some(s) = privacy_settings() {
        let _ = s.set_boolean("remove-old-trash-files", days.is_some());
        if let Some(d) = days {
            let _ = s.set_uint("old-files-age", d);
        }
        gio::Settings::sync();
    }
}

/// GTK's list of recently used files.
pub fn recent_path() -> PathBuf {
    glib::user_data_dir().join("recently-used.xbel")
}

/// Clear history: GTK's list emptied (it reloads the file).
/// The file stays private to the person (GTK keeps it 0600; seen in the
/// build VM, Dec 7).
pub fn clear_recent(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    crate::keyboard::write_whole(path, pv::EMPTY_XBEL, "the list of recent files")?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("Couldn't keep the list private: {e}"))
}

/// The Trash cleanup's rules file.
pub fn trash_rules_path() -> PathBuf {
    glib::user_config_dir()
        .join("user-tmpfiles.d")
        .join(pv::TRASH_RULES)
}

/// Writes the rules for `days`, or removes them.
pub fn set_trash_cleanup(path: &Path, days: Option<u32>) -> Result<(), String> {
    match days {
        Some(d) => crate::keyboard::write_whole(path, &pv::trash_rules(d), "the Trash cleanup"),
        None => match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Couldn't turn the Trash cleanup off: {e}")),
        },
    }
}

/// Location services are on (geoclue is set up).
pub fn location_on() -> bool {
    Path::new("/etc/geoclue/geoclue.conf").exists()
}
