// SPDX-License-Identifier: GPL-3.0-or-later
//! AI5's tailnet door: the Unix socket only tailscaled reaches, the
//! `tailscale serve` rule that points at it, who this computer is signed in
//! as, and the optional API key's hash. The checks and words are in
//! `crate::tailnet`; this part runs Tailscale and keeps the runtime state.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;

use super::{Director, Fail};
use crate::protocol::TailnetStatus;
use crate::settings::Tailnet;
use crate::sys::Output;
use crate::tailnet as ts;

/// The key change `tailnet.set` asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyChange {
    Off,
    Keep,
    New(String),
}

/// The tailnet door's runtime state (never persisted; the settings keep
/// only `on` and the key's hash).
#[derive(Default)]
pub struct Runtime {
    pub on: bool,
    pub address: Option<String>,
    pub host: Option<String>,
    pub owner_login: Option<String>,
    pub key_sha256: Option<String>,
    pub problem: Option<String>,
    pub stop: Option<watch::Sender<bool>>,
}

fn command_args(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

impl Director {
    pub fn tailnet_status(&self) -> TailnetStatus {
        let r = self.tailnet.lock().unwrap();
        TailnetStatus {
            on: r.on,
            address: r.address.clone(),
            key: r.key_sha256.is_some(),
            problem: r.problem.clone(),
        }
    }

    fn tailscale_program(&self) -> Option<std::path::PathBuf> {
        self.world.run.find("tailscale")
    }

    fn tailscale_run(&self, program: &Path, args: &[&str]) -> Result<Output, String> {
        self.world
            .run
            .run(program, args, Duration::from_secs(20))
            .ok_or_else(|| "Tailscale said: it couldn't start.".to_string())
    }

    fn tailscale_ok(&self, program: &Path, args: &[&str]) -> Result<Output, String> {
        let out = self.tailscale_run(program, args)?;
        if out.ok {
            Ok(out)
        } else {
            Err(format!("Tailscale said: {}", out.reason()))
        }
    }

    /// Checks Tailscale and `tailscale serve status --json`. Returns the
    /// signed-in identity, this computer's name, and whether our rule is
    /// already there.
    fn tailnet_check(&self) -> Result<(ts::Info, String, bool), String> {
        let prog = self
            .tailscale_program()
            .ok_or_else(|| ts::NOT_INSTALLED.to_string())?;
        let out = self.tailscale_ok(&prog, &["status", "--json"])?;
        let info = ts::parse_status_str(&out.stdout).map_err(|e| format!("Tailscale said: {e}"))?;
        if !info.signed_in {
            return Err(ts::NOT_SIGNED_IN.into());
        }
        if !info.https_certs {
            return Err(ts::HTTPS_OFF.into());
        }
        let dns = info
            .dns_name
            .clone()
            .ok_or_else(|| ts::NOT_SIGNED_IN.to_string())?;
        let out = self.tailscale_ok(&prog, &["serve", "status", "--json"])?;
        let v: Value = serde_json::from_str(&out.stdout)
            .map_err(|_| "Tailscale said: The serve status couldn't be read.".to_string())?;
        let socket = self.world.dirs.tailnet_socket();
        if let Some(target) = ts::serve_target_443_root(&v) {
            if !ts::target_is_ours(&target, &socket) {
                return Err(ts::conflict_problem(&dns, &target));
            }
            return Ok((info, dns, true));
        }
        Ok((info, dns, false))
    }

    fn tailnet_add_rule(&self, socket: &Path) -> Result<(), String> {
        let prog = self
            .tailscale_program()
            .ok_or_else(|| ts::NOT_INSTALLED.to_string())?;
        let target = format!("unix:{}", socket.display());
        self.tailscale_ok(&prog, &["serve", "--bg", "--https=443", target.as_str()])
            .map(|_| ())
    }

    /// Removes only our rule: runs `tailscale serve --https=443 off` when
    /// 443's `/` still points at our socket, then reads the status again.
    fn tailnet_remove_rule(&self) {
        let Some(prog) = self.tailscale_program() else {
            return;
        };
        let Ok(out) = self.tailscale_ok(&prog, &["serve", "status", "--json"]) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<Value>(&out.stdout) else {
            return;
        };
        let socket = self.world.dirs.tailnet_socket();
        if ts::serve_has_ours(&v, &socket) {
            let _ = self.tailscale_ok(&prog, &["serve", "--https=443", "off"]);
            let _ = self.tailscale_run(&prog, &["serve", "status", "--json"]);
        }
    }

    fn save_tailnet(&self, on: bool, key_sha256: Option<String>) -> Result<(), Fail> {
        crate::settings::update(&self.world.dirs.settings(), |s| {
            s.tailnet = Tailnet { on, key_sha256 };
        })
        .map(|_| ())
        .map_err(|e| {
            Fail::new(
                500,
                "bad",
                format!("The tailnet setting couldn't be saved ({e})."),
            )
        })
    }

    fn stop_door(&self) {
        let mut r = self.tailnet.lock().unwrap();
        if let Some(tx) = r.stop.take() {
            let _ = tx.send(true);
        }
        let _ = std::fs::remove_file(self.world.dirs.tailnet_socket());
    }

    fn tailnet_failed(&self, problem: String) -> TailnetStatus {
        self.stop_door();
        let _ = self.save_tailnet(false, None);
        let mut r = self.tailnet.lock().unwrap();
        r.on = false;
        r.address = None;
        r.host = None;
        r.owner_login = None;
        r.key_sha256 = None;
        r.problem = Some(problem);
        TailnetStatus {
            on: false,
            address: None,
            key: false,
            problem: r.problem.clone(),
        }
    }

    /// `tailnet.get` / `tailnet.set`'s set.
    pub async fn tailnet_set(
        self: &Arc<Self>,
        on: bool,
        key: KeyChange,
    ) -> Result<TailnetStatus, Fail> {
        if !on {
            self.stop_door();
            let dir = self.clone();
            let _ = tokio::task::spawn_blocking(move || dir.tailnet_remove_rule()).await;
            self.save_tailnet(false, None)?;
            let mut r = self.tailnet.lock().unwrap();
            r.on = false;
            r.address = None;
            r.host = None;
            r.owner_login = None;
            r.key_sha256 = None;
            r.problem = None;
            drop(r);
            self.emit(serde_json::json!({ "event": "settings" }));
            return Ok(self.tailnet_status());
        }

        // Already on: only the key changes.
        let already_on = {
            let r = self.tailnet.lock().unwrap();
            r.on
        };
        if already_on {
            let old = self.tailnet.lock().unwrap().key_sha256.clone();
            let new_key = match key {
                KeyChange::Off => None,
                KeyChange::Keep => old,
                KeyChange::New(h) => Some(h),
            };
            self.save_tailnet(true, new_key.clone())?;
            let mut r = self.tailnet.lock().unwrap();
            r.key_sha256 = new_key;
            r.problem = None;
            drop(r);
            self.emit(serde_json::json!({ "event": "settings" }));
            return Ok(self.tailnet_status());
        }

        // Turning on: check Tailscale first.
        let dir = self.clone();
        let checked = tokio::task::spawn_blocking(move || dir.tailnet_check())
            .await
            .unwrap_or_else(|_| Err("Tailscale said: the check stopped unexpectedly.".into()));
        let (info, dns, already_rule) = match checked {
            Ok(x) => x,
            Err(problem) => return Ok(self.tailnet_failed(problem)),
        };

        let socket_path = self.world.dirs.tailnet_socket();
        let listener = match super::control::bind(&socket_path) {
            Ok(l) => l,
            Err(e) => {
                return Ok(
                    self.tailnet_failed(format!("The tailnet door couldn't be opened ({e})."))
                );
            }
        };
        let (stop_tx, stop_rx) = watch::channel(false);
        {
            let d = self.clone();
            tokio::spawn(super::http::serve_tailnet(d, listener, stop_rx));
        }

        if !already_rule {
            let dir = self.clone();
            let sock = socket_path.clone();
            let added = tokio::task::spawn_blocking(move || dir.tailnet_add_rule(&sock))
                .await
                .unwrap_or_else(
                    |_| Err("Tailscale said: the command stopped unexpectedly.".into()),
                );
            if let Err(problem) = added {
                return Ok(self.tailnet_failed(problem));
            }
        }

        let old_key = self.tailnet.lock().unwrap().key_sha256.clone().or_else(|| {
            crate::settings::Settings::load(&self.world.dirs.settings())
                .tailnet
                .key_sha256
        });
        let new_key = match key {
            KeyChange::Off => None,
            KeyChange::Keep => old_key,
            KeyChange::New(h) => Some(h),
        };
        if let Err(f) = self.save_tailnet(true, new_key.clone()) {
            self.stop_door();
            let dir = self.clone();
            let _ = tokio::task::spawn_blocking(move || dir.tailnet_remove_rule()).await;
            return Err(f);
        }
        {
            let mut r = self.tailnet.lock().unwrap();
            r.on = true;
            r.address = Some(format!("https://{dns}/v1"));
            r.host = Some(dns);
            r.owner_login = info.login.clone();
            r.key_sha256 = new_key;
            r.problem = None;
            r.stop = Some(stop_tx);
        }
        self.emit(serde_json::json!({ "event": "settings" }));
        Ok(self.tailnet_status())
    }

    /// At director start with `on`, puts the socket and the serve rule back.
    pub async fn tailnet_start(self: &Arc<Self>) {
        let s = crate::settings::Settings::load(&self.world.dirs.settings());
        if !s.tailnet.on {
            return;
        }
        {
            let mut r = self.tailnet.lock().unwrap();
            r.key_sha256 = s.tailnet.key_sha256.clone();
        }
        let _ = self.tailnet_set(true, KeyChange::Keep).await;
    }

    /// At shutdown (AI off or the unit stopping): stops the socket and
    /// takes our serve rule out. The settings keep `on`.
    pub async fn tailnet_shutdown(self: &Arc<Self>) {
        let on = {
            let mut r = self.tailnet.lock().unwrap();
            let on = r.on;
            if let Some(tx) = r.stop.take() {
                let _ = tx.send(true);
            }
            r.on = false;
            r.address = None;
            r.host = None;
            r.owner_login = None;
            r.stop = None;
            on
        };
        let _ = std::fs::remove_file(self.world.dirs.tailnet_socket());
        if on {
            let dir = self.clone();
            let _ = tokio::task::spawn_blocking(move || dir.tailnet_remove_rule()).await;
        }
    }

    /// The peer's uid on the tailnet door: SO_PEERCRED in real life.
    pub fn tailnet_peer_uid(&self, stream: &tokio::net::UnixStream) -> Option<u32> {
        match &self.cfg.peer_check.0 {
            Some(f) => f(stream),
            None => stream.peer_cred().ok().map(|c| c.uid()),
        }
    }
}

/// Parses `tailnet.set`'s `key`: `"off"`, `"keep"`, or a new key's SHA-256
/// in hex.
pub fn parse_key_change(v: Option<&Value>) -> Result<KeyChange, Fail> {
    match v.and_then(Value::as_str).unwrap_or("keep") {
        "off" => Ok(KeyChange::Off),
        "keep" => Ok(KeyChange::Keep),
        s if s.len() == 64 && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) => {
            Ok(KeyChange::New(s.to_string()))
        }
        _ => Err(Fail::new(
            400,
            "bad",
            "key is \"off\", \"keep\", or a new key's SHA-256 in hex.",
        )),
    }
}

/// For tests and logs: the command line the serve rule uses.
pub fn serve_command_args(socket: &Path) -> Vec<String> {
    let target = format!("unix:{}", socket.display());
    command_args(&["serve", "--bg", "--https=443", &target])
}
