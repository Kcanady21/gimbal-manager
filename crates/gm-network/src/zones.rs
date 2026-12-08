// SPDX-License-Identifier: GPL-3.0-or-later
//! Home networks for Settings → Firewall
//! (gimbal-manager-prompts/M26-firewall.md, FW5): each saved Wi-Fi and wired
//! connection's `connection.zone`. `gimbal-home` puts the network in
//! firewalld's home zone; empty leaves it in the default zone. As the user,
//! no root (the `networkmanager` group), as M1 and M10. A connection in use
//! is reapplied (no reconnect), so the zone changes at once.

use std::collections::HashMap;

use gio::prelude::*;

use crate::{
    ACTIVE, CONNECTION, DEVICE, NM, NM_PATH, Nested, SETTINGS, SETTINGS_PATH, bus, call,
    connection_settings, get, paths,
};

const WIFI: &str = "802-11-wireless";
const WIRED: &str = "802-3-ethernet";

/// A saved network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// Its settings object.
    pub settings: String,
    pub name: String,
    pub wifi: bool,
    /// `connection.zone` ("" = the default zone).
    pub zone: String,
    /// Connected now.
    pub active: bool,
}

fn setting(n: &Nested, key: &str) -> String {
    n.get("connection")
        .and_then(|m| m.get(key))
        .and_then(|v| v.str().map(str::to_string))
        .unwrap_or_default()
}

/// Settings path → the active connection's devices, for those in use.
async fn active_devices(bus: &gio::DBusConnection) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    let Ok(list) = get(bus, NM_PATH, NM, "ActiveConnections").await else {
        return out;
    };
    for a in paths(&list) {
        let Ok(conn) = get(bus, &a, ACTIVE, "Connection").await else {
            continue;
        };
        let Some(conn) = conn.get::<glib::variant::ObjectPath>() else {
            continue;
        };
        let devices = match get(bus, &a, ACTIVE, "Devices").await {
            Ok(d) => paths(&d),
            Err(_) => Vec::new(),
        };
        out.insert(conn.as_str().to_string(), devices);
    }
    out
}

/// The saved Wi-Fi and wired networks, connected ones first, then by name.
pub async fn places() -> Result<Vec<Place>, String> {
    let bus = bus().await?;
    let active = active_devices(&bus).await;
    let list = call(
        &bus,
        SETTINGS_PATH,
        SETTINGS,
        "ListConnections",
        None,
        "(ao)",
    )
    .await?;
    let mut out = Vec::new();
    for path in paths(&list.child_value(0)) {
        let Ok(n) = connection_settings(&bus, &path).await else {
            continue;
        };
        let kind = setting(&n, "type");
        if kind != WIFI && kind != WIRED {
            continue;
        }
        out.push(Place {
            name: setting(&n, "id"),
            wifi: kind == WIFI,
            zone: setting(&n, "zone"),
            active: active.contains_key(&path),
            settings: path,
        });
    }
    out.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

/// Sets a saved network's zone; a network in use takes it at once.
pub async fn set_zone(settings: &str, zone: &str) -> Result<(), String> {
    let bus = bus().await?;
    let mut n = connection_settings(&bus, settings).await?;
    n.entry("connection".to_string())
        .or_default()
        .insert("zone".to_string(), zone.to_variant());
    // Secrets aren't in GetSettings; NetworkManager keeps the saved ones.
    call(
        &bus,
        settings,
        CONNECTION,
        "Update",
        Some((n,).to_variant()),
        "()",
    )
    .await
    .map_err(|e| format!("Couldn't change the network ({e})."))?;
    if let Some(devices) = active_devices(&bus).await.get(settings) {
        let empty: Nested = HashMap::new();
        for d in devices {
            call(
                &bus,
                d,
                DEVICE,
                "Reapply",
                Some((empty.clone(), 0u64, 0u32).to_variant()),
                "()",
            )
            .await
            .map_err(|e| format!("The network will use this after it reconnects ({e})."))?;
        }
    }
    Ok(())
}
