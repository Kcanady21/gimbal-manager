// SPDX-License-Identifier: GPL-3.0-or-later
//! The NetworkManager connection settings for a new Wi-Fi connection, as
//! plain data. `gm-network` turns them into the D-Bus `a{sa{sv}}`.
//!
//! Setting and property names: NetworkManager's `nm-settings(5)` (1.58):
//! `connection`, `802-11-wireless`, `802-11-wireless-security`, `802-1x`.

use std::collections::BTreeMap;

use crate::wifi::Security;

/// One property value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Str(String),
    Bool(bool),
    Bytes(Vec<u8>),
    StrList(Vec<String>),
    /// `u` (M10: WireGuard's port and keepalive, prefixes).
    U32(u32),
    /// `au` (IPv4 DNS servers, network byte order as NetworkManager wants).
    U32List(Vec<u32>),
    /// `a{ss}` (a VPN's `data` and `secrets`).
    StrMap(BTreeMap<String, String>),
    /// `aa{sv}` (addresses, WireGuard peers).
    Dicts(Vec<BTreeMap<String, Value>>),
}

/// setting name -> property name -> value.
pub type Settings = BTreeMap<String, BTreeMap<String, Value>>;

/// EAP method for an enterprise network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    /// PEAP: what eduroam schools use most.
    #[default]
    Peap,
    Ttls,
}

/// The method inside the PEAP or TTLS tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Inner {
    #[default]
    Mschapv2,
    /// TTLS only.
    Pap,
}

/// How the network's login server is checked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Ca {
    /// The system's certificate list (NetworkManager's `system-ca-certs`).
    #[default]
    System,
    /// A certificate the school gives out, read from its file by the app and
    /// passed as data (DER). Not a path: NixOS runs wpa_supplicant sandboxed
    /// (`PrivateTmp`, `ProtectSystem=strict`, only `/etc` and `/nix/store`
    /// bound), so it can't open a file in /tmp or the home folder (found in
    /// the build VM, Dec 3).
    Certificate {
        /// The file's name, shown on the form.
        name: String,
        der: Vec<u8>,
    },
    /// No check. Anyone nearby could pose as the network and collect the
    /// password; the form warns.
    DontCheck,
}

/// The eduroam form (scope G4): school email or user name, password, and the
/// Advanced section. Empty `anonymous` and `domain` mean "work it out from the
/// user name".
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Enterprise {
    pub user: String,
    pub password: String,
    pub method: Method,
    pub inner: Inner,
    pub anonymous: String,
    pub domain: String,
    pub ca: Ca,
}

/// The part after the `@` of `you@school.edu`, when there is one.
pub fn realm(user: &str) -> Option<&str> {
    let (_, realm) = user.trim().rsplit_once('@')?;
    (!realm.is_empty() && realm.contains('.') && !realm.contains(char::is_whitespace))
        .then_some(realm)
}

impl Enterprise {
    /// The outer identity sent before the tunnel is up, so the user name
    /// stays private: `anonymous@school.edu`, as eduroam recommends. Without
    /// a realm, none (the real name is used).
    pub fn anonymous_identity(&self) -> Option<String> {
        let typed = self.anonymous.trim();
        if !typed.is_empty() {
            return Some(typed.to_string());
        }
        realm(&self.user).map(|r| format!("anonymous@{r}"))
    }

    /// The server certificate must belong to this domain (NetworkManager's
    /// `domain-suffix-match`): the school's, from the user name by default.
    pub fn server_domain(&self) -> Option<String> {
        let typed = self.domain.trim();
        if !typed.is_empty() {
            return Some(typed.to_string());
        }
        realm(&self.user).map(str::to_string)
    }

    pub fn check(&self) -> Result<(), String> {
        if self.user.trim().is_empty() {
            return Err("Type your email or user name.".to_string());
        }
        if self.password.is_empty() {
            return Err("Type your password.".to_string());
        }
        if self.method == Method::Peap && self.inner == Inner::Pap {
            return Err("PEAP needs MSCHAPv2. Choose TTLS for PAP.".to_string());
        }
        match &self.ca {
            Ca::System if self.server_domain().is_none() => Err(
                "Without a domain in the user name, type the server domain under Advanced, so the network's server can be checked."
                    .to_string(),
            ),
            Ca::Certificate { der, .. } if der.is_empty() => {
                Err("Choose the certificate file again.".to_string())
            }
            _ => Ok(()),
        }
    }
}

/// What kind of network a new connection is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Join {
    Open,
    Owe,
    /// WPA/WPA2 or WPA3 personal.
    Personal {
        security: Security,
        password: String,
    },
    Enterprise(Enterprise),
}

/// A certificate file's contents as DER, the form NetworkManager takes as a
/// "blob" (`802-1x.ca-cert` bytes without a `file://` prefix). Takes DER as
/// is, or the first certificate of a PEM file.
pub fn certificate_der(file: &[u8]) -> Result<Vec<u8>, String> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let not_a_cert = || "That file isn't a certificate (PEM or DER).".to_string();
    // DER: an ASN.1 SEQUENCE.
    if file.first() == Some(&0x30) {
        return Ok(file.to_vec());
    }
    let text = std::str::from_utf8(file).map_err(|_| not_a_cert())?;
    let start = text.find(BEGIN).ok_or_else(not_a_cert)? + BEGIN.len();
    let end = text[start..].find(END).ok_or_else(not_a_cert)? + start;
    let der = base64(&text[start..end]).ok_or_else(not_a_cert)?;
    if der.first() == Some(&0x30) {
        Ok(der)
    } else {
        Err(not_a_cert())
    }
}

/// Standard base64, ignoring whitespace. `None` on anything else.
fn base64(text: &str) -> Option<Vec<u8>> {
    fn value(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    }
    let clean: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    let body = clean
        .strip_suffix(b"==")
        .or_else(|| clean.strip_suffix(b"="))
        .unwrap_or(&clean);
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in body {
        acc = (acc << 6) | value(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The settings for a new connection to `ssid`. `hidden` adds
/// `802-11-wireless.hidden` so NetworkManager probes for it by name.
pub fn new_connection(ssid: &[u8], join: &Join, hidden: bool) -> Settings {
    let mut settings = Settings::new();
    let mut put = |setting: &str, key: &str, value: Value| {
        settings
            .entry(setting.to_string())
            .or_default()
            .insert(key.to_string(), value);
    };
    put(
        "connection",
        "id",
        Value::Str(String::from_utf8_lossy(ssid).to_string()),
    );
    put("connection", "type", Value::Str("802-11-wireless".into()));
    put("802-11-wireless", "ssid", Value::Bytes(ssid.to_vec()));
    put(
        "802-11-wireless",
        "mode",
        Value::Str("infrastructure".into()),
    );
    if hidden {
        put("802-11-wireless", "hidden", Value::Bool(true));
    }
    match join {
        Join::Open => {}
        Join::Owe => put(
            "802-11-wireless-security",
            "key-mgmt",
            Value::Str("owe".into()),
        ),
        Join::Personal { security, password } => {
            let key_mgmt = security.key_mgmt().unwrap_or("wpa-psk");
            put(
                "802-11-wireless-security",
                "key-mgmt",
                Value::Str(key_mgmt.into()),
            );
            put(
                "802-11-wireless-security",
                "psk",
                Value::Str(password.clone()),
            );
        }
        Join::Enterprise(e) => {
            put(
                "802-11-wireless-security",
                "key-mgmt",
                Value::Str("wpa-eap".into()),
            );
            let method = match e.method {
                Method::Peap => "peap",
                Method::Ttls => "ttls",
            };
            put("802-1x", "eap", Value::StrList(vec![method.into()]));
            put("802-1x", "identity", Value::Str(e.user.trim().into()));
            put("802-1x", "password", Value::Str(e.password.clone()));
            let inner = match e.inner {
                Inner::Mschapv2 => "mschapv2",
                Inner::Pap => "pap",
            };
            put("802-1x", "phase2-auth", Value::Str(inner.into()));
            if let Some(anonymous) = e.anonymous_identity() {
                put("802-1x", "anonymous-identity", Value::Str(anonymous));
            }
            match &e.ca {
                Ca::System => {
                    put("802-1x", "system-ca-certs", Value::Bool(true));
                }
                Ca::Certificate { der, .. } => {
                    put("802-1x", "ca-cert", Value::Bytes(der.clone()));
                }
                Ca::DontCheck => {}
            }
            if e.ca != Ca::DontCheck
                && let Some(domain) = e.server_domain()
            {
                put("802-1x", "domain-suffix-match", Value::Str(domain));
            }
        }
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(s: &'a Settings, setting: &str, key: &str) -> Option<&'a Value> {
        s.get(setting)?.get(key)
    }

    fn eduroam() -> Enterprise {
        Enterprise {
            user: " ada@school.edu ".into(),
            password: "correct horse".into(),
            ..Enterprise::default()
        }
    }

    #[test]
    fn realm_and_the_derived_identity_and_domain() {
        assert_eq!(realm("ada@school.edu"), Some("school.edu"));
        assert_eq!(realm("ada"), None);
        assert_eq!(realm("ada@localhost"), None);
        assert_eq!(realm("ada@"), None);
        let e = eduroam();
        assert_eq!(
            e.anonymous_identity().as_deref(),
            Some("anonymous@school.edu")
        );
        assert_eq!(e.server_domain().as_deref(), Some("school.edu"));
        let typed = Enterprise {
            anonymous: "@school.edu".into(),
            domain: "radius.school.edu".into(),
            ..eduroam()
        };
        assert_eq!(typed.anonymous_identity().as_deref(), Some("@school.edu"));
        assert_eq!(typed.server_domain().as_deref(), Some("radius.school.edu"));
    }

    #[test]
    fn the_eduroam_form_becomes_peap_mschapv2_checked_against_the_school() {
        let s = new_connection(b"eduroam", &Join::Enterprise(eduroam()), false);
        assert_eq!(
            get(&s, "802-11-wireless-security", "key-mgmt"),
            Some(&Value::Str("wpa-eap".into()))
        );
        assert_eq!(
            get(&s, "802-1x", "eap"),
            Some(&Value::StrList(vec!["peap".into()]))
        );
        assert_eq!(
            get(&s, "802-1x", "identity"),
            Some(&Value::Str("ada@school.edu".into()))
        );
        assert_eq!(
            get(&s, "802-1x", "phase2-auth"),
            Some(&Value::Str("mschapv2".into()))
        );
        assert_eq!(
            get(&s, "802-1x", "anonymous-identity"),
            Some(&Value::Str("anonymous@school.edu".into()))
        );
        assert_eq!(
            get(&s, "802-1x", "system-ca-certs"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            get(&s, "802-1x", "domain-suffix-match"),
            Some(&Value::Str("school.edu".into()))
        );
        assert_eq!(get(&s, "802-11-wireless", "hidden"), None);
        assert_eq!(
            get(&s, "802-11-wireless", "ssid"),
            Some(&Value::Bytes(b"eduroam".to_vec()))
        );
    }

    #[test]
    fn a_certificate_file_and_dont_check() {
        let file = Enterprise {
            ca: Ca::Certificate {
                name: "school-ca.pem".into(),
                der: vec![0x30, 0x03, 0x02, 0x01, 0x05],
            },
            method: Method::Ttls,
            inner: Inner::Pap,
            ..eduroam()
        };
        let s = new_connection(b"eduroam", &Join::Enterprise(file), false);
        assert_eq!(
            get(&s, "802-1x", "ca-cert"),
            Some(&Value::Bytes(vec![0x30, 0x03, 0x02, 0x01, 0x05]))
        );
        assert_eq!(
            get(&s, "802-1x", "eap"),
            Some(&Value::StrList(vec!["ttls".into()]))
        );
        assert_eq!(
            get(&s, "802-1x", "phase2-auth"),
            Some(&Value::Str("pap".into()))
        );
        assert_eq!(get(&s, "802-1x", "system-ca-certs"), None);

        let none = Enterprise {
            ca: Ca::DontCheck,
            ..eduroam()
        };
        let s = new_connection(b"eduroam", &Join::Enterprise(none), false);
        assert_eq!(get(&s, "802-1x", "system-ca-certs"), None);
        assert_eq!(get(&s, "802-1x", "ca-cert"), None);
        assert_eq!(get(&s, "802-1x", "domain-suffix-match"), None);
    }

    #[test]
    fn certificate_files_become_der() {
        // "MAMCAQU=" is the DER bytes 30 03 02 01 05.
        let pem = b"junk\n-----BEGIN CERTIFICATE-----\nMAMC\nAQU=\n-----END CERTIFICATE-----\n";
        assert_eq!(
            certificate_der(pem).unwrap(),
            vec![0x30, 0x03, 0x02, 0x01, 0x05]
        );
        assert_eq!(
            certificate_der(&[0x30, 0x01, 0x00]).unwrap(),
            vec![0x30, 0x01, 0x00]
        );
        assert!(certificate_der(b"hello").is_err());
        assert!(
            certificate_der(b"-----BEGIN CERTIFICATE-----\n!!\n-----END CERTIFICATE-----").is_err()
        );
        let empty = Enterprise {
            ca: Ca::Certificate {
                name: "x".into(),
                der: Vec::new(),
            },
            ..eduroam()
        };
        assert!(empty.check().is_err());
    }

    #[test]
    fn the_form_says_what_is_missing() {
        assert!(eduroam().check().is_ok());
        let no_user = Enterprise {
            user: " ".into(),
            ..eduroam()
        };
        assert_eq!(
            no_user.check().unwrap_err(),
            "Type your email or user name."
        );
        let no_domain = Enterprise {
            user: "ada".into(),
            ..eduroam()
        };
        assert!(no_domain.check().unwrap_err().contains("server domain"));
        let typed_domain = Enterprise {
            domain: "school.edu".into(),
            ..no_domain.clone()
        };
        assert!(typed_domain.check().is_ok());
        let unchecked = Enterprise {
            ca: Ca::DontCheck,
            ..no_domain
        };
        assert!(unchecked.check().is_ok());
        let peap_pap = Enterprise {
            inner: Inner::Pap,
            ..eduroam()
        };
        assert!(peap_pap.check().unwrap_err().contains("TTLS"));
        let empty = Enterprise {
            password: String::new(),
            ..eduroam()
        };
        assert_eq!(empty.check().unwrap_err(), "Type your password.");
    }

    #[test]
    fn personal_open_owe_and_hidden() {
        let s = new_connection(
            b"Home",
            &Join::Personal {
                security: Security::Sae,
                password: "long enough".into(),
            },
            true,
        );
        assert_eq!(
            get(&s, "802-11-wireless-security", "key-mgmt"),
            Some(&Value::Str("sae".into()))
        );
        assert_eq!(
            get(&s, "802-11-wireless-security", "psk"),
            Some(&Value::Str("long enough".into()))
        );
        assert_eq!(
            get(&s, "802-11-wireless", "hidden"),
            Some(&Value::Bool(true))
        );
        let open = new_connection(b"Cafe", &Join::Open, false);
        assert!(!open.contains_key("802-11-wireless-security"));
        assert_eq!(
            get(&open, "connection", "type"),
            Some(&Value::Str("802-11-wireless".into()))
        );
        let owe = new_connection(b"Cafe", &Join::Owe, false);
        assert_eq!(
            get(&owe, "802-11-wireless-security", "key-mgmt"),
            Some(&Value::Str("owe".into()))
        );
    }
}
