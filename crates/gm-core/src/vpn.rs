// SPDX-License-Identifier: GPL-3.0-or-later
//! VPNs for Settings → Network (gimbal-manager-prompts/M10-network.md): the
//! kinds in words, WireGuard `.conf` files, the IPsec and OpenConnect forms,
//! and their NetworkManager settings (`nm-settings(5)` and the plugins' own
//! `vpn.data` keys, read from NetworkManager-libreswan 1.2.31 and
//! NetworkManager-openconnect 1.2.10 in the build VM, step 0).
//!
//! Keys and passwords are never logged or written to a file here: they go
//! into `Settings`, which gm-network sends inside the D-Bus call (NE5).

use std::collections::BTreeMap;

use crate::settings::{Settings, Value};

pub const OPENVPN: &str = "org.freedesktop.NetworkManager.openvpn";
pub const LIBRESWAN: &str = "org.freedesktop.NetworkManager.libreswan";
pub const OPENCONNECT: &str = "org.freedesktop.NetworkManager.openconnect";

/// The kinds the page adds (NE2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    WireGuard,
    OpenVpn,
    Ipsec,
    OpenConnect,
    /// Another plugin's VPN, made elsewhere: listed, switched, not edited.
    Other,
}

impl Kind {
    pub fn words(self) -> &'static str {
        match self {
            Kind::WireGuard => "WireGuard",
            Kind::OpenVpn => "OpenVPN",
            Kind::Ipsec => "IPsec",
            Kind::OpenConnect => "Cisco, Fortinet or GlobalProtect",
            Kind::Other => "VPN",
        }
    }

    /// From a connection's `connection.type` and `vpn.service-type`.
    pub fn of(conn_type: &str, service: &str) -> Option<Kind> {
        match conn_type {
            "wireguard" => Some(Kind::WireGuard),
            "vpn" => Some(match service {
                OPENVPN => Kind::OpenVpn,
                LIBRESWAN | "org.freedesktop.NetworkManager.openswan" => Kind::Ipsec,
                OPENCONNECT => Kind::OpenConnect,
                _ => Kind::Other,
            }),
            _ => None,
        }
    }
}

/// A VPN NetworkManager knows, and whether it's on.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
pub struct Vpn {
    /// Its settings object.
    pub path: String,
    pub uuid: String,
    pub name: String,
    pub conn_type: String,
    pub service: String,
    /// Its active connection, when on or connecting.
    pub active: Option<String>,
    pub state: State,
    /// `ipv4.never-default`: only its own networks go through it.
    pub only_own_networks: bool,
}

impl Vpn {
    pub fn kind(&self) -> Kind {
        Kind::of(&self.conn_type, &self.service).unwrap_or(Kind::Other)
    }

    /// "IPsec · Connected".
    pub fn subtitle(&self) -> String {
        match self.state.words() {
            "" => self.kind().words().to_string(),
            s => format!("{} · {s}", self.kind().words()),
        }
    }
}

/// A wired port.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
pub struct Wired {
    /// Its device object.
    pub device: String,
    pub interface: String,
    /// A cable is in.
    pub carrier: bool,
    /// The connection on it now: its name and settings object.
    pub connection: String,
    pub settings: String,
    pub state: State,
}

impl Wired {
    pub fn subtitle(&self) -> String {
        if !self.carrier {
            "Cable unplugged".into()
        } else {
            match self.state {
                State::On => format!("Connected · {}", self.connection),
                State::Connecting => "Connecting…".into(),
                _ => "Not connected".into(),
            }
        }
    }
}

/// The Wi-Fi network in use (for its Details, M1's gap).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
pub struct InUse {
    pub name: String,
    pub device: String,
    pub settings: String,
}

/// What Settings → Network shows from NetworkManager.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
pub struct Overview {
    pub wired: Vec<Wired>,
    pub vpns: Vec<Vpn>,
    pub wifi: Option<InUse>,
}

/// NetworkManager's active-connection state, in the page's terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum State {
    #[default]
    Off,
    Connecting,
    On,
    Disconnecting,
}

impl State {
    /// NetworkManager's `NMActiveConnectionState`.
    pub fn from_nm(v: u32) -> State {
        match v {
            1 => State::Connecting,
            2 => State::On,
            3 => State::Disconnecting,
            _ => State::Off,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            State::Off => "",
            State::Connecting => "Connecting… approve the sign-in if you're asked",
            State::On => "Connected",
            State::Disconnecting => "Disconnecting…",
        }
    }
}

/// One WireGuard peer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Peer {
    pub public_key: String,
    pub preshared_key: Option<String>,
    pub endpoint: Option<String>,
    pub allowed_ips: Vec<String>,
    pub keepalive: Option<u32>,
}

/// A WireGuard `.conf` file (`wg-quick`'s format).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WireGuard {
    pub private_key: String,
    pub addresses: Vec<String>,
    pub dns: Vec<String>,
    pub listen_port: Option<u32>,
    pub mtu: Option<u32>,
    pub peers: Vec<Peer>,
}

fn key_ok(k: &str) -> bool {
    k.len() == 44
        && k.ends_with('=')
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
}

impl WireGuard {
    /// Reads a `.conf` file. A problem is said in words; a key is never
    /// part of the message.
    pub fn parse(text: &str) -> Result<WireGuard, String> {
        let mut wg = WireGuard::default();
        let mut section = "";
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') {
                section = match line.to_ascii_lowercase().as_str() {
                    "[interface]" => "interface",
                    "[peer]" => {
                        wg.peers.push(Peer::default());
                        "peer"
                    }
                    _ => {
                        return Err(format!(
                            "Line {}: “{line}” isn't a WireGuard section.",
                            n + 1
                        ));
                    }
                };
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(format!("Line {} isn't a setting.", n + 1));
            };
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_string());
            let list = || -> Vec<String> {
                v.split(',')
                    .map(|x| x.trim().to_string())
                    .filter(|x| !x.is_empty())
                    .collect()
            };
            let num = || v.parse::<u32>().ok();
            match (section, k.as_str()) {
                ("interface", "privatekey") => wg.private_key = v.clone(),
                ("interface", "address") => wg.addresses.extend(list()),
                ("interface", "dns") => wg.dns.extend(list()),
                ("interface", "listenport") => wg.listen_port = num(),
                ("interface", "mtu") => wg.mtu = num(),
                ("peer", _) => {
                    let p = wg.peers.last_mut().unwrap();
                    match k.as_str() {
                        "publickey" => p.public_key = v.clone(),
                        "presharedkey" => p.preshared_key = Some(v.clone()),
                        "endpoint" => p.endpoint = Some(v.clone()),
                        "allowedips" => p.allowed_ips.extend(list()),
                        "persistentkeepalive" => p.keepalive = num(),
                        _ => {}
                    }
                }
                ("interface", other) => {
                    return Err(format!(
                        "This file uses a setting Gimbal can't set up yet: {other} (line {}).",
                        n + 1
                    ));
                }
                _ => return Err(format!("Line {} comes before [Interface].", n + 1)),
            }
        }
        if !key_ok(&wg.private_key) {
            return Err("The file has no private key, or it isn't one.".into());
        }
        if wg.addresses.is_empty() {
            return Err("The file gives this computer no address (Address).".into());
        }
        if wg.peers.is_empty() {
            return Err("The file has no [Peer] to connect to.".into());
        }
        for p in &wg.peers {
            if !key_ok(&p.public_key) {
                return Err("A peer's public key is missing or isn't one.".into());
            }
            if p.allowed_ips.is_empty() {
                return Err("A peer has no AllowedIPs.".into());
            }
        }
        Ok(wg)
    }

    /// Everything through it (an AllowedIPs of 0.0.0.0/0).
    pub fn full_tunnel(&self) -> bool {
        self.peers.iter().any(|p| {
            p.allowed_ips
                .iter()
                .any(|a| a == "0.0.0.0/0" || a == "::/0")
        })
    }

    /// NetworkManager's settings for it. `name` is the VPN's name;
    /// `interface` its interface (at most 15 characters).
    pub fn settings(&self, name: &str) -> Settings {
        let mut s = Settings::new();
        s.insert(
            "connection".into(),
            connection(name, "wireguard", Some(&interface_name(name))),
        );
        let mut wg = BTreeMap::new();
        wg.insert("private-key".into(), Value::Str(self.private_key.clone()));
        wg.insert("private-key-flags".into(), Value::U32(0));
        if let Some(p) = self.listen_port {
            wg.insert("listen-port".into(), Value::U32(p));
        }
        if let Some(m) = self.mtu {
            wg.insert("mtu".into(), Value::U32(m));
        }
        let peers = self
            .peers
            .iter()
            .map(|p| {
                let mut d = BTreeMap::new();
                d.insert("public-key".into(), Value::Str(p.public_key.clone()));
                d.insert("allowed-ips".into(), Value::StrList(p.allowed_ips.clone()));
                if let Some(e) = &p.endpoint {
                    d.insert("endpoint".into(), Value::Str(e.clone()));
                }
                if let Some(k) = &p.preshared_key {
                    d.insert("preshared-key".into(), Value::Str(k.clone()));
                    d.insert("preshared-key-flags".into(), Value::U32(0));
                }
                if let Some(k) = p.keepalive {
                    d.insert("persistent-keepalive".into(), Value::U32(k));
                }
                d
            })
            .collect();
        wg.insert("peers".into(), Value::Dicts(peers));
        s.insert("wireguard".into(), wg);
        let (v4, v6): (Vec<&String>, Vec<&String>) =
            self.addresses.iter().partition(|a| !a.contains(':'));
        s.insert("ipv4".into(), manual(&v4, &self.dns, false));
        if v6.is_empty() {
            let mut ip6 = BTreeMap::new();
            ip6.insert("method".into(), Value::Str("disabled".into()));
            s.insert("ipv6".into(), ip6);
        } else {
            s.insert("ipv6".into(), manual(&v6, &[], true));
        }
        s
    }
}

/// An interface name from the VPN's name: letters and digits, `wg-` first,
/// at most 15 characters (the kernel's limit).
pub fn interface_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let clean = if clean.is_empty() {
        "vpn".to_string()
    } else {
        clean
    };
    format!("wg-{}", &clean[..clean.len().min(12)])
}

fn connection(name: &str, kind: &str, iface: Option<&str>) -> BTreeMap<String, Value> {
    let mut c = BTreeMap::new();
    c.insert("id".into(), Value::Str(name.to_string()));
    c.insert("type".into(), Value::Str(kind.into()));
    c.insert("autoconnect".into(), Value::Bool(false));
    if let Some(i) = iface {
        c.insert("interface-name".into(), Value::Str(i.into()));
    }
    c
}

fn manual(addresses: &[&String], dns: &[String], v6: bool) -> BTreeMap<String, Value> {
    let mut ip = BTreeMap::new();
    if addresses.is_empty() {
        ip.insert("method".into(), Value::Str("disabled".into()));
        return ip;
    }
    ip.insert("method".into(), Value::Str("manual".into()));
    let data = addresses
        .iter()
        .filter_map(|a| crate::ipconfig::split_cidr(a, v6))
        .map(|(addr, prefix)| {
            let mut d = BTreeMap::new();
            d.insert("address".into(), Value::Str(addr));
            d.insert("prefix".into(), Value::U32(prefix));
            d
        })
        .collect();
    ip.insert("address-data".into(), Value::Dicts(data));
    let v4dns: Vec<u32> = dns
        .iter()
        .filter_map(|d| d.parse::<std::net::Ipv4Addr>().ok())
        .map(crate::ipconfig::dns_u32)
        .collect();
    if !v6 && !v4dns.is_empty() {
        ip.insert("dns".into(), Value::U32List(v4dns));
    }
    ip
}

/// IPsec (NetworkManager-libreswan), typed in (NE1, NE2).
#[derive(Debug, Clone, PartialEq)]
pub struct Ipsec {
    pub name: String,
    /// The gateway's name or address.
    pub gateway: String,
    /// IKEv1 (school and work gateways), else IKEv2.
    pub ikev1: bool,
    /// IKEv1 aggressive mode: the plugin uses it only with a group name
    /// (`leftid`), found in the build VM (step 0).
    pub aggressive: bool,
    /// The group name (leftid), as the gateway knows it.
    pub group: String,
    /// The gateway's own identity (rightid), if it says one.
    pub gateway_id: String,
    pub user: String,
    /// The group key (pre-shared key). Saved: Noctalia's prompt can only
    /// ask for one password (step 0), and it's the gateway's shared key.
    pub group_key: String,
    /// "Save the password"; off = asked every time (NE3).
    pub save_password: bool,
    pub password: String,
    /// The gateway's algorithms, if it needs particular ones
    /// ("aes128-sha2_256-modp2048"; libreswan 5 wants `-`, not `;`).
    pub ike: String,
    pub esp: String,
}

impl Default for Ipsec {
    fn default() -> Self {
        Ipsec {
            name: String::new(),
            gateway: String::new(),
            ikev1: true,
            aggressive: true,
            group: String::new(),
            gateway_id: String::new(),
            user: String::new(),
            group_key: String::new(),
            save_password: false,
            password: String::new(),
            ike: String::new(),
            esp: String::new(),
        }
    }
}

fn host_ok(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c))
}

fn proposal_ok(p: &str) -> bool {
    p.chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_,;".contains(c))
}

impl Ipsec {
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Give the VPN a name.".into());
        }
        if !host_ok(self.gateway.trim()) {
            return Err("The gateway should be a name like vpn.school.edu or an address.".into());
        }
        if self.ikev1 && self.aggressive && self.group.trim().is_empty() {
            return Err("Aggressive mode needs the group name the gateway expects.".into());
        }
        if self.ikev1 && self.group_key.is_empty() {
            return Err("Type the group key (the pre-shared key).".into());
        }
        if !proposal_ok(&self.ike) || !proposal_ok(&self.esp) {
            return Err("The algorithms look like aes128-sha2_256-modp2048.".into());
        }
        Ok(())
    }

    /// The gateway's identity: "@name" for a name, as libreswan writes it.
    fn id(v: &str) -> String {
        let v = v.trim();
        if v.is_empty() || v.starts_with('@') || v.parse::<std::net::IpAddr>().is_ok() {
            v.to_string()
        } else {
            format!("@{v}")
        }
    }

    pub fn data(&self) -> BTreeMap<String, String> {
        let mut d = BTreeMap::new();
        d.insert("right".into(), self.gateway.trim().to_string());
        d.insert(
            "ikev2".into(),
            if self.ikev1 { "never" } else { "insist" }.into(),
        );
        if self.ikev1 {
            if self.aggressive {
                d.insert("aggrmode".into(), "yes".into());
            }
            if !self.user.trim().is_empty() {
                d.insert("leftxauthusername".into(), self.user.trim().to_string());
            }
            d.insert("pskvalue-flags".into(), "0".into());
            d.insert(
                "xauthpassword-flags".into(),
                if self.save_password { "0" } else { "2" }.into(),
            );
        }
        if !self.group.trim().is_empty() {
            d.insert("leftid".into(), Ipsec::id(&self.group));
        }
        if !self.gateway_id.trim().is_empty() {
            d.insert("rightid".into(), Ipsec::id(&self.gateway_id));
        }
        for (k, v) in [("ike", &self.ike), ("esp", &self.esp)] {
            if !v.trim().is_empty() {
                d.insert(k.into(), v.trim().replace(';', "-"));
            }
        }
        d
    }

    pub fn secrets(&self) -> BTreeMap<String, String> {
        let mut s = BTreeMap::new();
        if !self.group_key.is_empty() {
            s.insert("pskvalue".into(), self.group_key.clone());
        }
        if self.save_password && !self.password.is_empty() {
            s.insert("xauthpassword".into(), self.password.clone());
        }
        s
    }

    pub fn settings(&self) -> Settings {
        vpn_settings(&self.name, LIBRESWAN, self.data(), self.secrets())
    }

    /// Read back from a connection's `vpn.data` (secrets aren't read).
    pub fn from_data(name: &str, d: &BTreeMap<String, String>) -> Ipsec {
        let g = |k: &str| d.get(k).cloned().unwrap_or_default();
        Ipsec {
            name: name.to_string(),
            gateway: g("right"),
            ikev1: g("ikev2") != "insist" && g("ikev2") != "yes",
            aggressive: g("aggrmode") == "yes",
            group: g("leftid").trim_start_matches('@').to_string(),
            gateway_id: g("rightid").trim_start_matches('@').to_string(),
            user: g("leftxauthusername"),
            save_password: g("xauthpassword-flags") == "0",
            ike: g("ike"),
            esp: g("esp"),
            ..Ipsec::default()
        }
    }
}

/// OpenConnect's protocols.
pub const OPENCONNECT_PROTOCOLS: [(&str, &str); 3] = [
    ("anyconnect", "Cisco AnyConnect"),
    ("fortinet", "Fortinet SSL VPN"),
    ("gp", "Palo Alto GlobalProtect"),
];

/// OpenConnect, typed in: the protocol and the gateway; the sign-in is the
/// plugin's own (its web or password form, asked when connecting).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OpenConnect {
    pub name: String,
    pub protocol: String,
    pub gateway: String,
}

impl OpenConnect {
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Give the VPN a name.".into());
        }
        if !OPENCONNECT_PROTOCOLS
            .iter()
            .any(|(p, _)| *p == self.protocol)
        {
            return Err("Choose the kind of gateway.".into());
        }
        let host = self
            .gateway
            .trim()
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or("");
        if !host_ok(host) {
            return Err("The gateway should be a name like vpn.company.com.".into());
        }
        Ok(())
    }

    pub fn settings(&self) -> Settings {
        let mut d = BTreeMap::new();
        d.insert("gateway".into(), self.gateway.trim().to_string());
        d.insert("protocol".into(), self.protocol.clone());
        for k in ["cookie-flags", "gateway-flags", "gwcert-flags"] {
            d.insert(k.into(), "2".into());
        }
        vpn_settings(&self.name, OPENCONNECT, d, BTreeMap::new())
    }
}

fn vpn_settings(
    name: &str,
    service: &str,
    data: BTreeMap<String, String>,
    secrets: BTreeMap<String, String>,
) -> Settings {
    let mut s = Settings::new();
    s.insert("connection".into(), connection(name.trim(), "vpn", None));
    let mut v = BTreeMap::new();
    v.insert("service-type".into(), Value::Str(service.into()));
    v.insert("data".into(), Value::StrMap(data));
    if !secrets.is_empty() {
        v.insert("secrets".into(), Value::StrMap(secrets));
    }
    s.insert("vpn".into(), v);
    let mut ip4 = BTreeMap::new();
    ip4.insert("method".into(), Value::Str("auto".into()));
    s.insert("ipv4".into(), ip4);
    let mut ip6 = BTreeMap::new();
    ip6.insert("method".into(), Value::Str("auto".into()));
    s.insert("ipv6".into(), ip6);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
    const PUB: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";

    fn conf() -> String {
        format!(
            "[Interface]\nPrivateKey = {KEY}\nAddress = 10.64.1.2/32, fc00:bbbb::2/128\nDNS = 10.64.0.1\n\n[Peer]\nPublicKey = {PUB}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = 185.65.134.1:51820 # a comment\n"
        )
    }

    #[test]
    fn a_wireguard_file() {
        let wg = WireGuard::parse(&conf()).unwrap();
        assert_eq!(wg.addresses, vec!["10.64.1.2/32", "fc00:bbbb::2/128"]);
        assert_eq!(wg.dns, vec!["10.64.0.1"]);
        assert!(wg.full_tunnel());
        let s = wg.settings("Mullvad Sweden");
        assert_eq!(
            s["connection"]["interface-name"],
            Value::Str("wg-mullvadswede".into())
        );
        assert_eq!(s["wireguard"]["private-key"], Value::Str(KEY.into()));
        let Value::Dicts(peers) = &s["wireguard"]["peers"] else {
            panic!()
        };
        assert_eq!(
            peers[0]["endpoint"],
            Value::Str("185.65.134.1:51820".into())
        );
        assert_eq!(s["ipv4"]["method"], Value::Str("manual".into()));
        let Value::Dicts(a) = &s["ipv4"]["address-data"] else {
            panic!()
        };
        assert_eq!(a[0]["address"], Value::Str("10.64.1.2".into()));
        assert_eq!(a[0]["prefix"], Value::U32(32));
        assert_eq!(
            s["ipv4"]["dns"],
            Value::U32List(vec![u32::from_le_bytes([10, 64, 0, 1])])
        );
        assert_eq!(s["ipv6"]["method"], Value::Str("manual".into()));
        // Two peers, a split tunnel.
        let two = format!(
            "[Interface]\nPrivateKey={KEY}\nAddress=10.0.0.2/24\n[Peer]\nPublicKey={PUB}\nAllowedIPs=10.0.0.0/24\n[Peer]\nPublicKey={PUB}\nAllowedIPs=10.1.0.0/24\nPersistentKeepalive=25\n"
        );
        let wg = WireGuard::parse(&two).unwrap();
        assert_eq!(wg.peers.len(), 2);
        assert_eq!(wg.peers[1].keepalive, Some(25));
        assert!(!wg.full_tunnel());
    }

    #[test]
    fn wireguard_files_that_cant_be_used() {
        let no_key = conf().replace(&format!("PrivateKey = {KEY}\n"), "");
        let e = WireGuard::parse(&no_key).unwrap_err();
        assert_eq!(e, "The file has no private key, or it isn't one.");
        let bad = conf().replace("[Peer]", "[Pear]");
        assert!(
            WireGuard::parse(&bad)
                .unwrap_err()
                .contains("isn't a WireGuard section")
        );
        let unknown = conf().replace("DNS = 10.64.0.1", "PostUp = iptables -A …");
        let e = WireGuard::parse(&unknown).unwrap_err();
        assert!(
            e.starts_with("This file uses a setting Gimbal can't set up yet: postup"),
            "{e}"
        );
        // A key never appears in a message.
        let short = conf().replace(PUB, "abc");
        let e = WireGuard::parse(&short).unwrap_err();
        assert!(!e.contains(KEY) && !e.contains("abc"), "{e}");
        assert_eq!(interface_name("!!"), "wg-vpn");
    }

    #[test]
    fn an_ipsec_gateway_like_fits() {
        let mut f = Ipsec {
            name: "School".into(),
            gateway: "vpn.school.edu".into(),
            group: "students".into(),
            user: "ada".into(),
            group_key: "group-secret".into(),
            ike: "aes128-sha2_256;modp2048".into(),
            ..Ipsec::default()
        };
        f.check().unwrap();
        let d = f.data();
        assert_eq!(d["right"], "vpn.school.edu");
        assert_eq!(d["ikev2"], "never");
        assert_eq!(d["aggrmode"], "yes");
        assert_eq!(d["leftid"], "@students");
        assert_eq!(d["ike"], "aes128-sha2_256-modp2048");
        assert_eq!(d["pskvalue-flags"], "0");
        assert_eq!(d["xauthpassword-flags"], "2", "asked every time");
        assert_eq!(f.secrets().get("xauthpassword"), None);
        assert_eq!(f.secrets()["pskvalue"], "group-secret");
        // Saved password.
        f.save_password = true;
        f.password = "pw".into();
        assert_eq!(f.data()["xauthpassword-flags"], "0");
        assert_eq!(f.secrets()["xauthpassword"], "pw");
        // Read back (no secrets).
        let back = Ipsec::from_data("School", &f.data());
        assert_eq!(back.group, "students");
        assert!(back.aggressive && back.ikev1 && back.save_password);
        // An address as the gateway's identity stays as it is.
        f.gateway_id = "163.118.181.14".into();
        assert_eq!(f.data()["rightid"], "163.118.181.14");
        // Checks.
        let mut g = f.clone();
        g.group.clear();
        assert_eq!(
            g.check().unwrap_err(),
            "Aggressive mode needs the group name the gateway expects."
        );
        g.gateway = "vpn school".into();
        assert!(g.check().is_err());
        let v2 = Ipsec {
            ikev1: false,
            aggressive: false,
            ..f.clone()
        };
        assert_eq!(v2.data()["ikev2"], "insist");
        assert!(!v2.data().contains_key("aggrmode"));
        let s = f.settings();
        assert_eq!(s["vpn"]["service-type"], Value::Str(LIBRESWAN.into()));
        assert_eq!(s["connection"]["type"], Value::Str("vpn".into()));
    }

    #[test]
    fn openconnect_and_kinds() {
        let o = OpenConnect {
            name: "Work".into(),
            protocol: "fortinet".into(),
            gateway: "https://vpn.company.com/".into(),
        };
        o.check().unwrap();
        let s = o.settings();
        let Value::StrMap(d) = &s["vpn"]["data"] else {
            panic!()
        };
        assert_eq!(d["protocol"], "fortinet");
        assert!(
            OpenConnect {
                protocol: "x".into(),
                ..o.clone()
            }
            .check()
            .is_err()
        );
        assert_eq!(Kind::of("wireguard", ""), Some(Kind::WireGuard));
        assert_eq!(Kind::of("vpn", LIBRESWAN), Some(Kind::Ipsec));
        assert_eq!(Kind::of("vpn", "org.example"), Some(Kind::Other));
        assert_eq!(Kind::of("802-11-wireless", ""), None);
        let v = Vpn {
            conn_type: "vpn".into(),
            service: OPENVPN.into(),
            state: State::On,
            ..Vpn::default()
        };
        assert_eq!(v.subtitle(), "OpenVPN · Connected");
        assert_eq!(State::from_nm(1), State::Connecting);
    }
}
