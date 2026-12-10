// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Sharing (M21), as the person: what's running, this
//! computer's addresses, `~/.ssh/authorized_keys`, shared folders with
//! `net usershare`, and Sunshine: its API on `https://localhost:47990`
//! through curl, whose config (with the sign-in) goes on curl's standard
//! input. The remote desktop sign-in is the person's own (M34): Gimbal
//! Manager never makes one, never rewrites one to get in, and keeps the
//! password only in the login keyring when the person asks.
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

/// The remote desktop sign-in the person chose (M34): Sunshine's user name
/// and password. Only ever from the person (typed, or remembered in their
/// keyring at their word); never made, written to a file or logged.
#[derive(Clone, PartialEq)]
pub struct SignIn {
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SignIn({}, <hidden>)", self.user)
    }
}

/// gimbald's polkit action for Settings → Sharing: the admin password
/// that turns remote desktop on also guards setting its sign-in (M34).
pub const SHARING_ACTION: &str = "io.github.kcanady21.gimbal.sharing";

/// Asks polkit whether Gimbal Manager may set the remote desktop sign-in:
/// the same action, prompt and few-minute grace as the Sharing switches.
/// The subject is this process's own name on the system bus, which polkit
/// maps to the process and session itself. With `interactive`, polkit's
/// agent asks for the admin password. Answers (allowed, a password would
/// be asked for); an error means polkit couldn't be asked.
pub async fn authorize_sharing(interactive: bool) -> Result<(bool, bool), String> {
    use gio::prelude::*;
    let bus = gio::bus_get_future(gio::BusType::System)
        .await
        .map_err(|e| format!("Couldn't ask for the admin password: {e}"))?;
    let name = bus
        .unique_name()
        .ok_or_else(|| "Couldn't ask for the admin password.".to_string())?;
    let mut subject = std::collections::HashMap::new();
    subject.insert("name".to_string(), name.to_variant());
    let details: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let args = glib::Variant::tuple_from_iter([
        ("system-bus-name", subject).to_variant(),
        SHARING_ACTION.to_variant(),
        details.to_variant(),
        u32::from(interactive).to_variant(),
        "".to_variant(),
    ]);
    let reply = bus
        .call_future(
            Some("org.freedesktop.PolicyKit1"),
            "/org/freedesktop/PolicyKit1/Authority",
            "org.freedesktop.PolicyKit1.Authority",
            "CheckAuthorization",
            Some(&args),
            Some(glib::VariantTy::new("((bba{ss}))").expect("reply type")),
            gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
            300_000,
        )
        .await
        .map_err(|e| format!("Couldn't ask for the admin password: {e}"))?;
    let r = reply.child_value(0);
    Ok((
        r.child_value(0).get::<bool>().unwrap_or(false),
        r.child_value(1).get::<bool>().unwrap_or(false),
    ))
}

/// The password Gimbal Manager 0.30–0.41 made, from its old keyring entry:
/// SI6 changes that sign-in through Sunshine without a restart.
pub fn old_password() -> Option<String> {
    keyring_lookup(&OLD_ATTRS)
}

/// Keyring attributes for a remembered remote desktop password.
fn remembered_attrs(user: &str) -> [&str; 4] {
    ["service", "gimbal-remote-desktop", "account", user]
}

/// Keyring attributes of the password Gimbal Manager 0.30–0.41 made itself.
const OLD_ATTRS: [&str; 4] = ["service", "gimbal-sunshine", "account", "gimbal"];

fn keyring_lookup(attrs: &[&str]) -> Option<String> {
    let out = Command::new("secret-tool")
        .arg("lookup")
        .args(attrs)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// Stores a secret; the secret goes on secret-tool's standard input.
fn keyring_store(label: &str, attrs: &[&str], secret: &str) -> Result<(), String> {
    let mut child = Command::new("secret-tool")
        .args(["store", "--label", label])
        .args(attrs)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| sh::KEYRING_REFUSED.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(secret.as_bytes())
            .map_err(|_| sh::KEYRING_REFUSED.to_string())?;
    }
    if child.wait().is_ok_and(|s| s.success()) {
        Ok(())
    } else {
        Err(sh::KEYRING_REFUSED.into())
    }
}

fn keyring_clear(attrs: &[&str]) {
    let _ = Command::new("secret-tool")
        .arg("clear")
        .args(attrs)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The remote desktop password remembered in the keyring for `user`.
pub fn remembered(user: &str) -> Option<String> {
    keyring_lookup(&remembered_attrs(user))
}

/// Remembers the remote desktop password in the login keyring (only when
/// the person ticks "Remember in my keyring"). Never a file.
pub fn remember(user: &str, password: &str) -> Result<(), String> {
    keyring_store("Remote desktop sign-in", &remembered_attrs(user), password)
}

/// Forgets a remembered remote desktop password.
pub fn forget_remembered(user: &str) {
    keyring_clear(&remembered_attrs(user));
}

/// Sunshine's state file (its sign-in and paired devices).
pub fn sunshine_state_path() -> PathBuf {
    glib::user_config_dir()
        .join("sunshine")
        .join("sunshine_state.json")
}

/// The remote desktop user name, when Sunshine has a sign-in.
pub fn sunshine_user() -> Option<String> {
    sh::state_user(&std::fs::read_to_string(sunshine_state_path()).ok()?)
}

/// Where Gimbal Manager 0.30–0.41 kept the password it made when the
/// keyring couldn't (a plain file). Gone from 0.42.0 on.
pub fn old_password_file() -> PathBuf {
    glib::user_state_dir()
        .join("gimbal-manager")
        .join("sunshine-password")
}

/// At start: deletes the old plain-text password file. Its password moves
/// to the keyring first (under the old entry, only so the Sharing page can
/// tell the sign-in was made for the person, SI6), if the keyring takes it.
pub fn drop_old_password_file(path: &Path) {
    let Ok(text) = std::fs::read_to_string(path) else {
        let _ = std::fs::remove_file(path);
        return;
    };
    let pw = text.trim();
    if !pw.is_empty() && keyring_lookup(&OLD_ATTRS).is_none() {
        let _ = keyring_store("Sunshine (Gimbal Manager)", &OLD_ATTRS, pw);
    }
    let _ = std::fs::remove_file(path);
}

/// Whether Sunshine's sign-in is the one Gimbal Manager made itself before
/// 0.42.0 (user `gimbal` and its old keyring entry or file).
pub fn made_for_the_person() -> bool {
    sunshine_user().as_deref() == Some("gimbal")
        && (keyring_lookup(&OLD_ATTRS).is_some() || old_password_file().exists())
}

/// Removes what Gimbal Manager kept of the sign-in it made.
pub fn remove_old() {
    keyring_clear(&OLD_ATTRS);
    let _ = std::fs::remove_file(old_password_file());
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

/// Waits (up to 15 s) for Sunshine's web port.
fn wait_for_sunshine() {
    for _ in 0..30 {
        let up = std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], 47990)),
            std::time::Duration::from_millis(300),
        )
        .is_ok();
        if up {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// Creates Sunshine's first sign-in with the person's choice, through its
/// own welcome form (`/api/password`, no sign-in yet). Sunshine refuses
/// when it already has one.
pub fn create_sign_in(user: &str, password: &str) -> Result<(), sh::SunError> {
    wait_for_sunshine();
    let body = sh::new_sign_in_body(user, password);
    match request(None, "POST", "/api/password", Some(&body)) {
        Err(sh::SunError::Wrong) => Err(sh::SunError::Other(
            "Remote desktop already has a sign-in.".into(),
        )),
        r => r.and_then(|b| sh::api_result(&b).map_err(sh::SunError::Other)),
    }
}

/// Changes the sign-in through Sunshine's Password form: the current one,
/// then the new one.
pub fn change_sign_in(current: &SignIn, user: &str, password: &str) -> Result<(), sh::SunError> {
    let body = sh::change_sign_in_body(&current.user, &current.password, user, password);
    request(Some(current), "POST", "/api/password", Some(&body))
        .and_then(|b| sh::api_result(&b).map_err(sh::SunError::Other))
}

/// "Forgot it?" and SI6: takes the sign-in out of Sunshine's state file
/// (paired devices kept) and restarts Sunshine, which then waits for a new
/// one. The only place Gimbal Manager writes Sunshine's state file, and it
/// only removes.
pub fn clear_sign_in() -> Result<(), String> {
    let path = sunshine_state_path();
    let fail = |e: std::io::Error| format!("Couldn't change Sunshine's settings: {e}");
    if let Ok(old) = std::fs::read_to_string(&path) {
        let text = sh::state_without_sign_in(&old)
            .ok_or_else(|| "Sunshine's settings file isn't one it wrote.".to_string())?;
        let tmp = path.with_extension("gimbal-tmp");
        std::fs::write(&tmp, text).map_err(fail)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(fail)?;
        std::fs::rename(&tmp, &path).map_err(fail)?;
    }
    let _ = Command::new("systemctl")
        .args(["--user", "restart", "sunshine.service"])
        .stdin(Stdio::null())
        .status();
    std::thread::sleep(std::time::Duration::from_millis(500));
    wait_for_sunshine();
    Ok(())
}

/// Whether Sunshine takes this sign-in.
pub fn check(sign_in: &SignIn) -> Result<(), sh::SunError> {
    request(Some(sign_in), "GET", "/api/clients/list", None).map(|_| ())
}

/// One request to Sunshine's API with the person's sign-in; curl's config
/// (the sign-in and any body) on its standard input. Sunshine is never
/// changed to get in: a refused sign-in is `SunError::Wrong`.
fn request(
    sign_in: Option<&SignIn>,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Result<String, sh::SunError> {
    let mut config = format!(
        "url = {}\nrequest = {method}\nsilent\ninsecure\nmax-time = 10\nwrite-out = \"\\n%{{http_code}}\"\n",
        sh::curl_quote(&format!("https://localhost:47990{path}")),
    );
    if let Some(s) = sign_in {
        config.push_str(&format!(
            "user = {}\n",
            sh::curl_quote(&format!("{}:{}", s.user, s.password))
        ));
    }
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
        .map_err(|e| sh::SunError::Other(format!("Couldn't reach Sunshine: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| sh::SunError::Other(format!("Couldn't reach Sunshine: {e}")))?;
    let (code, text) = sh::split_http(&String::from_utf8_lossy(&out.stdout));
    sh::sun_answer(if out.status.success() { code } else { 0 }, &text)
}

/// Devices waiting to pair.
pub fn waiting(sign_in: &SignIn) -> Result<Vec<Waiting>, sh::SunError> {
    request(Some(sign_in), "GET", "/api/pin", None).map(|t| sh::parse_waiting(&t))
}

/// Paired devices.
pub fn paired(sign_in: &SignIn) -> Result<Vec<Paired>, sh::SunError> {
    request(Some(sign_in), "GET", "/api/clients/list", None).map(|t| sh::parse_paired(&t))
}

/// Pairs a waiting device with the PIN it shows.
pub fn pair(sign_in: &SignIn, id: &str, pin: &str, name: &str) -> Result<(), sh::SunError> {
    let body = serde_json::json!({"pairing_id": id, "pin": pin, "name": name}).to_string();
    request(Some(sign_in), "POST", "/api/pin", Some(&body))
        .and_then(|t| sh::api_result(&t).map_err(sh::SunError::Other))
}

/// Forgets a paired device.
pub fn unpair(sign_in: &SignIn, uuid: &str) -> Result<(), sh::SunError> {
    let body = serde_json::json!({ "uuid": uuid }).to_string();
    request(Some(sign_in), "POST", "/api/clients/unpair", Some(&body))
        .and_then(|t| sh::api_result(&t).map_err(sh::SunError::Other))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_never_shows_its_password() {
        let s = SignIn {
            user: "kyle".into(),
            password: "Horse-Staple-91".into(),
        };
        assert_eq!(format!("{s:?}"), "SignIn(kyle, <hidden>)");
    }

    #[test]
    fn the_old_plain_text_file_is_deleted() {
        let dir = std::env::temp_dir().join(format!("gimbal-m34-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("sunshine-password");
        // Empty: nothing goes to the keyring, the file still goes.
        std::fs::write(&f, "\n").unwrap();
        drop_old_password_file(&f);
        assert!(!f.exists());
        // Missing: nothing happens.
        drop_old_password_file(&f);
        assert!(!f.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Polkit answers the sharing action for this process without a
    /// prompt: not allowed yet, a password would be asked for. Real system
    /// bus; run by hand with `--ignored` (no prompt is shown).
    #[test]
    #[ignore]
    fn polkit_answers_without_a_prompt() {
        let ctx = glib::MainContext::new();
        let r = ctx.block_on(authorize_sharing(false));
        println!("polkit: {r:?}");
        let (allowed, challenge) = r.expect("polkit answers");
        assert!(allowed || challenge);
    }

    /// M34 SI3: nothing here makes a password, keeps one in a file, or
    /// writes Sunshine's sign-in; the state file is only read, and only
    /// `clear_sign_in` writes it (removing the sign-in).
    #[test]
    fn no_password_is_made_or_written() {
        let src = include_str!("sharing.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        for gone in [
            "random_text",
            "sunshine_password(",
            "SUNSHINE_USER",
            "state_with_credentials",
            "file_store",
            "sunshine_hash",
        ] {
            assert!(!code.contains(gone), "{gone}");
        }
        let writers: Vec<&str> = code
            .split("\npub fn ")
            .filter(|f| f.contains("std::fs::write("))
            .map(|f| f.split('(').next().unwrap_or_default())
            .collect();
        assert_eq!(writers, vec!["write_keys", "clear_sign_in"]);
    }
}
