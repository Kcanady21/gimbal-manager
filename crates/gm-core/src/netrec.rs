// SPDX-License-Identifier: GPL-3.0-or-later
//! What a trial connected to (M50 Part A), from two records:
//! - pasta's packet capture of the sandbox's own network (a pcap stream,
//!   read as it's written so a big download never fills the disk): DNS
//!   questions and answers, each TCP connection's first packet, and the
//!   name a TLS connection asks for (SNI). Contents are never read past
//!   the TLS greeting;
//! - strace's `connect` lines (`PID<program> connect(…)`): which program
//!   made each connection.
//!
//! No I/O here: gm-system feeds the bytes and saves the summary.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::IpAddr;

/// When a connection was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// While the installer ran.
    Install,
    /// While the installed app ran in its trial (Part B).
    Trial,
}

/// One host the run connected to, with how often.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    /// Its name (from DNS or TLS), else the address.
    pub host: String,
    /// Its address, when the name came from elsewhere.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub address: String,
    pub port: u16,
    pub count: u32,
    /// The programs that made it (from strace), when known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<String>,
    pub phase: Phase,
    /// No name was ever looked up or asked for: a bare address.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bare: bool,
    /// UDP (QUIC, calls, time): carries no readable name, so a nameless
    /// one isn't a sign of anything.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub udp: bool,
    /// An address on the person's own network (their router, another
    /// computer, one of their Tailscale machines), not the internet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

/// What the capture showed, kept small.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// Names looked up, in order, each once.
    pub asked: Vec<String>,
    /// Address -> the name whose answer gave it.
    pub answers: BTreeMap<String, String>,
    /// (address, port) -> (connections, TLS name).
    pub flows: Vec<Flow>,
    /// The capture was cut short or unreadable after this many packets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken_after: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flow {
    pub address: String,
    pub port: u16,
    pub udp: bool,
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sni: Option<String>,
}

/// The most distinct flows and names kept: a run that connects to more is
/// summarised, not stored whole.
const MAX_FLOWS: usize = 2000;
const MAX_NAMES: usize = 2000;
/// Bytes of one packet kept for reading: enough for any TLS greeting.
const KEEP: usize = 4096;

/// A pcap stream read piece by piece (`feed`), then `finish`.
#[derive(Debug, Default)]
pub struct Capture {
    buf: Vec<u8>,
    header: Option<Header>,
    /// Bytes of the current packet still to skip (past `KEEP`).
    skip: usize,
    packets: u64,
    seen: Seen,
    /// The TCP connections waiting for their TLS greeting: (address, port).
    open: Vec<(String, u16)>,
    broken: bool,
}

#[derive(Debug, Clone, Copy)]
struct Header {
    big_endian: bool,
    nanos: bool,
    link: u32,
}

impl Capture {
    pub fn new() -> Capture {
        Capture::default()
    }

    /// Reads more of the stream. Never fails: anything it can't read stops
    /// the reading and is noted in `Seen::broken_after`.
    pub fn feed(&mut self, bytes: &[u8]) {
        if self.broken {
            return;
        }
        let mut bytes = bytes;
        if self.skip > 0 {
            let n = self.skip.min(bytes.len());
            self.skip -= n;
            bytes = &bytes[n..];
        }
        self.buf.extend_from_slice(bytes);
        loop {
            if self.skip > 0 {
                let n = self.skip.min(self.buf.len());
                self.buf.drain(..n);
                self.skip -= n;
                if self.skip > 0 {
                    return;
                }
            }
            let Some(h) = self.header else {
                if self.buf.len() < 24 {
                    return;
                }
                let magic = [self.buf[0], self.buf[1], self.buf[2], self.buf[3]];
                let (big_endian, nanos) = match magic {
                    [0xd4, 0xc3, 0xb2, 0xa1] => (false, false),
                    [0xa1, 0xb2, 0xc3, 0xd4] => (true, false),
                    [0x4d, 0x3c, 0xb2, 0xa1] => (false, true),
                    [0xa1, 0xb2, 0x3c, 0x4d] => (true, true),
                    _ => {
                        self.broken = true;
                        return;
                    }
                };
                let link = u32_at(&self.buf, 20, big_endian);
                self.header = Some(Header {
                    big_endian,
                    nanos,
                    link,
                });
                self.buf.drain(..24);
                continue;
            };
            let _ = h.nanos;
            if self.buf.len() < 16 {
                return;
            }
            let incl = u32_at(&self.buf, 8, h.big_endian) as usize;
            if incl > 1 << 24 {
                self.broken = true;
                return;
            }
            let kept = incl.min(KEEP);
            if self.buf.len() < 16 + kept {
                return;
            }
            let packet: Vec<u8> = self.buf[16..16 + kept].to_vec();
            self.buf.drain(..16 + kept);
            self.skip = incl - kept;
            self.packets += 1;
            if h.link == 1 {
                self.ethernet(&packet);
            }
        }
    }

    pub fn finish(mut self) -> Seen {
        if self.broken {
            self.seen.broken_after = Some(self.packets);
        }
        self.seen
    }

    fn ethernet(&mut self, p: &[u8]) {
        if p.len() < 14 {
            return;
        }
        let ether = u16::from_be_bytes([p[12], p[13]]);
        let ip = &p[14..];
        let (proto, src, dst, l4) = match ether {
            0x0800 if ip.len() >= 20 => {
                let ihl = usize::from(ip[0] & 0x0f) * 4;
                if ip.len() < ihl {
                    return;
                }
                let s = IpAddr::from([ip[12], ip[13], ip[14], ip[15]]);
                let d = IpAddr::from([ip[16], ip[17], ip[18], ip[19]]);
                (ip[9], s, d, &ip[ihl..])
            }
            0x86dd if ip.len() >= 40 => {
                let (mut s, mut a) = ([0u8; 16], [0u8; 16]);
                s.copy_from_slice(&ip[8..24]);
                a.copy_from_slice(&ip[24..40]);
                (ip[6], IpAddr::from(s), IpAddr::from(a), &ip[40..])
            }
            _ => return,
        };
        match proto {
            17 if l4.len() >= 8 => {
                let sport = u16::from_be_bytes([l4[0], l4[1]]);
                let dport = u16::from_be_bytes([l4[2], l4[3]]);
                let body = &l4[8..];
                if dport == 53 {
                    if let Some(q) = dns_question(body) {
                        self.asked(q);
                    }
                    self.flow(&dst.to_string(), dport, true);
                } else if sport == 53 {
                    self.dns_answers(body);
                } else if !self.sent_to(&src.to_string(), sport) {
                    self.flow(&dst.to_string(), dport, true);
                }
            }
            6 if l4.len() >= 20 => {
                let dport = u16::from_be_bytes([l4[2], l4[3]]);
                let off = usize::from(l4[12] >> 4) * 4;
                let flags = l4[13];
                let syn = flags & 0x02 != 0 && flags & 0x10 == 0;
                let addr = dst.to_string();
                if syn {
                    self.flow(&addr, dport, false);
                    if !self.open.iter().any(|(a, p)| *a == addr && *p == dport) {
                        self.open.push((addr, dport));
                        if self.open.len() > 256 {
                            self.open.remove(0);
                        }
                    }
                } else if l4.len() > off
                    && let Some(i) = self
                        .open
                        .iter()
                        .position(|(a, p)| *a == addr && *p == dport)
                {
                    let body = &l4[off..];
                    if body.first() == Some(&0x16) {
                        if let Some(name) = tls_sni(body)
                            && let Some(f) = self
                                .seen
                                .flows
                                .iter_mut()
                                .find(|f| !f.udp && f.address == addr && f.port == dport)
                            && f.sni.is_none()
                        {
                            f.sni = Some(name);
                        }
                        self.open.remove(i);
                    } else if !body.is_empty() {
                        self.open.remove(i);
                    }
                }
            }
            _ => {}
        }
    }

    /// Whether the run sent UDP to this address and port before: a packet
    /// from there is the answer, not a connection of its own.
    fn sent_to(&self, address: &str, port: u16) -> bool {
        self.seen
            .flows
            .iter()
            .any(|f| f.udp && f.port == port && f.address == address)
    }

    fn asked(&mut self, name: String) {
        if !self.seen.asked.contains(&name) && self.seen.asked.len() < MAX_NAMES {
            self.seen.asked.push(name);
        }
    }

    fn flow(&mut self, address: &str, port: u16, udp: bool) {
        if let Some(f) = self
            .seen
            .flows
            .iter_mut()
            .find(|f| f.udp == udp && f.port == port && f.address == address)
        {
            // UDP has no connections: its first packet counts once.
            if !udp {
                f.count = f.count.saturating_add(1);
            }
            return;
        }
        if self.seen.flows.len() < MAX_FLOWS {
            self.seen.flows.push(Flow {
                address: address.to_string(),
                port,
                udp,
                count: 1,
                sni: None,
            });
        }
    }

    fn dns_answers(&mut self, msg: &[u8]) {
        let Some(question) = dns_question(msg) else {
            return;
        };
        if msg.len() < 12 {
            return;
        }
        let qd = u16::from_be_bytes([msg[4], msg[5]]);
        let an = u16::from_be_bytes([msg[6], msg[7]]);
        let mut at = 12;
        for _ in 0..qd {
            let Some((_, next)) = dns_name(msg, at) else {
                return;
            };
            at = next + 4;
        }
        for _ in 0..an {
            let Some((_, next)) = dns_name(msg, at) else {
                return;
            };
            if msg.len() < next + 10 {
                return;
            }
            let kind = u16::from_be_bytes([msg[next], msg[next + 1]]);
            let len = usize::from(u16::from_be_bytes([msg[next + 8], msg[next + 9]]));
            let data = next + 10;
            if msg.len() < data + len {
                return;
            }
            let addr = match (kind, len) {
                (1, 4) => Some(IpAddr::from([
                    msg[data],
                    msg[data + 1],
                    msg[data + 2],
                    msg[data + 3],
                ])),
                (28, 16) => {
                    let mut a = [0u8; 16];
                    a.copy_from_slice(&msg[data..data + 16]);
                    Some(IpAddr::from(a))
                }
                _ => None,
            };
            if let Some(a) = addr
                && self.seen.answers.len() < MAX_NAMES
            {
                self.seen
                    .answers
                    .entry(a.to_string())
                    .or_insert_with(|| question.clone());
            }
            at = data + len;
        }
    }
}

fn u32_at(b: &[u8], at: usize, big: bool) -> u32 {
    let x = [b[at], b[at + 1], b[at + 2], b[at + 3]];
    if big {
        u32::from_be_bytes(x)
    } else {
        u32::from_le_bytes(x)
    }
}

/// A DNS message's first question's name, lower case.
fn dns_question(msg: &[u8]) -> Option<String> {
    if msg.len() < 12 || u16::from_be_bytes([msg[4], msg[5]]) == 0 {
        return None;
    }
    let (name, _) = dns_name(msg, 12)?;
    (!name.is_empty()).then(|| name.to_ascii_lowercase())
}

/// A (possibly compressed) DNS name at `at`, and where the next field
/// starts.
fn dns_name(msg: &[u8], at: usize) -> Option<(String, usize)> {
    let mut parts: Vec<String> = Vec::new();
    let mut i = at;
    let mut end = None;
    let mut jumps = 0;
    loop {
        let len = *msg.get(i)?;
        if len == 0 {
            end.get_or_insert(i + 1);
            break;
        }
        if len & 0xc0 == 0xc0 {
            let lo = *msg.get(i + 1)?;
            end.get_or_insert(i + 2);
            i = usize::from(u16::from_be_bytes([len & 0x3f, lo]));
            jumps += 1;
            if jumps > 16 {
                return None;
            }
            continue;
        }
        let l = usize::from(len);
        let label = msg.get(i + 1..i + 1 + l)?;
        if !label
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_')
        {
            return None;
        }
        parts.push(String::from_utf8_lossy(label).into_owned());
        if parts.len() > 64 {
            return None;
        }
        i += 1 + l;
    }
    Some((parts.join("."), end?))
}

/// The server name a TLS ClientHello asks for.
fn tls_sni(rec: &[u8]) -> Option<String> {
    // Record: type 22, version (2), length (2); handshake: type 1, length (3).
    if rec.len() < 9 || rec[0] != 0x16 || rec[5] != 0x01 {
        return None;
    }
    let hs = &rec[9..];
    // version (2) + random (32)
    let mut i = 34;
    let sid = usize::from(*hs.get(i)?);
    i += 1 + sid;
    let suites = usize::from(u16::from_be_bytes([*hs.get(i)?, *hs.get(i + 1)?]));
    i += 2 + suites;
    let comp = usize::from(*hs.get(i)?);
    i += 1 + comp;
    let ext_len = usize::from(u16::from_be_bytes([*hs.get(i)?, *hs.get(i + 1)?]));
    i += 2;
    let end = (i + ext_len).min(hs.len());
    while i + 4 <= end {
        let kind = u16::from_be_bytes([hs[i], hs[i + 1]]);
        let len = usize::from(u16::from_be_bytes([hs[i + 2], hs[i + 3]]));
        let data = hs.get(i + 4..i + 4 + len)?;
        if kind == 0 && data.len() >= 5 && data[2] == 0 {
            let n = usize::from(u16::from_be_bytes([data[3], data[4]]));
            let name = data.get(5..5 + n)?;
            if name
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(c))
            {
                return Some(String::from_utf8_lossy(name).to_ascii_lowercase());
            }
            return None;
        }
        i += 4 + len;
    }
    None
}

/// strace's `connect` lines: (address, port) -> programs, from lines like
/// `7<curl> connect(5, {sa_family=AF_INET, sin_port=htons(443),
/// sin_addr=inet_addr("1.2.3.4")}, 16) = 0`.
pub fn programs(strace: &str) -> BTreeMap<(String, u16), Vec<String>> {
    let mut out: BTreeMap<(String, u16), Vec<String>> = BTreeMap::new();
    for line in strace.lines() {
        let Some(c) = line.find(" connect(") else {
            continue;
        };
        let program = line[..c]
            .split_once('<')
            .and_then(|(_, rest)| rest.strip_suffix('>'))
            .unwrap_or_default();
        let rest = &line[c..];
        let port = rest
            .split_once("_port=htons(")
            .and_then(|(_, r)| r.split_once(')'))
            .and_then(|(n, _)| n.parse::<u16>().ok());
        let address = if rest.contains("AF_INET6") {
            rest.split_once("inet_pton(AF_INET6, \"")
                .and_then(|(_, r)| r.split_once('"'))
                .map(|(a, _)| a.to_string())
        } else if rest.contains("AF_INET,") {
            rest.split_once("inet_addr(\"")
                .and_then(|(_, r)| r.split_once('"'))
                .map(|(a, _)| a.to_string())
        } else {
            None
        };
        let (Some(port), Some(address)) = (port, address) else {
            continue;
        };
        // An IPv4 address written as IPv6 (::ffff:1.2.3.4).
        let address = address
            .strip_prefix("::ffff:")
            .filter(|a| a.contains('.'))
            .map(String::from)
            .unwrap_or(address);
        let list = out.entry((address, port)).or_default();
        if !program.is_empty() && !list.iter().any(|p| p == program) {
            list.push(program.to_string());
        }
    }
    out
}

/// Whether an address is this computer's or a private network's (pasta's
/// own, the resolver's): not a host on the internet.
pub fn is_local(address: &str) -> bool {
    match address.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => {
            a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_broadcast()
                || a.is_multicast()
                // Tailscale's and other carrier-grade NAT addresses.
                || (a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]))
        }
        Ok(IpAddr::V6(a)) => {
            a.is_loopback()
                || a.is_unspecified()
                || a.is_multicast()
                || (a.segments()[0] & 0xfe00) == 0xfc00
                || (a.segments()[0] & 0xffc0) == 0xfe80
        }
        Err(_) => false,
    }
}

/// Addresses that aren't another machine's: this one's own loopback, and the
/// "anyone there?" ones every desktop program calls out to.
fn is_nobody(address: &str) -> bool {
    match address.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => {
            a.is_loopback()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_broadcast()
                || a.is_multicast()
        }
        Ok(IpAddr::V6(a)) => {
            a.is_loopback()
                || a.is_unspecified()
                || a.is_multicast()
                || (a.segments()[0] & 0xffc0) == 0xfe80
        }
        Err(_) => false,
    }
}

/// The connections to show: every flow to another machine, on the internet or
/// the person's own network, named from TLS or DNS, with strace's programs.
/// Name lookups at the computer's own `resolvers` are left out (they show as
/// the names); port 53 of anything else isn't one.
pub fn connections(
    seen: &Seen,
    strace: &str,
    phase: Phase,
    resolvers: &[String],
) -> Vec<Connection> {
    let progs = programs(strace);
    let mut out: Vec<Connection> = Vec::new();
    let mut push = |address: &str, port: u16, count: u32, sni: Option<&str>, udp: bool| {
        if is_nobody(address) || (port == 53 && resolvers.iter().any(|r| r == address)) {
            return;
        }
        let name = sni
            .map(String::from)
            .or_else(|| seen.answers.get(address).cloned());
        let bare = name.is_none();
        let host = name.clone().unwrap_or_else(|| address.to_string());
        let programs = progs
            .get(&(address.to_string(), port))
            .cloned()
            .unwrap_or_default();
        if let Some(c) = out
            .iter_mut()
            .find(|c| c.host == host && c.port == port && c.udp == udp)
        {
            c.count = c.count.saturating_add(count);
            for p in programs {
                if !c.programs.contains(&p) {
                    c.programs.push(p);
                }
            }
            return;
        }
        out.push(Connection {
            address: if bare {
                String::new()
            } else {
                address.to_string()
            },
            host,
            port,
            count,
            programs,
            phase,
            bare,
            udp,
            local: is_local(address),
        });
    };
    for f in &seen.flows {
        push(&f.address, f.port, f.count, f.sni.as_deref(), f.udp);
    }
    // Only when the capture was cut short: strace's own. A whole capture
    // already has every connection, and strace also logs the probes programs
    // make to choose between addresses, which send nothing.
    if seen.broken_after.is_some() {
        for (address, port) in progs.keys() {
            if !seen
                .flows
                .iter()
                .any(|f| f.address == *address && f.port == *port)
            {
                push(address, *port, 1, None, false);
            }
        }
    }
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.host.cmp(&b.host)));
    out
}

/// The part of a host name its owner registered (`cdn.example.com` ->
/// `example.com`, `a.b.co.uk` -> `b.co.uk`), for "is this the app's own
/// host". Addresses come back as they are.
pub fn site(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.parse::<IpAddr>().is_ok() {
        return host;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() <= 2 {
        return host;
    }
    let n = labels.len();
    // Two-part endings where people register a third label.
    const TWO: &[&str] = &[
        "co.uk",
        "org.uk",
        "ac.uk",
        "gov.uk",
        "com.au",
        "net.au",
        "org.au",
        "co.jp",
        "co.nz",
        "com.br",
        "com.cn",
        "co.in",
        "co.kr",
        "com.mx",
        "co.za",
        "github.io",
        "amazonaws.com",
        "cloudfront.net",
        "googleapis.com",
        "workers.dev",
        "r2.dev",
        "web.app",
        "firebaseapp.com",
        "herokuapp.com",
        "onrender.com",
        "fly.dev",
        "gitlab.io",
        "pages.dev",
        "netlify.app",
        "vercel.app",
        "codeberg.page",
    ];
    let last_two = format!("{}.{}", labels[n - 2], labels[n - 1]);
    if TWO.contains(&last_two.as_str()) {
        labels[n - 3..].join(".")
    } else {
        last_two
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tiny pcap writer for tests: Ethernet frames around IPv4 packets.
    pub struct Pcap(pub Vec<u8>);

    impl Pcap {
        pub fn new() -> Pcap {
            let mut b = Vec::new();
            b.extend_from_slice(&[0xd4, 0xc3, 0xb2, 0xa1]);
            b.extend_from_slice(&2u16.to_le_bytes());
            b.extend_from_slice(&4u16.to_le_bytes());
            b.extend_from_slice(&[0; 8]);
            b.extend_from_slice(&65535u32.to_le_bytes());
            b.extend_from_slice(&1u32.to_le_bytes());
            Pcap(b)
        }
        fn frame(&mut self, ip: Vec<u8>) {
            let mut f = vec![0u8; 12];
            f.extend_from_slice(&[0x08, 0x00]);
            f.extend(ip);
            self.0.extend_from_slice(&[0; 8]);
            self.0.extend_from_slice(&(f.len() as u32).to_le_bytes());
            self.0.extend_from_slice(&(f.len() as u32).to_le_bytes());
            self.0.extend(f);
        }
        fn ipv4(proto: u8, src: [u8; 4], dst: [u8; 4], l4: Vec<u8>) -> Vec<u8> {
            let mut ip = vec![0x45, 0, 0, 0, 0, 0, 0, 0, 64, proto, 0, 0];
            ip.extend(src);
            ip.extend(dst);
            ip.extend(l4);
            ip
        }
        pub fn dns_query(&mut self, dst: [u8; 4], name: &str) {
            let mut msg = vec![0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
            msg.extend(qname(name));
            msg.extend([0, 1, 0, 1]);
            let mut udp = vec![0xc0, 0x00, 0, 53, 0, 0, 0, 0];
            udp.extend(msg);
            self.frame(Self::ipv4(17, [10, 0, 2, 15], dst, udp));
        }
        pub fn dns_answer(&mut self, from: [u8; 4], name: &str, addr: [u8; 4]) {
            let mut msg = vec![0x12, 0x34, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
            msg.extend(qname(name));
            msg.extend([0, 1, 0, 1]);
            // The answer's name is a pointer to the question's (offset 12).
            msg.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
            msg.extend(addr);
            let mut udp = vec![0, 53, 0xc0, 0x00, 0, 0, 0, 0];
            udp.extend(msg);
            self.frame(Self::ipv4(17, from, [10, 0, 2, 15], udp));
        }
        pub fn udp(&mut self, from: ([u8; 4], u16), to: ([u8; 4], u16)) {
            let mut udp = from.1.to_be_bytes().to_vec();
            udp.extend(to.1.to_be_bytes());
            udp.extend([0; 12]);
            self.frame(Self::ipv4(17, from.0, to.0, udp));
        }
        pub fn syn(&mut self, dst: [u8; 4], port: u16) {
            let mut tcp = vec![0xc0, 0x01];
            tcp.extend(port.to_be_bytes());
            tcp.extend([0; 8]);
            tcp.extend([0x50, 0x02, 0, 0, 0, 0, 0, 0]);
            self.frame(Self::ipv4(6, [10, 0, 2, 15], dst, tcp));
        }
        pub fn hello(&mut self, dst: [u8; 4], port: u16, sni: &str) {
            let mut tcp = vec![0xc0, 0x01];
            tcp.extend(port.to_be_bytes());
            tcp.extend([0; 8]);
            tcp.extend([0x50, 0x18, 0, 0, 0, 0, 0, 0]);
            tcp.extend(client_hello(sni));
            self.frame(Self::ipv4(6, [10, 0, 2, 15], dst, tcp));
        }
        /// A big packet (a download's data), to be skipped past.
        pub fn bulk(&mut self, dst: [u8; 4], port: u16, size: usize) {
            let mut tcp = vec![0xc0, 0x01];
            tcp.extend(port.to_be_bytes());
            tcp.extend([0; 8]);
            tcp.extend([0x50, 0x10, 0, 0, 0, 0, 0, 0]);
            tcp.extend(std::iter::repeat_n(0x17u8, size));
            self.frame(Self::ipv4(6, dst, [10, 0, 2, 15], tcp));
        }
    }

    fn qname(name: &str) -> Vec<u8> {
        let mut v = Vec::new();
        for l in name.split('.') {
            v.push(l.len() as u8);
            v.extend(l.as_bytes());
        }
        v.push(0);
        v
    }

    fn client_hello(sni: &str) -> Vec<u8> {
        let mut ext = Vec::new();
        let name = sni.as_bytes();
        let list_len = (name.len() + 3) as u16;
        ext.extend([0, 0]);
        ext.extend((list_len + 2).to_be_bytes());
        ext.extend(list_len.to_be_bytes());
        ext.push(0);
        ext.extend((name.len() as u16).to_be_bytes());
        ext.extend(name);
        let mut hs = vec![3, 3];
        hs.extend([7u8; 32]);
        hs.push(0); // session id
        hs.extend([0, 2, 0x13, 0x01]); // one suite
        hs.extend([1, 0]); // compression
        hs.extend((ext.len() as u16).to_be_bytes());
        hs.extend(ext);
        let mut body = vec![1];
        body.extend(&(hs.len() as u32).to_be_bytes()[1..]);
        body.extend(hs);
        let mut rec = vec![0x16, 3, 1];
        rec.extend((body.len() as u16).to_be_bytes());
        rec.extend(body);
        rec
    }

    fn sample() -> Vec<u8> {
        let mut p = Pcap::new();
        p.dns_query([100, 100, 100, 100], "example.com");
        p.dns_answer([100, 100, 100, 100], "example.com", [93, 184, 215, 14]);
        p.syn([93, 184, 215, 14], 443);
        p.hello([93, 184, 215, 14], 443, "www.example.com");
        p.bulk([93, 184, 215, 14], 443, 60_000);
        p.syn([203, 0, 113, 9], 8080);
        p.0
    }

    #[test]
    fn a_capture_gives_names_hosts_and_bare_addresses() {
        let mut c = Capture::new();
        c.feed(&sample());
        let seen = c.finish();
        assert_eq!(seen.asked, ["example.com"]);
        assert_eq!(seen.answers.get("93.184.215.14").unwrap(), "example.com");
        assert!(seen.broken_after.is_none());
        let strace = "7<curl> connect(5, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr(\"93.184.215.14\")}, 16) = -1 EINPROGRESS\n\
                      9<python3> connect(3, {sa_family=AF_INET, sin_port=htons(8080), sin_addr=inet_addr(\"203.0.113.9\")}, 16) = 0\n\
                      7<curl> connect(5, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr(\"100.100.100.100\")}, 16) = 0\n";
        let conns = connections(
            &seen,
            strace,
            Phase::Install,
            &["100.100.100.100".to_string()],
        );
        assert_eq!(conns.len(), 2, "{conns:?}");
        let web = conns.iter().find(|c| c.port == 443).unwrap();
        assert_eq!(web.host, "www.example.com");
        assert_eq!(web.address, "93.184.215.14");
        assert_eq!(web.programs, ["curl"]);
        assert!(!web.bare);
        let raw = conns.iter().find(|c| c.port == 8080).unwrap();
        assert_eq!(raw.host, "203.0.113.9");
        assert!(raw.bare);
        assert_eq!(raw.programs, ["python3"]);
    }

    #[test]
    fn your_own_network_and_other_name_servers_are_shown() {
        let mut p = Pcap::new();
        p.dns_query([192, 168, 1, 1], "example.com");
        // Another name server: a way to send things out unseen.
        p.dns_query([203, 0, 113, 53], "c2VjcmV0.example.net");
        p.syn([192, 168, 1, 20], 445);
        p.udp(([10, 0, 2, 15], 5353), ([224, 0, 0, 251], 5353));
        // A question and its answer are one connection, to the other end.
        p.udp(([10, 0, 2, 15], 40000), ([192, 168, 1, 20], 137));
        p.udp(([192, 168, 1, 20], 137), ([10, 0, 2, 15], 40000));
        let mut c = Capture::new();
        c.feed(&p.0);
        let conns = connections(
            &c.finish(),
            "",
            Phase::Install,
            &["192.168.1.1".to_string()],
        );
        let shown: Vec<(&str, u16, bool)> = conns
            .iter()
            .map(|c| (c.host.as_str(), c.port, c.local))
            .collect();
        assert_eq!(
            shown,
            [
                ("192.168.1.20", 445, true),
                ("192.168.1.20", 137, true),
                ("203.0.113.53", 53, false)
            ]
        );
    }

    #[test]
    fn the_stream_reads_the_same_in_any_pieces() {
        let whole = sample();
        let mut one = Capture::new();
        one.feed(&whole);
        let one = one.finish();
        for size in [1, 7, 100, 4097, 65536] {
            let mut c = Capture::new();
            for chunk in whole.chunks(size) {
                c.feed(chunk);
            }
            assert_eq!(c.finish(), one, "pieces of {size}");
        }
    }

    #[test]
    fn garbage_stops_reading_and_says_so() {
        let mut c = Capture::new();
        c.feed(b"this is not a capture at all......");
        let seen = c.finish();
        assert_eq!(seen.broken_after, Some(0));
        // Only strace's connections are left.
        let strace = "3<sh> connect(4, {sa_family=AF_INET6, sin6_port=htons(443), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, \"2606:4700::1\", &sin6_addr), sin6_scope_id=0}, 28) = 0\n";
        let conns = connections(&seen, strace, Phase::Trial, &[]);
        assert_eq!(conns.len(), 1);
        assert_eq!(conns[0].host, "2606:4700::1");
        assert_eq!(conns[0].phase, Phase::Trial);
        assert!(conns[0].bare);
    }

    #[test]
    fn local_addresses_and_sites() {
        for a in [
            "127.0.0.1",
            "10.0.2.2",
            "192.168.1.3",
            "100.100.100.100",
            "::1",
            "fd7a::53",
            "fe80::1",
        ] {
            assert!(is_local(a), "{a}");
        }
        for a in ["93.184.215.14", "2606:4700::1"] {
            assert!(!is_local(a), "{a}");
        }
        assert_eq!(site("cdn.example.com"), "example.com");
        assert_eq!(site("example.com"), "example.com");
        assert_eq!(site("files.a.co.uk"), "a.co.uk");
        assert_eq!(site("kcanady21.github.io"), "kcanady21.github.io");
        assert_eq!(site("1.2.3.4"), "1.2.3.4");
    }

    #[test]
    fn strace_lines_give_programs() {
        let s = "12<node> connect(19, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr(\"1.2.3.4\")}, 16 <unfinished ...>\n\
                 12<node> <... connect resumed>) = 0\n\
                 4<git-remote-https> connect(3, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr(\"1.2.3.4\")}, 16) = 0\n\
                 4<x> connect(3, {sa_family=AF_UNIX, sun_path=\"/run/x\"}, 110) = -1\n";
        let p = programs(s);
        assert_eq!(p.len(), 1);
        assert_eq!(
            p[&("1.2.3.4".to_string(), 443)],
            ["node", "git-remote-https"]
        );
    }
}
