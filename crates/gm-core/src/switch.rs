// SPDX-License-Identifier: GPL-3.0-or-later
//! A switch that happened but left some services not started
//! (gimbal-manager-prompts/M3-drives.md, found in the build VM). NixOS's
//! switch then ends with status 4 and prints "the following units failed:
//! …". The change is in: the running system is the new one, so gimbald keeps
//! the files that describe it and says which services didn't start, rather
//! than putting the old files back and calling the change failed. A build
//! that fails never gets that far, so it never prints the line.

use crate::drives::{self, DrivesFile};

/// The units in a "the following units failed: a.service, b.service"
/// line, if it is one.
pub fn failed_units(line: &str) -> Option<Vec<String>> {
    let (_, rest) = line.split_once("the following units failed:")?;
    let units: Vec<String> = rest
        .split([',', ' '])
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(String::from)
        .collect();
    (!units.is_empty()).then_some(units)
}

/// systemd's escaping in unit names undone (`\x2d` → `-`).
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("\\x") {
        out.push_str(&rest[..i]);
        let hex = rest.get(i + 2..i + 4).unwrap_or("");
        match u8::from_str_radix(hex, 16) {
            Ok(b) if hex.len() == 2 => {
                out.push(b as char);
                rest = &rest[i + 4..];
            }
            _ => {
                out.push_str("\\x");
                rest = &rest[i + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The system a switch log line names: `switching to system configuration
/// /nix/store/…-nixos-system-…` (also the line ending in `failed (status 4)`).
pub fn switching_to(line: &str) -> Option<&str> {
    let rest = line
        .trim()
        .strip_prefix("switching to system configuration ")?;
    let path = rest.split_whitespace().next()?;
    path.starts_with('/').then_some(path)
}

/// When the switch ended with an error after the new system was in place
/// (activation steps that didn't finish, e.g. a user manager going away):
/// the change is kept and the message says so.
pub const ROUGH_SWITCH: &str = "Some parts of the system didn't restart cleanly, but the change is in place. The details are under Details.";

/// What the job's message adds, in plain words: an encrypted drive of
/// Settings → Drives whose unlock step failed is named (its password wasn't
/// given); any other unit is listed.
pub fn failed_words(units: &[String], file: &DrivesFile) -> String {
    let mut locked = Vec::new();
    let mut others = Vec::new();
    for u in units {
        let drive = u
            .strip_prefix("systemd-cryptsetup@")
            .and_then(|r| r.strip_suffix(".service"))
            .map(unescape)
            .and_then(|name| file.drives.iter().find(|d| drives::mapper_name(d) == name));
        match drive {
            Some(d) => locked.push(d.label.clone()),
            None => others.push(u.clone()),
        }
    }
    let mut words = Vec::new();
    for label in locked {
        words.push(format!(
            "{label} is locked: its password wasn't given. Unlock it in Settings → Drives."
        ));
    }
    if !others.is_empty() {
        words.push(format!(
            "Some services didn't start: {}. Restarting the computer may fix this; the details are under Details.",
            others.join(", ")
        ));
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drives::Drive;

    #[test]
    fn the_failed_units_line_is_read() {
        assert_eq!(
            failed_units(
                "warning: the following units failed: systemd-cryptsetup@gimbal\\x2d11794ad0.service"
            ),
            Some(vec![
                "systemd-cryptsetup@gimbal\\x2d11794ad0.service".into()
            ])
        );
        assert_eq!(
            failed_units("warning: the following units failed: a.service, b.mount").unwrap(),
            vec!["a.service", "b.mount"]
        );
        assert_eq!(failed_units("building '/nix/store/x.drv'..."), None);
        assert_eq!(failed_units("the following units failed:"), None);
    }

    #[test]
    fn a_locked_drive_is_named_and_others_listed() {
        let mut file = DrivesFile::parse(None).unwrap();
        file.upsert(Drive {
            uuid: "11794ad0-8a98-4692-846e-02e11e7a26fc".into(),
            label: "Vault".into(),
            encrypted: true,
            ..Drive::default()
        });
        let units = vec![
            "systemd-cryptsetup@gimbal\\x2d11794ad0.service".to_string(),
            "foo.service".to_string(),
        ];
        assert_eq!(
            failed_words(&units, &file),
            "Vault is locked: its password wasn't given. Unlock it in Settings → Drives. Some services didn't start: foo.service. Restarting the computer may fix this; the details are under Details."
        );
        assert_eq!(unescape("gimbal\\x2dabc\\xZZ"), "gimbal-abc\\xZZ");
    }

    #[test]
    fn the_system_a_switch_names() {
        assert_eq!(
            switching_to("switching to system configuration /nix/store/abc-nixos-system-x"),
            Some("/nix/store/abc-nixos-system-x")
        );
        assert_eq!(
            switching_to(
                "switching to system configuration /nix/store/abc-nixos-system-x failed (status 4)"
            ),
            Some("/nix/store/abc-nixos-system-x")
        );
        assert_eq!(switching_to("activating the configuration..."), None);
    }
}
