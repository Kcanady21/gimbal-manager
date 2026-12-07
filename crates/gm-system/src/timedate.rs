// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Time & language's links (gimbal-manager-prompts/
//! M12-time-and-language.md), as the logged-in user, through GIO on the
//! system bus:
//! - timedated: the time zone, whether the clock is set from the internet
//!   and synced, and changing the zone (`SetTimezone`, with polkit's
//!   administrator prompt, LT2);
//! - systemd: whether automatic-timezoned is enabled (LT3);
//! - logind: restarting, after a language or formats change (the lingering
//!   user manager reads `/etc/locale.conf` only when it starts);
//! - Noctalia's clock settings (LT7, D17: opened, never written).
//!
//! The automatic time zone, the language, the formats and the name change
//! through gimbald (`Client::set_computer`).

use gio::prelude::*;
use gm_core::computer::TimeState;

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TIMEDATE: &str = "org.freedesktop.timedate1";
const TIMEDATE_PATH: &str = "/org/freedesktop/timedate1";
const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const AUTOMATIC: &str = "automatic-timezoned.service";

pub async fn system_bus() -> Option<gio::DBusConnection> {
    gio::bus_get_future(gio::BusType::System).await.ok()
}

/// A method call; `to` is the service's name and object path.
async fn call(
    bus: &gio::DBusConnection,
    to: (&str, &str),
    iface: &str,
    method: &str,
    args: Option<glib::Variant>,
    flags: gio::DBusCallFlags,
    timeout: i32,
) -> Result<glib::Variant, glib::Error> {
    bus.call_future(
        Some(to.0),
        to.1,
        iface,
        method,
        args.as_ref(),
        None,
        flags,
        timeout,
    )
    .await
}

/// Everything the page shows about the clock, read now.
pub async fn read(bus: &gio::DBusConnection) -> TimeState {
    let mut s = TimeState::default();
    if let Ok(v) = call(
        bus,
        (TIMEDATE, TIMEDATE_PATH),
        PROPERTIES,
        "GetAll",
        Some((TIMEDATE,).to_variant()),
        gio::DBusCallFlags::NONE,
        3_000,
    )
    .await
    {
        let d = glib::VariantDict::new(Some(&v.child_value(0)));
        s.zone = d
            .lookup_value("Timezone", None)
            .and_then(|v| v.get::<String>())
            .unwrap_or_default();
        s.ntp = d
            .lookup_value("NTP", None)
            .and_then(|v| v.get::<bool>())
            .unwrap_or(false);
        s.synced = d
            .lookup_value("NTPSynchronized", None)
            .and_then(|v| v.get::<bool>())
            .unwrap_or(false);
    }
    s.automatic = unit_enabled(bus, AUTOMATIC).await;
    s
}

/// Whether a unit is enabled (its file state), without loading anything.
async fn unit_enabled(bus: &gio::DBusConnection, unit: &str) -> bool {
    call(
        bus,
        (SYSTEMD, SYSTEMD_PATH),
        "org.freedesktop.systemd1.Manager",
        "GetUnitFileState",
        Some((unit,).to_variant()),
        gio::DBusCallFlags::NONE,
        3_000,
    )
    .await
    .ok()
    .and_then(|v| v.child_value(0).get::<String>())
    .is_some_and(|state| matches!(state.as_str(), "enabled" | "enabled-runtime" | "linked"))
}

/// Changes the time zone (LT2): polkit asks for an administrator's
/// password through the desktop's agent.
pub async fn set_zone(bus: &gio::DBusConnection, zone: &str) -> Result<(), String> {
    if !gm_core::zones::id_ok(zone) {
        return Err(format!("“{zone}” isn't a time zone."));
    }
    call(
        bus,
        (TIMEDATE, TIMEDATE_PATH),
        TIMEDATE,
        "SetTimezone",
        Some((zone, true).to_variant()),
        gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
        // Long enough to type a password.
        180_000,
    )
    .await
    .map(|_| ())
    .map_err(|e| zone_error(&e))
}

fn zone_error(e: &glib::Error) -> String {
    let m = e.message();
    if m.contains("Interactive authentication required")
        || m.contains("not authorized")
        || m.contains("NotAuthorized")
        || m.contains("dismissed")
        || m.contains("AccessDenied")
    {
        "The time zone wasn't changed: an administrator's password wasn't given.".into()
    } else if m.contains("Invalid or not installed time zone") {
        "The time zone wasn't changed: this computer doesn't know that zone.".into()
    } else if m.contains("read-only") || m.contains("Read-only") {
        "The time zone wasn't changed: the system keeps it fixed.".into()
    } else {
        format!("The time zone wasn't changed: {m}")
    }
}

/// The computer's name now (the kernel's).
pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// `/etc/locale.conf`'s values (LANG, LC_TIME, …): the system's language
/// and formats now.
pub fn locale_conf() -> String {
    std::fs::read_to_string("/etc/locale.conf").unwrap_or_default()
}

/// Restarts the computer (after a language or formats change). logind
/// lets the active user, and asks polkit when others are logged in.
pub async fn restart() -> Result<(), String> {
    let bus = system_bus()
        .await
        .ok_or_else(|| "Couldn't reach the system.".to_string())?;
    call(
        &bus,
        (LOGIND, LOGIND_PATH),
        "org.freedesktop.login1.Manager",
        "Reboot",
        Some((true,).to_variant()),
        gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
        180_000,
    )
    .await
    .map(|_| ())
    .map_err(|e| format!("Couldn't restart: {}", e.message()))
}

/// Opens Noctalia's settings for the bar's clock (LT7). Noctalia only
/// moves to a section when its settings open fresh (M9).
pub fn open_noctalia_clock() {
    let _ = gio::Subprocess::newv(
        &[
            "sh".as_ref(),
            "-c".as_ref(),
            "noctalia msg settings-close; sleep 0.3; noctalia msg settings-open-widget main clock"
                .as_ref(),
        ],
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    );
}
