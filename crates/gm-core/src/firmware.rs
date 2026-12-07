// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → About → Firmware (M15 AF2–AF6): fwupd's devices, releases and
//! remotes as plain data, and everything the page says about them in words.
//! gm-system reads them over D-Bus (fwupd 2.1's dictionaries: flags are
//! bit sets, a release's checksums one comma-separated string).
//!
//! What's offered (AF6): the newest upgrade fwupd lists first, never a
//! downgrade, a reinstall or lvfs-testing (which stays off in gimbal-nix).

use serde::{Deserialize, Serialize};

/// fwupd's device flags (`FwupdDeviceFlags`, fwupd-enums.h 2.1.10).
pub mod device_flag {
    pub const INTERNAL: u64 = 1 << 0;
    pub const UPDATABLE: u64 = 1 << 1;
    pub const REQUIRE_AC: u64 = 1 << 3;
    pub const LOCKED: u64 = 1 << 4;
    pub const SUPPORTED: u64 = 1 << 5;
    pub const NEEDS_REBOOT: u64 = 1 << 8;
    pub const NEEDS_SHUTDOWN: u64 = 1 << 17;
    pub const USABLE_DURING_UPDATE: u64 = 1 << 29;
    pub const UPDATABLE_HIDDEN: u64 = 1 << 37;
    pub const EMULATED: u64 = 1 << 49;
}

/// fwupd's device problems (`FwupdDeviceProblem`).
pub mod problem {
    pub const SYSTEM_POWER_TOO_LOW: u64 = 1 << 0;
    pub const UNREACHABLE: u64 = 1 << 1;
    pub const POWER_TOO_LOW: u64 = 1 << 2;
    pub const UPDATE_PENDING: u64 = 1 << 3;
    pub const REQUIRE_AC_POWER: u64 = 1 << 4;
    pub const LID_IS_CLOSED: u64 = 1 << 5;
    pub const IS_EMULATED: u64 = 1 << 6;
    pub const MISSING_LICENSE: u64 = 1 << 7;
    pub const SYSTEM_INHIBIT: u64 = 1 << 8;
    pub const UPDATE_IN_PROGRESS: u64 = 1 << 9;
    pub const IN_USE: u64 = 1 << 10;
    pub const DISPLAY_REQUIRED: u64 = 1 << 11;
    pub const LOWER_PRIORITY: u64 = 1 << 12;
    pub const INSECURE_PLATFORM: u64 = 1 << 13;
    pub const FIRMWARE_LOCKED: u64 = 1 << 14;
}

/// fwupd's release flags (a release's `TrustFlags` on D-Bus).
pub mod release_flag {
    pub const TRUSTED_PAYLOAD: u64 = 1 << 0;
    pub const TRUSTED_METADATA: u64 = 1 << 1;
    pub const IS_UPGRADE: u64 = 1 << 2;
    pub const IS_DOWNGRADE: u64 = 1 << 3;
    pub const BLOCKED_VERSION: u64 = 1 << 4;
    pub const BLOCKED_APPROVAL: u64 = 1 << 5;
}

/// fwupd's update states (`FwupdUpdateState`).
pub mod update_state {
    pub const PENDING: u32 = 1;
    pub const FAILED: u32 = 3;
    pub const NEEDS_REBOOT: u32 = 4;
    pub const FAILED_TRANSIENT: u32 = 5;
}

/// A remote's kind (`FwupdRemoteKind`).
pub mod remote_kind {
    pub const DOWNLOAD: u32 = 1;
    pub const LOCAL: u32 = 2;
    pub const DIRECTORY: u32 = 3;
}

/// One device fwupd knows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub vendor: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub plugin: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub flags: u64,
    #[serde(default)]
    pub problems: u64,
    /// fwupd's `UpdateState` after an install: 1 pending (runs at the next
    /// boot), 4 needs a restart (seen in the build VM, Dec 7).
    #[serde(default)]
    pub update_state: u32,
    /// Upgrades fwupd offers for it, newest first (`GetUpgrades`).
    #[serde(default)]
    pub releases: Vec<Release>,
}

/// One firmware release.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Release {
    #[serde(default)]
    pub remote: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub summary: String,
    /// fwupd's markup (`<p>`, `<ul><li>`).
    #[serde(default)]
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub filename: String,
    /// Hex SHA-1 and SHA-256 of the file (the "container").
    #[serde(default)]
    pub checksums: Vec<String>,
    #[serde(default)]
    pub locations: Vec<String>,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub flags: u64,
}

/// One metadata source.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Remote {
    pub id: String,
    #[serde(default)]
    pub kind: u32,
    #[serde(default)]
    pub enabled: bool,
    /// When its metadata was last fetched (Unix seconds; fwupd's
    /// `u64::MAX` and 0/1 mean never or not applicable).
    #[serde(default)]
    pub mtime: u64,
    /// The metadata's address (download remotes).
    #[serde(default)]
    pub uri: String,
    /// Where relative firmware locations are found: `FirmwareBaseUri` for a
    /// download remote; the metadata file's folder for a local one.
    #[serde(default)]
    pub base: String,
}

/// Splits fwupd's comma-separated `Checksum` string.
pub fn split_checksums(s: &str) -> Vec<String> {
    s.split(',')
        .map(|c| c.trim().to_ascii_lowercase())
        .filter(|c| !c.is_empty())
        .collect()
}

impl Device {
    pub fn has(&self, flag: u64) -> bool {
        self.flags & flag != 0
    }

    /// The name shown: fwupd's, "System Firmware" said plainly.
    pub fn title(&self) -> String {
        match self.name.as_str() {
            "System Firmware" => "System firmware (BIOS)".to_string(),
            "" => "Unnamed device".to_string(),
            n => n.to_string(),
        }
    }

    /// The upgrade offered: fwupd's first upgrade that isn't a downgrade
    /// or blocked (AF6).
    pub fn update(&self) -> Option<&Release> {
        self.releases.iter().find(|r| {
            r.flags & release_flag::IS_DOWNGRADE == 0
                && r.flags & (release_flag::BLOCKED_VERSION | release_flag::BLOCKED_APPROVAL) == 0
                && r.flags & release_flag::IS_UPGRADE != 0
        })
    }

    /// An installed update that finishes at the next restart: fwupd's
    /// update state (pending, needs a restart) or its "update pending"
    /// problem.
    pub fn waiting_restart(&self) -> bool {
        self.problems & problem::UPDATE_PENDING != 0
            || self.update_state == update_state::PENDING
            || self.update_state == update_state::NEEDS_REBOOT
    }

    /// Updatable now, or only held back by a problem (fwupd's
    /// `updatable-hidden`: on battery, lid closed).
    pub fn updatable(&self) -> bool {
        self.has(device_flag::UPDATABLE) || self.has(device_flag::UPDATABLE_HIDDEN)
    }
}

/// Listed on the page (AF6): devices that can be updated, or have an
/// update; with "Show all devices", every named device.
pub fn shown(d: &Device, all: bool) -> bool {
    if d.name.is_empty() {
        return false;
    }
    all || d.updatable() || d.update().is_some()
}

/// The page's order: updates first, then the system firmware, then by name.
pub fn sorted(devices: &[Device], all: bool) -> Vec<&Device> {
    let mut v: Vec<&Device> = devices.iter().filter(|d| shown(d, all)).collect();
    v.sort_by_key(|d| {
        (
            d.update().is_none(),
            d.name != "System Firmware",
            d.title().to_lowercase(),
        )
    });
    v
}

/// The devices with an update waiting (for the Library and the
/// notification, AF4).
pub fn waiting(devices: &[Device]) -> Vec<&Device> {
    devices
        .iter()
        .filter(|d| d.update().is_some() && !d.name.is_empty())
        .collect()
}

/// Why a device can't be updated now, in words.
pub fn problem_words(problems: u64) -> Option<&'static str> {
    use problem::*;
    let table: [(u64, &str); 13] = [
        (UPDATE_PENDING, "An update is waiting for a restart."),
        (UPDATE_IN_PROGRESS, "An update is being installed."),
        (REQUIRE_AC_POWER, "Plug in the charger to update this."),
        (
            SYSTEM_POWER_TOO_LOW,
            "Charge the battery before updating this.",
        ),
        (
            POWER_TOO_LOW,
            "The device's own battery is too low to update it.",
        ),
        (LID_IS_CLOSED, "Open the laptop's lid to update this."),
        (DISPLAY_REQUIRED, "Connect a display to update this."),
        (UNREACHABLE, "The device can't be reached right now."),
        (IN_USE, "The device is in use. Try again when it isn't."),
        (
            SYSTEM_INHIBIT,
            "Something on this computer is holding off firmware updates right now.",
        ),
        (
            FIRMWARE_LOCKED,
            "The firmware is locked. Unlock it in the computer's firmware settings first.",
        ),
        (
            INSECURE_PLATFORM,
            "fwupd won't update this on a computer it considers insecure.",
        ),
        (
            MISSING_LICENSE,
            "The device needs a vendor licence before it can be updated.",
        ),
    ];
    table
        .iter()
        .find(|(bit, _)| problems & bit != 0)
        .map(|(_, w)| *w)
}

/// The row's subtitle: "Version 1.2.2 · Up to date", "Version 1.2.2 ·
/// 1.2.4 is available", or a problem.
pub fn state_words(d: &Device) -> String {
    let current = if d.version.is_empty() {
        String::new()
    } else {
        format!("Version {} · ", d.version)
    };
    if d.waiting_restart() {
        return format!("{current}An update is waiting for a restart.");
    }
    if let Some(p) = problem_words(d.problems & !problem::LOWER_PRIORITY & !problem::IS_EMULATED)
        && let Some(r) = d.update()
    {
        return format!("{current}{} is available. {p}", r.version);
    }
    let failed = matches!(
        d.update_state,
        update_state::FAILED | update_state::FAILED_TRANSIENT
    );
    match d.update() {
        Some(r) if failed => format!(
            "{current}{} is available. The last update didn't finish.",
            r.version
        ),
        Some(r) => format!("{current}{} is available", r.version),
        None if d.updatable() => format!("{current}Up to date"),
        None => current.trim_end_matches(" · ").to_string(),
    }
}

/// What an update needs, as short lines: restarts, the charger, the device
/// being unusable meanwhile.
pub fn needs_words(d: &Device) -> Vec<&'static str> {
    let mut out = Vec::new();
    if d.has(device_flag::NEEDS_REBOOT) {
        out.push("Finishes when the computer restarts.");
    }
    if d.has(device_flag::NEEDS_SHUTDOWN) {
        out.push("Finishes when the computer is shut down.");
    }
    if d.has(device_flag::REQUIRE_AC) {
        out.push("Keep the charger plugged in.");
    }
    if !d.has(device_flag::USABLE_DURING_UPDATE) && !d.has(device_flag::NEEDS_REBOOT) {
        out.push("The device can't be used while it updates.");
    }
    out
}

/// fwupd's release notes (a little XML: `<p>`, `<ul>`/`<ol>` with `<li>`,
/// `<em>`, `<code>`) as plain text: paragraphs, and "• " list items.
pub fn notes(markup: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    let b = markup.as_bytes();
    let mut ordered: Vec<Option<u32>> = Vec::new();
    while i < b.len() {
        if b[i] == b'<' {
            let end = markup[i..].find('>').map(|e| i + e).unwrap_or(b.len() - 1);
            let tag = markup[i + 1..end].trim().to_ascii_lowercase();
            let name = tag
                .trim_start_matches('/')
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('/');
            let closing = tag.starts_with('/');
            match (name, closing) {
                ("p", false) | ("ul", false) | ("ol", false) => {
                    if !out.is_empty() && !out.ends_with("\n\n") {
                        out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
                    }
                    match name {
                        "ul" => ordered.push(None),
                        "ol" => ordered.push(Some(0)),
                        _ => {}
                    }
                }
                ("ul", true) | ("ol", true) => {
                    ordered.pop();
                }
                ("li", false) => {
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    match ordered.last_mut() {
                        Some(Some(n)) => {
                            *n += 1;
                            out.push_str(&format!("{n}. "));
                        }
                        _ => out.push_str("• "),
                    }
                }
                ("br", _) => out.push('\n'),
                _ => {}
            }
            i = end + 1;
            continue;
        }
        let next = markup[i..].find('<').map(|n| i + n).unwrap_or(b.len());
        let text = &markup[i..next];
        let text = text
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&#39;", "'")
            .replace("&amp;", "&");
        let words: Vec<&str> = text.split_whitespace().collect();
        if !words.is_empty() {
            let starts_space = text.starts_with(char::is_whitespace);
            if starts_space && !out.is_empty() && !out.ends_with(['\n', ' ']) {
                out.push(' ');
            }
            out.push_str(&words.join(" "));
            if text.ends_with(char::is_whitespace) {
                out.push(' ');
            }
        }
        i = next;
    }
    out.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// How the update's file is reached.
#[derive(Debug, Clone, PartialEq)]
pub enum Fetch {
    /// A file on this computer (a local or directory remote); fwupd checks
    /// its signature itself.
    Local(String),
    /// Downloaded over https, then checked against the release's checksum.
    Download {
        url: String,
        file_name: String,
        sha256: Option<String>,
        sha1: Option<String>,
        size: Option<u64>,
    },
}

/// Where the release's file comes from (AF2). A download must be https and
/// have a checksum; anything else isn't offered.
pub fn fetch(r: &Release, remote: Option<&Remote>) -> Result<Fetch, String> {
    let loc = r
        .locations
        .first()
        .ok_or("fwupd doesn't say where this update's file is.")?;
    let kind = remote.map(|x| x.kind).unwrap_or(remote_kind::DOWNLOAD);
    if kind == remote_kind::LOCAL || kind == remote_kind::DIRECTORY {
        let path = if let Some(p) = loc.strip_prefix("file://") {
            p.to_string()
        } else if loc.starts_with('/') {
            loc.clone()
        } else {
            let base = remote.map(|x| x.base.as_str()).unwrap_or("");
            let base = base.strip_prefix("file://").unwrap_or(base);
            format!(
                "{}/{}",
                base.trim_end_matches('/'),
                loc.trim_start_matches("./")
            )
        };
        return Ok(Fetch::Local(path));
    }
    let url = if loc.contains("://") {
        loc.clone()
    } else {
        let base = remote.map(|x| x.base.as_str()).unwrap_or("");
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            loc.trim_start_matches("./")
        )
    };
    if !url.starts_with("https://") {
        return Err("This update isn't offered over https, so Gimbal won't download it.".into());
    }
    let sha256 = r.checksums.iter().find(|c| c.len() == 64).cloned();
    let sha1 = r.checksums.iter().find(|c| c.len() == 40).cloned();
    if sha256.is_none() && sha1.is_none() {
        return Err("fwupd lists no checksum for this update, so Gimbal won't install it.".into());
    }
    let file_name = if r.filename.is_empty() {
        url.rsplit('/').next().unwrap_or("firmware.cab").to_string()
    } else {
        r.filename.clone()
    };
    Ok(Fetch::Download {
        url,
        file_name,
        sha256,
        sha1,
        size: (r.size > 0).then_some(r.size),
    })
}

/// fwupd's status while it works (`FwupdStatus`), in words.
pub fn status_words(status: u32) -> Option<&'static str> {
    Some(match status {
        2 => "Loading…",
        3 => "Unpacking…",
        4 => "Restarting the device…",
        5 => "Writing…",
        6 => "Checking…",
        7 => "Scheduling…",
        8 => "Downloading…",
        9 => "Reading…",
        10 => "Erasing…",
        11 => "Waiting for permission…",
        12 => "Waiting for the device…",
        13 => "Shutting down…",
        14 => "Waiting for you…",
        _ => return None,
    })
}

/// fwupd's errors in words (AF5). `name` is the D-Bus error's name
/// (`org.freedesktop.fwupd.AcPowerRequired`); `message` fwupd's text.
pub fn error_words(name: &str, message: &str) -> String {
    let short = name.rsplit('.').next().unwrap_or(name);
    let said = match short {
        "AcPowerRequired" => "Plug in the charger first, then try again.",
        "BatteryLevelTooLow" => "Charge the battery first, then try again.",
        "NothingToDo" | "VersionSame" => "This firmware is already installed.",
        "VersionNewer" => "Newer firmware is already installed.",
        "AlreadyPending" => "This update is already waiting for a restart.",
        "AuthFailed" | "PermissionDenied" | "AccessDenied" | "NotAuthorized" => {
            "The update wasn't allowed. Nothing was changed."
        }
        "AuthExpired" => "The permission expired. Try again.",
        "SignatureInvalid" => "The update's signature isn't valid, so it wasn't installed.",
        "InvalidFile" | "InvalidData" => "The update's file isn't valid, so it wasn't installed.",
        "NotSupported" => "fwupd can't update this device.",
        "NeedsUserAction" => "The device needs you to do something first.",
        "Busy" => "fwupd is busy with something else. Try again in a moment.",
        "NotReachable" => "The device can't be reached right now.",
        "TimedOut" => "The device stopped answering. Try again.",
        "BrokenSystem" => "fwupd says this system can't be updated safely.",
        "ServiceUnknown" | "NameHasNoOwner" | "SpawnFailed" | "SpawnServiceNotFound" => {
            "fwupd isn't running on this computer."
        }
        _ => "",
    };
    let message = message.trim();
    match (said.is_empty(), message.is_empty()) {
        (false, _) => said.to_string(),
        (true, false) => format!("The update failed: {message}"),
        (true, true) => "The update failed. Nothing was changed.".to_string(),
    }
}

/// The newest metadata fetch among enabled download remotes.
pub fn last_checked(remotes: &[Remote]) -> Option<u64> {
    remotes
        .iter()
        .filter(|r| r.enabled && r.kind == remote_kind::DOWNLOAD)
        .map(|r| r.mtime)
        .filter(|&t| t > 1 && t != u64::MAX)
        .max()
}

/// "Checked 20 minutes ago", "Checked 3 hours ago", "Never checked".
pub fn checked_words(last: Option<u64>, now: u64) -> String {
    let Some(t) = last else {
        return "Not checked yet.".to_string();
    };
    let ago = now.saturating_sub(t);
    let (n, unit) = if ago < 120 {
        return "Checked just now.".to_string();
    } else if ago < 2 * 3600 {
        (ago / 60, "minutes")
    } else if ago < 2 * 86_400 {
        (ago / 3600, "hours")
    } else {
        (ago / 86_400, "days")
    };
    format!("Checked {n} {unit} ago.")
}

/// The Library's line (AF4): "Firmware updates: Integrated Webcam" or
/// "… for 3 devices".
pub fn library_words(waiting: &[&Device]) -> Option<String> {
    match waiting {
        [] => None,
        [one] => Some(format!("A firmware update is ready for {}.", one.title())),
        [a, b] => Some(format!(
            "Firmware updates are ready for {} and {}.",
            a.title(),
            b.title()
        )),
        many => Some(format!(
            "Firmware updates are ready for {} devices.",
            many.len()
        )),
    }
}

/// "firmware for 1 device" / "firmware for 2 devices" (the notification).
pub fn count_words(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("firmware for 1 device".into()),
        n => Some(format!("firmware for {n} devices")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webcam() -> Device {
        Device {
            id: "08d460be".into(),
            name: "Integrated Webcam™".into(),
            vendor: "ACME Corp.".into(),
            version: "1.2.2".into(),
            plugin: "test".into(),
            // fwupd 2.1.10's real value for the test plugin's webcam.
            flags: 4_785_074_704_744_482,
            releases: vec![
                Release {
                    remote: "fwupd-tests".into(),
                    version: "1.2.4".into(),
                    description: "<p>Fixes another bug with the flux capacitor to prevent time going backwards.</p>".into(),
                    filename: "fakedevice124.cab".into(),
                    checksums: split_checksums("fc0aabcf98bf3546c91270f2941f0acd0395dd79"),
                    locations: vec!["./fakedevice124.cab".into()],
                    size: 17,
                    flags: 7,
                    ..Release::default()
                },
                Release {
                    remote: "lvfs".into(),
                    version: "1.2.4".into(),
                    checksums: split_checksums("db63711564cacef1c7c4e028a1470e214fe0496a,a92d4f433e925ea8e4a10d25dfa58e64ba1e68d07ee963605a2ccbaa2e3185aa"),
                    locations: vec!["https://fwupd.org/downloads/a92d4f433e925ea8e4a10d25dfa58e64ba1e68d07ee963605a2ccbaa2e3185aa-fakedevice124.cab".into()],
                    filename: "fakedevice124.cab".into(),
                    size: 10,
                    flags: 6,
                    ..Release::default()
                },
            ],
            ..Device::default()
        }
    }

    /// The Framework's BIOS on battery (the laptop, Dec 7).
    fn bios_on_battery() -> Device {
        use device_flag::*;
        Device {
            id: "1e4fa9ce".into(),
            name: "System Firmware".into(),
            vendor: "Framework".into(),
            version: "0.0.3.20".into(),
            flags: INTERNAL
                | REQUIRE_AC
                | SUPPORTED
                | NEEDS_REBOOT
                | USABLE_DURING_UPDATE
                | UPDATABLE_HIDDEN,
            problems: problem::REQUIRE_AC_POWER,
            ..Device::default()
        }
    }

    #[test]
    fn flags_and_what_is_shown() {
        let w = webcam();
        assert!(w.has(device_flag::UPDATABLE) && w.has(device_flag::SUPPORTED));
        assert!(!w.has(device_flag::NEEDS_REBOOT));
        assert_eq!(w.update().map(|r| r.remote.as_str()), Some("fwupd-tests"));
        let cpu = Device {
            name: "Ryzen 9 9900X 12-Core Processor".into(),
            flags: device_flag::INTERNAL,
            ..Device::default()
        };
        let unnamed = Device::default();
        let b = bios_on_battery();
        assert!(shown(&w, false) && shown(&b, false));
        assert!(!shown(&cpu, false) && shown(&cpu, true));
        assert!(!shown(&unnamed, true));
        let all = [cpu.clone(), b.clone(), w.clone()];
        let order: Vec<String> = sorted(&all, true).iter().map(|d| d.title()).collect();
        assert_eq!(
            order,
            vec![
                "Integrated Webcam™",
                "System firmware (BIOS)",
                "Ryzen 9 9900X 12-Core Processor"
            ]
        );
        assert_eq!(waiting(&all).len(), 1);
    }

    #[test]
    fn no_downgrades_or_blocked_versions() {
        let mut d = webcam();
        for r in &mut d.releases {
            r.flags = release_flag::IS_DOWNGRADE | release_flag::TRUSTED_METADATA;
        }
        assert!(d.update().is_none());
        d.releases[0].flags = release_flag::IS_UPGRADE | release_flag::BLOCKED_VERSION;
        assert!(d.update().is_none());
        d.releases[1].flags = release_flag::IS_UPGRADE;
        assert_eq!(d.update().map(|r| r.remote.as_str()), Some("lvfs"));
    }

    #[test]
    fn states_and_needs_in_words() {
        let w = webcam();
        assert_eq!(state_words(&w), "Version 1.2.2 · 1.2.4 is available");
        assert_eq!(
            needs_words(&w),
            vec!["The device can't be used while it updates."]
        );
        let mut b = bios_on_battery();
        // Up to date (the laptop's BIOS on Dec 7): the battery doesn't matter.
        assert_eq!(state_words(&b), "Version 0.0.3.20 · Up to date");
        assert_eq!(
            needs_words(&b),
            vec![
                "Finishes when the computer restarts.",
                "Keep the charger plugged in."
            ]
        );
        b.releases = vec![Release {
            version: "0.0.3.21".into(),
            flags: release_flag::IS_UPGRADE,
            ..Release::default()
        }];
        assert_eq!(
            state_words(&b),
            "Version 0.0.3.20 · 0.0.3.21 is available. Plug in the charger to update this."
        );
        b.problems = problem::UPDATE_PENDING;
        assert_eq!(
            state_words(&b),
            "Version 0.0.3.20 · An update is waiting for a restart."
        );
        // fwupd 2.1.10 after an install that needs a restart (the test
        // webcam in the build VM): no problem bit, the update state is 4.
        let mut w = webcam();
        w.releases.clear();
        w.update_state = update_state::NEEDS_REBOOT;
        assert!(w.waiting_restart());
        assert_eq!(
            state_words(&w),
            "Version 1.2.2 · An update is waiting for a restart."
        );
        w.update_state = 2;
        assert!(!w.waiting_restart());
        // After the restart fwupd marked the test webcam's update failed
        // (it went back to 1.2.2): offered again, and said.
        let mut w = webcam();
        w.update_state = update_state::FAILED;
        assert_eq!(
            state_words(&w),
            "Version 1.2.2 · 1.2.4 is available. The last update didn't finish."
        );
        let plain = Device {
            name: "Display".into(),
            ..Device::default()
        };
        assert_eq!(state_words(&plain), "");
        assert_eq!(
            problem_words(problem::LID_IS_CLOSED),
            Some("Open the laptop's lid to update this.")
        );
        assert_eq!(problem_words(0), None);
        assert_eq!(b.title(), "System firmware (BIOS)");
    }

    #[test]
    fn release_notes_as_plain_text() {
        assert_eq!(
            notes(
                "<p>Fixes another bug with the flux capacitor to prevent time going backwards.</p>"
            ),
            "Fixes another bug with the flux capacitor to prevent time going backwards."
        );
        assert_eq!(
            notes(
                "<p>This release:</p><ul><li>Fixes <em>sleep</em> on battery</li><li>Adds &quot;USB4&quot; &amp; more</li></ul><p>Install it plugged in.</p>"
            ),
            "This release:\n\n• Fixes sleep on battery\n• Adds \"USB4\" & more\n\nInstall it plugged in."
        );
        assert_eq!(
            notes("<p>Steps:</p><ol><li>One</li><li>Two</li></ol>"),
            "Steps:\n\n1. One\n2. Two"
        );
        assert_eq!(notes(""), "");
        assert_eq!(notes("plain words"), "plain words");
    }

    #[test]
    fn where_the_file_comes_from_and_its_checksum() {
        let w = webcam();
        let local = Remote {
            id: "fwupd-tests".into(),
            kind: remote_kind::LOCAL,
            enabled: true,
            base: "/nix/store/x-fwupd-installedTests/share/installed-tests/fwupd".into(),
            ..Remote::default()
        };
        assert_eq!(
            fetch(&w.releases[0], Some(&local)),
            Ok(Fetch::Local(
                "/nix/store/x-fwupd-installedTests/share/installed-tests/fwupd/fakedevice124.cab"
                    .into()
            ))
        );
        let lvfs = Remote {
            id: "lvfs".into(),
            kind: remote_kind::DOWNLOAD,
            enabled: true,
            base: "https://fwupd.org/downloads".into(),
            ..Remote::default()
        };
        assert_eq!(
            fetch(&w.releases[1], Some(&lvfs)),
            Ok(Fetch::Download {
                url: "https://fwupd.org/downloads/a92d4f433e925ea8e4a10d25dfa58e64ba1e68d07ee963605a2ccbaa2e3185aa-fakedevice124.cab".into(),
                file_name: "fakedevice124.cab".into(),
                sha256: Some("a92d4f433e925ea8e4a10d25dfa58e64ba1e68d07ee963605a2ccbaa2e3185aa".into()),
                sha1: Some("db63711564cacef1c7c4e028a1470e214fe0496a".into()),
                size: Some(10),
            })
        );
        // A relative location on a download remote uses its base.
        let mut r = w.releases[1].clone();
        r.locations = vec!["abc-x.cab".into()];
        assert!(matches!(
            fetch(&r, Some(&lvfs)),
            Ok(Fetch::Download { url, .. }) if url == "https://fwupd.org/downloads/abc-x.cab"
        ));
        r.locations = vec!["http://example.com/x.cab".into()];
        assert!(fetch(&r, Some(&lvfs)).unwrap_err().contains("https"));
        r.locations = vec!["https://example.com/x.cab".into()];
        r.checksums.clear();
        assert!(fetch(&r, Some(&lvfs)).unwrap_err().contains("checksum"));
        r.locations.clear();
        assert!(fetch(&r, Some(&lvfs)).is_err());
    }

    #[test]
    fn errors_and_progress_in_words() {
        assert_eq!(
            error_words(
                "org.freedesktop.fwupd.AcPowerRequired",
                "Cannot install update when not on AC power"
            ),
            "Plug in the charger first, then try again."
        );
        assert_eq!(
            error_words("org.freedesktop.fwupd.AuthFailed", "Failed to obtain auth"),
            "The update wasn't allowed. Nothing was changed."
        );
        assert_eq!(
            error_words("org.freedesktop.DBus.Error.ServiceUnknown", ""),
            "fwupd isn't running on this computer."
        );
        assert_eq!(
            error_words("org.freedesktop.fwupd.Internal", "device exploded"),
            "The update failed: device exploded"
        );
        assert_eq!(
            error_words("", ""),
            "The update failed. Nothing was changed."
        );
        assert_eq!(status_words(5), Some("Writing…"));
        assert_eq!(status_words(1), None);
    }

    #[test]
    fn when_it_last_checked() {
        let remotes = vec![
            Remote {
                id: "lvfs".into(),
                kind: remote_kind::DOWNLOAD,
                enabled: true,
                mtime: 10_000,
                ..Remote::default()
            },
            Remote {
                id: "lvfs-testing".into(),
                kind: remote_kind::DOWNLOAD,
                enabled: false,
                mtime: 20_000,
                ..Remote::default()
            },
            Remote {
                id: "vendor".into(),
                kind: remote_kind::LOCAL,
                enabled: true,
                mtime: u64::MAX,
                ..Remote::default()
            },
        ];
        assert_eq!(last_checked(&remotes), Some(10_000));
        assert_eq!(checked_words(Some(10_000), 10_030), "Checked just now.");
        assert_eq!(
            checked_words(Some(10_000), 10_000 + 20 * 60),
            "Checked 20 minutes ago."
        );
        assert_eq!(
            checked_words(Some(10_000), 10_000 + 5 * 3600),
            "Checked 5 hours ago."
        );
        assert_eq!(
            checked_words(Some(10_000), 10_000 + 3 * 86_400),
            "Checked 3 days ago."
        );
        assert_eq!(checked_words(None, 5), "Not checked yet.");
    }

    #[test]
    fn library_and_notification_words() {
        let w = webcam();
        let b = Device {
            name: "System Firmware".into(),
            ..Device::default()
        };
        assert_eq!(library_words(&[]), None);
        assert_eq!(
            library_words(&[&w]).as_deref(),
            Some("A firmware update is ready for Integrated Webcam™.")
        );
        assert_eq!(
            library_words(&[&w, &b]).as_deref(),
            Some("Firmware updates are ready for Integrated Webcam™ and System firmware (BIOS).")
        );
        assert_eq!(
            library_words(&[&w, &b, &w]).as_deref(),
            Some("Firmware updates are ready for 3 devices.")
        );
        assert_eq!(count_words(0), None);
        assert_eq!(count_words(1).as_deref(), Some("firmware for 1 device"));
        assert_eq!(count_words(2).as_deref(), Some("firmware for 2 devices"));
    }
}
