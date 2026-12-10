// SPDX-License-Identifier: GPL-3.0-or-later
//! Tailscale for Settings → Network (gimbal-manager-prompts/M10-network.md,
//! NE10): `tailscale status --json` read, its exit nodes grouped (your own
//! devices, then Mullvad's servers by country and city, from Tailscale's
//! Mullvad add-on), and the commands the page runs as Tailscale's operator.
//! Not a NetworkManager VPN: Tailscale runs its own service and interface.

use std::collections::BTreeMap;

use serde::Deserialize;

/// Tailscale's backend state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backend {
    Running,
    /// Off (`tailscale down`).
    Stopped,
    NeedsLogin,
    NeedsMachineAuth,
    Starting,
    #[default]
    Unknown,
}

impl Backend {
    fn from(s: &str) -> Backend {
        match s {
            "Running" => Backend::Running,
            "Stopped" => Backend::Stopped,
            "NeedsLogin" => Backend::NeedsLogin,
            "NeedsMachineAuth" => Backend::NeedsMachineAuth,
            "Starting" => Backend::Starting,
            _ => Backend::Unknown,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Backend::Running => "Connected",
            Backend::Stopped => "Off",
            Backend::NeedsLogin => "Signed out",
            Backend::NeedsMachineAuth => {
                "Waiting for your tailnet's admin to approve this computer"
            }
            Backend::Starting => "Starting…",
            Backend::Unknown => "",
        }
    }
}

/// Where a Mullvad server is (Tailscale's `Location`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Location {
    pub country: String,
    pub country_code: String,
    pub city: String,
    pub city_code: String,
    pub priority: i64,
    /// Where the city is (M35's nearest city); 0, 0 when Tailscale didn't
    /// say.
    pub latitude: f64,
    pub longitude: f64,
}

/// A device that offers itself as an exit node.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExitNode {
    pub id: String,
    /// Its host name ("us-lax-wg-402", "home-server").
    pub name: String,
    /// Its Tailscale IPv4 address (what `--exit-node=` is given).
    pub ip: String,
    pub online: bool,
    /// In use now.
    pub current: bool,
    /// Mullvad's servers have one; your own devices don't.
    pub location: Option<Location>,
}

/// What the section shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub backend: Backend,
    pub auth_url: String,
    pub self_name: String,
    pub self_ip: String,
    pub tailnet: String,
    pub nodes: Vec<ExitNode>,
}

/// Tailscale writes `null` for an empty list or a missing value
/// (`"TailscaleIPs": null` when signed out, found in the build VM).
fn or_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Option::unwrap_or_default)
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawPeer {
    #[serde(rename = "ID")]
    #[serde(deserialize_with = "or_default")]
    id: String,
    #[serde(deserialize_with = "or_default")]
    host_name: String,
    #[serde(rename = "DNSName")]
    #[serde(deserialize_with = "or_default")]
    dns_name: String,
    #[serde(deserialize_with = "or_default")]
    tailscale_i_ps: Vec<String>,
    #[serde(deserialize_with = "or_default")]
    online: bool,
    #[serde(deserialize_with = "or_default")]
    exit_node: bool,
    #[serde(deserialize_with = "or_default")]
    exit_node_option: bool,
    location: Option<Location>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RawTailnet {
    #[serde(deserialize_with = "or_default")]
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct Raw {
    #[serde(deserialize_with = "or_default")]
    backend_state: String,
    #[serde(rename = "AuthURL")]
    #[serde(deserialize_with = "or_default")]
    auth_url: String,
    #[serde(rename = "Self")]
    me: Option<RawPeer>,
    /// `null` when signed out.
    peer: Option<BTreeMap<String, RawPeer>>,
    current_tailnet: Option<RawTailnet>,
}

impl Status {
    pub fn parse(json: &str) -> Result<Status, String> {
        let raw: Raw =
            serde_json::from_str(json).map_err(|e| format!("Tailscale's status: {e}"))?;
        let ipv4 = |ips: &[String]| {
            ips.iter()
                .find(|i| !i.contains(':'))
                .cloned()
                .unwrap_or_default()
        };
        let mut nodes: Vec<ExitNode> = raw
            .peer
            .iter()
            .flat_map(|p| p.values())
            .filter(|p| p.exit_node_option || p.exit_node)
            .map(|p| ExitNode {
                id: p.id.clone(),
                name: if p.host_name.is_empty() {
                    p.dns_name.split('.').next().unwrap_or("").to_string()
                } else {
                    p.host_name.clone()
                },
                ip: ipv4(&p.tailscale_i_ps),
                online: p.online,
                current: p.exit_node,
                location: p.location.clone().filter(|l| !l.country.is_empty()),
            })
            .collect();
        nodes.sort_by(|a, b| a.name.cmp(&b.name));
        let me = raw.me.unwrap_or_default();
        Ok(Status {
            backend: Backend::from(&raw.backend_state),
            auth_url: raw.auth_url,
            self_name: me.host_name,
            self_ip: ipv4(&me.tailscale_i_ps),
            tailnet: raw.current_tailnet.map(|t| t.name).unwrap_or_default(),
            nodes,
        })
    }

    pub fn current(&self) -> Option<&ExitNode> {
        self.nodes.iter().find(|n| n.current)
    }

    /// Your own devices offered as exit nodes.
    pub fn own(&self) -> Vec<&ExitNode> {
        self.nodes.iter().filter(|n| n.location.is_none()).collect()
    }

    /// Mullvad's servers: country → city → servers, best first (Tailscale's
    /// Priority, then online, then name).
    pub fn mullvad(&self) -> BTreeMap<String, BTreeMap<String, Vec<&ExitNode>>> {
        let mut out: BTreeMap<String, BTreeMap<String, Vec<&ExitNode>>> = BTreeMap::new();
        for n in &self.nodes {
            if let Some(l) = &n.location {
                out.entry(l.country.clone())
                    .or_default()
                    .entry(l.city.clone())
                    .or_default()
                    .push(n);
            }
        }
        for cities in out.values_mut() {
            for list in cities.values_mut() {
                list.sort_by(|a, b| {
                    let pa = a.location.as_ref().map(|l| l.priority).unwrap_or(0);
                    let pb = b.location.as_ref().map(|l| l.priority).unwrap_or(0);
                    pb.cmp(&pa)
                        .then(b.online.cmp(&a.online))
                        .then(a.name.cmp(&b.name))
                });
            }
        }
        out
    }

    /// The server to use in a city: the best one that's online.
    pub fn best_in<'a>(&'a self, country: &str, city: &str) -> Option<&'a ExitNode> {
        let m = self.mullvad();
        m.get(country)?
            .get(city)?
            .iter()
            .find(|n| n.online)
            .copied()
    }

    /// The exit node in words: "Mullvad: Los Angeles, CA, USA", "home-server",
    /// "None".
    pub fn exit_words(&self) -> String {
        match self.current() {
            None => "None".into(),
            Some(n) => match &n.location {
                Some(l) => format!("Mullvad: {}, {}", l.city, l.country),
                None => n.name.clone(),
            },
        }
    }

    /// The search over Mullvad's list: country, city or code.
    pub fn matches(l: &Location, text: &str) -> bool {
        let t = text.trim().to_lowercase();
        t.is_empty()
            || l.country.to_lowercase().contains(&t)
            || l.city.to_lowercase().contains(&t)
            || l.country_code.to_lowercase() == t
            || l.city_code.to_lowercase() == t
    }
}

/// The commands the page runs (as the operator; no password).
pub fn up() -> Vec<String> {
    vec!["up".into()]
}

pub fn down() -> Vec<String> {
    vec!["down".into()]
}

/// `None` = no exit node.
pub fn set_exit(ip: Option<&str>) -> Vec<String> {
    vec!["set".into(), format!("--exit-node={}", ip.unwrap_or(""))]
}

pub fn set_lan(on: bool) -> Vec<String> {
    vec!["set".into(), format!("--exit-node-allow-lan-access={on}")]
}

/// `tailscale debug prefs`: whether the local network stays reachable.
pub fn lan_from_prefs(json: &str) -> Option<bool> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v.get("ExitNodeAllowLANAccess")?.as_bool()
}

/// A refusal in words: Tailscale says the operator is missing.
pub fn error_words(stderr: &str) -> String {
    if stderr.contains("Access denied") || stderr.contains("operator") {
        "Tailscale didn't let this account change it. Make yourself Tailscale's operator: sudo tailscale set --operator=$USER (Gimbal's Tailscale recipe does this)."
            .into()
    } else {
        let first = stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        format!("Tailscale couldn't do it: {first}")
    }
}

/// The tests' status: a signed-in tailnet with two of your own devices
/// and five Mullvad servers (names and addresses made up, the shape from a
/// real `tailscale status --json`).
#[doc(hidden)]
pub mod testing {
    pub const STATUS: &str = r#"{
  "Version": "1.90.0", "BackendState": "Running", "AuthURL": "",
  "Self": {"ID": "nSELF", "HostName": "framework", "DNSName": "framework.example.ts.net.", "TailscaleIPs": ["100.64.0.1", "fd7a::1"], "Online": true},
  "CurrentTailnet": {"Name": "ada@example.com", "MagicDNSSuffix": "example.ts.net"},
  "Peer": {
    "k1": {"ID": "nHOME", "HostName": "home-server", "DNSName": "home-server.example.ts.net.", "TailscaleIPs": ["100.64.0.2"], "Online": true, "ExitNode": false, "ExitNodeOption": true},
    "k2": {"ID": "nPHONE", "HostName": "phone", "TailscaleIPs": ["100.64.0.3"], "Online": false, "ExitNode": false, "ExitNodeOption": false},
    "k3": {"ID": "nLAX1", "HostName": "us-lax-wg-401", "TailscaleIPs": ["100.70.0.1"], "Online": true, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "Los Angeles, CA", "CityCode": "LAX", "Priority": 50}},
    "k4": {"ID": "nLAX2", "HostName": "us-lax-wg-402", "TailscaleIPs": ["100.70.0.2"], "Online": true, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "Los Angeles, CA", "CityCode": "LAX", "Priority": 100}},
    "k5": {"ID": "nNYC1", "HostName": "us-nyc-wg-301", "TailscaleIPs": ["100.70.1.1"], "Online": true, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "New York, NY", "CityCode": "NYC", "Priority": 100}},
    "k6": {"ID": "nSTO1", "HostName": "se-sto-wg-001", "TailscaleIPs": ["100.71.0.1"], "Online": true, "ExitNode": true, "ExitNodeOption": true, "Location": {"Country": "Sweden", "CountryCode": "SE", "City": "Stockholm", "CityCode": "STO", "Priority": 100}},
    "k7": {"ID": "nSTO2", "HostName": "se-sto-wg-002", "TailscaleIPs": ["100.71.0.2"], "Online": false, "ExitNodeOption": true, "Location": {"Country": "Sweden", "CountryCode": "SE", "City": "Stockholm", "CityCode": "STO", "Priority": 200}}
  }
}"#;

    pub const SIGNED_OUT: &str = r#"{"BackendState": "NeedsLogin", "AuthURL": "https://login.tailscale.com/a/abc", "TailscaleIPs": null, "Self": {"ID": "", "HostName": "framework", "DNSName": "", "TailscaleIPs": null, "Addrs": []}, "Peer": null, "CurrentTailnet": null}"#;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_and_exit_nodes() {
        let s = Status::parse(testing::STATUS).unwrap();
        assert_eq!(s.backend, Backend::Running);
        assert_eq!(s.self_ip, "100.64.0.1");
        assert_eq!(s.tailnet, "ada@example.com");
        // The phone offers nothing; six exit nodes.
        assert_eq!(s.nodes.len(), 6);
        let own: Vec<&str> = s.own().iter().map(|n| n.name.as_str()).collect();
        assert_eq!(own, vec!["home-server"]);
        let m = s.mullvad();
        assert_eq!(m.keys().cloned().collect::<Vec<_>>(), vec!["Sweden", "USA"]);
        assert_eq!(m["USA"].len(), 2);
        // Best first by Priority.
        assert_eq!(m["USA"]["Los Angeles, CA"][0].name, "us-lax-wg-402");
        // The best that's online (the higher-priority one is offline).
        assert_eq!(
            s.best_in("Sweden", "Stockholm").unwrap().name,
            "se-sto-wg-001"
        );
        assert_eq!(s.exit_words(), "Mullvad: Stockholm, Sweden");
        let l = m["USA"]["New York, NY"][0].location.clone().unwrap();
        assert!(Status::matches(&l, "new york"));
        assert!(Status::matches(&l, "us"));
        assert!(Status::matches(&l, "NYC"));
        assert!(!Status::matches(&l, "sweden"));
    }

    #[test]
    fn signed_out_and_commands() {
        let s = Status::parse(testing::SIGNED_OUT).unwrap();
        assert_eq!(s.backend, Backend::NeedsLogin);
        assert_eq!(s.backend.words(), "Signed out");
        assert!(s.auth_url.starts_with("https://login.tailscale.com/"));
        assert!(s.nodes.is_empty());
        assert_eq!(s.exit_words(), "None");
        assert!(Status::parse("not json").is_err());
        assert_eq!(
            set_exit(Some("100.70.0.2")),
            vec!["set", "--exit-node=100.70.0.2"]
        );
        assert_eq!(set_exit(None), vec!["set", "--exit-node="]);
        assert_eq!(
            set_lan(true),
            vec!["set", "--exit-node-allow-lan-access=true"]
        );
        assert_eq!(
            lan_from_prefs(r#"{"ExitNodeAllowLANAccess": true}"#),
            Some(true)
        );
        assert!(error_words("Access denied: prefs write access denied").contains("operator"));
        assert_eq!(
            error_words("\nsomething broke\n"),
            "Tailscale couldn't do it: something broke"
        );
    }
}
