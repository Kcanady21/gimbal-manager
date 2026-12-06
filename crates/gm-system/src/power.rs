// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Power's links (gimbal-manager-prompts/M9-power.md), as the
//! logged-in user, through GIO on the system bus:
//! - power-profiles-daemon: the modes, the one in use, and changing it
//!   (PW3; its polkit rule lets the active user);
//! - UPower: the battery, the lid, being on battery, and the charge limit
//!   (`EnableChargeThreshold`, allowed for the active user, PW3);
//! - logind: what the lid and the power button do now (PW6), and whether
//!   hibernating works;
//! - a watch on all three while the page is shown (PW8);
//! - Noctalia's idle timers, read with `noctalia msg config-get` (D17:
//!   never written), and opening its Power settings (PW4).
//!
//! The lid, the power button and the delay change through gimbald
//! (`Client::set_power`).

use gio::prelude::*;
use gm_core::power::{Battery, Idle, PowerState};

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const UPOWER: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
const DEVICE: &str = "org.freedesktop.UPower.Device";
const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
/// power-profiles-daemon's name since 0.20, then its old one.
const PROFILES: [(&str, &str); 2] = [
    (
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
    ),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
];

pub async fn system_bus() -> Option<gio::DBusConnection> {
    gio::bus_get_future(gio::BusType::System).await.ok()
}

async fn get_all(
    bus: &gio::DBusConnection,
    name: &str,
    path: &str,
    iface: &str,
) -> Option<glib::VariantDict> {
    let v = bus
        .call_future(
            Some(name),
            path,
            PROPERTIES,
            "GetAll",
            Some(&(iface,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2_000,
        )
        .await
        .ok()?;
    Some(glib::VariantDict::new(Some(&v.child_value(0))))
}

fn get<T: glib::variant::FromVariant>(d: &glib::VariantDict, key: &str) -> Option<T> {
    d.lookup_value(key, None)?.get::<T>()
}

/// Everything the page shows, read now.
pub async fn read(bus: &gio::DBusConnection) -> PowerState {
    let mut s = PowerState::default();
    // power-profiles-daemon.
    for (name, path) in PROFILES {
        if let Some(d) = get_all(bus, name, path, name).await {
            s.active_mode = get(&d, "ActiveProfile").unwrap_or_default();
            s.degraded = get(&d, "PerformanceDegraded").unwrap_or_default();
            if let Some(list) = d.lookup_value("Profiles", None) {
                for i in 0..list.n_children() {
                    let p = glib::VariantDict::new(Some(&list.child_value(i)));
                    if let Some(n) = get::<String>(&p, "Profile") {
                        s.modes.push(n);
                    }
                }
            }
            break;
        }
    }
    // UPower.
    if let Some(d) = get_all(bus, UPOWER, UPOWER_PATH, UPOWER).await {
        s.on_battery = get(&d, "OnBattery").unwrap_or(false);
        s.lid_present = get(&d, "LidIsPresent").unwrap_or(false);
    }
    s.battery = battery(bus).await;
    // logind.
    if let Some(d) = get_all(bus, LOGIND, LOGIND_PATH, MANAGER).await {
        s.lid = get(&d, "HandleLidSwitch").unwrap_or_default();
        s.lid_plugged_in = get(&d, "HandleLidSwitchExternalPower").unwrap_or_default();
        s.power_key = get(&d, "HandlePowerKey").unwrap_or_default();
    }
    s.can_hibernate = bus
        .call_future(
            Some(LOGIND),
            LOGIND_PATH,
            MANAGER,
            "CanHibernate",
            None,
            None,
            gio::DBusCallFlags::NONE,
            2_000,
        )
        .await
        .ok()
        .and_then(|v| v.child_value(0).get::<String>())
        .is_some_and(|a| a == "yes" || a == "challenge");
    s
}

/// The system's battery (a power supply, type 2), if any.
async fn battery(bus: &gio::DBusConnection) -> Option<Battery> {
    let v = bus
        .call_future(
            Some(UPOWER),
            UPOWER_PATH,
            UPOWER,
            "EnumerateDevices",
            None,
            None,
            gio::DBusCallFlags::NONE,
            2_000,
        )
        .await
        .ok()?;
    let paths = v.child_value(0);
    for i in 0..paths.n_children() {
        let path = paths.child_value(i).str().unwrap_or_default().to_string();
        let Some(d) = get_all(bus, UPOWER, &path, DEVICE).await else {
            continue;
        };
        if get::<u32>(&d, "Type") != Some(2)
            || !get::<bool>(&d, "PowerSupply").unwrap_or(false)
            || !get::<bool>(&d, "IsPresent").unwrap_or(true)
        {
            continue;
        }
        return Some(Battery {
            path,
            percent: get(&d, "Percentage").unwrap_or(0.0),
            state: get(&d, "State").unwrap_or(0),
            time_to_empty: get(&d, "TimeToEmpty").unwrap_or(0),
            time_to_full: get(&d, "TimeToFull").unwrap_or(0),
            capacity: get(&d, "Capacity").unwrap_or(0.0),
            cycles: get(&d, "ChargeCycles").unwrap_or(-1),
            limit_supported: get(&d, "ChargeThresholdSupported").unwrap_or(false),
            limit_on: get(&d, "ChargeThresholdEnabled").unwrap_or(false),
            limit_start: get(&d, "ChargeStartThreshold").unwrap_or(0),
            limit_end: get(&d, "ChargeEndThreshold").unwrap_or(0),
        });
    }
    None
}

/// A refusal or a failure in plain words.
fn refused(e: &glib::Error, what: &str) -> String {
    let t = e.to_string();
    if t.contains("AccessDenied") || t.contains("NotAuthorized") || t.contains("Not Authorized") {
        format!("Couldn't change {what}: only the person using this computer at its screen can.")
    } else {
        format!("Couldn't change {what}. The service that does it didn't answer.")
    }
}

/// Changes the power mode (power-profiles-daemon's `ActiveProfile`).
pub async fn set_mode(bus: &gio::DBusConnection, mode: &str) -> Result<(), String> {
    let mut last = String::from("Couldn't change the power mode: its service isn't running.");
    for (name, path) in PROFILES {
        let r = bus
            .call_future(
                Some(name),
                path,
                PROPERTIES,
                "Set",
                Some(&(name, "ActiveProfile", mode.to_variant()).to_variant()),
                None,
                gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
                10_000,
            )
            .await;
        match r {
            Ok(_) => return Ok(()),
            // The other name isn't there: keep the first answer.
            Err(e) if e.to_string().contains("ServiceUnknown") => {}
            Err(e) => last = refused(&e, "the power mode"),
        }
    }
    Err(last)
}

/// Turns UPower's charge limit on or off for the battery at `path`.
pub async fn set_charge_limit(
    bus: &gio::DBusConnection,
    path: &str,
    on: bool,
) -> Result<(), String> {
    if !glib::Variant::is_object_path(path) {
        return Err("no battery".into());
    }
    bus.call_future(
        Some(UPOWER),
        path,
        DEVICE,
        "EnableChargeThreshold",
        Some(&(on,).to_variant()),
        None,
        gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
        30_000,
    )
    .await
    .map(|_| ())
    .map_err(|e| refused(&e, "the charge limit"))
}

/// Follows UPower, power-profiles-daemon and logind while it lives: `f`
/// means "read again".
pub struct PowerWatch {
    _signals: Vec<gio::SignalSubscription>,
}

pub fn watch(bus: &gio::DBusConnection, f: impl Fn() + Clone + 'static) -> PowerWatch {
    let mut signals = Vec::new();
    for name in [UPOWER, LOGIND, PROFILES[0].0, PROFILES[1].0] {
        let f = f.clone();
        signals.push(bus.subscribe_to_signal(
            Some(name),
            Some(PROPERTIES),
            Some("PropertiesChanged"),
            None,
            None,
            gio::DBusSignalFlags::NONE,
            move |_| f(),
        ));
    }
    PowerWatch { _signals: signals }
}

/// Noctalia's idle timers (`noctalia msg config-get`); `None` when Noctalia
/// isn't there.
pub fn idle() -> Option<Idle> {
    let get = |key: &str| -> Option<String> {
        let out = std::process::Command::new("noctalia")
            .args(["msg", "config-get", key])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let values: Vec<(Option<String>, Option<String>)> = gm_core::power::IDLE_KEYS
        .iter()
        .map(|(on, secs)| (get(on), get(secs)))
        .collect();
    if values.iter().all(|(a, b)| a.is_none() && b.is_none()) {
        return None;
    }
    Some(Idle::from_values(&values))
}

/// Noctalia's settings at its Power section (its Idle tab is one click
/// away). An open settings window is closed first: Noctalia only goes to a
/// section when it opens.
pub fn open_noctalia_power() {
    let _ = gio::Subprocess::newv(
        &[
            "sh".as_ref(),
            "-c".as_ref(),
            "noctalia msg settings-close; sleep 0.3; noctalia msg settings-open power".as_ref(),
        ],
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    );
}
