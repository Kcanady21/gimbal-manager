// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Network's links to NetworkManager
//! (gimbal-manager-prompts/M10-network.md): wired ports, VPNs and the Wi-Fi
//! network in use, a connection's details and IP settings, adding, switching
//! and deleting connections, OpenVPN files through NetworkManager's own
//! import, and a watch while the page is shown (NE8).
//!
//! As the user, no root (NE5, as M1). Keys and passwords go only inside the
//! D-Bus call. Password prompts are answered by Noctalia, which is a
//! NetworkManager secret agent (found in the build VM, step 0).

use std::collections::HashMap;

use gio::prelude::*;
use gm_core::ipconfig::{Details, Ip4, dns_from_u32};
use gm_core::settings::Settings;
use gm_core::vpn::{InUse, Overview, State, Vpn, Wired};

use crate::{
    ACTIVE, CONNECTION, DEVICE, NM, NM_PATH, Nested, SETTINGS, SETTINGS_PATH, bus, call,
    connection_settings, get, object_path, paths, to_variant, value_variant,
};

const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";
const IP6: &str = "org.freedesktop.NetworkManager.IP6Config";
const DEVICE_ETHERNET: u32 = 1;
const DEVICE_WIFI: u32 = 2;

fn s(v: Option<&glib::Variant>) -> String {
    v.and_then(|v| v.str().map(str::to_string))
        .unwrap_or_default()
}

fn setting_str(n: &Nested, setting: &str, key: &str) -> String {
    s(n.get(setting).and_then(|m| m.get(key)))
}

async fn get_or<T: glib::variant::FromVariant>(
    bus: &gio::DBusConnection,
    path: &str,
    iface: &str,
    prop: &str,
) -> Option<T> {
    get(bus, path, iface, prop).await.ok()?.get::<T>()
}

/// Active connections: settings path → (active path, state).
async fn active_map(bus: &gio::DBusConnection) -> HashMap<String, (String, State)> {
    let mut out = HashMap::new();
    let Ok(list) = get(bus, NM_PATH, NM, "ActiveConnections").await else {
        return out;
    };
    for a in paths(&list) {
        let conn: String = get_or::<glib::variant::ObjectPath>(bus, &a, ACTIVE, "Connection")
            .await
            .map(|p| p.as_str().to_string())
            .unwrap_or_default();
        let state = get_or::<u32>(bus, &a, ACTIVE, "State").await.unwrap_or(0);
        out.insert(conn, (a, State::from_nm(state)));
    }
    out
}

/// What the page shows.
pub async fn overview() -> Result<Overview, String> {
    let bus = bus().await?;
    let active = active_map(&bus).await;
    let mut o = Overview::default();
    // Wired ports and the Wi-Fi network in use.
    let devices = call(&bus, NM_PATH, NM, "GetDevices", None, "(ao)").await?;
    for dev in paths(&devices.child_value(0)) {
        let kind = get_or::<u32>(&bus, &dev, DEVICE, "DeviceType")
            .await
            .unwrap_or(0);
        if kind != DEVICE_ETHERNET && kind != DEVICE_WIFI {
            continue;
        }
        let ac = get_or::<glib::variant::ObjectPath>(&bus, &dev, DEVICE, "ActiveConnection")
            .await
            .map(|p| p.as_str().to_string())
            .filter(|p| p != "/");
        let (name, settings, state) = match &ac {
            Some(a) => (
                get_or::<String>(&bus, a, ACTIVE, "Id")
                    .await
                    .unwrap_or_default(),
                get_or::<glib::variant::ObjectPath>(&bus, a, ACTIVE, "Connection")
                    .await
                    .map(|p| p.as_str().to_string())
                    .unwrap_or_default(),
                State::from_nm(get_or::<u32>(&bus, a, ACTIVE, "State").await.unwrap_or(0)),
            ),
            None => (String::new(), String::new(), State::Off),
        };
        if kind == DEVICE_ETHERNET {
            o.wired.push(Wired {
                device: dev.clone(),
                interface: get_or::<String>(&bus, &dev, DEVICE, "Interface")
                    .await
                    .unwrap_or_default(),
                carrier: get_or::<bool>(&bus, &dev, WIRED, "Carrier")
                    .await
                    .unwrap_or(false),
                connection: name,
                settings,
                state,
            });
        } else if state == State::On && o.wifi.is_none() {
            o.wifi = Some(InUse {
                name,
                device: dev.clone(),
                settings,
            });
        }
    }
    // VPNs (WireGuard and the plugins' kinds).
    let list = call(
        &bus,
        SETTINGS_PATH,
        SETTINGS,
        "ListConnections",
        None,
        "(ao)",
    )
    .await?;
    for path in paths(&list.child_value(0)) {
        let Ok(n) = connection_settings(&bus, &path).await else {
            continue;
        };
        let conn_type = setting_str(&n, "connection", "type");
        let service = setting_str(&n, "vpn", "service-type");
        if gm_core::vpn::Kind::of(&conn_type, &service).is_none() {
            continue;
        }
        let (act, state) = active.get(&path).cloned().unwrap_or_default();
        o.vpns.push(Vpn {
            uuid: setting_str(&n, "connection", "uuid"),
            name: setting_str(&n, "connection", "id"),
            conn_type,
            service,
            active: (!act.is_empty()).then_some(act),
            state,
            only_own_networks: n
                .get("ipv4")
                .and_then(|m| m.get("never-default"))
                .and_then(|v| v.get::<bool>())
                .unwrap_or(false),
            path,
        });
    }
    o.vpns.sort_by_key(|v| v.name.to_lowercase());
    Ok(o)
}

fn address_data(v: Option<glib::Variant>) -> Vec<String> {
    let Some(v) = v else { return Vec::new() };
    (0..v.n_children())
        .filter_map(|i| {
            let d = glib::VariantDict::new(Some(&v.child_value(i)));
            let a = d.lookup::<String>("address").ok().flatten()?;
            let p = d.lookup::<u32>("prefix").ok().flatten().unwrap_or(0);
            Some(format!("{a}/{p}"))
        })
        .collect()
}

/// A device's details (wired, Wi-Fi), or an active VPN's (`active`).
pub async fn details(device: Option<&str>, active: Option<&str>) -> Result<Details, String> {
    let bus = bus().await?;
    let mut d = Details::default();
    let ip_owner = |p: &str| p.to_string();
    let (owner, owner_iface) = match (device, active) {
        (Some(dev), _) => (ip_owner(dev), DEVICE),
        (None, Some(a)) => (ip_owner(a), ACTIVE),
        _ => return Ok(d),
    };
    if let Some(dev) = device {
        d.interface = get_or::<String>(&bus, dev, DEVICE, "Interface")
            .await
            .unwrap_or_default();
        d.hardware = get_or::<String>(&bus, dev, DEVICE, "HwAddress")
            .await
            .unwrap_or_default();
        d.speed = get_or::<u32>(&bus, dev, WIRED, "Speed").await.unwrap_or(0);
    }
    let ip4 = get_or::<glib::variant::ObjectPath>(&bus, &owner, owner_iface, "Ip4Config")
        .await
        .map(|p| p.as_str().to_string())
        .filter(|p| p != "/");
    if let Some(c) = ip4 {
        d.ip4 = address_data(get(&bus, &c, IP4, "AddressData").await.ok());
        d.router = get_or::<String>(&bus, &c, IP4, "Gateway")
            .await
            .unwrap_or_default();
        if let Ok(ns) = get(&bus, &c, IP4, "NameserverData").await {
            for i in 0..ns.n_children() {
                let n = glib::VariantDict::new(Some(&ns.child_value(i)));
                if let Ok(Some(a)) = n.lookup::<String>("address") {
                    d.dns.push(a);
                }
            }
        }
    }
    let ip6 = get_or::<glib::variant::ObjectPath>(&bus, &owner, owner_iface, "Ip6Config")
        .await
        .map(|p| p.as_str().to_string())
        .filter(|p| p != "/");
    if let Some(c) = ip6 {
        d.ip6 = address_data(get(&bus, &c, IP6, "AddressData").await.ok())
            .into_iter()
            .filter(|a| !a.starts_with("fe80"))
            .collect();
    }
    Ok(d)
}

/// A connection's IPv4 settings.
pub async fn ip4(settings: &str) -> Result<Ip4, String> {
    let bus = bus().await?;
    let n = connection_settings(&bus, settings).await?;
    let ip = n.get("ipv4").cloned().unwrap_or_default();
    let manual = s(ip.get("method")) == "manual";
    let address = address_data(ip.get("address-data").cloned())
        .into_iter()
        .next()
        .unwrap_or_default();
    let dns = ip
        .get("dns")
        .and_then(|v| v.get::<Vec<u32>>())
        .unwrap_or_default()
        .into_iter()
        .map(|u| dns_from_u32(u).to_string())
        .collect();
    Ok(Ip4 {
        manual,
        address,
        router: s(ip.get("gateway")),
        dns,
    })
}

/// Changes a connection's settings in `setting` (the stored secrets stay:
/// NetworkManager keeps them when an update has none, M1), then brings it
/// up again if it's on, so the change applies.
async fn update(
    settings: &str,
    setting: &str,
    props: Vec<(String, glib::Variant)>,
    drop: &[&str],
) -> Result<(), String> {
    let bus = bus().await?;
    let mut n = connection_settings(&bus, settings).await?;
    let section = n.entry(setting.to_string()).or_default();
    for k in drop {
        section.remove(*k);
    }
    for (k, v) in props {
        section.insert(k, v);
    }
    call(
        &bus,
        settings,
        CONNECTION,
        "Update",
        Some((n,).to_variant()),
        "()",
    )
    .await?;
    if let Some((_, state)) = active_map(&bus).await.get(settings).cloned()
        && state == State::On
    {
        let _ = activate(settings).await;
    }
    Ok(())
}

pub async fn set_ip4(settings: &str, ip: &Ip4) -> Result<(), String> {
    ip.check()?;
    let props = ip
        .properties()
        .iter()
        .map(|(k, v)| (k.clone(), value_variant(v)))
        .collect();
    // The old address list would win over address-data; the router goes
    // unless manual sets one (NetworkManager refuses one with no address).
    update(settings, "ipv4", props, &["addresses", "routes", "gateway"])
        .await
        .map_err(|e| format!("Couldn't change the address settings ({e})."))
}

/// "Use this VPN for all traffic" off = `never-default` (NE1).
pub async fn set_only_own_networks(settings: &str, on: bool) -> Result<(), String> {
    update(
        settings,
        "ipv4",
        vec![("never-default".into(), on.to_variant())],
        &[],
    )
    .await?;
    update(
        settings,
        "ipv6",
        vec![("never-default".into(), on.to_variant())],
        &[],
    )
    .await
}

/// Adds a connection (a VPN); returns its settings object.
pub async fn add(settings: &Settings) -> Result<String, String> {
    let bus = bus().await?;
    let reply = call(
        &bus,
        SETTINGS_PATH,
        SETTINGS,
        "AddConnection",
        // `(a{sa{sv}})`: the settings themselves, not a variant of them.
        Some(glib::Variant::tuple_from_iter([to_variant(settings)])),
        "(o)",
    )
    .await?;
    Ok(reply.child_value(0).str().unwrap_or("/").to_string())
}

/// Turns a connection on (VPNs pick the default device themselves).
pub async fn activate(settings: &str) -> Result<String, String> {
    let bus = bus().await?;
    let args = glib::Variant::tuple_from_iter([
        object_path(settings)?,
        object_path("/")?,
        object_path("/")?,
    ]);
    let reply = call(&bus, NM_PATH, NM, "ActivateConnection", Some(args), "(o)").await?;
    Ok(reply.child_value(0).str().unwrap_or("/").to_string())
}

pub async fn deactivate(active: &str) -> Result<(), String> {
    let bus = bus().await?;
    call(
        &bus,
        NM_PATH,
        NM,
        "DeactivateConnection",
        Some(glib::Variant::tuple_from_iter([object_path(active)?])),
        "()",
    )
    .await
    .map(|_| ())
}

pub async fn delete(settings: &str) -> Result<(), String> {
    let bus = bus().await?;
    call(&bus, settings, CONNECTION, "Delete", None, "()")
        .await
        .map(|_| ())
}

/// An OpenVPN file through NetworkManager's own import (its plugin reads
/// the file and the certificates beside it), as `nmcli` does it. Returns
/// the new VPN's name.
pub fn import_openvpn(file: &std::path::Path) -> Result<String, String> {
    let out = std::process::Command::new("nmcli")
        .args(["connection", "import", "type", "openvpn", "file"])
        .arg(file)
        .output()
        .map_err(|e| format!("Couldn't run nmcli: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    if out.status.success() {
        // "Connection 'name' (uuid) successfully added."
        let name = text.split('\'').nth(1).unwrap_or("the VPN").to_string();
        Ok(name)
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let first = err
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        Err(format!(
            "NetworkManager couldn't import this OpenVPN file: {}",
            first.trim_start_matches("Error: ")
        ))
    }
}

/// Follows NetworkManager while it lives: `f` means "read again".
pub struct Watch {
    _signals: Vec<gio::SignalSubscription>,
}

pub async fn watch(f: impl Fn() + Clone + 'static) -> Option<Watch> {
    let bus = bus().await.ok()?;
    let mut signals = Vec::new();
    for (iface, member) in [
        ("org.freedesktop.DBus.Properties", "PropertiesChanged"),
        (ACTIVE, "StateChanged"),
        (SETTINGS, "NewConnection"),
        (SETTINGS, "ConnectionRemoved"),
    ] {
        let f = f.clone();
        signals.push(bus.subscribe_to_signal(
            Some(NM),
            Some(iface),
            Some(member),
            None,
            None,
            gio::DBusSignalFlags::NONE,
            move |_| f(),
        ));
    }
    Some(Watch { _signals: signals })
}
