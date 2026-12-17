// SPDX-License-Identifier: GPL-3.0-or-later
//! Tailscale's answers for the tailnet door (AI5): who this computer is
//! signed in as, its name, whether HTTPS certificates are on, what port
//! 443's `/` serves now, the API key's constant-time check, and the owner
//! of a loopback connection from `/proc/net/tcp`. Pure data; the director
//! runs the commands and opens the listener.

use serde_json::Value;
use sha2::{Digest, Sha256};

pub const NOT_INSTALLED: &str = "Install Tailscale from the Store first.";
pub const NOT_SIGNED_IN: &str = "Sign in to Tailscale first (Settings → Network → Tailscale).";
pub const HTTPS_OFF: &str =
    "Turn on HTTPS certificates for your tailnet in Tailscale's admin console (DNS page).";
pub const ONLY_OWN: &str = "Only your own devices can use this computer's AI. Sign in to Tailscale with the same account on that device.";
pub const ONLY_OWN_KEY: &str = "Only your own devices can use this computer's AI. Sign in to Tailscale with the same account on that device, or use the key.";
pub const WRONG_KEY: &str = "The key is wrong.";
pub const DOOR_ONLY_TAILSCALE: &str = "This door is only for Tailscale.";
pub const RULE_LEFT: &str = "Tailscale didn't remove the rule. Turn it off with: tailscale serve --https=443 --set-path=/ off";
/// AI5 r2: the loopback port the tailnet door listens on while it is open.
pub const PORT: u16 = 13304;
/// The local address the tailnet door listens on: loopback only.
pub const BIND_ADDR: &str = "127.0.0.1:13304";
/// The target our `tailscale serve` rule points at.
pub const TARGET: &str = "http://127.0.0.1:13304";
pub fn port_taken_problem() -> String {
    format!(
        "Port {PORT} on this computer is in use by another program, so other devices can't be let in."
    )
}

/// The pieces of `tailscale status --json` the door needs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Info {
    pub signed_in: bool,
    /// The account this computer is signed in as (Self.UserID → User[id].LoginName).
    pub login: Option<String>,
    /// This computer's Tailscale name, without the trailing dot.
    pub dns_name: Option<String>,
    pub https_certs: bool,
}

/// Reads `tailscale status --json`. Values keep their name in the real
/// output; tests use alice@example.com and desktop.example.ts.net.
pub fn parse_status(json: &Value) -> Result<Info, String> {
    let state = json
        .get("BackendState")
        .and_then(Value::as_str)
        .unwrap_or("");
    let signed_in = state == "Running";
    let me = json.get("Self").cloned().unwrap_or(Value::Null);
    let user_id = match me.get("UserID") {
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    };
    let login = user_id.and_then(|id| {
        json.get("User")?
            .get(&id)?
            .get("LoginName")?
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    });
    let dns_name = me
        .get("DNSName")
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('.').to_string())
        .filter(|s| !s.is_empty());
    let https_certs = json
        .get("CertDomains")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(|s| !s.is_empty())));
    Ok(Info {
        signed_in,
        login,
        dns_name,
        https_certs,
    })
}

/// `tailscale status --json` as an [`Info`].
pub fn parse_status_str(text: &str) -> Result<Info, String> {
    let v: Value = serde_json::from_str(text)
        .map_err(|_| "Tailscale's status couldn't be read.".to_string())?;
    parse_status(&v)
}

/// What 443's `/` points at in `tailscale serve status --json`, if
/// anything.
pub fn serve_target_443_root(json: &Value) -> Option<String> {
    let web = json.get("Web")?.as_object()?;
    for (host_port, server) in web {
        // Web keys are "NAME.ts.net:443" (or just the port in older files).
        let on_443 = host_port.ends_with(":443") || host_port == "443";
        if !on_443 {
            continue;
        }
        let handlers = server
            .get("Handlers")
            .or_else(|| server.get("handlers"))
            .and_then(Value::as_object)?;
        if let Some(h) = handlers.get("/") {
            if let Some(proxy) = h
                .get("Proxy")
                .or_else(|| h.get("proxy"))
                .and_then(Value::as_str)
            {
                return Some(proxy.to_string());
            }
            return Some("something else".into());
        }
    }
    None
}

/// Whether a serve target is the director's tailnet door: exactly
/// `http://127.0.0.1:13304` (or the two shorter forms Tailscale may write).
pub fn target_is_ours(target: &str) -> bool {
    matches!(
        target,
        "http://127.0.0.1:13304" | "127.0.0.1:13304" | "http://localhost:13304"
    )
}

/// Whether `tailscale serve status --json` already has our door at 443's `/`.
pub fn serve_has_ours(json: &Value) -> bool {
    serve_target_443_root(json).is_some_and(|t| target_is_ours(&t))
}

/// The target in plain words for the "already shares something else" line.
pub fn target_words(target: &str) -> String {
    if let Some(path) = target.strip_prefix("unix://") {
        return format!("a program on this computer at {path}");
    }
    if let Some(path) = target.strip_prefix("unix:") {
        return format!("a program on this computer at {path}");
    }
    if target.starts_with("http://") || target.starts_with("https://") {
        return target.to_string();
    }
    if target == "something else" {
        return "something else on this computer".into();
    }
    target.to_string()
}

pub fn conflict_problem(dns: &str, target: &str) -> String {
    format!(
        "Tailscale already shares something else at https://{dns}/. Turn that off first, or ask for help. It shares {}.",
        target_words(target)
    )
}

/// The local end of a `/proc/net/tcp` or `/proc/net/tcp6` address column
/// (`0100007F:3410` for 127.0.0.1:13328), as an IPv4 address and port.
/// IPv4-mapped IPv6 loopback (`::ffff:127.0.0.1`) reads as 127.0.0.1.
fn parse_proc_end(text: &str) -> Option<(std::net::Ipv4Addr, u16)> {
    let (addr, port) = text.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let ip = match addr.len() {
        8 => {
            let n = u32::from_str_radix(addr, 16).ok()?;
            std::net::Ipv4Addr::from(n.to_le_bytes())
        }
        32 => {
            let mut bytes = [0u8; 16];
            for (i, chunk) in addr.as_bytes().chunks(8).enumerate() {
                let word = std::str::from_utf8(chunk).ok()?;
                let n = u32::from_str_radix(word, 16).ok()?;
                bytes[i * 4..i * 4 + 4].copy_from_slice(&n.to_le_bytes());
            }
            let v6 = std::net::Ipv6Addr::from(bytes);
            v6.to_ipv4_mapped()?
        }
        _ => return None,
    };
    Some((ip, port))
}

/// Looks up the owner uid of the established connection whose local end is
/// `127.0.0.1:<local_port>` and whose remote end is
/// `127.0.0.1:<remote_port>` in `/proc/net/tcp` (or `/proc/net/tcp6`) text.
/// Rows in other states (LISTEN, TIME_WAIT, …) are ignored.
pub fn proc_tcp_uid(text: &str, local_port: u16, remote_port: u16) -> Option<u32> {
    let here = std::net::Ipv4Addr::LOCALHOST;
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 8 {
            continue;
        }
        // Fields: sl local rem st tx:rx tr:tm retrnsmt uid ...
        let Some((lip, lport)) = parse_proc_end(fields[1]) else {
            continue;
        };
        let Some((rip, rport)) = parse_proc_end(fields[2]) else {
            continue;
        };
        let Ok(state) = u8::from_str_radix(fields[3], 16) else {
            continue;
        };
        if state != 0x01 {
            continue;
        }
        if lip == here
            && rip == here
            && lport == local_port
            && rport == remote_port
            && let Ok(uid) = fields[7].parse::<u32>()
        {
            return Some(uid);
        }
    }
    None
}

/// The connecting socket's owner uid, read from `/proc/net/tcp` and
/// `/proc/net/tcp6` by the port pair (the client's local port and our
/// listening port). None when no established row matches.
pub fn peer_uid_from_proc(peer: std::net::SocketAddr, our_port: u16) -> Option<u32> {
    let local_port = peer.port();
    for path in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(text) = std::fs::read_to_string(path)
            && let Some(uid) = proc_tcp_uid(&text, local_port, our_port)
        {
            return Some(uid);
        }
    }
    None
}

fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let d = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&d);
    out
}

fn hex_decode_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    for i in 0..32 {
        let hi = (bytes[i * 2] as char).to_digit(16)?;
        let lo = (bytes[i * 2 + 1] as char).to_digit(16)?;
        out[i] = ((hi << 4) | lo) as u8;
    }
    Some(out)
}

/// Compares two byte strings in constant time: every byte is looked at,
/// whatever the first difference is.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// Whether a sent token's SHA-256 is the stored hex digest, checked in
/// constant time.
pub fn key_matches(token: &str, sha_hex: &str) -> bool {
    let Some(expected) = hex_decode_32(sha_hex) else {
        return false;
    };
    let got = sha256_bytes(token.as_bytes());
    constant_time_eq(&got, &expected)
}

/// The SHA-256 of a key, in lowercase hex.
pub fn sha256_hex(text: &str) -> String {
    sha256_bytes(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn status_json() -> Value {
        serde_json::json!({
            "BackendState": "Running",
            "CertDomains": ["desktop.example.ts.net"],
            "Self": {
                "UserID": 42,
                "DNSName": "desktop.example.ts.net.",
                "HostName": "desktop"
            },
            "User": {
                "42": { "LoginName": "alice@example.com" }
            }
        })
    }

    #[test]
    fn status_gives_login_name_and_https() {
        let i = parse_status(&status_json()).unwrap();
        assert!(i.signed_in);
        assert_eq!(i.login.as_deref(), Some("alice@example.com"));
        assert_eq!(i.dns_name.as_deref(), Some("desktop.example.ts.net"));
        assert!(i.https_certs);
        let out = serde_json::json!({"BackendState":"NeedsLogin","CertDomains":null,"Self":{"DNSName":""},"Peer":null});
        let i = parse_status(&out).unwrap();
        assert!(!i.signed_in && !i.https_certs && i.login.is_none());
    }

    #[test]
    fn serve_status_finds_ours_and_someone_elses() {
        let empty = serde_json::json!({});
        assert_eq!(serve_target_443_root(&empty), None);
        assert!(!serve_has_ours(&empty));
        for target in [
            "http://127.0.0.1:13304",
            "127.0.0.1:13304",
            "http://localhost:13304",
        ] {
            let ours = serde_json::json!({
                "TCP": {"443": {"HTTPS": true}},
                "Web": {
                    "desktop.example.ts.net:443": {
                        "Handlers": { "/": { "Proxy": target } }
                    }
                }
            });
            assert!(serve_has_ours(&ours), "{target}");
        }
        let other = serde_json::json!({
            "Web": {
                "desktop.example.ts.net:443": {
                    "Handlers": { "/": { "Proxy": "http://127.0.0.1:3000" } }
                }
            }
        });
        assert_eq!(
            serve_target_443_root(&other).as_deref(),
            Some("http://127.0.0.1:3000")
        );
        assert!(!serve_has_ours(&other));
        let p = conflict_problem("desktop.example.ts.net", "http://127.0.0.1:3000");
        assert!(p.starts_with(
            "Tailscale already shares something else at https://desktop.example.ts.net/."
        ));
        assert!(p.contains("http://127.0.0.1:3000"));
    }

    #[test]
    fn proc_net_tcp_finds_the_matching_established_owner() {
        // IPv4 and IPv6 (IPv4-mapped loopback) rows, made-up ports and uids.
        // 0100007F = 127.0.0.1; 0000000000000000FFFF00000100007F = ::ffff:127.0.0.1.
        let fixture = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:3410 0100007F:33F8 01 00000000:00000000 00:00000000 00000000     0        0 1001 1
   1: 0100007F:3411 0100007F:33F8 01 00000000:00000000 00:00000000 00000000  1000        0 1002 1
   2: 0000000000000000FFFF00000100007F:3412 0000000000000000FFFF00000100007F:33F8 01 00000000:00000000 00:00000000 00000000     0        0 1003 1
   3: 0100007F:3413 0100007F:33F8 06 00000000:00000000 00:00000000 00000000     0        0 1004 1
   4: 0100007F:3410 0100007F:33F8 06 00000000:00000000 00:00000000 00000000  1000        0 1005 1
   5: 00000000000000000000000001000000:3415 00000000000000000000000001000000:33F8 01 00000000:00000000 00:00000000 00000000     0        0 1006 1
";
        // 0x3410 = 13328, 0x33F8 = 13304.
        assert_eq!(proc_tcp_uid(fixture, 0x3410, 0x33F8), Some(0));
        assert_eq!(proc_tcp_uid(fixture, 0x3411, 0x33F8), Some(1000));
        assert_eq!(proc_tcp_uid(fixture, 0x3412, 0x33F8), Some(0));
        // TIME_WAIT rows for the same pair are ignored, and no match is None.
        assert_eq!(proc_tcp_uid(fixture, 0x3413, 0x33F8), None);
        assert_eq!(proc_tcp_uid(fixture, 0x3410, 0x33F9), None);
        assert_eq!(proc_tcp_uid(fixture, 0x3414, 0x33F8), None);
        // ::1 is not 127.0.0.1.
        assert_eq!(proc_tcp_uid(fixture, 0x3415, 0x33F8), None);
    }

    #[test]
    fn key_check_is_constant_time_and_requires_the_right_key() {
        let key = "gai-example-key";
        let sha = sha256_hex(key);
        assert!(key_matches(key, &sha));
        assert!(!key_matches("gai-wrong-key", &sha));
        assert!(!key_matches(key, "00"));
        assert!(constant_time_eq(b"abcdef", b"abcdef"));
        assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert_eq!(
            sha256_hex(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
