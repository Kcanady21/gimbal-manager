// SPDX-License-Identifier: GPL-3.0-or-later
//! Tailscale's answers for the tailnet door (AI5): who this computer is
//! signed in as, its name, whether HTTPS certificates are on, what port
//! 443's `/` serves now, and the API key's constant-time check. Pure data;
//! the director runs the commands and opens the socket.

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

/// Whether a serve target is the director's Unix socket.
pub fn target_is_ours(target: &str, socket: &std::path::Path) -> bool {
    let want = format!("unix:{}", socket.display());
    let want2 = format!("unix://{}", socket.display());
    target == want || target == want2
}

/// Whether `tailscale serve status --json` already has our socket at 443's `/`.
pub fn serve_has_ours(json: &Value, socket: &std::path::Path) -> bool {
    serve_target_443_root(json).is_some_and(|t| target_is_ours(&t, socket))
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
        let socket = std::path::Path::new("/run/user/1000/gimbal-ai/tailnet.sock");
        let empty = serde_json::json!({});
        assert_eq!(serve_target_443_root(&empty), None);
        assert!(!serve_has_ours(&empty, socket));
        let ours = serde_json::json!({
            "TCP": {"443": {"HTTPS": true}},
            "Web": {
                "desktop.example.ts.net:443": {
                    "Handlers": { "/": { "Proxy": "unix:/run/user/1000/gimbal-ai/tailnet.sock" } }
                }
            }
        });
        assert!(serve_has_ours(&ours, socket));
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
        assert!(!serve_has_ours(&other, socket));
        let p = conflict_problem("desktop.example.ts.net", "http://127.0.0.1:3000");
        assert!(p.starts_with(
            "Tailscale already shares something else at https://desktop.example.ts.net/."
        ));
        assert!(p.contains("http://127.0.0.1:3000"));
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
