// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Firewall (gimbal-manager-prompts/M26-firewall.md):
//!
//! - **`firewall.json`** beside `configuration.nix`: the person's openings,
//!   each on every network or on home networks only (FW3). gimbald's
//!   `SetFirewall` checks it with `FirewallFile::parse`; gimbal-nix's
//!   `firewall.nix` reads it.
//! - **Presets** for things people open ports for (FW4).
//! - **`/etc/gimbal/firewall-open.json`**: what Gimbal's own pieces opened,
//!   by module, written by gimbal-nix at build time, in words (FW6).
//! - **Home networks**: NetworkManager's `connection.zone` set to
//!   `gimbal-home` (FW5).

use serde::{Deserialize, Serialize};

/// The person's openings, beside `configuration.nix`.
pub const FILE_NAME: &str = "firewall.json";
/// What Gimbal's own pieces opened (gimbal-nix, at build time).
pub const OPEN_FILE: &str = "/etc/gimbal/firewall-open.json";
/// firewalld's zone for home networks; any other network is in the default.
pub const HOME_ZONE: &str = "gimbal-home";

/// FW3's limits.
pub const MAX_OPENINGS: usize = 50;
pub const MAX_NAME: usize = 64;
pub const MAX_RANGES: usize = 16;
pub const MAX_RANGE_PORTS: u32 = 1000;

/// Where an opening applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Where {
    #[default]
    Home,
    Everywhere,
}

impl Where {
    pub fn words(self) -> &'static str {
        match self {
            Where::Home => "Home networks only",
            Where::Everywhere => "Every network",
        }
    }
}

/// One opening: TCP and/or UDP ports or ranges (`[from, to]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opening {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default)]
    pub tcp: Vec<[u16; 2]>,
    #[serde(default)]
    pub udp: Vec<[u16; 2]>,
    #[serde(rename = "where", default)]
    pub place: Where,
}

impl Opening {
    /// "TCP and UDP 1714–1764", "TCP 22000, UDP 21027 and 22000".
    pub fn ports_words(&self) -> String {
        ports_words(&self.tcp, &self.udp)
    }

    fn check(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("an opening needs a name".into());
        }
        if name.chars().count() > MAX_NAME {
            return Err(format!("“{name}” is longer than {MAX_NAME} letters"));
        }
        if name.chars().any(char::is_control) {
            return Err("a name can't have control characters".into());
        }
        if self.tcp.is_empty() && self.udp.is_empty() {
            return Err(format!("“{name}” has no ports"));
        }
        if self.tcp.len() > MAX_RANGES || self.udp.len() > MAX_RANGES {
            return Err(format!("“{name}” has more than {MAX_RANGES} port ranges"));
        }
        for [from, to] in self.tcp.iter().chain(&self.udp) {
            if *from == 0 || from > to {
                return Err(format!(
                    "“{name}” has a port range that isn't valid ({from}–{to})"
                ));
            }
            if u32::from(*to) - u32::from(*from) + 1 > MAX_RANGE_PORTS {
                return Err(format!(
                    "“{name}” opens more than {MAX_RANGE_PORTS} ports in one range"
                ));
            }
        }
        if let Some(p) = &self.preset
            && preset(p).is_none()
        {
            return Err(format!("“{p}” isn't a preset Gimbal knows"));
        }
        Ok(())
    }
}

/// `firewall.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallFile {
    pub version: u32,
    #[serde(default)]
    pub openings: Vec<Opening>,
}

impl Default for FirewallFile {
    fn default() -> Self {
        FirewallFile {
            version: Self::VERSION,
            openings: Vec::new(),
        }
    }
}

impl FirewallFile {
    pub const VERSION: u32 = 1;

    /// Reads and checks it (gimbald never trusts what it's sent).
    pub fn parse(text: &str) -> Result<FirewallFile, String> {
        let f: FirewallFile =
            serde_json::from_str(text).map_err(|e| format!("firewall.json: {e}"))?;
        if f.version != Self::VERSION {
            return Err(format!("firewall.json: version {} isn't known", f.version));
        }
        if f.openings.len() > MAX_OPENINGS {
            return Err(format!("more than {MAX_OPENINGS} openings"));
        }
        for o in &f.openings {
            o.check()?;
        }
        Ok(f)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// The job's words: "KDE Connect (home networks only), Web (every network)".
    pub fn words(&self) -> String {
        if self.openings.is_empty() {
            return "no openings of your own".into();
        }
        self.openings
            .iter()
            .map(|o| format!("{} ({})", o.name.trim(), o.place.words().to_lowercase()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn ranges_words(r: &[[u16; 2]]) -> String {
    let parts: Vec<String> = r
        .iter()
        .map(|[a, b]| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}–{b}")
            }
        })
        .collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].clone(),
        n => format!("{} and {}", parts[..n - 1].join(", "), parts[n - 1]),
    }
}

/// Ports in words: both the same → "TCP and UDP 1714–1764".
pub fn ports_words(tcp: &[[u16; 2]], udp: &[[u16; 2]]) -> String {
    match (tcp.is_empty(), udp.is_empty()) {
        (false, false) if tcp == udp => format!("TCP and UDP {}", ranges_words(tcp)),
        (false, false) => format!("TCP {}, UDP {}", ranges_words(tcp), ranges_words(udp)),
        (false, true) => format!("TCP {}", ranges_words(tcp)),
        (true, false) => format!("UDP {}", ranges_words(udp)),
        (true, true) => String::new(),
    }
}

/// A port or range typed by the person: "8080" or "1714-1764" (or with –).
pub fn parse_ports(text: &str) -> Result<[u16; 2], String> {
    let t = text.trim().replace('–', "-");
    let bad = || {
        format!(
            "“{}” isn't a port (1–65535) or a range like 1714-1764.",
            text.trim()
        )
    };
    let (a, b) = match t.split_once('-') {
        Some((a, b)) => (a.trim(), b.trim()),
        None => (t.as_str(), t.as_str()),
    };
    let a: u16 = a.parse().map_err(|_| bad())?;
    let b: u16 = b.parse().map_err(|_| bad())?;
    if a == 0 || a > b {
        return Err(bad());
    }
    if u32::from(b) - u32::from(a) + 1 > MAX_RANGE_PORTS {
        return Err(format!("A range can open at most {MAX_RANGE_PORTS} ports."));
    }
    Ok([a, b])
}

/// A list typed by the person: "8080, 3000-3010" (commas or spaces); empty
/// is no ports.
pub fn parse_port_list(text: &str) -> Result<Vec<[u16; 2]>, String> {
    let mut out = Vec::new();
    for part in text
        .replace(" - ", "-")
        .replace(" – ", "-")
        .split([',', ' ', ';'])
        .filter(|p| !p.trim().is_empty())
    {
        out.push(parse_ports(part)?);
    }
    if out.len() > MAX_RANGES {
        return Err(format!("At most {MAX_RANGES} ports or ranges."));
    }
    Ok(out)
}

/// A custom opening from the dialog's fields, checked as gimbald will.
pub fn custom_opening(name: &str, tcp: &str, udp: &str, place: Where) -> Result<Opening, String> {
    let o = Opening {
        name: name.trim().to_string(),
        preset: None,
        tcp: parse_port_list(tcp)?,
        udp: parse_port_list(udp)?,
        place,
    };
    if o.name.is_empty() {
        return Err("Give it a name, like “Game server”.".into());
    }
    if o.tcp.is_empty() && o.udp.is_empty() {
        return Err("Type at least one TCP or UDP port.".into());
    }
    o.check().map_err(|e| {
        let mut e = e;
        if let Some(f) = e.get_mut(0..1) {
            f.make_ascii_uppercase();
        }
        format!("{e}.")
    })?;
    Ok(o)
}

/// A preset (FW4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub why: &'static str,
    pub tcp: &'static [[u16; 2]],
    pub udp: &'static [[u16; 2]],
}

impl Preset {
    pub fn opening(&self, place: Where) -> Opening {
        Opening {
            name: self.name.to_string(),
            preset: Some(self.id.to_string()),
            tcp: self.tcp.to_vec(),
            udp: self.udp.to_vec(),
            place,
        }
    }

    pub fn ports_words(&self) -> String {
        ports_words(self.tcp, self.udp)
    }
}

pub const PRESETS: [Preset; 6] = [
    Preset {
        id: "kde-connect",
        name: "KDE Connect",
        why: "Your phone finds this computer (KDE Connect or GSConnect).",
        tcp: &[[1714, 1764]],
        udp: &[[1714, 1764]],
    },
    Preset {
        id: "localsend",
        name: "LocalSend",
        why: "Send files to this computer from phones and other computers.",
        tcp: &[[53317, 53317]],
        udp: &[[53317, 53317]],
    },
    Preset {
        id: "syncthing",
        name: "Syncthing",
        why: "Other devices sync folders with this computer directly.",
        tcp: &[[22000, 22000]],
        udp: &[[21027, 21027], [22000, 22000]],
    },
    Preset {
        id: "warpinator",
        name: "Warpinator",
        why: "Send files between computers on the same network.",
        tcp: &[[42000, 42001]],
        udp: &[[42000, 42000]],
    },
    Preset {
        id: "minecraft",
        name: "Minecraft server",
        why: "Friends join a Minecraft world hosted on this computer.",
        tcp: &[[25565, 25565]],
        udp: &[],
    },
    Preset {
        id: "spotify-connect",
        name: "Spotify Connect",
        why: "Spotify on your phone finds this computer to play on it.",
        tcp: &[],
        udp: &[[57621, 57621]],
    },
];

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// One module's openings in `/etc/gimbal/firewall-open.json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Opened {
    /// The module file that opened them, e.g. `sshd.nix`.
    pub module: String,
    #[serde(default)]
    pub tcp: Vec<[u16; 2]>,
    #[serde(default)]
    pub udp: Vec<[u16; 2]>,
}

#[derive(Debug, Clone, Deserialize)]
struct OpenFile {
    #[serde(default)]
    opened: Vec<Opened>,
}

/// A row in "Open on this computer".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemRow {
    pub title: String,
    pub ports: String,
    /// Where to change it, if anywhere ("Sharing").
    pub change_in: Option<&'static str>,
    /// The person's words under the row.
    pub note: String,
}

/// A module file's name in words, and where it's changed (FW6).
pub fn module_words(module: &str) -> (String, Option<&'static str>) {
    let base = module.rsplit('/').next().unwrap_or(module);
    let known: Option<(&str, Option<&'static str>)> = match base {
        "sshd.nix" => Some(("Remote login (SSH)", Some("Sharing"))),
        "avahi-daemon.nix" => Some(("Finding printers and devices", None)),
        "samba.nix" | "samba-wsdd.nix" | "wsdd.nix" => Some(("Shared folders", Some("Sharing"))),
        "sunshine.nix" => Some(("Remote desktop", Some("Sharing"))),
        "steam.nix" => Some(("Steam Remote Play and game transfers", Some("Library"))),
        "tailscale.nix" => Some(("Tailscale", Some("Network"))),
        "kdeconnect.nix" => Some(("KDE Connect", None)),
        "syncthing.nix" => Some(("Syncthing", None)),
        _ => None,
    };
    match known {
        Some((t, c)) => (t.to_string(), c),
        None => (
            format!("Opened by the system ({})", base.trim_end_matches(".nix")),
            None,
        ),
    }
}

/// One row being gathered: title, where to change it, TCP, UDP, is SSH.
type Gathered = (
    String,
    Option<&'static str>,
    Vec<[u16; 2]>,
    Vec<[u16; 2]>,
    bool,
);

/// Ranges sorted, with touching and overlapping ones joined:
/// 47998, 47999, 48000 → 47998–48000.
pub fn merged(mut r: Vec<[u16; 2]>) -> Vec<[u16; 2]> {
    r.sort();
    let mut out: Vec<[u16; 2]> = Vec::new();
    for [a, b] in r {
        match out.last_mut() {
            Some(last) if u32::from(a) <= u32::from(last[1]) + 1 => last[1] = last[1].max(b),
            _ => out.push([a, b]),
        }
    }
    out
}

/// "Open on this computer" from `firewall-open.json`. Modules that share a
/// name are one row. `ssh_in_sharing`: whether Sharing's remote login is
/// on; if not, SSH was turned on by this computer's own settings (FW8).
pub fn system_rows(open_json: &str, ssh_in_sharing: bool) -> Vec<SystemRow> {
    let Ok(f) = serde_json::from_str::<OpenFile>(open_json) else {
        return Vec::new();
    };
    let mut rows: Vec<Gathered> = Vec::new();
    for o in f.opened {
        if o.tcp.is_empty() && o.udp.is_empty() {
            continue;
        }
        let is_ssh = o.module.ends_with("sshd.nix");
        let (title, change_in) = module_words(&o.module);
        match rows.iter_mut().find(|r| r.0 == title) {
            Some(r) => {
                r.2.extend(o.tcp);
                r.3.extend(o.udp);
            }
            None => rows.push((title, change_in, o.tcp, o.udp, is_ssh)),
        }
    }
    rows.into_iter()
        .map(|(title, change_in, mut tcp, mut udp, is_ssh)| {
            for v in [&mut tcp, &mut udp] {
                *v = merged(std::mem::take(v));
            }
            let (change_in, note) = if is_ssh && !ssh_in_sharing {
                (
                    None,
                    "Turned on by this computer's own settings, on every network.".to_string(),
                )
            } else {
                let note = match change_in {
                    Some(place) => format!("On every network. Change it in {place}."),
                    None => "On every network.".to_string(),
                };
                (change_in, note)
            };
            SystemRow {
                ports: ports_words(&tcp, &udp),
                title,
                change_in,
                note,
            }
        })
        .collect()
}

/// A network's place in words, from its zone.
pub fn is_home(zone: &str) -> bool {
    zone == HOME_ZONE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kde(place: Where) -> Opening {
        preset("kde-connect").unwrap().opening(place)
    }

    #[test]
    fn the_file_round_trips_and_is_checked() {
        let f = FirewallFile {
            version: 1,
            openings: vec![
                kde(Where::Home),
                Opening {
                    name: "Web".into(),
                    preset: None,
                    tcp: vec![[8080, 8080]],
                    udp: vec![],
                    place: Where::Everywhere,
                },
            ],
        };
        let text = f.to_json();
        assert!(text.contains("\"where\": \"home\""));
        assert_eq!(FirewallFile::parse(&text).unwrap(), f);
        assert_eq!(
            f.words(),
            "KDE Connect (home networks only), Web (every network)"
        );
        assert_eq!(FirewallFile::default().words(), "no openings of your own");

        let bad = |json: &str| FirewallFile::parse(json).unwrap_err();
        assert!(bad(r#"{"version":2}"#).contains("version"));
        assert!(
            bad(r#"{"version":1,"openings":[{"name":"x","tcp":[[0,5]]}]}"#).contains("isn't valid")
        );
        assert!(
            bad(r#"{"version":1,"openings":[{"name":"x","tcp":[[9,5]]}]}"#).contains("isn't valid")
        );
        assert!(
            bad(r#"{"version":1,"openings":[{"name":"x","tcp":[[1,2000]]}]}"#)
                .contains("more than 1000")
        );
        assert!(bad(r#"{"version":1,"openings":[{"name":"x"}]}"#).contains("no ports"));
        assert!(
            bad(r#"{"version":1,"openings":[{"name":" ","tcp":[[1,1]]}]}"#)
                .contains("needs a name")
        );
        assert!(
            bad(r#"{"version":1,"openings":[{"name":"x","tcp":[[1,1]],"where":"work"}]}"#)
                .contains("firewall.json")
        );
        assert!(
            bad(r#"{"version":1,"openings":[{"name":"x","preset":"nope","tcp":[[1,1]]}]}"#)
                .contains("preset")
        );
        assert!(
            bad(r#"{"version":1,"openings":[{"name":"a\u0007","tcp":[[1,1]]}]}"#)
                .contains("control")
        );
        assert!(
            bad(r#"{"version":1,"openings":[{"name":"x","tcp":[[70000,70000]]}]}"#)
                .contains("firewall.json")
        );
        let long = format!(
            r#"{{"version":1,"openings":[{{"name":"{}","tcp":[[1,1]]}}]}}"#,
            "a".repeat(65)
        );
        assert!(bad(&long).contains("longer"));
        let many = format!(
            r#"{{"version":1,"openings":[{}]}}"#,
            vec![r#"{"name":"x","tcp":[[1,1]]}"#; 51].join(",")
        );
        assert!(bad(&many).contains("more than 50"));
    }

    #[test]
    fn ports_in_words() {
        assert_eq!(kde(Where::Home).ports_words(), "TCP and UDP 1714–1764");
        assert_eq!(
            preset("syncthing").unwrap().ports_words(),
            "TCP 22000, UDP 21027 and 22000"
        );
        assert_eq!(preset("minecraft").unwrap().ports_words(), "TCP 25565");
        assert_eq!(
            preset("spotify-connect").unwrap().ports_words(),
            "UDP 57621"
        );
        assert_eq!(
            ports_words(&[[1, 1], [5, 6], [9, 9]], &[]),
            "TCP 1, 5–6 and 9"
        );
    }

    #[test]
    fn typed_ports() {
        assert_eq!(parse_ports(" 8080 "), Ok([8080, 8080]));
        assert_eq!(parse_ports("1714-1764"), Ok([1714, 1764]));
        assert_eq!(parse_ports("1714 – 1764"), Ok([1714, 1764]));
        assert!(parse_ports("0").is_err());
        assert!(parse_ports("70000").is_err());
        assert!(parse_ports("10-5").is_err());
        assert!(parse_ports("web").is_err());
        assert!(parse_ports("1-2000").unwrap_err().contains("1000"));
    }

    #[test]
    fn custom_openings_from_the_dialog() {
        let o = custom_opening(" Game ", "8080, 3000-3010", "", Where::Everywhere).unwrap();
        assert_eq!(o.name, "Game");
        assert_eq!(o.tcp, vec![[8080, 8080], [3000, 3010]]);
        assert_eq!(o.ports_words(), "TCP 8080 and 3000–3010");
        assert_eq!(
            parse_port_list("1714 - 1764 22").unwrap(),
            vec![[1714, 1764], [22, 22]]
        );
        assert!(
            custom_opening("", "80", "", Where::Home)
                .unwrap_err()
                .contains("name")
        );
        assert!(
            custom_opening("x", "", " ", Where::Home)
                .unwrap_err()
                .contains("at least one")
        );
        assert!(
            custom_opening("x", "80, web", "", Where::Home)
                .unwrap_err()
                .contains("“web”")
        );
        assert!(
            custom_opening(&"a".repeat(70), "80", "", Where::Home)
                .unwrap_err()
                .ends_with(".")
        );
    }

    #[test]
    fn every_preset_is_a_valid_opening() {
        let f = FirewallFile {
            version: 1,
            openings: PRESETS.iter().map(|p| p.opening(Where::Home)).collect(),
        };
        assert!(FirewallFile::parse(&f.to_json()).is_ok());
    }

    #[test]
    fn gimbals_own_openings_in_words() {
        let json = r#"{"opened":[
            {"module":"/nix/store/x-source/nixos/modules/services/networking/ssh/sshd.nix","tcp":[[22,22]]},
            {"module":"/nix/store/x-source/nixos/modules/services/networking/avahi-daemon.nix","udp":[[5353,5353]]},
            {"module":"/nix/store/x/samba.nix","tcp":[[139,139],[445,445]],"udp":[[137,138]]},
            {"module":"/nix/store/x/samba-wsdd.nix","tcp":[[5357,5357]],"udp":[[3702,3702]]},
            {"module":"/nix/store/x/udp-over-tcp.nix"},
            {"module":"/nix/store/x/mystery.nix","tcp":[[9000,9000]]}
        ]}"#;
        let rows = system_rows(json, true);
        let titles: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "Remote login (SSH)",
                "Finding printers and devices",
                "Shared folders",
                "Opened by the system (mystery)"
            ]
        );
        assert_eq!(rows[0].ports, "TCP 22");
        assert_eq!(rows[0].change_in, Some("Sharing"));
        assert_eq!(rows[2].ports, "TCP 139, 445 and 5357, UDP 137–138 and 3702");
        assert_eq!(rows[1].note, "On every network.");
        // SSH not from Sharing: this computer's own settings (FW8).
        let rows = system_rows(json, false);
        assert_eq!(rows[0].change_in, None);
        assert!(rows[0].note.contains("own settings"));
        assert!(system_rows("not json", true).is_empty());
    }

    #[test]
    fn neighbouring_ports_join() {
        assert_eq!(
            merged(vec![
                [48000, 48000],
                [47998, 47998],
                [47999, 47999],
                [48002, 48002],
                [48010, 48010]
            ]),
            vec![[47998, 48000], [48002, 48002], [48010, 48010]]
        );
        assert_eq!(
            merged(vec![[1, 10], [5, 20], [22, 22]]),
            vec![[1, 20], [22, 22]]
        );
        assert_eq!(
            merged(vec![[65535, 65535], [65534, 65535]]),
            vec![[65534, 65535]]
        );
    }

    #[test]
    fn home_zone() {
        assert!(is_home("gimbal-home"));
        assert!(!is_home(""));
        assert!(!is_home("public"));
    }
}
