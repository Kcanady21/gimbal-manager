// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Power (gimbal-manager-prompts/M9-power.md): what the lid, the
//! power button and a long sleep do (`power.json`, written by gimbald,
//! PW2), the battery and the power modes in words, and Noctalia's idle
//! timers in words (shown, never changed: D17, PW4). No D-Bus here.

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "power.json";

/// What closing the lid does (logind's words, as power.json and gimbal-nix
/// store them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LidAction {
    SuspendThenHibernate,
    Suspend,
    Hibernate,
    Lock,
    Ignore,
}

impl LidAction {
    pub const ALL: [LidAction; 5] = [
        LidAction::SuspendThenHibernate,
        LidAction::Suspend,
        LidAction::Hibernate,
        LidAction::Lock,
        LidAction::Ignore,
    ];

    pub fn words(self) -> &'static str {
        match self {
            LidAction::SuspendThenHibernate => "Sleep, then hibernate",
            LidAction::Suspend => "Sleep",
            LidAction::Hibernate => "Hibernate",
            LidAction::Lock => "Lock the screen",
            LidAction::Ignore => "Do nothing",
        }
    }

    pub fn logind(self) -> &'static str {
        match self {
            LidAction::SuspendThenHibernate => "suspend-then-hibernate",
            LidAction::Suspend => "suspend",
            LidAction::Hibernate => "hibernate",
            LidAction::Lock => "lock",
            LidAction::Ignore => "ignore",
        }
    }

    /// logind's value; anything else it may say (hybrid-sleep, poweroff…)
    /// is `None`, shown as it is.
    pub fn from_logind(v: &str) -> Option<LidAction> {
        LidAction::ALL.into_iter().find(|a| a.logind() == v)
    }

    pub fn needs_hibernate(self) -> bool {
        matches!(self, LidAction::SuspendThenHibernate | LidAction::Hibernate)
    }
}

/// What the power button does. `Menu` = logind ignores it and Mango opens
/// Noctalia's power menu (PW5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyAction {
    Poweroff,
    Suspend,
    Hibernate,
    Menu,
    Ignore,
}

impl KeyAction {
    pub const ALL: [KeyAction; 5] = [
        KeyAction::Poweroff,
        KeyAction::Suspend,
        KeyAction::Hibernate,
        KeyAction::Menu,
        KeyAction::Ignore,
    ];

    pub fn words(self) -> &'static str {
        match self {
            KeyAction::Poweroff => "Power off",
            KeyAction::Suspend => "Sleep",
            KeyAction::Hibernate => "Hibernate",
            KeyAction::Menu => "Show the power menu",
            KeyAction::Ignore => "Do nothing",
        }
    }

    pub fn logind(self) -> &'static str {
        match self {
            KeyAction::Poweroff => "poweroff",
            KeyAction::Suspend => "suspend",
            KeyAction::Hibernate => "hibernate",
            KeyAction::Menu | KeyAction::Ignore => "ignore",
        }
    }

    /// logind's value. "ignore" is the menu or nothing: `file` says which.
    pub fn from_logind(v: &str, file: Option<KeyAction>) -> Option<KeyAction> {
        match v {
            "ignore" => Some(match file {
                Some(KeyAction::Menu) => KeyAction::Menu,
                _ => KeyAction::Ignore,
            }),
            _ => KeyAction::ALL
                .into_iter()
                .find(|a| a.logind() == v && *a != KeyAction::Menu),
        }
    }
}

/// How long a lid sleep lasts before hibernating (minutes).
pub const DELAYS: [u32; 5] = [30, 60, 90, 180, 360];

/// `power.json` beside `configuration.nix` (schema 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PowerFile {
    pub version: u32,
    pub lid: LidAction,
    pub lid_plugged_in: LidAction,
    pub power_key: KeyAction,
    pub hibernate_delay_minutes: u32,
}

impl Default for PowerFile {
    /// gimbal-nix's defaults (power.nix).
    fn default() -> Self {
        PowerFile {
            version: 1,
            lid: LidAction::SuspendThenHibernate,
            lid_plugged_in: LidAction::SuspendThenHibernate,
            power_key: KeyAction::Poweroff,
            hibernate_delay_minutes: 90,
        }
    }
}

impl PowerFile {
    /// Read and checked: gimbald runs this before writing anything.
    pub fn parse(text: &str) -> Result<PowerFile, String> {
        let f: PowerFile = serde_json::from_str(text).map_err(|e| format!("power.json: {e}"))?;
        if f.version != 1 {
            return Err(format!("power.json: version {} isn't known", f.version));
        }
        if !DELAYS.contains(&f.hibernate_delay_minutes) {
            return Err(format!(
                "power.json: {} minutes isn't one of the delays",
                f.hibernate_delay_minutes
            ));
        }
        Ok(f)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// For History and the job's message: "the lid: Sleep; plugged in: Do
    /// nothing; the power button: Show the power menu; hibernate after 3
    /// hours of sleep".
    pub fn words(&self) -> String {
        let lid = if self.lid == self.lid_plugged_in {
            format!("closing the lid: {}", self.lid.words())
        } else {
            format!(
                "closing the lid: {} on battery, {} when plugged in",
                self.lid.words(),
                self.lid_plugged_in.words()
            )
        };
        let mut s = format!("{lid}; the power button: {}", self.power_key.words());
        if self.lid.needs_hibernate() || self.lid_plugged_in.needs_hibernate() {
            s.push_str(&format!(
                "; hibernate after {} of sleep",
                delay_words(self.hibernate_delay_minutes)
            ));
        }
        s
    }
}

/// "90 minutes", "1 hour", "3 hours".
pub fn delay_words(minutes: u32) -> String {
    match minutes {
        m if m % 60 == 0 && m >= 60 => plural(m / 60, "hour"),
        m => plural(m, "minute"),
    }
}

fn plural(n: u32, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// "4 hours 50 minutes", "35 minutes", "less than a minute".
pub fn duration_words(secs: i64) -> String {
    let mins = (secs.max(0) + 30) / 60;
    let (h, m) = (mins / 60, mins % 60);
    match (h, m) {
        (0, 0) => "less than a minute".into(),
        (0, m) => plural(m as u32, "minute"),
        (h, 0) => plural(h as u32, "hour"),
        (h, m) => format!(
            "{} {}",
            plural(h as u32, "hour"),
            plural(m as u32, "minute")
        ),
    }
}

/// The battery as UPower reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Battery {
    /// UPower's object path (for the charge limit).
    pub path: String,
    pub percent: f64,
    /// UPower's State: 1 charging, 2 discharging, 3 empty, 4 fully
    /// charged, 5 pending charge, 6 pending discharge.
    pub state: u32,
    pub time_to_empty: i64,
    pub time_to_full: i64,
    /// Full charge now, in % of the design.
    pub capacity: f64,
    /// -1 or 0: unknown.
    pub cycles: i32,
    pub limit_supported: bool,
    pub limit_on: bool,
    pub limit_start: u32,
    pub limit_end: u32,
}

impl Battery {
    /// "77 %".
    pub fn level_words(&self) -> String {
        format!("{:.0} %", self.percent)
    }

    /// "On battery, 4 hours 50 minutes left".
    pub fn state_words(&self) -> String {
        match self.state {
            1 if self.time_to_full > 0 => {
                format!("Charging, {} until full", duration_words(self.time_to_full))
            }
            1 => "Charging".into(),
            2 if self.time_to_empty > 0 => {
                format!("On battery, {} left", duration_words(self.time_to_empty))
            }
            2 => "On battery".into(),
            3 => "Empty".into(),
            4 => "Fully charged".into(),
            5 if self.limit_on => format!(
                "Plugged in, not charging: it stops at {} % to preserve the battery",
                self.limit_end
            ),
            5 => "Plugged in, not charging".into(),
            6 => "On battery".into(),
            _ => "".into(),
        }
    }

    /// "Good: holds 92 % of its original charge" or "Worn: …", and the
    /// cycles when known.
    pub fn health_words(&self) -> Option<(String, String)> {
        if self.capacity <= 0.0 {
            return None;
        }
        let pct = self.capacity.round().min(100.0);
        let title = if pct >= 90.0 { "Good" } else { "Worn" };
        let mut sub = format!("Holds {pct:.0} % of the charge it held when new");
        if self.cycles > 0 {
            sub.push_str(&format!(", after {} charge cycles", self.cycles));
        }
        Some((title.into(), sub))
    }

    /// The charge limit's own line: "Stop charging at 80 %, start again
    /// below 75 %".
    pub fn limit_words(&self) -> String {
        if self.limit_start > 0 && self.limit_start < self.limit_end {
            format!(
                "Stop charging at {} %, start again below {} %",
                self.limit_end, self.limit_start
            )
        } else {
            format!("Stop charging at {} %", self.limit_end)
        }
    }
}

/// A power mode in words: (title, what it does).
pub fn mode_words(name: &str) -> (String, String) {
    match name {
        "power-saver" => (
            "Power saver".into(),
            "Longer battery life; slower and cooler".into(),
        ),
        "balanced" => (
            "Balanced".into(),
            "Speed and battery life in balance".into(),
        ),
        "performance" => (
            "Performance".into(),
            "Fastest; uses more power and runs warmer".into(),
        ),
        other => (other.to_string(), String::new()),
    }
}

/// power-profiles-daemon's order, not its list's.
pub const MODE_ORDER: [&str; 3] = ["power-saver", "balanced", "performance"];

/// power-profiles-daemon's `PerformanceDegraded` in words ("" = fine).
pub fn degraded_words(reason: &str) -> Option<String> {
    match reason {
        "" => None,
        "high-operating-temperature" => {
            Some("Performance is held back while the computer is hot.".into())
        }
        "lap-detected" => Some("Performance is held back while the computer is on a lap.".into()),
        other => Some(format!("Performance is held back now ({other}).")),
    }
}

/// Everything the page shows, as read from the system (or the stand-in's
/// file).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PowerState {
    pub battery: Option<Battery>,
    pub lid_present: bool,
    pub on_battery: bool,
    /// power-profiles-daemon's modes; empty when it isn't running.
    pub modes: Vec<String>,
    pub active_mode: String,
    pub degraded: String,
    /// logind's HandleLidSwitch, HandleLidSwitchExternalPower (empty = the
    /// same as on battery), HandlePowerKey.
    pub lid: String,
    pub lid_plugged_in: String,
    pub power_key: String,
    /// logind's CanHibernate is yes or challenge.
    pub can_hibernate: bool,
}

impl PowerState {
    /// What's in effect (PW6): logind's values; power.json only says
    /// whether "ignore" on the power button is the menu, and the delay.
    pub fn in_effect(&self, file: Option<&PowerFile>) -> PowerFile {
        let d = PowerFile::default();
        let lid = LidAction::from_logind(&self.lid).unwrap_or(d.lid);
        let plugged = if self.lid_plugged_in.is_empty() {
            lid
        } else {
            LidAction::from_logind(&self.lid_plugged_in).unwrap_or(lid)
        };
        PowerFile {
            version: 1,
            lid,
            lid_plugged_in: plugged,
            power_key: KeyAction::from_logind(&self.power_key, file.map(|f| f.power_key))
                .unwrap_or(d.power_key),
            hibernate_delay_minutes: file
                .map(|f| f.hibernate_delay_minutes)
                .unwrap_or(d.hibernate_delay_minutes),
        }
    }
}

/// Noctalia's idle timers (seconds; `None` = off).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Idle {
    pub screen_off: Option<u32>,
    pub lock: Option<u32>,
    pub sleep: Option<u32>,
}

/// Noctalia's config paths: (enabled, timeout) for screen off, lock, sleep.
pub const IDLE_KEYS: [(&str, &str); 3] = [
    (
        "idle.behavior.screen-off.enabled",
        "idle.behavior.screen-off.timeout",
    ),
    ("idle.behavior.lock.enabled", "idle.behavior.lock.timeout"),
    (
        "idle.behavior.lock-and-suspend.enabled",
        "idle.behavior.lock-and-suspend.timeout",
    ),
];

impl Idle {
    /// From `noctalia msg config-get`'s answers, in `IDLE_KEYS`' order.
    pub fn from_values(values: &[(Option<String>, Option<String>)]) -> Idle {
        let one = |i: usize| -> Option<u32> {
            let (on, secs) = values.get(i)?;
            if on.as_deref().map(str::trim) != Some("true") {
                return None;
            }
            secs.as_deref()?
                .trim()
                .parse::<f64>()
                .ok()
                .map(|s| s.round() as u32)
        };
        Idle {
            screen_off: one(0),
            lock: one(1),
            sleep: one(2),
        }
    }

    /// The page's three lines.
    pub fn lines(&self) -> [(String, String); 3] {
        let w = |v: Option<u32>| match v {
            Some(s) => after_words(s),
            None => "Off".to_string(),
        };
        [
            ("Turn the screen off".into(), w(self.screen_off)),
            ("Lock the screen".into(), w(self.lock)),
            ("Lock and sleep".into(), w(self.sleep)),
        ]
    }
}

/// "After 4 minutes 30 seconds", "After 10 minutes".
pub fn after_words(secs: u32) -> String {
    let (m, s) = (secs / 60, secs % 60);
    let t = match (m, s) {
        (0, s) => plural(s, "second"),
        (m, 0) if m % 60 == 0 => plural(m / 60, "hour"),
        (m, 0) => plural(m, "minute"),
        (m, s) => format!("{} {}", plural(m, "minute"), plural(s, "second")),
    };
    format!("After {t}")
}

/// A stand-in state for the tests of gm-core and the page: a laptop.
#[doc(hidden)]
pub mod testing {
    use super::*;

    pub fn laptop() -> PowerState {
        PowerState {
            battery: Some(Battery {
                path: "/org/freedesktop/UPower/devices/battery_BAT1".into(),
                percent: 77.0,
                state: 2,
                time_to_empty: 17400,
                time_to_full: 0,
                capacity: 84.69,
                cycles: 148,
                limit_supported: true,
                limit_on: false,
                limit_start: 75,
                limit_end: 80,
            }),
            lid_present: true,
            on_battery: true,
            modes: vec![
                "performance".into(),
                "balanced".into(),
                "power-saver".into(),
            ],
            active_mode: "power-saver".into(),
            degraded: String::new(),
            lid: "suspend-then-hibernate".into(),
            lid_plugged_in: String::new(),
            power_key: "poweroff".into(),
            can_hibernate: true,
        }
    }

    pub fn desktop() -> PowerState {
        PowerState {
            battery: None,
            lid_present: false,
            on_battery: false,
            modes: vec!["balanced".into(), "power-saver".into()],
            active_mode: "balanced".into(),
            lid: "suspend".into(),
            power_key: "poweroff".into(),
            can_hibernate: false,
            ..PowerState::default()
        }
    }
}

/// Whether the computer runs on AC power, from `/sys/class/power_supply`
/// (`root` in tests): a mains supply online, or no battery of its own (a
/// desktop). A peripheral's battery (a game controller, mouse or headset,
/// which the kernel marks `scope` = `Device`) isn't the computer's: Kyle's
/// desktop skipped its overnight update on Dec 11, 2026 as "on battery"
/// because of a Steam controller.
pub fn on_ac_power(root: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(root) else {
        return true;
    };
    let mut battery = false;
    for e in entries.flatten() {
        let read = |f: &str| {
            std::fs::read_to_string(e.path().join(f))
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        match read("type").as_str() {
            "Mains" if read("online") == "1" => return true,
            "Battery" if read("scope") != "Device" => battery = true,
            _ => {}
        }
    }
    !battery
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_both_ways_and_checked() {
        let f = PowerFile {
            lid: LidAction::Suspend,
            lid_plugged_in: LidAction::Ignore,
            power_key: KeyAction::Menu,
            hibernate_delay_minutes: 180,
            ..PowerFile::default()
        };
        let j = f.to_json();
        assert!(j.contains("\"lid-plugged-in\": \"ignore\""), "{j}");
        assert!(j.contains("\"power-key\": \"menu\""), "{j}");
        assert!(j.contains("\"hibernate-delay-minutes\": 180"), "{j}");
        assert!(j.contains("\"lid\": \"suspend\""), "{j}");
        assert_eq!(PowerFile::parse(&j).unwrap(), f);
        assert!(PowerFile::parse(&j.replace("180", "45")).is_err());
        assert!(PowerFile::parse(&j.replace("\"version\": 1", "\"version\": 2")).is_err());
        assert!(PowerFile::parse(&j.replace("\"suspend\"", "\"reboot\"")).is_err());
        assert!(PowerFile::parse("{").is_err());
        assert_eq!(
            f.words(),
            "closing the lid: Sleep on battery, Do nothing when plugged in; the power button: Show the power menu"
        );
        assert_eq!(
            PowerFile::default().words(),
            "closing the lid: Sleep, then hibernate; the power button: Power off; hibernate after 90 minutes of sleep"
        );
    }

    #[test]
    fn what_is_in_effect() {
        let mut s = testing::laptop();
        let e = s.in_effect(None);
        assert_eq!(e, PowerFile::default());
        s.power_key = "ignore".into();
        assert_eq!(s.in_effect(None).power_key, KeyAction::Ignore);
        let menu = PowerFile {
            power_key: KeyAction::Menu,
            hibernate_delay_minutes: 30,
            ..PowerFile::default()
        };
        assert_eq!(s.in_effect(Some(&menu)).power_key, KeyAction::Menu);
        assert_eq!(s.in_effect(Some(&menu)).hibernate_delay_minutes, 30);
        // logind wins over the file (a file not yet built in).
        s.power_key = "suspend".into();
        assert_eq!(s.in_effect(Some(&menu)).power_key, KeyAction::Suspend);
        s.lid_plugged_in = "lock".into();
        assert_eq!(s.in_effect(None).lid_plugged_in, LidAction::Lock);
        assert_eq!(s.in_effect(None).lid, LidAction::SuspendThenHibernate);
    }

    #[test]
    fn the_battery_in_words() {
        let b = testing::laptop().battery.unwrap();
        assert_eq!(b.level_words(), "77 %");
        assert_eq!(b.state_words(), "On battery, 4 hours 50 minutes left");
        assert_eq!(
            b.health_words().unwrap(),
            (
                "Worn".to_string(),
                "Holds 85 % of the charge it held when new, after 148 charge cycles".to_string()
            )
        );
        assert_eq!(
            b.limit_words(),
            "Stop charging at 80 %, start again below 75 %"
        );
        let charging = Battery {
            state: 1,
            time_to_full: 3600,
            capacity: 96.0,
            cycles: 0,
            ..b.clone()
        };
        assert_eq!(charging.state_words(), "Charging, 1 hour until full");
        assert_eq!(charging.health_words().unwrap().0, "Good");
        assert!(!charging.health_words().unwrap().1.contains("cycles"));
        let held = Battery {
            state: 5,
            limit_on: true,
            ..b.clone()
        };
        assert!(held.state_words().contains("stops at 80 %"));
        assert_eq!(duration_words(40), "1 minute");
        assert_eq!(duration_words(10), "less than a minute");
        assert_eq!(delay_words(90), "90 minutes");
        assert_eq!(delay_words(60), "1 hour");
        assert_eq!(delay_words(360), "6 hours");
    }

    #[test]
    fn modes_and_idle_in_words() {
        assert_eq!(mode_words("power-saver").0, "Power saver");
        assert_eq!(degraded_words(""), None);
        assert!(degraded_words("lap-detected").unwrap().contains("lap"));
        let s = |v: &str| Some(v.to_string());
        let idle = Idle::from_values(&[
            (s("true"), s("270.0")),
            (s("true\n"), s("600.0")),
            (s("false"), s("900.0")),
        ]);
        assert_eq!(
            idle,
            Idle {
                screen_off: Some(270),
                lock: Some(600),
                sleep: None
            }
        );
        let l = idle.lines();
        assert_eq!(l[0].1, "After 4 minutes 30 seconds");
        assert_eq!(l[1].1, "After 10 minutes");
        assert_eq!(l[2].1, "Off");
        assert_eq!(after_words(3600), "After 1 hour");
        assert_eq!(Idle::from_values(&[]), Idle::default());
    }

    #[test]
    fn a_controllers_battery_isnt_the_computers() {
        let root = std::env::temp_dir().join(format!("gimbal-power-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let supply = |name: &str, files: &[(&str, &str)]| {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            for (f, v) in files {
                std::fs::write(d.join(f), format!("{v}\n")).unwrap();
            }
        };
        // Kyle's desktop on Dec 11: only a Steam controller.
        supply(
            "steam-FXA996200563A",
            &[("type", "Battery"), ("scope", "Device"), ("status", "Full")],
        );
        assert!(on_ac_power(&root), "a desktop with a controller");
        // A laptop unplugged: its own battery has no scope file.
        supply("BAT1", &[("type", "Battery"), ("status", "Discharging")]);
        supply("ACAD", &[("type", "Mains"), ("online", "0")]);
        assert!(!on_ac_power(&root), "a laptop on battery");
        // Plugged in.
        supply("ACAD", &[("type", "Mains"), ("online", "1")]);
        assert!(on_ac_power(&root), "a laptop plugged in");
        // No power_supply folder at all.
        assert!(on_ac_power(&root.join("missing")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
