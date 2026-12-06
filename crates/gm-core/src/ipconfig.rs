// SPDX-License-Identifier: GPL-3.0-or-later
//! A connection's details and its IP settings, for Settings → Network
//! (gimbal-manager-prompts/M10-network.md, NE1): automatic or manual IPv4
//! (address, router, DNS), automatic or off IPv6, checked and in words.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};

use crate::settings::Value;

/// `10.64.1.2/32` → ("10.64.1.2", 32). `v6` says which kind is wanted.
pub fn split_cidr(a: &str, v6: bool) -> Option<(String, u32)> {
    let (addr, prefix) = a.trim().split_once('/').unwrap_or((a.trim(), ""));
    let ip: IpAddr = addr.parse().ok()?;
    if ip.is_ipv6() != v6 {
        return None;
    }
    let max = if v6 { 128 } else { 32 };
    let prefix = if prefix.is_empty() {
        max
    } else {
        prefix.parse::<u32>().ok().filter(|p| *p <= max)?
    };
    Some((addr.to_string(), prefix))
}

/// An IPv4 DNS server as NetworkManager's `au` wants it: the address's
/// bytes in network order, read as a little-endian number.
pub fn dns_u32(a: Ipv4Addr) -> u32 {
    u32::from_le_bytes(a.octets())
}

pub fn dns_from_u32(v: u32) -> Ipv4Addr {
    Ipv4Addr::from(v.to_le_bytes())
}

/// IPv4: automatic (DHCP) or manual.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Ip4 {
    pub manual: bool,
    /// "192.168.1.50/24".
    pub address: String,
    pub router: String,
    /// Extra or manual DNS servers.
    pub dns: Vec<String>,
}

impl Ip4 {
    pub fn check(&self) -> Result<(), String> {
        if self.manual {
            if split_cidr(&self.address, false).is_none() || !self.address.contains('/') {
                return Err("The address looks like 192.168.1.50/24.".into());
            }
            if !self.router.trim().is_empty() && self.router.trim().parse::<Ipv4Addr>().is_err() {
                return Err("The router looks like 192.168.1.1.".into());
            }
        }
        for d in &self.dns {
            if d.trim().parse::<Ipv4Addr>().is_err() {
                return Err(format!("“{d}” isn't an IPv4 address."));
            }
        }
        Ok(())
    }

    /// The `ipv4` setting's properties that change; the rest of the
    /// connection's `ipv4` stays.
    pub fn properties(&self) -> BTreeMap<String, Value> {
        let mut p = BTreeMap::new();
        let dns: Vec<u32> = self
            .dns
            .iter()
            .filter_map(|d| d.trim().parse::<Ipv4Addr>().ok())
            .map(dns_u32)
            .collect();
        p.insert("dns".into(), Value::U32List(dns));
        if self.manual {
            p.insert("method".into(), Value::Str("manual".into()));
            let (addr, prefix) = split_cidr(&self.address, false).unwrap_or_default();
            let mut d = BTreeMap::new();
            d.insert("address".into(), Value::Str(addr));
            d.insert("prefix".into(), Value::U32(prefix));
            p.insert("address-data".into(), Value::Dicts(vec![d]));
            p.insert("gateway".into(), Value::Str(self.router.trim().to_string()));
        } else {
            p.insert("method".into(), Value::Str("auto".into()));
            p.insert("address-data".into(), Value::Dicts(Vec::new()));
            // No "gateway": NetworkManager refuses even an empty one with no
            // addresses (found in the build VM); gm-network removes it.
        }
        p
    }

    /// "192.168.1.5, 1.1.1.1" → the list.
    pub fn parse_dns(text: &str) -> Vec<String> {
        text.split([',', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    }
}

/// What a connection has now (NetworkManager's IP config objects).
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Details {
    pub interface: String,
    pub ip4: Vec<String>,
    pub ip6: Vec<String>,
    pub router: String,
    pub dns: Vec<String>,
    pub hardware: String,
    /// Mb/s; 0 = unknown.
    pub speed: u32,
}

impl Details {
    /// The page's lines: (title, value). Empty values are left out.
    pub fn lines(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        let mut add = |t: &str, s: String| {
            if !s.is_empty() {
                v.push((t.to_string(), s));
            }
        };
        add("IPv4 address", self.ip4.join(", "));
        add("IPv6 address", self.ip6.join(", "));
        add("Router", self.router.clone());
        add("DNS", self.dns.join(", "));
        add("Hardware address", self.hardware.clone());
        add(
            "Speed",
            match self.speed {
                0 => String::new(),
                s if s >= 1000 && s % 1000 == 0 => format!("{} Gb/s", s / 1000),
                s => format!("{s} Mb/s"),
            },
        );
        add("Interface", self.interface.clone());
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_dns() {
        assert_eq!(
            split_cidr("10.0.0.2/24", false),
            Some(("10.0.0.2".into(), 24))
        );
        assert_eq!(split_cidr("10.0.0.2", false), Some(("10.0.0.2".into(), 32)));
        assert_eq!(split_cidr("10.0.0.2/33", false), None);
        assert_eq!(split_cidr("fc00::2/64", false), None);
        assert_eq!(split_cidr("fc00::2/64", true), Some(("fc00::2".into(), 64)));
        let a: Ipv4Addr = "10.98.0.1".parse().unwrap();
        assert_eq!(dns_from_u32(dns_u32(a)), a);
        // Network order: 1.1.1.2 → bytes 1,1,1,2.
        assert_eq!(
            dns_u32("1.1.1.2".parse().unwrap()).to_le_bytes(),
            [1, 1, 1, 2]
        );
        assert_eq!(
            Ip4::parse_dns("1.1.1.1, 9.9.9.9 "),
            vec!["1.1.1.1", "9.9.9.9"]
        );
    }

    #[test]
    fn manual_and_automatic() {
        let m = Ip4 {
            manual: true,
            address: "192.168.1.50/24".into(),
            router: "192.168.1.1".into(),
            dns: vec!["1.1.1.1".into()],
        };
        m.check().unwrap();
        let p = m.properties();
        assert_eq!(p["method"], Value::Str("manual".into()));
        assert_eq!(p["gateway"], Value::Str("192.168.1.1".into()));
        let Value::Dicts(a) = &p["address-data"] else {
            panic!()
        };
        assert_eq!(a[0]["prefix"], Value::U32(24));
        assert!(
            Ip4 {
                address: "192.168.1.50".into(),
                ..m.clone()
            }
            .check()
            .is_err()
        );
        assert!(
            Ip4 {
                router: "router".into(),
                ..m.clone()
            }
            .check()
            .is_err()
        );
        assert!(
            Ip4 {
                dns: vec!["x".into()],
                ..m.clone()
            }
            .check()
            .unwrap_err()
            .contains("“x”")
        );
        let auto = Ip4::default();
        auto.check().unwrap();
        assert_eq!(auto.properties()["method"], Value::Str("auto".into()));
        assert_eq!(auto.properties()["address-data"], Value::Dicts(vec![]));
    }

    #[test]
    fn details_in_words() {
        let d = Details {
            interface: "enp0s1".into(),
            ip4: vec!["10.0.2.15/24".into()],
            router: "10.0.2.2".into(),
            dns: vec!["10.0.2.3".into()],
            hardware: "52:54:00:12:34:56".into(),
            speed: 1000,
            ..Details::default()
        };
        let l = d.lines();
        assert_eq!(l[0], ("IPv4 address".into(), "10.0.2.15/24".into()));
        assert!(l.contains(&("Speed".into(), "1 Gb/s".into())));
        assert!(!l.iter().any(|(t, _)| t == "IPv6 address"));
    }
}
