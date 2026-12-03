// SPDX-License-Identifier: GPL-3.0-or-later
//! Wi-Fi networks for the Wi-Fi page: what NetworkManager reports about each
//! access point and each saved connection, turned into rows. Adapted from
//! Gimbal Installer's `gi-core/src/wifi.rs` (same author, same licence).
//!
//! The flag values are NetworkManager's `NM80211ApFlags` and
//! `NM80211ApSecurityFlags` (libnm `nm-dbus-interface.h`, NetworkManager 1.58).

/// `NM_802_11_AP_FLAGS_PRIVACY`: the access point needs some kind of key.
const AP_PRIVACY: u32 = 0x1;
const KEY_MGMT_PSK: u32 = 0x100;
const KEY_MGMT_802_1X: u32 = 0x200;
const KEY_MGMT_SAE: u32 = 0x400;
const KEY_MGMT_OWE: u32 = 0x800;
const KEY_MGMT_OWE_TM: u32 = 0x1000;
const KEY_MGMT_EAP_SUITE_B_192: u32 = 0x2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// No password.
    Open,
    /// Opportunistic Wireless Encryption: no password, still encrypted.
    Owe,
    /// WPA/WPA2 personal (also WPA2/WPA3 mixed networks).
    Psk,
    /// WPA3 personal only.
    Sae,
    /// Old WEP. Not offered: NetworkManager can still join a saved one.
    Wep,
    /// WPA enterprise: a user name and password checked by a server, as on
    /// eduroam and most school and work networks.
    Enterprise,
}

impl Security {
    pub fn from_flags(flags: u32, wpa: u32, rsn: u32) -> Security {
        let both = wpa | rsn;
        if both & (KEY_MGMT_802_1X | KEY_MGMT_EAP_SUITE_B_192) != 0 {
            Security::Enterprise
        } else if both & KEY_MGMT_PSK != 0 {
            Security::Psk
        } else if rsn & KEY_MGMT_SAE != 0 {
            Security::Sae
        } else if rsn & (KEY_MGMT_OWE | KEY_MGMT_OWE_TM) != 0 {
            Security::Owe
        } else if flags & AP_PRIVACY != 0 {
            Security::Wep
        } else {
            Security::Open
        }
    }

    /// From a saved connection's `802-11-wireless-security.key-mgmt`
    /// (missing for an open network).
    pub fn from_key_mgmt(key_mgmt: Option<&str>) -> Security {
        match key_mgmt {
            None => Security::Open,
            Some("owe") => Security::Owe,
            Some("wpa-psk") => Security::Psk,
            Some("sae") => Security::Sae,
            Some("wpa-eap" | "wpa-eap-suite-b-192" | "ieee8021x") => Security::Enterprise,
            Some(_) => Security::Wep,
        }
    }

    /// A personal network's password (WPA/WPA2/WPA3).
    pub fn needs_password(self) -> bool {
        matches!(self, Security::Psk | Security::Sae)
    }

    /// Whether Gimbal Manager can set up a new connection to it.
    pub fn supported(self) -> bool {
        self != Security::Wep
    }

    pub fn secured(self) -> bool {
        self != Security::Open
    }

    /// `802-11-wireless-security.key-mgmt`, or `None` for an open network
    /// (no security section at all).
    pub fn key_mgmt(self) -> Option<&'static str> {
        match self {
            Security::Open => None,
            Security::Owe => Some("owe"),
            Security::Psk => Some("wpa-psk"),
            Security::Sae => Some("sae"),
            Security::Wep => Some("none"),
            Security::Enterprise => Some("wpa-eap"),
        }
    }
}

/// One access point as NetworkManager reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct AccessPoint {
    /// The D-Bus object path, used to connect to this one.
    pub path: String,
    pub ssid: Vec<u8>,
    /// 0–100.
    pub strength: u8,
    pub flags: u32,
    pub wpa_flags: u32,
    pub rsn_flags: u32,
}

/// One saved Wi-Fi connection (a NetworkManager connection profile).
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    /// The D-Bus object path of the `Settings.Connection`.
    pub path: String,
    /// `connection.id`, what NetworkManager and other tools call it.
    pub id: String,
    pub ssid: Vec<u8>,
    pub security: Security,
    pub autoconnect: bool,
}

impl Saved {
    pub fn name(&self) -> String {
        ssid_name(&self.ssid).unwrap_or_else(|| self.id.clone())
    }
}

/// One row on the Wi-Fi page: a network in range.
#[derive(Debug, Clone, PartialEq)]
pub struct Network {
    pub name: String,
    pub strength: u8,
    pub security: Security,
    /// The strongest access point with this name.
    pub ap_path: String,
    pub connected: bool,
    /// The saved connection for this name, if there is one.
    pub saved: Option<Saved>,
}

/// The page's two lists.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lists {
    /// Networks in range: connected first, then strongest, then by name.
    pub in_range: Vec<Network>,
    /// Saved networks that aren't in range, by name, so they can be forgotten.
    pub out_of_range: Vec<Saved>,
}

/// An SSID as text, or `None` for a hidden network (empty or all zero bytes).
pub fn ssid_name(ssid: &[u8]) -> Option<String> {
    if ssid.is_empty() || ssid.iter().all(|b| *b == 0) {
        return None;
    }
    let name = String::from_utf8_lossy(ssid).trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// One row per network name: the strongest access point wins, and a name
/// counts as connected when any of its access points is the active one.
/// Hidden networks (no name) are left out; "Connect to hidden network" covers
/// them. A saved connection is matched by its SSID bytes.
pub fn lists(aps: &[AccessPoint], active_ap: Option<&str>, saved: &[Saved]) -> Lists {
    let mut in_range: Vec<Network> = Vec::new();
    for ap in aps {
        let Some(name) = ssid_name(&ap.ssid) else {
            continue;
        };
        let connected = active_ap == Some(ap.path.as_str());
        let security = Security::from_flags(ap.flags, ap.wpa_flags, ap.rsn_flags);
        match in_range.iter_mut().find(|n| n.name == name) {
            Some(n) => {
                if ap.strength > n.strength {
                    n.strength = ap.strength;
                    n.ap_path = ap.path.clone();
                    n.security = security;
                }
                n.connected |= connected;
            }
            None => {
                let saved = saved.iter().find(|s| s.ssid == ap.ssid).cloned();
                in_range.push(Network {
                    name,
                    strength: ap.strength,
                    security,
                    ap_path: ap.path.clone(),
                    connected,
                    saved,
                });
            }
        }
    }
    sort(&mut in_range);
    let mut out_of_range: Vec<Saved> = saved
        .iter()
        .filter(|s| !aps.iter().any(|ap| ap.ssid == s.ssid))
        .cloned()
        .collect();
    out_of_range.sort_by_key(|s| s.name().to_lowercase());
    // Two profiles for one network (NetworkManager allows it) show once.
    out_of_range.dedup_by(|a, b| a.ssid == b.ssid);
    Lists {
        in_range,
        out_of_range,
    }
}

/// Connected first, then strongest, then by name.
pub fn sort(networks: &mut [Network]) {
    networks.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(b.strength.cmp(&a.strength))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// The symbolic icon for a signal strength, as GNOME's network menu uses.
pub fn signal_icon(strength: u8) -> &'static str {
    match strength {
        0..=24 => "network-wireless-signal-weak-symbolic",
        25..=49 => "network-wireless-signal-ok-symbolic",
        50..=74 => "network-wireless-signal-good-symbolic",
        _ => "network-wireless-signal-excellent-symbolic",
    }
}

/// The row's second line.
pub fn subtitle(n: &Network) -> &'static str {
    if n.connected {
        "Connected"
    } else if n.saved.is_some() {
        "Saved"
    } else {
        match n.security {
            Security::Open => "Open network",
            Security::Owe => "Open, encrypted",
            Security::Psk | Security::Sae => "Needs a password",
            Security::Enterprise => "School or work login",
            Security::Wep => "Old WEP security, not supported",
        }
    }
}

/// WPA passwords are 8–63 characters, or 64 hex digits.
pub fn check_password(password: &str) -> Result<(), String> {
    let n = password.chars().count();
    if n < 8 {
        Err("Wi-Fi passwords are at least 8 characters.".to_string())
    } else if n > 64 {
        Err("That's longer than a Wi-Fi password can be.".to_string())
    } else {
        Ok(())
    }
}

/// A network name typed for a hidden network: 1–32 bytes.
pub fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        Err("Type the network's name.".to_string())
    } else if name.len() > 32 {
        Err("Network names are at most 32 bytes.".to_string())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ap(path: &str, ssid: &str, strength: u8, rsn: u32) -> AccessPoint {
        AccessPoint {
            path: path.into(),
            ssid: ssid.as_bytes().to_vec(),
            strength,
            flags: if rsn != 0 { AP_PRIVACY } else { 0 },
            wpa_flags: 0,
            rsn_flags: rsn,
        }
    }

    fn saved(path: &str, ssid: &str, security: Security) -> Saved {
        Saved {
            path: path.into(),
            id: ssid.into(),
            ssid: ssid.as_bytes().to_vec(),
            security,
            autoconnect: true,
        }
    }

    #[test]
    fn security_from_networkmanager_flags() {
        assert_eq!(Security::from_flags(0, 0, 0), Security::Open);
        assert_eq!(Security::from_flags(1, 0, KEY_MGMT_PSK), Security::Psk);
        assert_eq!(
            Security::from_flags(1, 0, KEY_MGMT_PSK | KEY_MGMT_SAE),
            Security::Psk
        );
        assert_eq!(Security::from_flags(1, 0, KEY_MGMT_SAE), Security::Sae);
        assert_eq!(Security::from_flags(0, 0, KEY_MGMT_OWE), Security::Owe);
        assert_eq!(Security::from_flags(1, 0, 0), Security::Wep);
        assert_eq!(
            Security::from_flags(1, KEY_MGMT_802_1X, KEY_MGMT_802_1X),
            Security::Enterprise
        );
        assert!(Security::Enterprise.supported() && !Security::Wep.supported());
        assert_eq!(Security::Enterprise.key_mgmt(), Some("wpa-eap"));
    }

    #[test]
    fn security_from_a_saved_profile() {
        assert_eq!(Security::from_key_mgmt(None), Security::Open);
        assert_eq!(Security::from_key_mgmt(Some("wpa-psk")), Security::Psk);
        assert_eq!(
            Security::from_key_mgmt(Some("wpa-eap")),
            Security::Enterprise
        );
        assert_eq!(Security::from_key_mgmt(Some("none")), Security::Wep);
    }

    #[test]
    fn one_row_per_name_connected_first_then_strongest() {
        let aps = [
            ap("/ap/1", "Home", 40, KEY_MGMT_PSK),
            ap("/ap/2", "Home", 80, KEY_MGMT_PSK),
            ap("/ap/3", "Cafe", 90, 0),
            ap("/ap/4", "", 99, 0),
            ap("/ap/5", "eduroam", 20, KEY_MGMT_802_1X),
            ap("/ap/6", "Office", 10, KEY_MGMT_PSK),
        ];
        let l = lists(&aps, Some("/ap/6"), &[]);
        let names: Vec<_> = l.in_range.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["Office", "Cafe", "Home", "eduroam"]);
        let home = &l.in_range[2];
        assert_eq!((home.strength, home.ap_path.as_str()), (80, "/ap/2"));
        assert_eq!(subtitle(&l.in_range[0]), "Connected");
        assert_eq!(subtitle(&l.in_range[1]), "Open network");
        assert_eq!(subtitle(home), "Needs a password");
        assert_eq!(subtitle(&l.in_range[3]), "School or work login");
    }

    #[test]
    fn saved_networks_match_by_ssid_and_the_rest_are_out_of_range() {
        let aps = [ap("/ap/1", "Home", 60, KEY_MGMT_PSK)];
        let saved = [
            saved("/s/2", "Work", Security::Psk),
            saved("/s/1", "Home", Security::Psk),
            saved("/s/3", "airport", Security::Open),
            saved("/s/4", "Work", Security::Psk),
        ];
        let l = lists(&aps, None, &saved);
        assert_eq!(
            l.in_range[0].saved.as_ref().map(|s| s.path.as_str()),
            Some("/s/1")
        );
        assert_eq!(subtitle(&l.in_range[0]), "Saved");
        let out: Vec<_> = l.out_of_range.iter().map(Saved::name).collect();
        assert_eq!(out, ["airport", "Work"]);
    }

    #[test]
    fn hidden_names_and_checks() {
        assert_eq!(ssid_name(&[0, 0, 0]), None);
        assert_eq!(ssid_name(b""), None);
        assert_eq!(ssid_name(b" eduroam "), Some("eduroam".to_string()));
        assert!(check_password("short").is_err());
        assert!(check_password("long enough").is_ok());
        assert!(check_password(&"x".repeat(65)).is_err());
        assert!(check_name("  ").is_err());
        assert!(check_name(&"n".repeat(33)).is_err());
        assert!(check_name("Lab").is_ok());
        assert_eq!(signal_icon(10), "network-wireless-signal-weak-symbolic");
    }
}
