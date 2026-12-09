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

/// What stopped a build before anything was built: Nix refused a package
/// or a check inside one failed while it read the configuration. Trying
/// again, in compatibility mode or otherwise, can't help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocker {
    /// The package, without its version (`discord-unwrapped`).
    pub name: String,
    /// Why, in plain words, after "the build stopped at NAME: ".
    pub why: &'static str,
}

impl Blocker {
    /// "The build stopped at discord-unwrapped: it's unfree, and Gimbal OS
    /// hasn't allowed it."
    pub fn sentence(&self) -> String {
        format!("The build stopped at {}: {}.", self.name, self.why)
    }
}

/// A `name-version` from Nix's messages, without the version: everything
/// before the last `-` that starts a version (a digit).
fn without_version(full: &str) -> &str {
    let b = full.as_bytes();
    (1..b.len())
        .rev()
        .find(|&i| b[i - 1] == b'-' && b[i].is_ascii_digit())
        .map_or(full, |i| &full[..i - 1])
}

/// The package a Nix file under `pkgs/` belongs to: the folder holding
/// `package.nix` or `default.nix`.
fn package_of(location: &str) -> Option<&str> {
    let (_, rest) = location.split_once("/pkgs/")?;
    let path = rest.split(':').next()?;
    let parts: Vec<&str> = path.split('/').collect();
    let n = parts.len();
    (n >= 2).then(|| parts[n - 2]).filter(|p| !p.is_empty())
}

/// What stopped a failed build, from its output, when it stopped while
/// Nix read the configuration (see `Blocker`).
pub fn blocker(lines: &[String]) -> Option<Blocker> {
    for (i, line) in lines.iter().enumerate() {
        if let Some((_, rest)) = line.split_once("Refusing to evaluate package '") {
            let full = rest.split('\'').next().unwrap_or("");
            let why = if rest.contains("unfree license") {
                "it's unfree, and Gimbal OS hasn't allowed it"
            } else if rest.contains("marked as insecure") {
                "this Gimbal OS version marks it insecure"
            } else if rest.contains("marked as broken") {
                "this Gimbal OS version marks it broken"
            } else if rest.contains("not available on the requested hostPlatform")
                || rest.contains("not supported on")
            {
                "it isn't available for this computer"
            } else {
                "Nix refused it"
            };
            return Some(Blocker {
                name: without_version(full).to_string(),
                why,
            });
        }
        if line.contains("error: assertion") && line.contains("failed") {
            let name = lines[i..]
                .iter()
                .take(4)
                .find_map(|l| package_of(l))
                .unwrap_or("a package");
            return Some(Blocker {
                name: name.to_string(),
                why: "a check in it fails in this Gimbal OS version",
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_stopped_a_build_is_named() {
        let lines = |t: &str| t.lines().map(String::from).collect::<Vec<_>>();
        // Kyle's desktop, Dec 9: the welcome's Discord, RStudio and Zotero.
        let discord = lines(
            "building the system configuration...\nerror:\n       error: Refusing to evaluate package 'discord-unwrapped-1.0.168' in /nix/store/x-source/pkgs/by-name/di/discord/metadata.nix:68 because it has an unfree license (‘unfree’)",
        );
        let b = blocker(&discord).unwrap();
        assert_eq!(b.name, "discord-unwrapped");
        assert_eq!(
            b.sentence(),
            "The build stopped at discord-unwrapped: it's unfree, and Gimbal OS hasn't allowed it."
        );
        let quarto = lines(
            "       error: assertion '((lib).versionOlder (pandoc).version \"3.8\")' failed\n       at «github:NixOS/nixpkgs/8ce6465»/pkgs/by-name/qu/quarto/package.nix:65:7:",
        );
        assert_eq!(
            blocker(&quarto).unwrap().sentence(),
            "The build stopped at quarto: a check in it fails in this Gimbal OS version."
        );
        let zotero = lines(
            "error: Refusing to evaluate package 'firefox-esr-140-bin-unwrapped-140.17.0esr' in /nix/store/x/pkgs/by-name/zo/zotero/firefox-esr-140-bin.nix:121 because it is marked as insecure",
        );
        assert_eq!(
            blocker(&zotero).unwrap().name,
            "firefox-esr-140-bin-unwrapped"
        );
        assert_eq!(without_version("steam-1.0.0.87"), "steam");
        assert_eq!(without_version("plain"), "plain");
        // A build that failed while building isn't a blocker.
        assert_eq!(
            blocker(&lines(
                "error: builder for 'broken' failed with exit code 1"
            )),
            None
        );
    }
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
