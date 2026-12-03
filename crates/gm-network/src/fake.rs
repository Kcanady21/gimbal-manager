// SPDX-License-Identifier: GPL-3.0-or-later
//! A text file that stands in for NetworkManager, for the UI tests and for
//! trying the page without touching the real Wi-Fi.
//!
//! One line each:
//! - `radio-off` (Wi-Fi switched off) or `no-device` (no Wi-Fi card);
//! - `ap|NAME|STRENGTH|SECURITY|CONNECTED`: a network in range, SECURITY one of
//!   `open owe psk sae wep enterprise`, CONNECTED `1` or `0`;
//! - `saved|NAME|SECURITY|AUTOCONNECT`: a saved connection.
//!
//! What it accepts: the personal password `correct horse`; the enterprise
//! login `ada@school.edu` with `correct horse`; a hidden network only if an
//! `ap` line with its name exists. A successful join marks the network
//! connected (and nothing else) and saves it.

use std::path::Path;

use gm_core::failure::Failure;
use gm_core::settings::Join;
use gm_core::wifi::{self, AccessPoint, Saved, Security};

use crate::{State, Target};

/// The password the fake accepts.
pub const PASSWORD: &str = "correct horse";
/// The enterprise user name the fake accepts.
pub const USER: &str = "ada@school.edu";

fn security(word: &str) -> Security {
    match word {
        "open" => Security::Open,
        "owe" => Security::Owe,
        "psk" => Security::Psk,
        "sae" => Security::Sae,
        "wep" => Security::Wep,
        _ => Security::Enterprise,
    }
}

fn word(s: Security) -> &'static str {
    match s {
        Security::Open => "open",
        Security::Owe => "owe",
        Security::Psk => "psk",
        Security::Sae => "sae",
        Security::Wep => "wep",
        Security::Enterprise => "enterprise",
    }
}

/// Flags for an access point of this security, as NetworkManager reports.
fn flags(s: Security) -> (u32, u32) {
    match s {
        Security::Open => (0, 0),
        Security::Owe => (0, 0x800),
        Security::Psk => (1, 0x100),
        Security::Sae => (1, 0x400),
        Security::Wep => (1, 0),
        Security::Enterprise => (1, 0x200),
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| e.to_string())
}

fn saved_path(name: &str) -> String {
    format!("/fake/saved/{name}")
}

pub fn state(path: &Path) -> State {
    let text = read(path);
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let enabled = !lines.contains(&"radio-off");
    let no_device = lines.contains(&"no-device");
    let mut aps = Vec::new();
    let mut active = None;
    let mut saved = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let f: Vec<&str> = line.split('|').collect();
        match f.as_slice() {
            ["ap", name, strength, sec, connected] if enabled && !no_device => {
                let (fl, rsn) = flags(security(sec));
                let ap_path = format!("/fake/ap/{i}");
                if *connected == "1" {
                    active = Some(ap_path.clone());
                }
                aps.push(AccessPoint {
                    path: ap_path,
                    ssid: name.as_bytes().to_vec(),
                    strength: strength.parse().unwrap_or(0),
                    flags: fl,
                    wpa_flags: 0,
                    rsn_flags: rsn,
                });
            }
            ["saved", name, sec, auto] => saved.push(Saved {
                path: saved_path(name),
                id: name.to_string(),
                ssid: name.as_bytes().to_vec(),
                security: security(sec),
                autoconnect: *auto == "1",
            }),
            _ => {}
        }
    }
    State {
        enabled,
        no_device,
        lists: wifi::lists(&aps, active.as_deref(), &saved),
    }
}

pub fn set_enabled(path: &Path, on: bool) -> Result<(), String> {
    let text = read(path);
    let mut lines: Vec<&str> = text.lines().filter(|l| l.trim() != "radio-off").collect();
    if !on {
        lines.insert(0, "radio-off");
    }
    write(path, &(lines.join("\n") + "\n"))
}

pub fn connect(path: &Path, target: &Target) -> Result<(), Failure> {
    let name = target.name();
    let text = read(path);
    let in_range = text.lines().any(|l| l.starts_with(&format!("ap|{name}|")));
    let (ok, sec, kind_fail) = match target {
        Target::Saved(s) => (in_range, s.security, Failure::NotFound),
        Target::New { join, ap_path, .. } => {
            if ap_path.is_none() && !in_range {
                return Err(Failure::NotFound);
            }
            match join {
                Join::Open => (true, Security::Open, Failure::Other),
                Join::Owe => (true, Security::Owe, Failure::Other),
                Join::Personal { security, password } => {
                    (password == PASSWORD, *security, Failure::WrongPassword)
                }
                Join::Enterprise(e) => (
                    e.user.trim() == USER && e.password == PASSWORD,
                    Security::Enterprise,
                    Failure::Login,
                ),
            }
        }
    };
    if !ok {
        return Err(kind_fail);
    }
    // Connected: only this network, and it is saved.
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('|').collect();
        match f.as_slice() {
            ["ap", n, strength, s, _] => {
                let c = if *n == name { "1" } else { "0" };
                out.push(format!("ap|{n}|{strength}|{s}|{c}"));
            }
            _ => out.push(line.to_string()),
        }
    }
    if !text
        .lines()
        .any(|l| l.starts_with(&format!("saved|{name}|")))
    {
        out.push(format!("saved|{name}|{}|1", word(sec)));
    }
    write(path, &(out.join("\n") + "\n")).map_err(|_| Failure::Other)
}

pub fn forget(path: &Path, saved: &Saved) -> Result<(), String> {
    let name = saved.name();
    let text = read(path);
    let out: Vec<String> = text
        .lines()
        .filter(|l| !l.starts_with(&format!("saved|{name}|")))
        .map(|l| {
            // Forgetting the connected network also disconnects it.
            let f: Vec<&str> = l.split('|').collect();
            match f.as_slice() {
                ["ap", n, strength, s, _] if *n == name => format!("ap|{n}|{strength}|{s}|0"),
                _ => l.to_string(),
            }
        })
        .collect();
    write(path, &(out.join("\n") + "\n"))
}

pub fn set_autoconnect(path: &Path, saved: &Saved, on: bool) -> Result<(), String> {
    let name = saved.name();
    let text = read(path);
    let out: Vec<String> = text
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            match f.as_slice() {
                ["saved", n, s, _] if *n == name => {
                    format!("saved|{n}|{s}|{}", if on { 1 } else { 0 })
                }
                _ => l.to_string(),
            }
        })
        .collect();
    write(path, &(out.join("\n") + "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::settings::Enterprise;

    fn file(text: &str) -> std::path::PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!(
            "gimbal-manager-fake-{}-{unique}",
            std::process::id()
        ));
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn the_fake_joins_saves_forgets_and_switches_off() {
        let p = file("ap|eduroam|70|enterprise|0\nap|Home|50|psk|0\nsaved|Old|psk|1\n");
        let s = state(&p);
        assert!(s.enabled && !s.no_device);
        assert_eq!(s.lists.in_range.len(), 2);
        assert_eq!(s.lists.out_of_range[0].name(), "Old");

        let join = |user: &str| Target::New {
            ssid: b"eduroam".to_vec(),
            ap_path: Some("/fake/ap/0".into()),
            join: Join::Enterprise(Enterprise {
                user: user.into(),
                password: PASSWORD.into(),
                ..Enterprise::default()
            }),
        };
        assert_eq!(connect(&p, &join("bob@school.edu")), Err(Failure::Login));
        connect(&p, &join(USER)).unwrap();
        let s = state(&p);
        assert!(s.lists.in_range[0].connected);
        let saved = s.lists.in_range[0].saved.clone().unwrap();
        assert_eq!(saved.security, Security::Enterprise);

        set_autoconnect(&p, &saved, false).unwrap();
        assert!(
            !state(&p).lists.in_range[0]
                .saved
                .as_ref()
                .unwrap()
                .autoconnect
        );
        forget(&p, &saved).unwrap();
        let s = state(&p);
        let eduroam = s
            .lists
            .in_range
            .iter()
            .find(|n| n.name == "eduroam")
            .unwrap();
        assert!(!eduroam.connected && eduroam.saved.is_none());

        let hidden = Target::New {
            ssid: b"Lab".to_vec(),
            ap_path: None,
            join: Join::Open,
        };
        assert_eq!(connect(&p, &hidden), Err(Failure::NotFound));

        set_enabled(&p, false).unwrap();
        assert!(!state(&p).enabled);
        assert!(state(&p).lists.in_range.is_empty());
        set_enabled(&p, true).unwrap();
        assert!(state(&p).enabled);
        let _ = std::fs::remove_file(&p);
    }
}
