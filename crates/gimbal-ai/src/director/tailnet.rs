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
use crate::settings::{Settings, Tailnet};
use crate::sys::Output;
use crate::tailnet as ts;

/// The key change `tailnet.set` asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyChange {
    Off,
    Keep,
    New(String),
}

/// One start retry loop, with the number that says which one it is.
pub struct Retry {
    pub id: u64,
    pub stop: watch::Sender<bool>,
}

/// The tailnet door's runtime state (never persisted; the settings keep
/// `on`, the key's hash and `found_tools`).
pub struct Runtime {
    /// The switch the person set; true also while a start retry waits.
    pub on: bool,
    /// The door is actually listening and the serve rule is in place.
    pub open: bool,
    pub address: Option<String>,
    pub host: Option<String>,
    pub owner_login: Option<String>,
    pub key_sha256: Option<String>,
    pub found_tools: bool,
    pub problem: Option<String>,
    pub stop: Option<watch::Sender<bool>>,
    pub retry: Option<Retry>,
    pub next_retry: u64,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime {
            on: false,
            open: false,
            address: None,
            host: None,
            owner_login: None,
            key_sha256: None,
            found_tools: true,
            problem: None,
            stop: None,
            retry: None,
            next_retry: 1,
        }
    }
}

struct Opened {
    info: ts::Info,
    dns: String,
    stop: watch::Sender<bool>,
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
            found_tools: r.found_tools,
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

    /// Removes only our rule: runs `tailscale serve --https=443
    /// --set-path=/ off` when 443's `/` still points at our socket, then
    /// reads the status again. Returns the problem line when the rule is
    /// still there afterwards.
    fn tailnet_remove_rule(&self) -> Option<String> {
        let prog = self.tailscale_program()?;
        let out = self
            .tailscale_ok(&prog, &["serve", "status", "--json"])
            .ok()?;
        let v = serde_json::from_str::<Value>(&out.stdout).ok()?;
        let socket = self.world.dirs.tailnet_socket();
        if !ts::serve_has_ours(&v, &socket) {
            return None;
        }
        let _ = self.tailscale_ok(&prog, &["serve", "--https=443", "--set-path=/", "off"]);
        let still = self
            .tailscale_run(&prog, &["serve", "status", "--json"])
            .ok()
            .and_then(|out| serde_json::from_str::<Value>(&out.stdout).ok())
            .is_some_and(|v| ts::serve_has_ours(&v, &socket));
        if still {
            self.log("tailnet", &[("rule_left", "yes".into())]);
            Some(ts::RULE_LEFT.to_string())
        } else {
            None
        }
    }

    fn save_tailnet(
        &self,
        on: bool,
        key_sha256: Option<String>,
        found_tools: bool,
    ) -> Result<(), Fail> {
        crate::settings::update(&self.world.dirs.settings(), |s| {
            s.tailnet = Tailnet {
                on,
                key_sha256,
                found_tools,
            };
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
        r.open = false;
        let _ = std::fs::remove_file(self.world.dirs.tailnet_socket());
    }

    fn cancel_retry(&self) {
        let mut r = self.tailnet.lock().unwrap();
        if let Some(retry) = r.retry.take() {
            let _ = retry.stop.send(true);
        }
    }

    /// A person's failed turn-on: the switch goes back off and the key hash
    /// is forgotten.
    fn tailnet_failed(&self, problem: String, found_tools: bool) -> TailnetStatus {
        self.cancel_retry();
        self.stop_door();
        let _ = self.save_tailnet(false, None, found_tools);
        let mut r = self.tailnet.lock().unwrap();
        r.on = false;
        r.open = false;
        r.address = None;
        r.host = None;
        r.owner_login = None;
        r.key_sha256 = None;
        r.found_tools = found_tools;
        r.problem = Some(problem);
        r.retry = None;
        TailnetStatus {
            on: false,
            address: None,
            key: false,
            problem: r.problem.clone(),
            found_tools,
        }
    }

    /// Checks Tailscale, binds the socket and puts our serve rule in place.
    /// The caller holds `tailnet_op` and keeps the runtime state in step.
    async fn tailnet_open_attempt(self: &Arc<Self>) -> Result<Opened, String> {
        let dir = self.clone();
        let checked = tokio::task::spawn_blocking(move || dir.tailnet_check())
            .await
            .unwrap_or_else(|_| Err("Tailscale said: the check stopped unexpectedly.".into()));
        let (info, dns, already_rule) = checked?;
        let socket_path = self.world.dirs.tailnet_socket();
        let listener = match super::control::bind(&socket_path) {
            Ok(l) => l,
            Err(e) => {
                return Err(format!("The tailnet door couldn't be opened ({e})."));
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
                let _ = stop_tx.send(true);
                let _ = std::fs::remove_file(&socket_path);
                return Err(problem);
            }
        }
        Ok(Opened {
            info,
            dns,
            stop: stop_tx,
        })
    }

    fn install_open(&self, opened: Opened, key_sha256: Option<String>, found_tools: bool) {
        let mut r = self.tailnet.lock().unwrap();
        r.on = true;
        r.open = true;
        r.address = Some(format!("https://{}/v1", opened.dns));
        r.host = Some(opened.dns);
        r.owner_login = opened.info.login;
        r.key_sha256 = key_sha256;
        r.found_tools = found_tools;
        r.problem = None;
        r.stop = Some(opened.stop);
    }

    fn start_retry_loop(self: &Arc<Self>) {
        let (id, cancel) = {
            let mut r = self.tailnet.lock().unwrap();
            if r.retry.is_some() {
                return;
            }
            let id = r.next_retry;
            r.next_retry += 1;
            let (tx, rx) = watch::channel(false);
            r.retry = Some(Retry { id, stop: tx });
            (id, rx)
        };
        let dir = self.clone();
        tokio::spawn(async move {
            dir.tailnet_retry_loop(id, cancel).await;
        });
    }

    /// A start with `on` that failed tries again quietly every
    /// `cfg.tailnet_retry` until it works or the person turns it off.
    async fn tailnet_retry_loop(self: Arc<Self>, id: u64, mut cancel: watch::Receiver<bool>) {
        loop {
            if *cancel.borrow() {
                break;
            }
            tokio::select! {
                _ = tokio::time::sleep(self.cfg.tailnet_retry) => {}
                _ = cancel.changed() => {
                    if *cancel.borrow() {
                        break;
                    }
                }
            }
            if *cancel.borrow() {
                break;
            }
            let _guard = tokio::select! {
                g = self.tailnet_op.lock() => g,
                _ = cancel.changed() => break,
            };
            if *cancel.borrow() {
                break;
            }
            let still = {
                let r = self.tailnet.lock().unwrap();
                r.on && !r.open && r.retry.as_ref().is_some_and(|x| x.id == id)
            };
            if !still {
                break;
            }
            match self.tailnet_open_attempt().await {
                Ok(opened) => {
                    {
                        let mut r = self.tailnet.lock().unwrap();
                        let key = r.key_sha256.clone();
                        let found = r.found_tools;
                        r.on = true;
                        r.open = true;
                        r.address = Some(format!("https://{}/v1", opened.dns));
                        r.host = Some(opened.dns);
                        r.owner_login = opened.info.login;
                        r.key_sha256 = key;
                        r.found_tools = found;
                        r.problem = None;
                        r.stop = Some(opened.stop);
                        r.retry = None;
                    }
                    self.emit(serde_json::json!({ "event": "settings" }));
                    break;
                }
                Err(problem) => {
                    let mut r = self.tailnet.lock().unwrap();
                    if r.retry.as_ref().is_some_and(|x| x.id == id) && r.on {
                        r.open = false;
                        r.problem = Some(problem);
                    }
                }
            }
        }
        let mut r = self.tailnet.lock().unwrap();
        if r.retry.as_ref().is_some_and(|x| x.id == id) {
            r.retry = None;
        }
    }

    /// `tailnet.get` / `tailnet.set`'s set.
    pub async fn tailnet_set(
        self: &Arc<Self>,
        on: bool,
        key: KeyChange,
        found_tools: Option<bool>,
    ) -> Result<TailnetStatus, Fail> {
        let _guard = self.tailnet_op.lock().await;
        let current_found = found_tools.unwrap_or_else(|| self.tailnet.lock().unwrap().found_tools);

        if !on {
            self.cancel_retry();
            self.stop_door();
            let dir = self.clone();
            let left = tokio::task::spawn_blocking(move || dir.tailnet_remove_rule())
                .await
                .unwrap_or(None);
            self.save_tailnet(false, None, current_found)?;
            let mut r = self.tailnet.lock().unwrap();
            r.on = false;
            r.open = false;
            r.address = None;
            r.host = None;
            r.owner_login = None;
            r.key_sha256 = None;
            r.found_tools = current_found;
            r.problem = left;
            r.stop = None;
            r.retry = None;
            drop(r);
            self.emit(serde_json::json!({ "event": "settings" }));
            return Ok(self.tailnet_status());
        }

        // Already on (open, or waiting for a start retry): only the key and
        // the found-tools switch change; the serve rule isn't touched.
        let already_on = self.tailnet.lock().unwrap().on;
        if already_on {
            let old = self.tailnet.lock().unwrap().key_sha256.clone().or_else(|| {
                Settings::load(&self.world.dirs.settings())
                    .tailnet
                    .key_sha256
            });
            let new_key = match key {
                KeyChange::Off => None,
                KeyChange::Keep => old,
                KeyChange::New(h) => Some(h),
            };
            self.save_tailnet(true, new_key.clone(), current_found)?;
            let mut r = self.tailnet.lock().unwrap();
            r.key_sha256 = new_key;
            r.found_tools = current_found;
            if r.open {
                r.problem = None;
            }
            drop(r);
            self.emit(serde_json::json!({ "event": "settings" }));
            return Ok(self.tailnet_status());
        }

        // Turning on from the person's switch: check Tailscale first.
        let old_key = self.tailnet.lock().unwrap().key_sha256.clone().or_else(|| {
            Settings::load(&self.world.dirs.settings())
                .tailnet
                .key_sha256
        });
        let new_key = match key {
            KeyChange::Off => None,
            KeyChange::Keep => old_key,
            KeyChange::New(h) => Some(h),
        };
        let opened = match self.tailnet_open_attempt().await {
            Ok(o) => o,
            Err(problem) => return Ok(self.tailnet_failed(problem, current_found)),
        };
        if let Err(f) = self.save_tailnet(true, new_key.clone(), current_found) {
            let _ = opened.stop.send(true);
            let _ = std::fs::remove_file(self.world.dirs.tailnet_socket());
            let dir = self.clone();
            let _ = tokio::task::spawn_blocking(move || dir.tailnet_remove_rule()).await;
            return Err(f);
        }
        self.install_open(opened, new_key, current_found);
        self.emit(serde_json::json!({ "event": "settings" }));
        Ok(self.tailnet_status())
    }

    /// At director start with `on`, puts the socket and the serve rule back.
    /// A problem keeps the settings as they are, reports it, and retries
    /// quietly until it works or the person turns the switch off.
    pub async fn tailnet_start(self: &Arc<Self>) {
        let _guard = self.tailnet_op.lock().await;
        let s = Settings::load(&self.world.dirs.settings());
        {
            let mut r = self.tailnet.lock().unwrap();
            r.found_tools = s.tailnet.found_tools;
            if !s.tailnet.on {
                return;
            }
            if r.on || r.open || r.retry.is_some() {
                return;
            }
            r.key_sha256 = s.tailnet.key_sha256.clone();
        }
        match self.tailnet_open_attempt().await {
            Ok(opened) => {
                let (key, found) = {
                    let r = self.tailnet.lock().unwrap();
                    (r.key_sha256.clone(), r.found_tools)
                };
                self.install_open(opened, key, found);
                self.emit(serde_json::json!({ "event": "settings" }));
            }
            Err(problem) => {
                {
                    let mut r = self.tailnet.lock().unwrap();
                    r.on = true;
                    r.open = false;
                    r.address = None;
                    r.host = None;
                    r.owner_login = None;
                    r.key_sha256 = s.tailnet.key_sha256.clone();
                    r.problem = Some(problem);
                }
                self.start_retry_loop();
            }
        }
    }

    /// At shutdown (AI off or the unit stopping): stops the socket and
    /// takes our serve rule out. The settings keep `on`.
    pub async fn tailnet_shutdown(self: &Arc<Self>) {
        let _guard = self.tailnet_op.lock().await;
        let was_open = {
            let mut r = self.tailnet.lock().unwrap();
            if let Some(retry) = r.retry.take() {
                let _ = retry.stop.send(true);
            }
            let open = r.open;
            if let Some(tx) = r.stop.take() {
                let _ = tx.send(true);
            }
            r.on = false;
            r.open = false;
            r.address = None;
            r.host = None;
            r.owner_login = None;
            r.stop = None;
            open
        };
        let _ = std::fs::remove_file(self.world.dirs.tailnet_socket());
        if was_open {
            let dir = self.clone();
            let left = tokio::task::spawn_blocking(move || dir.tailnet_remove_rule())
                .await
                .unwrap_or(None);
            if let Some(problem) = left {
                let mut r = self.tailnet.lock().unwrap();
                r.problem = Some(problem);
            }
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
