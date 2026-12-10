// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Sharing (gimbal-manager-prompts/M21-sharing.md): `sharing.json`
//! both ways, `authorized_keys` lines, `net usershare info`, Sunshine's
//! answers and every line of words.
//!
//! - Remote login, shared folders and remote desktop are switched in
//!   `sharing.json` (gimbald `SetSharing`), which gimbal-nix's `sharing.nix`
//!   applies over a machine's own lines (SR3).
//! - SSH keys and shared folders are the person's own (no password).

use serde::{Deserialize, Serialize};

/// gimbald's file beside `configuration.nix`.
pub const FILE_NAME: &str = "sharing.json";

/// What's switched; `None` leaves it to the machine's configuration.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct SharingFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_desktop: Option<bool>,
}

impl SharingFile {
    pub fn parse(text: &str) -> Result<SharingFile, String> {
        serde_json::from_str(text).map_err(|e| format!("sharing.json: {e}"))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// For History and the job's message: "remote login on, shared
    /// folders off".
    pub fn words(&self) -> String {
        let mut out = Vec::new();
        for (name, v) in [
            ("remote login", self.ssh),
            ("shared folders", self.folders),
            ("remote desktop", self.remote_desktop),
        ] {
            if let Some(on) = v {
                out.push(format!("{name} {}", if on { "on" } else { "off" }));
            }
        }
        if out.is_empty() {
            "as the computer's own configuration says".into()
        } else {
            out.join(", ")
        }
    }
}

/// What's running now, as the page shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct State {
    pub ssh: bool,
    pub folders: bool,
    pub remote_desktop: bool,
}

/// "Open to your network: remote login and shared folders", or that
/// nothing is.
pub fn firewall_words(s: &State) -> String {
    let mut open = Vec::new();
    if s.ssh {
        open.push("remote login");
    }
    if s.folders {
        open.push("shared folders");
    }
    if s.remote_desktop {
        open.push("remote desktop");
    }
    match open.len() {
        0 => "Nothing is open to your network.".into(),
        1 => format!("Open to your network: {}.", open[0]),
        _ => {
            let last = open.pop().unwrap_or_default();
            format!("Open to your network: {} and {last}.", open.join(", "))
        }
    }
}

/// Key types sshd takes, and how the page names them.
const KEY_TYPES: [(&str, &str); 7] = [
    ("ssh-ed25519", "ed25519"),
    ("ssh-rsa", "RSA"),
    ("ecdsa-sha2-nistp256", "ECDSA"),
    ("ecdsa-sha2-nistp384", "ECDSA"),
    ("ecdsa-sha2-nistp521", "ECDSA"),
    ("sk-ssh-ed25519@openssh.com", "ed25519 security key"),
    ("sk-ecdsa-sha2-nistp256@openssh.com", "ECDSA security key"),
];

/// One `authorized_keys` line.
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub line: String,
    /// "ed25519", "RSA"…
    pub kind: String,
    pub comment: String,
}

impl Key {
    /// "ed25519 · gimbal-laptop".
    pub fn words(&self) -> String {
        if self.comment.is_empty() {
            format!("{} key", self.kind)
        } else {
            format!("{} · {}", self.kind, self.comment)
        }
    }
}

/// Splits on whitespace outside double quotes (options may quote spaces).
fn fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in line.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                cur.push(ch);
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn base64_ok(s: &str) -> bool {
    s.len() >= 16
        && s.len().is_multiple_of(4)
        && s.trim_end_matches('=').len() + 2 >= s.len()
        && s.trim_end_matches('=')
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/')
}

/// A key line checked: options (if any), a known type, its base64 and a
/// comment. The base64 must start with the type's own name (as every
/// OpenSSH key does: "AAAAC3NzaC1lZDI1NTE5" is "ssh-ed25519").
pub fn parse_key(line: &str) -> Result<Key, String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Err("That's empty.".into());
    }
    if line.contains('\n') {
        return Err("Paste one key, on one line.".into());
    }
    if line.contains("PRIVATE KEY") {
        return Err("That's a private key. Paste the public one (the .pub file).".into());
    }
    let f = fields(line);
    let Some(at) = f.iter().position(|w| KEY_TYPES.iter().any(|(t, _)| t == w)) else {
        return Err(
            "That isn't an SSH public key (it should start with ssh-ed25519, ssh-rsa or ecdsa-…)."
                .into(),
        );
    };
    let kind = &f[at];
    let Some(blob) = f.get(at + 1) else {
        return Err("The key itself is missing after its type.".into());
    };
    if !base64_ok(blob) || !blob.starts_with(&type_prefix(kind)) {
        return Err("That key is damaged or cut short. Copy it again.".into());
    }
    Ok(Key {
        line: line.to_string(),
        kind: KEY_TYPES
            .iter()
            .find(|(t, _)| t == kind)
            .map(|(_, w)| w.to_string())
            .unwrap_or_default(),
        comment: f[at + 2..].join(" "),
    })
}

/// The first base64 characters every key of this type starts with: the
/// length (4 bytes) and the type's name, encoded, up to the last whole
/// group of three bytes.
fn type_prefix(kind: &str) -> String {
    let mut bytes = (kind.len() as u32).to_be_bytes().to_vec();
    bytes.extend_from_slice(kind.as_bytes());
    let whole = bytes.len() / 3 * 3;
    base64(&bytes[..whole])
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The keys in an `authorized_keys` file (comments and blank lines left
/// out; lines that aren't keys too).
pub fn keys(text: &str) -> Vec<Key> {
    text.lines().filter_map(|l| parse_key(l).ok()).collect()
}

/// The file with a key added (once; the same key again is refused).
pub fn add_key(text: &str, line: &str) -> Result<String, String> {
    let k = parse_key(line)?;
    let blob = |l: &str| {
        let f = fields(l);
        f.iter()
            .position(|w| KEY_TYPES.iter().any(|(t, _)| t == w))
            .and_then(|i| f.get(i + 1).cloned())
    };
    let new_blob = blob(&k.line);
    if text
        .lines()
        .any(|l| blob(l).is_some() && blob(l) == new_blob)
    {
        return Err("That key is already there.".into());
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&k.line);
    out.push('\n');
    Ok(out)
}

/// The file without one key line; every other line kept.
pub fn remove_key(text: &str, line: &str) -> String {
    let mut out: String = text
        .lines()
        .filter(|l| l.trim() != line.trim())
        .collect::<Vec<_>>()
        .join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// One of the person's shared folders (`net usershare info`).
#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    pub name: String,
    pub path: String,
    pub comment: String,
    /// Everyone may change files (`Everyone:F`); otherwise read only.
    pub can_change: bool,
    pub guest: bool,
}

impl Share {
    /// "Read only" or "Can change".
    pub fn access_words(&self) -> &'static str {
        if self.can_change {
            "Can change"
        } else {
            "Read only"
        }
    }
}

/// `net usershare info`'s answer.
pub fn parse_shares(text: &str) -> Vec<Share> {
    let mut out: Vec<Share> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(name) = t.strip_prefix('[').and_then(|n| n.strip_suffix(']')) {
            out.push(Share {
                name: name.to_string(),
                path: String::new(),
                comment: String::new(),
                can_change: false,
                guest: false,
            });
            continue;
        }
        let (Some(s), Some((k, v))) = (out.last_mut(), t.split_once('=')) else {
            continue;
        };
        match k {
            "path" => s.path = v.to_string(),
            "comment" => s.comment = v.to_string(),
            "usershare_acl" => {
                s.can_change = v
                    .split(',')
                    .any(|a| a.trim().eq_ignore_ascii_case("Everyone:F"));
            }
            "guest_ok" => s.guest = v.trim() == "y",
            _ => {}
        }
    }
    out
}

/// `net usershare add`'s ACL.
pub fn acl(can_change: bool) -> &'static str {
    if can_change {
        "Everyone:F"
    } else {
        "Everyone:R"
    }
}

/// A share name from a folder's name: letters, digits, `-` and `_` (others
/// become `-`), at most 40 characters, not taken. Samba's names are
/// case-insensitive.
pub fn share_name(folder: &str, taken: &[String]) -> String {
    let mut base: String = folder
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(40)
        .collect();
    if base.is_empty() {
        base = "shared".into();
    }
    let free = |n: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    if free(&base) {
        return base;
    }
    (2..)
        .map(|i| format!("{base}-{i}"))
        .find(|n| free(n))
        .unwrap_or(base)
}

/// A device waiting to pair (Sunshine's `GET /api/pin`).
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub id: String,
    pub name: String,
}

/// Sunshine's waiting devices.
pub fn parse_waiting(json: &str) -> Vec<Waiting> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    v.get("pairings")
        .and_then(|p| p.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let id = p.get("id")?.as_str()?.to_string();
                    let name = ["name", "client_name", "device_name", "hostname"]
                        .iter()
                        .find_map(|k| p.get(*k).and_then(|n| n.as_str()))
                        .unwrap_or_default()
                        .to_string();
                    Some(Waiting { id, name })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A paired device (Sunshine's `GET /api/clients/list`).
#[derive(Debug, Clone, PartialEq)]
pub struct Paired {
    pub uuid: String,
    pub name: String,
}

pub fn parse_paired(json: &str) -> Vec<Paired> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    v.get("named_certs")
        .and_then(|p| p.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    Some(Paired {
                        uuid: p.get("uuid")?.as_str()?.to_string(),
                        name: p
                            .get("name")
                            .and_then(|n| n.as_str())
                            .unwrap_or_default()
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Whether Sunshine said yes (`"status": true`), or its error in words.
pub fn api_result(json: &str) -> Result<(), String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "Sunshine didn't answer.".to_string())?;
    if v.get("status").and_then(|s| s.as_bool()) == Some(true) {
        return Ok(());
    }
    let e = v.get("error").and_then(|e| e.as_str()).unwrap_or_default();
    Err(if e.is_empty() {
        "Sunshine said no. Check the PIN and try again.".into()
    } else {
        format!("Sunshine said no: {e}.")
    })
}

/// The PIN Moonlight shows: four digits.
pub fn check_pin(pin: &str) -> Result<String, String> {
    let p = pin.trim();
    if p.len() == 4 && p.chars().all(|c| c.is_ascii_digit()) {
        Ok(p.to_string())
    } else {
        Err("The PIN is the four numbers Moonlight shows.".into())
    }
}

/// A device's name for Sunshine: up to 40 characters, no control
/// characters; "Moonlight" when empty.
pub fn device_name(name: &str) -> String {
    let n: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    if n.is_empty() { "Moonlight".into() } else { n }
}

/// The IPv4 addresses in `ip -o -4 addr show scope global` ("192.168.1.3").
pub fn parse_addresses(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let i = f.iter().position(|w| *w == "inet")?;
            let a = f.get(i + 1)?;
            Some(a.split('/').next().unwrap_or(a).to_string())
        })
        .collect()
}

/// A curl config line's value, quoted ("…" with \ and \" escaped).
pub fn curl_quote(v: &str) -> String {
    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
}

/// What went wrong talking to Sunshine with the remote desktop sign-in.
#[derive(Debug, Clone, PartialEq)]
pub enum SunError {
    /// Sunshine didn't take the sign-in (401, or "Invalid Current
    /// Credentials").
    Wrong,
    /// Sunshine has no sign-in yet (its pages redirect to its welcome).
    NoSignIn,
    Other(String),
}

impl SunError {
    pub fn words(&self) -> String {
        match self {
            SunError::Wrong => WRONG_PASSWORD.into(),
            SunError::NoSignIn => NO_SIGN_IN.into(),
            SunError::Other(e) => e.clone(),
        }
    }
}

pub const WRONG_PASSWORD: &str = "That isn't the remote desktop password.";
pub const NO_SIGN_IN: &str = "Remote desktop has no sign-in yet. Create one first.";
pub const NOT_ANSWERING: &str =
    "Sunshine isn't answering. It may still be starting; try again in a moment.";

/// The user name in Sunshine's state file (`sunshine_state.json`), when it
/// has a sign-in.
pub fn state_user(text: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let u = v.get("username")?.as_str()?.trim();
    (!u.is_empty()).then(|| u.to_string())
}

/// The state file's text without its sign-in (`username`, `salt`,
/// `password`), everything else (paired devices, …) kept. Sunshine then
/// asks for a new sign-in. `None` when the text isn't Sunshine's JSON.
pub fn state_without_sign_in(text: &str) -> Option<String> {
    let mut v: serde_json::Value = serde_json::from_str(text).ok()?;
    let o = v.as_object_mut()?;
    for k in ["username", "salt", "password"] {
        o.remove(k);
    }
    Some(serde_json::to_string_pretty(&v).unwrap_or_default() + "\n")
}

/// curl's output with `write-out = "\n%{http_code}"`: the status and the
/// body.
pub fn split_http(out: &str) -> (u16, String) {
    match out.rsplit_once('\n') {
        Some((body, code)) => (code.trim().parse().unwrap_or(0), body.to_string()),
        None => (out.trim().parse().unwrap_or(0), String::new()),
    }
}

/// Sunshine's answer, read: the body, or what went wrong.
pub fn sun_answer(code: u16, body: &str) -> Result<String, SunError> {
    let error = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_default();
    match code {
        200 => Ok(body.to_string()),
        301..=308 => Err(SunError::NoSignIn),
        401 => Err(SunError::Wrong),
        400 if error == "Invalid Current Credentials" => Err(SunError::Wrong),
        0 => Err(SunError::Other(NOT_ANSWERING.into())),
        _ if !error.is_empty() => Err(SunError::Other(format!("Sunshine said no: {error}."))),
        _ => Err(SunError::Other(format!("Sunshine said no ({code})."))),
    }
}

/// Checks a new remote desktop sign-in: a user name (no `:`, which ends a
/// user name in a sign-in), and a password typed twice that
/// `users::strength` calls good enough.
pub fn check_sign_in(user: &str, password: &str, again: &str) -> Result<(), String> {
    let u = user.trim();
    if u.is_empty() {
        return Err("Type a remote desktop user name.".into());
    }
    if u.contains(':') || u.chars().any(char::is_control) {
        return Err("The remote desktop user name can't have a colon (:).".into());
    }
    if u.chars().count() > 64 {
        return Err("The remote desktop user name can have at most 64 characters.".into());
    }
    if password.is_empty() {
        return Err("Type a remote desktop password.".into());
    }
    if password.chars().any(char::is_control) || password.chars().count() > 128 {
        return Err(
            "The remote desktop password can't have line breaks or be over 128 characters.".into(),
        );
    }
    if password != again {
        return Err("The two remote desktop passwords aren't the same.".into());
    }
    let (ok, words) = crate::users::strength(password, u);
    if !ok {
        return Err(format!("{words}."));
    }
    Ok(())
}

/// The body that creates Sunshine's first sign-in (its welcome page's form).
pub fn new_sign_in_body(user: &str, password: &str) -> String {
    serde_json::json!({
        "newUsername": user.trim(),
        "newPassword": password,
        "confirmNewPassword": password,
    })
    .to_string()
}

/// The body that changes Sunshine's sign-in (its Password page's form).
pub fn change_sign_in_body(
    current_user: &str,
    current_password: &str,
    user: &str,
    password: &str,
) -> String {
    serde_json::json!({
        "currentUsername": current_user,
        "currentPassword": current_password,
        "newUsername": user.trim(),
        "newPassword": password,
        "confirmNewPassword": password,
    })
    .to_string()
}

/// The remote desktop sign-in dialog's words (M34 SI1): it says plainly
/// that this is a new sign-in, not the computer's login.
pub const SIGN_IN_TITLE: &str = "Create a remote desktop sign-in";
pub const SIGN_IN_NOT_LOGIN: &str = "This is a new user name and password only for remote desktop. It is not the password you use to log in to this computer.";
pub const SIGN_IN_WARNING: &str = "Anyone with this sign-in, or with a device you pair, can see and control this computer from somewhere else. Use a password you don't use anywhere else.";
pub const CHANGE_TITLE: &str = "Change the remote desktop sign-in";
pub const ASK_TITLE: &str = "Remote desktop password";
pub const USER_LABEL: &str = "Remote desktop user name";
pub const PASSWORD_LABEL: &str = "Remote desktop password";
pub const AGAIN_LABEL: &str = "Type the remote desktop password again";
pub const REMEMBER_LABEL: &str = "Remember in my keyring";
/// The Change dialog's lines (SI4): paired devices are kept; a restart only
/// when Gimbal Manager doesn't know the current password.
pub const CHANGE_KEEPS_DEVICES: &str = "Paired devices stay paired.";
pub const CHANGE_RESTARTS: &str =
    "Remote desktop restarts: a device streaming now is disconnected.";
/// polkit said no (or the prompt was cancelled).
pub const NO_ADMIN: &str = "Nothing was changed: the admin password wasn't given.";
pub const KEYRING_REFUSED: &str = "The keyring didn't keep it; you'll be asked next time.";
pub const MADE_FOR_YOU: &str = "Gimbal Manager chose this sign-in for you";
pub const MADE_FOR_YOU_NOTE: &str = "Choose your own remote desktop user name and password.";

/// "Type the remote desktop password for kyle. …" (the ask, SI5).
pub fn ask_words(user: &str) -> String {
    format!(
        "Type the remote desktop password for {user}. It's the one you chose for remote desktop, not your login password."
    )
}

/// The sign-in row's subtitle.
pub fn sign_in_words(user: Option<&str>) -> String {
    match user {
        Some(u) => u.to_string(),
        None => "Not created yet".into(),
    }
}

/// How to reach this computer: "kyle-framework.local".
pub fn local_name(hostname: &str) -> String {
    format!("{}.local", hostname.trim())
}

/// "ssh kyle@kyle-framework.local".
pub fn ssh_words(user: &str, hostname: &str) -> String {
    format!("ssh {user}@{}", local_name(hostname))
}

/// "smb://kyle-framework.local/Public".
pub fn share_address(hostname: &str, share: &str) -> String {
    format!("smb://{}/{share}", local_name(hostname))
}

/// "1 more key comes from this computer's configuration." (sshd's
/// `/etc/ssh/authorized_keys.d/USER`, which the page doesn't change), or
/// nothing.
pub fn system_keys_words(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "1 more key comes from this computer's configuration.".into(),
        n => format!("{n} more keys come from this computer's configuration."),
    }
}

/// The note under Shared folders.
pub const FOLDERS_NOTE: &str =
    "Other computers open them with your sharing password. It isn't your login password.";

/// The note under Remote desktop.
pub const DESKTOP_NOTE: &str =
    "Stream this screen to another device with Moonlight (free for phones, tablets and computers).";

/// The note under Remote login.
pub const SSH_NOTE: &str = "Only keys you add here can log in. Passwords never can.";

#[cfg(test)]
mod tests {
    use super::*;

    const ED: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFDhEGK6sX3kcgDQj3sOWDT0VCqberu6JEQ7SjjhbK7w gimbal-nixvm";

    #[test]
    fn sharing_file_both_ways() {
        let f = SharingFile::parse("{}").unwrap();
        assert_eq!(f, SharingFile::default());
        assert_eq!(f.words(), "as the computer's own configuration says");
        let f = SharingFile {
            ssh: Some(true),
            folders: Some(false),
            remote_desktop: None,
        };
        let j = f.to_json();
        assert!(j.contains("\"ssh\": true") && !j.contains("remote-desktop"));
        assert_eq!(SharingFile::parse(&j).unwrap(), f);
        assert_eq!(f.words(), "remote login on, shared folders off");
        assert!(SharingFile::parse("{\"ssh\": true, \"x\": 1}").is_err());
        assert!(SharingFile::parse("{\"ssh\": \"yes\"}").is_err());
        assert!(
            SharingFile::parse("{\"remote-desktop\": true}")
                .unwrap()
                .remote_desktop
                == Some(true)
        );
    }

    #[test]
    fn firewall() {
        assert_eq!(
            firewall_words(&State::default()),
            "Nothing is open to your network."
        );
        let s = State {
            ssh: true,
            folders: false,
            remote_desktop: false,
        };
        assert_eq!(firewall_words(&s), "Open to your network: remote login.");
        let s = State {
            ssh: true,
            folders: true,
            remote_desktop: true,
        };
        assert_eq!(
            firewall_words(&s),
            "Open to your network: remote login, shared folders and remote desktop."
        );
    }

    #[test]
    fn key_lines() {
        let k = parse_key(ED).unwrap();
        assert_eq!(
            (k.kind.as_str(), k.comment.as_str()),
            ("ed25519", "gimbal-nixvm")
        );
        assert_eq!(k.words(), "ed25519 · gimbal-nixvm");
        // RSA with options (quoted spaces) and a comment with spaces.
        let rsa = "from=\"192.168.1.0/24\",command=\"echo hi there\" ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQC7 Kyle's desktop key";
        let k = parse_key(rsa).unwrap();
        assert_eq!(
            (k.kind.as_str(), k.comment.as_str()),
            ("RSA", "Kyle's desktop key")
        );
        let ecdsa = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBExy";
        assert_eq!(parse_key(ecdsa).unwrap().words(), "ECDSA key");
        // Bad ones.
        assert!(parse_key("").is_err());
        assert!(parse_key("hello world").is_err());
        assert!(parse_key("ssh-ed25519").is_err());
        assert!(parse_key("ssh-ed25519 AAAAB3NzaC1yc2EAAAADAQABAAABgQC7 wrong-type").is_err());
        assert!(parse_key("ssh-ed25519 AAAA!!!! x").is_err());
        assert!(
            parse_key("-----BEGIN OPENSSH PRIVATE KEY-----")
                .unwrap_err()
                .contains("private key")
        );
        assert_eq!(type_prefix("ssh-ed25519"), "AAAAC3NzaC1lZDI1NTE5");
        assert_eq!(type_prefix("ssh-rsa"), "AAAAB3NzaC1y");
    }

    #[test]
    fn keys_file() {
        let text = "# mine\n\n".to_string() + ED + "\nnot a key\n";
        assert_eq!(keys(&text).len(), 1);
        let other = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGhoaGhoaGhoaGhoaGhoaGhoaGhoaGhoaGhoaGhoaGhv phone";
        let t2 = add_key(&text, other).unwrap();
        assert_eq!(keys(&t2).len(), 2);
        assert!(t2.starts_with("# mine\n") && t2.ends_with("phone\n"));
        assert_eq!(
            add_key(&t2, &format!("{other} again")).unwrap_err(),
            "That key is already there."
        );
        let t3 = remove_key(&t2, ED);
        assert_eq!(keys(&t3).len(), 1);
        assert!(t3.contains("# mine") && t3.contains("not a key"));
        assert_eq!(add_key("", ED).unwrap(), format!("{ED}\n"));
        assert_eq!(remove_key(&format!("{ED}\n"), ED), "");
    }

    #[test]
    fn usershares_from_step0() {
        let info = "[public]\npath=/home/kyle/Public\ncomment=Kyle's public folder\nusershare_acl=Everyone:R,\nguest_ok=y\n\n[music]\npath=/home/kyle/Music\ncomment=\nusershare_acl=Everyone:F,\nguest_ok=n\n";
        let s = parse_shares(info);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, "public");
        assert_eq!(s[0].path, "/home/kyle/Public");
        assert!(!s[0].can_change && s[0].guest);
        assert_eq!(s[0].access_words(), "Read only");
        assert!(s[1].can_change && !s[1].guest);
        assert_eq!(s[1].access_words(), "Can change");
        assert!(parse_shares("").is_empty());
        assert_eq!(acl(true), "Everyone:F");
        assert_eq!(share_name("Public", &[]), "Public");
        assert_eq!(share_name("My Photos!", &[]), "My-Photos");
        assert_eq!(share_name("Public", &["public".into()]), "Public-2");
        assert_eq!(
            share_name("Public", &["public".into(), "Public-2".into()]),
            "Public-3"
        );
        assert_eq!(share_name("!!!", &[]), "shared");
    }

    #[test]
    fn sunshine_answers_from_step0() {
        assert!(parse_waiting("{\"pairings\":[]}").is_empty());
        let w = parse_waiting(
            "{\"pairings\":[{\"id\":\"0123456789abcdef0123456789abcdef\",\"name\":\"Pixel\"}]}",
        );
        assert_eq!(w[0].id, "0123456789abcdef0123456789abcdef");
        assert_eq!(w[0].name, "Pixel");
        assert!(parse_waiting("not json").is_empty());
        assert!(parse_paired("{\"named_certs\":[],\"status\":true}").is_empty());
        let p = parse_paired(
            "{\"named_certs\":[{\"name\":\"Desktop\",\"uuid\":\"A1\"}],\"status\":true}",
        );
        assert_eq!(p[0].name, "Desktop");
        assert!(api_result("{\"status\":true}").is_ok());
        assert_eq!(
            api_result("{\"error\":\"pairing_id must contain exactly 32 hexadecimal characters\",\"status\":false,\"status_code\":400}")
                .unwrap_err(),
            "Sunshine said no: pairing_id must contain exactly 32 hexadecimal characters."
        );
        assert!(api_result("").is_err());
        assert_eq!(check_pin(" 1234 ").unwrap(), "1234");
        assert!(check_pin("123").is_err() && check_pin("12a4").is_err());
        assert_eq!(device_name("  "), "Moonlight");
        assert_eq!(device_name("Kyle's phone"), "Kyle's phone");
    }

    #[test]
    fn addresses_and_curl() {
        let ip = "2: wlp1s0    inet 192.168.1.3/24 brd 192.168.1.255 scope global dynamic noprefixroute wlp1s0\\       valid_lft 80000sec preferred_lft 80000sec\n3: tailscale0    inet 100.64.0.5/32 scope global tailscale0\n";
        assert_eq!(parse_addresses(ip), vec!["192.168.1.3", "100.64.0.5"]);
        assert!(parse_addresses("").is_empty());
        assert_eq!(curl_quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn sign_in_from_step0() {
        // Answers seen from Sunshine 2026.914 in M34's Step 0.
        assert_eq!(
            split_http("{\"status\":true}\n200"),
            (200, "{\"status\":true}".to_string())
        );
        assert_eq!(split_http("\n307"), (307, String::new()));
        assert_eq!(split_http(""), (0, String::new()));
        assert!(sun_answer(200, "{\"status\":true}").is_ok());
        assert_eq!(sun_answer(307, ""), Err(SunError::NoSignIn));
        assert_eq!(
            sun_answer(
                401,
                "{\"error\":\"Unauthorized\",\"status\":false,\"status_code\":401}"
            ),
            Err(SunError::Wrong)
        );
        assert_eq!(
            sun_answer(
                400,
                "{\"error\":\"Invalid Current Credentials\",\"status\":false,\"status_code\":400}"
            ),
            Err(SunError::Wrong)
        );
        assert_eq!(
            sun_answer(
                400,
                "{\"error\":\"Password Mismatch\",\"status\":false,\"status_code\":400}"
            ),
            Err(SunError::Other(
                "Sunshine said no: Password Mismatch.".into()
            ))
        );
        assert_eq!(sun_answer(0, "").unwrap_err().words(), NOT_ANSWERING);
        assert_eq!(
            SunError::Wrong.words(),
            "That isn't the remote desktop password."
        );

        let state = "{\n    \"username\": \"bob\",\n    \"salt\": \"mgtwerVo0wf(0R15\",\n    \"password\": \"BEDC\",\n    \"root\": {\"named_devices\": [1]}\n}";
        assert_eq!(state_user(state).as_deref(), Some("bob"));
        assert_eq!(state_user("{}"), None);
        assert_eq!(state_user("{\"username\":\"\"}"), None);
        assert_eq!(state_user("not json"), None);
        let cleared = state_without_sign_in(state).unwrap();
        let v: serde_json::Value = serde_json::from_str(&cleared).unwrap();
        assert!(
            v.get("username").is_none() && v.get("salt").is_none() && v.get("password").is_none()
        );
        assert_eq!(v["root"]["named_devices"][0], 1, "paired devices kept");
        assert!(state_without_sign_in("nope").is_none());

        let b: serde_json::Value =
            serde_json::from_str(&new_sign_in_body(" alice ", "p\"w")).unwrap();
        assert_eq!(b["newUsername"], "alice");
        assert_eq!(b["newPassword"], "p\"w");
        assert_eq!(b["confirmNewPassword"], "p\"w");
        let b: serde_json::Value =
            serde_json::from_str(&change_sign_in_body("alice", "old", "bob", "new")).unwrap();
        assert_eq!(b["currentUsername"], "alice");
        assert_eq!(b["currentPassword"], "old");
        assert_eq!(b["newUsername"], "bob");
    }

    #[test]
    fn sign_in_checks() {
        let ok = "Horse-Staple-91";
        assert_eq!(
            check_sign_in(" ", ok, ok).unwrap_err(),
            "Type a remote desktop user name."
        );
        assert!(check_sign_in("a:b", ok, ok).unwrap_err().contains("colon"));
        assert_eq!(
            check_sign_in("alice", "", "").unwrap_err(),
            "Type a remote desktop password."
        );
        assert_eq!(
            check_sign_in("alice", ok, "Horse-Staple-92").unwrap_err(),
            "The two remote desktop passwords aren't the same."
        );
        assert_eq!(
            check_sign_in("alice", "short", "short").unwrap_err(),
            "Too short: use at least 8 characters."
        );
        assert_eq!(
            check_sign_in("alice", "alice12345", "alice12345").unwrap_err(),
            "Too easy to guess."
        );
        assert!(check_sign_in("alice", ok, ok).is_ok());
        assert!(SIGN_IN_NOT_LOGIN.contains("not the password you use to log in"));
        for l in [USER_LABEL, PASSWORD_LABEL, AGAIN_LABEL] {
            assert!(l.to_lowercase().contains("remote desktop"), "{l}");
        }
        assert_eq!(sign_in_words(None), "Not created yet");
        assert!(ask_words("kyle").contains("not your login password"));
    }

    #[test]
    fn words() {
        assert_eq!(local_name("kyle-framework"), "kyle-framework.local");
        assert_eq!(
            ssh_words("kyle", "kyle-framework"),
            "ssh kyle@kyle-framework.local"
        );
        assert_eq!(
            share_address("kyle-framework", "Public"),
            "smb://kyle-framework.local/Public"
        );
        assert!(FOLDERS_NOTE.contains("isn't your login password"));
        assert_eq!(system_keys_words(0), "");
        assert_eq!(
            system_keys_words(2),
            "2 more keys come from this computer's configuration."
        );
    }
}
