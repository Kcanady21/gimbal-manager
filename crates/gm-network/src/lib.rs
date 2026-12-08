// SPDX-License-Identifier: GPL-3.0-or-later
//! NetworkManager over D-Bus (system bus, through GIO), for the Wi-Fi page.
//!
//! No root and no password: Kyle's user is in the `networkmanager` group, and
//! NetworkManager's polkit rules let that group scan, connect and change
//! system connections (scope G5). Passwords travel only inside the D-Bus
//! calls and stay in NetworkManager's root-only profiles (G6).
//!
//! D-Bus API: NetworkManager 1.58's introspection
//! (`org.freedesktop.NetworkManager{,.Device,.Device.Wireless,.AccessPoint,
//! .Connection.Active,.Settings,.Settings.Connection}`). Adapted from Gimbal
//! Installer's `gi-ui/src/wifi.rs` (same author, same licence).
//!
//! `Source::Fake` stands in for NetworkManager in the UI tests and the
//! example (see `fake`).
#![forbid(unsafe_code)]

pub mod fake;
pub mod net;
pub mod zones;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gio::prelude::*;
use gm_core::failure::{self, Failure, Kind};
use gm_core::settings::{self, Join, Settings, Value};
use gm_core::wifi::{self, AccessPoint, Lists, Saved, Security};

pub(crate) const NM: &str = "org.freedesktop.NetworkManager";
pub(crate) const NM_PATH: &str = "/org/freedesktop/NetworkManager";
pub(crate) const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
pub(crate) const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
pub(crate) const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
pub(crate) const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
pub(crate) const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// NM_DEVICE_TYPE_WIFI.
const DEVICE_TYPE_WIFI: u32 = 2;
/// NM_DEVICE_STATE_PREPARE and _FAILED.
const DEVICE_PREPARE: u32 = 40;
const DEVICE_FAILED: u32 = 120;
/// NM_ACTIVE_CONNECTION_STATE_*.
const ACTIVATED: u32 = 2;
const DEACTIVATING: u32 = 3;
const DEACTIVATED: u32 = 4;
/// How long a join may take. NetworkManager's own DHCP timeout is 45 s and
/// an 802.1X login can take a while on a busy campus.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    NetworkManager,
    /// A text file that stands for NetworkManager (`fake`).
    Fake(PathBuf),
}

/// What the Wi-Fi page shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    /// Wi-Fi is switched on (NetworkManager's WirelessEnabled).
    pub enabled: bool,
    /// No Wi-Fi card at all.
    pub no_device: bool,
    pub lists: Lists,
}

/// What to connect to.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A new connection. `ap_path` is the access point to use, or `None` for
    /// a hidden network.
    New {
        ssid: Vec<u8>,
        ap_path: Option<String>,
        join: Join,
    },
    /// A saved connection, with its own settings and secrets.
    Saved(Saved),
}

impl Target {
    pub fn name(&self) -> String {
        match self {
            Target::New { ssid, .. } => {
                wifi::ssid_name(ssid).unwrap_or_else(|| String::from_utf8_lossy(ssid).into())
            }
            Target::Saved(s) => s.name(),
        }
    }

    fn kind(&self) -> Kind {
        let security = match self {
            Target::New { join, .. } => match join {
                Join::Open | Join::Owe => Security::Open,
                Join::Personal { security, .. } => *security,
                Join::Enterprise(_) => Security::Enterprise,
            },
            Target::Saved(s) => s.security,
        };
        match security {
            Security::Enterprise => Kind::Enterprise,
            Security::Psk | Security::Sae | Security::Wep => Kind::Personal,
            Security::Open | Security::Owe => Kind::Open,
        }
    }

    fn hidden(&self) -> bool {
        matches!(self, Target::New { ap_path: None, .. })
    }
}

fn msg(e: glib::Error) -> String {
    e.message().to_string()
}

pub(crate) async fn bus() -> Result<gio::DBusConnection, String> {
    gio::bus_get_future(gio::BusType::System).await.map_err(msg)
}

pub(crate) async fn call(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    args: Option<glib::Variant>,
    reply: &str,
) -> Result<glib::Variant, String> {
    let reply = glib::VariantTy::new(reply).map_err(|e| e.to_string())?;
    bus.call_future(
        Some(NM),
        path,
        interface,
        method,
        args.as_ref(),
        Some(reply),
        gio::DBusCallFlags::NONE,
        30_000,
    )
    .await
    .map_err(msg)
}

pub(crate) async fn get(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    property: &str,
) -> Result<glib::Variant, String> {
    let reply = call(
        bus,
        path,
        PROPERTIES,
        "Get",
        Some((interface, property).to_variant()),
        "(v)",
    )
    .await?;
    reply
        .child_value(0)
        .as_variant()
        .ok_or_else(|| "NetworkManager sent an unexpected reply".to_string())
}

pub(crate) fn paths(v: &glib::Variant) -> Vec<String> {
    v.iter()
        .filter_map(|c| c.str().map(str::to_owned))
        .collect()
}

pub(crate) fn object_path(path: &str) -> Result<glib::Variant, String> {
    glib::variant::ObjectPath::try_from(path.to_string())
        .map(|p| p.to_variant())
        .map_err(|_| format!("not a D-Bus object path: {path}"))
}

async fn wifi_device(bus: &gio::DBusConnection) -> Result<Option<String>, String> {
    let devices = call(bus, NM_PATH, NM, "GetDevices", None, "(ao)").await?;
    for dev in paths(&devices.child_value(0)) {
        if get(bus, &dev, DEVICE, "DeviceType").await?.get::<u32>() == Some(DEVICE_TYPE_WIFI) {
            return Ok(Some(dev));
        }
    }
    Ok(None)
}

async fn access_point(bus: &gio::DBusConnection, path: &str) -> Result<AccessPoint, String> {
    let all = call(
        bus,
        path,
        PROPERTIES,
        "GetAll",
        Some((AP,).to_variant()),
        "(a{sv})",
    )
    .await?;
    let dict = glib::VariantDict::new(Some(&all.child_value(0)));
    let u = |key: &str| dict.lookup::<u32>(key).ok().flatten().unwrap_or(0);
    Ok(AccessPoint {
        path: path.to_string(),
        ssid: dict
            .lookup::<Vec<u8>>("Ssid")
            .ok()
            .flatten()
            .unwrap_or_default(),
        strength: dict.lookup::<u8>("Strength").ok().flatten().unwrap_or(0),
        flags: u("Flags"),
        wpa_flags: u("WpaFlags"),
        rsn_flags: u("RsnFlags"),
    })
}

/// A connection's settings as nested maps (secrets are never included by
/// GetSettings).
pub(crate) type Nested = HashMap<String, HashMap<String, glib::Variant>>;

pub(crate) async fn connection_settings(
    bus: &gio::DBusConnection,
    path: &str,
) -> Result<Nested, String> {
    let reply = call(bus, path, CONNECTION, "GetSettings", None, "(a{sa{sv}})").await?;
    reply
        .child_value(0)
        .get::<Nested>()
        .ok_or_else(|| "NetworkManager sent unreadable settings".to_string())
}

/// Saved Wi-Fi connections.
async fn saved(bus: &gio::DBusConnection) -> Result<Vec<Saved>, String> {
    let list = call(
        bus,
        SETTINGS_PATH,
        SETTINGS,
        "ListConnections",
        None,
        "(ao)",
    )
    .await?;
    let mut out = Vec::new();
    for path in paths(&list.child_value(0)) {
        // A connection can vanish between the list and the read.
        let Ok(s) = connection_settings(bus, &path).await else {
            continue;
        };
        let text = |setting: &str, key: &str| {
            s.get(setting)
                .and_then(|m| m.get(key))
                .and_then(|v| v.str().map(str::to_owned))
        };
        if text("connection", "type").as_deref() != Some("802-11-wireless") {
            continue;
        }
        let ssid = s
            .get("802-11-wireless")
            .and_then(|m| m.get("ssid"))
            .and_then(|v| v.get::<Vec<u8>>())
            .unwrap_or_default();
        let autoconnect = s
            .get("connection")
            .and_then(|m| m.get("autoconnect"))
            .and_then(|v| v.get::<bool>())
            .unwrap_or(true);
        out.push(Saved {
            path,
            id: text("connection", "id").unwrap_or_default(),
            ssid,
            security: Security::from_key_mgmt(
                text("802-11-wireless-security", "key-mgmt").as_deref(),
            ),
            autoconnect,
        });
    }
    Ok(out)
}

/// What the page shows. With `rescan`, asks the card to look again first and
/// waits a few seconds for the results.
pub async fn state(source: &Source, rescan: bool) -> Result<State, String> {
    let Source::NetworkManager = source else {
        let Source::Fake(path) = source else {
            unreachable!()
        };
        return Ok(fake::state(path));
    };
    let bus = bus().await?;
    let enabled = get(&bus, NM_PATH, NM, "WirelessEnabled")
        .await?
        .get::<bool>()
        .unwrap_or(false);
    let saved = saved(&bus).await.unwrap_or_default();
    let Some(dev) = wifi_device(&bus).await? else {
        return Ok(State {
            enabled,
            no_device: true,
            lists: wifi::lists(&[], None, &saved),
        });
    };
    if !enabled {
        return Ok(State {
            enabled,
            no_device: false,
            lists: wifi::lists(&[], None, &saved),
        });
    }
    if rescan {
        // Refused when the card scanned a moment ago; its list is fresh then.
        let _ = call(
            &bus,
            &dev,
            WIRELESS,
            "RequestScan",
            Some((HashMap::<String, glib::Variant>::new(),).to_variant()),
            "()",
        )
        .await;
        glib::timeout_future(Duration::from_secs(4)).await;
    }
    let mut aps = Vec::new();
    for ap in paths(&get(&bus, &dev, WIRELESS, "AccessPoints").await?) {
        // An access point can vanish between the list and the read.
        if let Ok(ap) = access_point(&bus, &ap).await {
            aps.push(ap);
        }
    }
    let active = get(&bus, &dev, WIRELESS, "ActiveAccessPoint")
        .await
        .ok()
        .and_then(|v| v.str().map(str::to_owned))
        .filter(|p| p != "/");
    Ok(State {
        enabled,
        no_device: false,
        lists: wifi::lists(&aps, active.as_deref(), &saved),
    })
}

/// Switches Wi-Fi on or off.
pub async fn set_enabled(source: &Source, on: bool) -> Result<(), String> {
    match source {
        Source::Fake(path) => fake::set_enabled(path, on),
        Source::NetworkManager => {
            let bus = bus().await?;
            call(
                &bus,
                NM_PATH,
                PROPERTIES,
                "Set",
                Some((NM, "WirelessEnabled", on.to_variant()).to_variant()),
                "()",
            )
            .await
            .map(|_| ())
        }
    }
}

pub(crate) fn to_variant(settings: &Settings) -> glib::Variant {
    let nested: Nested = settings
        .iter()
        .map(|(setting, props)| {
            let props = props
                .iter()
                .map(|(key, value)| (key.clone(), value_variant(value)))
                .collect();
            (setting.clone(), props)
        })
        .collect();
    nested.to_variant()
}

/// One property value as NetworkManager's D-Bus type.
pub(crate) fn value_variant(value: &Value) -> glib::Variant {
    match value {
        Value::Str(s) => s.to_variant(),
        Value::Bool(b) => b.to_variant(),
        Value::Bytes(b) => b.to_variant(),
        Value::StrList(l) => l.to_variant(),
        Value::U32(n) => n.to_variant(),
        Value::U32List(l) => l.to_variant(),
        Value::StrMap(m) => m
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<HashMap<String, String>>()
            .to_variant(),
        Value::Dicts(list) => {
            let dicts: Vec<HashMap<String, glib::Variant>> = list
                .iter()
                .map(|d| {
                    d.iter()
                        .map(|(k, v)| (k.clone(), value_variant(v)))
                        .collect()
                })
                .collect();
            dicts.to_variant()
        }
    }
}

/// Joins `target`. A new connection that fails is deleted, so the next try
/// with another password starts clean; a saved one is kept. The error is a
/// message for the page.
pub async fn connect(source: &Source, target: &Target) -> Result<(), String> {
    let name = target.name();
    if let Source::Fake(path) = source {
        glib::timeout_future(Duration::from_millis(50)).await;
        return fake::connect(path, target)
            .map_err(|f| failure::message(f, &name, target.hidden()));
    }
    let bus = bus().await?;
    let other = || failure::message(Failure::Other, &name, target.hidden());
    let Some(dev) = wifi_device(&bus).await? else {
        return Err(other());
    };
    // Every device state change of this attempt, with its reason. Polling
    // can miss the short FAILED state that carries the real reason.
    let transitions: Rc<RefCell<Vec<(u32, u32)>>> = Rc::default();
    let seen = transitions.clone();
    let _subscription = bus.subscribe_to_signal(
        Some(NM),
        Some(DEVICE),
        Some("StateChanged"),
        Some(&dev),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some((new, _old, reason)) = signal.parameters.get::<(u32, u32, u32)>() {
                if debug() {
                    eprintln!("gm-network: device state {new} reason {reason}");
                }
                seen.borrow_mut().push((new, reason));
            }
        },
    );
    let (created, active) = match target {
        Target::New {
            ssid,
            ap_path,
            join,
        } => {
            let settings = settings::new_connection(ssid, join, ap_path.is_none());
            let args = glib::Variant::tuple_from_iter([
                to_variant(&settings),
                object_path(&dev)?,
                object_path(ap_path.as_deref().unwrap_or("/"))?,
            ]);
            let reply = call(
                &bus,
                NM_PATH,
                NM,
                "AddAndActivateConnection",
                Some(args),
                "(oo)",
            )
            .await
            .map_err(|e| format!("{} ({e})", other()))?;
            (
                reply.child_value(0).str().map(str::to_owned),
                reply.child_value(1).str().unwrap_or("/").to_string(),
            )
        }
        Target::Saved(saved) => {
            let args = glib::Variant::tuple_from_iter([
                object_path(&saved.path)?,
                object_path(&dev)?,
                object_path("/")?,
            ]);
            let reply = call(&bus, NM_PATH, NM, "ActivateConnection", Some(args), "(o)")
                .await
                .map_err(|e| format!("{} ({e})", other()))?;
            (None, reply.child_value(0).str().unwrap_or("/").to_string())
        }
    };
    let outcome = watch(&bus, &active, target, &transitions).await;
    if outcome.is_err()
        && let Some(created) = created.filter(|p| p != "/")
    {
        let _ = call(&bus, &created, CONNECTION, "Delete", None, "()").await;
    }
    outcome
}

fn fail(target: &Target, furthest: u32, reason: u32, timed_out: bool) -> Result<(), String> {
    let f = failure::classify(target.kind(), furthest, reason, timed_out);
    Err(failure::message(f, &target.name(), target.hidden()))
}

fn debug() -> bool {
    std::env::var_os("GM_NETWORK_DEBUG").is_some()
}

/// The furthest device state this attempt reached and the reason it failed,
/// from the device's state changes. Only changes from this attempt's PREPARE
/// on count: switching away from the current network first passes through
/// higher states (deactivating) that say nothing about this one.
pub fn summarize(transitions: &[(u32, u32)]) -> (u32, u32) {
    let ours = transitions
        .iter()
        .position(|(state, _)| *state == DEVICE_PREPARE)
        .map_or(&[][..], |i| &transitions[i..]);
    let furthest = ours
        .iter()
        .map(|(state, _)| *state)
        .filter(|state| *state != DEVICE_FAILED)
        .max()
        .unwrap_or(0);
    let reason = ours
        .iter()
        .rev()
        .find(|(state, _)| *state == DEVICE_FAILED)
        .or_else(|| ours.iter().rev().find(|(_, reason)| *reason != 0))
        .map_or(0, |(_, reason)| *reason);
    (furthest, reason)
}

/// Follows an activation until it is up, fails or times out.
async fn watch(
    bus: &gio::DBusConnection,
    active: &str,
    target: &Target,
    transitions: &Rc<RefCell<Vec<(u32, u32)>>>,
) -> Result<(), String> {
    let start = Instant::now();
    loop {
        glib::timeout_future(Duration::from_millis(500)).await;
        let state = get(bus, active, ACTIVE, "State")
            .await
            .map(|v| v.get::<u32>());
        if debug() {
            eprintln!("gm-network: active connection {state:?}");
        }
        match state {
            Ok(Some(ACTIVATED)) => return Ok(()),
            Ok(Some(DEACTIVATING | DEACTIVATED)) | Err(_) => {
                // Let the device's FAILED change arrive.
                glib::timeout_future(Duration::from_millis(500)).await;
                let (furthest, reason) = summarize(&transitions.borrow());
                return fail(target, furthest, reason, false);
            }
            _ if start.elapsed() > CONNECT_TIMEOUT => {
                let _ = call(
                    bus,
                    NM_PATH,
                    NM,
                    "DeactivateConnection",
                    Some(glib::Variant::tuple_from_iter([object_path(active)?])),
                    "()",
                )
                .await;
                let (furthest, reason) = summarize(&transitions.borrow());
                return fail(target, furthest, reason, true);
            }
            _ => {}
        }
    }
}

/// Forgets a saved network: deletes its NetworkManager connection, and any
/// other saved connection for the same network name, so it really is gone
/// (NetworkManager allows several; the page shows one row).
pub async fn forget(source: &Source, saved: &Saved) -> Result<(), String> {
    match source {
        Source::Fake(path) => fake::forget(path, saved),
        Source::NetworkManager => {
            let bus = bus().await?;
            let mut paths = vec![saved.path.clone()];
            for other in self::saved(&bus).await.unwrap_or_default() {
                if other.ssid == saved.ssid && !paths.contains(&other.path) {
                    paths.push(other.path);
                }
            }
            for path in paths {
                call(&bus, &path, CONNECTION, "Delete", None, "()")
                    .await
                    .map_err(|e| format!("Couldn't forget “{}” ({e}).", saved.name()))?;
            }
            Ok(())
        }
    }
}

/// Turns "Connect automatically" on or off for a saved network. The update
/// carries no secrets; NetworkManager keeps the stored ones when an update
/// has none (checked in the build VM, see docs/notes/M1.md).
pub async fn set_autoconnect(source: &Source, saved: &Saved, on: bool) -> Result<(), String> {
    match source {
        Source::Fake(path) => fake::set_autoconnect(path, saved, on),
        Source::NetworkManager => {
            let bus = bus().await?;
            let mut s = connection_settings(&bus, &saved.path).await?;
            s.entry("connection".to_string())
                .or_default()
                .insert("autoconnect".to_string(), on.to_variant());
            call(
                &bus,
                &saved.path,
                CONNECTION,
                "Update",
                Some((s,).to_variant()),
                "()",
            )
            .await
            .map(|_| ())
            .map_err(|e| format!("Couldn't change “{}” ({e}).", saved.name()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::summarize;

    #[test]
    fn only_this_attempts_state_changes_count() {
        // Switching from a connected network (100 -> 110 -> 30), then this
        // attempt: prepare, config, need-auth, failed with "no secrets",
        // then disconnected.
        let t = [
            (110, 39),
            (30, 39),
            (40, 0),
            (50, 0),
            (60, 0),
            (120, 7),
            (30, 0),
        ];
        assert_eq!(summarize(&t), (60, 7));
        // Got an address but DHCP failed.
        let t = [(40, 0), (50, 0), (70, 0), (120, 17), (30, 0)];
        assert_eq!(summarize(&t), (70, 17));
        assert_eq!(summarize(&[]), (0, 0));
    }
}
