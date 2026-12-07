// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Sharing (M21), as the person: what's running, this
//! computer's addresses, `~/.ssh/authorized_keys`, shared folders with
//! `net usershare`, and Sunshine: its credentials (generated once, kept in
//! the keyring, stored for Sunshine as its own salted hash, never on a
//! command line) and its API on `https://localhost:47990` through curl,
//! whose config (with the password) goes on curl's standard input.
//! Blocking: run off the main thread.
//!
//! Turning things on and off, and the sharing password, are gimbald's
//! (`SetSharing`, `SetSharingPassword`).

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gm_core::sharing::{self as sh, Paired, Share, State, Waiting};

fn quiet(cmd: &mut Command) -> Option<String> {
    let out = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn active(user: bool, unit: &str) -> bool {
    let mut c = Command::new("systemctl");
    if user {
        c.arg("--user");
    }
    c.args(["is-active", "--quiet", unit]);
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// What's running now.
pub fn state() -> State {
    State {
        ssh: active(false, "sshd.service"),
        folders: active(false, "samba-smbd.service"),
        remote_desktop: active(true, "sunshine.service"),
    }
}

/// This computer's name.
pub fn hostname() -> String {
    glib::host_name().to_string()
}

/// Its IPv4 addresses on the network.
pub fn addresses() -> Vec<String> {
    quiet(Command::new("ip").args(["-o", "-4", "addr", "show", "scope", "global"]))
        .map(|t| sh::parse_addresses(&t))
        .unwrap_or_default()
}

/// `~/.ssh/authorized_keys`.
pub fn keys_path() -> PathBuf {
    glib::home_dir().join(".ssh").join("authorized_keys")
}

/// The keys the system's configuration gives the person
/// (`/etc/ssh/authorized_keys.d/USER`).
pub fn system_keys_path() -> PathBuf {
    PathBuf::from("/etc/ssh/authorized_keys.d").join(glib::user_name())
}

/// Writes the keys file whole, private (0600 in a 0700 folder), as sshd
/// wants it.
pub fn write_keys(path: &Path, text: &str) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Couldn't save your keys: {e}");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
    }
    let tmp = path.with_extension("gimbal-tmp");
    std::fs::write(&tmp, text).map_err(fail)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(fail)?;
    std::fs::rename(&tmp, path).map_err(fail)
}

fn net(args: &[&str]) -> Result<String, String> {
    let out = Command::new("net")
        .arg("usershare")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "Samba isn't running. Turn shared folders on first.".to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let e = String::from_utf8_lossy(&out.stderr);
        Err(format!("Samba said: {}", e.trim()))
    }
}

/// The person's shared folders.
pub fn shares() -> Vec<Share> {
    net(&["info"])
        .map(|t| sh::parse_shares(&t))
        .unwrap_or_default()
}

/// Shares a folder (or changes a share: `net usershare add` replaces it).
pub fn add_share(name: &str, path: &str, comment: &str, can_change: bool) -> Result<(), String> {
    net(&[
        "add",
        name,
        path,
        comment,
        sh::acl(can_change),
        "guest_ok=n",
    ])
    .map(|_| ())
}

/// Stops sharing a folder.
pub fn delete_share(name: &str) -> Result<(), String> {
    net(&["delete", name]).map(|_| ())
}

/// Sunshine's user name for Gimbal Manager.
pub const SUNSHINE_USER: &str = "gimbal";
const KEYRING: [&str; 4] = ["service", "gimbal-sunshine", "account", SUNSHINE_USER];

fn keyring_lookup() -> Option<String> {
    let out = Command::new("secret-tool")
        .arg("lookup")
        .args(KEYRING)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

fn keyring_store(secret: &str) -> Result<(), String> {
    let mut child = Command::new("secret-tool")
        .args(["store", "--label", "Sunshine (Gimbal Manager)"])
        .args(KEYRING)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Couldn't reach the keyring: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(secret.as_bytes())
            .map_err(|e| format!("Couldn't reach the keyring: {e}"))?;
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    if ok {
        Ok(())
    } else {
        Err("The keyring didn't keep Sunshine's password.".into())
    }
}

/// Letters and digits from the kernel's random source.
fn random_text(n: usize) -> Result<String, String> {
    const A: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut buf = vec![0u8; n * 2];
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .map_err(|e| format!("Couldn't make a password: {e}"))?;
    Ok(buf
        .iter()
        .filter(|b| (**b as usize) < 256 / A.len() * A.len())
        .take(n)
        .map(|b| A[*b as usize % A.len()] as char)
        .collect())
}

/// Sunshine's state file (its web credentials and paired devices).
pub fn sunshine_state_path() -> PathBuf {
    glib::user_config_dir()
        .join("sunshine")
        .join("sunshine_state.json")
}

/// The state file's text with Gimbal Manager's credentials, other keys kept.
fn state_with_credentials(old: &str, password: &str, salt: &str) -> String {
    let mut v: serde_json::Value = serde_json::from_str(old).unwrap_or(serde_json::json!({}));
    if !v.is_object() {
        v = serde_json::json!({});
    }
    let digest = glib::compute_checksum_for_string(
        glib::ChecksumType::Sha256,
        format!("{password}{salt}").as_str(),
    )
    .map(|d| d.to_string())
    .unwrap_or_default();
    v["username"] = SUNSHINE_USER.into();
    v["salt"] = salt.into();
    v["password"] = sh::sunshine_hash(&digest).into();
    serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
}

/// Where Sunshine's password is kept when the keyring can't keep it (locked
/// at an automatic login, or its prompt cancelled): private to the person,
/// as Sunshine's own state file is.
pub fn sunshine_password_file() -> PathBuf {
    glib::user_state_dir()
        .join("gimbal-manager")
        .join("sunshine-password")
}

fn file_lookup() -> Option<String> {
    let t = std::fs::read_to_string(sunshine_password_file()).ok()?;
    let t = t.trim().to_string();
    (!t.is_empty()).then_some(t)
}

fn file_store(secret: &str) -> Result<(), String> {
    let p = sunshine_password_file();
    let fail = |e: std::io::Error| format!("Couldn't keep Sunshine's password: {e}");
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
    }
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, secret).map_err(fail)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(fail)?;
    std::fs::rename(&tmp, &p).map_err(fail)
}

/// Starts or stops Sunshine as the person: a switch installs or removes its
/// user service but doesn't start or stop it (build VM).
pub fn run_sunshine(on: bool) {
    let _ = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .stdin(Stdio::null())
        .status();
    let _ = Command::new("systemctl")
        .args([
            "--user",
            if on { "start" } else { "stop" },
            "sunshine.service",
        ])
        .stdin(Stdio::null())
        .status();
}

/// Sunshine's credentials for its API: from the keyring (or, when it can't
/// keep them, the private file), or made once, then stored for Sunshine,
/// which reads them when it starts again.
pub fn sunshine_password() -> Result<String, String> {
    if let Some(p) = keyring_lookup().or_else(file_lookup) {
        return Ok(p);
    }
    let password = random_text(24)?;
    if keyring_store(&password).is_err() {
        file_store(&password)?;
    }
    store_for_sunshine(&password)?;
    Ok(password)
}

/// Writes Gimbal Manager's credentials into Sunshine's state (a new salt)
/// and restarts it, then waits (up to 15 s) for its web port.
fn store_for_sunshine(password: &str) -> Result<(), String> {
    let salt = random_text(16)?;
    let path = sunshine_state_path();
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Couldn't save Sunshine's settings: {e}"))?;
    }
    let tmp = path.with_extension("gimbal-tmp");
    std::fs::write(&tmp, state_with_credentials(&old, password, &salt))
        .and_then(|()| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)))
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("Couldn't save Sunshine's settings: {e}"))?;
    let _ = Command::new("systemctl")
        .args(["--user", "restart", "sunshine.service"])
        .stdin(Stdio::null())
        .status();
    for _ in 0..30 {
        let up = std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], 47990)),
            std::time::Duration::from_millis(300),
        )
        .is_ok();
        if up {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Ok(())
}

/// One request to Sunshine's API; curl's config (the password and any
/// body) on its standard input.
fn api(method: &str, path: &str, body: Option<&str>) -> Result<String, String> {
    let password = sunshine_password()?;
    let answer = request(&password, method, path, body)?;
    // Sunshine no longer takes the password (its state was changed or
    // reset): store it for Sunshine again, once.
    if answer.contains("\"status_code\":401") {
        store_for_sunshine(&password)?;
        return request(&password, method, path, body);
    }
    Ok(answer)
}

fn request(password: &str, method: &str, path: &str, body: Option<&str>) -> Result<String, String> {
    let mut config = format!(
        "user = {}\nurl = {}\nrequest = {method}\nsilent\ninsecure\nmax-time = 10\n",
        sh::curl_quote(&format!("{SUNSHINE_USER}:{password}")),
        sh::curl_quote(&format!("https://localhost:47990{path}")),
    );
    if let Some(b) = body {
        config.push_str("header = \"Content-Type: application/json\"\n");
        config.push_str(&format!("data = {}\n", sh::curl_quote(b)));
    }
    let mut child = Command::new("curl")
        .args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Couldn't reach Sunshine: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Couldn't reach Sunshine: {e}"))?;
    if !out.status.success() {
        return Err(
            "Sunshine isn't answering. It may still be starting; try again in a moment.".into(),
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Devices waiting to pair.
pub fn waiting() -> Result<Vec<Waiting>, String> {
    api("GET", "/api/pin", None).map(|t| sh::parse_waiting(&t))
}

/// Paired devices.
pub fn paired() -> Result<Vec<Paired>, String> {
    api("GET", "/api/clients/list", None).map(|t| sh::parse_paired(&t))
}

/// Pairs a waiting device with the PIN it shows.
pub fn pair(id: &str, pin: &str, name: &str) -> Result<(), String> {
    let body = serde_json::json!({"pairing_id": id, "pin": pin, "name": name}).to_string();
    sh::api_result(&api("POST", "/api/pin", Some(&body))?)
}

/// Forgets a paired device.
pub fn unpair(uuid: &str) -> Result<(), String> {
    let body = serde_json::json!({ "uuid": uuid }).to_string();
    sh::api_result(&api("POST", "/api/clients/unpair", Some(&body))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_keep_the_rest_of_the_state() {
        let t = state_with_credentials("{\"root\":{\"uniqueid\":\"X\"}}", "pass", "salt");
        let v: serde_json::Value = serde_json::from_str(&t).unwrap();
        assert_eq!(v["root"]["uniqueid"], "X");
        assert_eq!(v["username"], "gimbal");
        assert_eq!(v["salt"], "salt");
        // SHA-256 of "passsalt", its bytes reversed, upper case (as Sunshine).
        assert_eq!(
            v["password"],
            "F6EE91A141ED0AACAA7B3A29A76AF64291439FAA3C5233C7BD6A92765B50B2C8"
        );
        let t = state_with_credentials("not json", "p", "s");
        assert!(serde_json::from_str::<serde_json::Value>(&t).is_ok());
        assert_eq!(random_text(24).unwrap().len(), 24);
    }
}
