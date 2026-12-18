// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8's client side of MCP, for the tool servers the director shares
//! (AI-D18). A command server is a child process speaking newline-delimited
//! JSON-RPC on stdin/stdout; an address server is called over HTTP. Both the
//! stateless revision (2026-07-28) and the session revisions (2025-11-25,
//! 2025-06-18) are spoken. No key is ever on a command line: a shared
//! server's keyring values are given to it in its environment.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::net;
use super::{Director, Fail};
use crate::tools::sandbox;
use crate::tools::{self, Added, Ready, Shared};

pub const MODERN: &str = "2026-07-28";
pub const LEGACY: &str = "2025-11-25";
pub const LEGACY_OLD: &str = "2025-06-18";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Era {
    Modern(String),
    Legacy(String),
}

fn meta(version: &str) -> Value {
    json!({"io.modelcontextprotocol/protocolVersion": version,
           "io.modelcontextprotocol/clientInfo": {"name": "gimbal-ai", "version": env!("CARGO_PKG_VERSION")},
           "io.modelcontextprotocol/clientCapabilities": {}})
}

fn request_body(era: &Era, id: u64, method: &str, mut params: Value) -> Value {
    if let Era::Modern(v) = era {
        let m = meta(v);
        match params.as_object_mut() {
            Some(p) => {
                p.insert("_meta".into(), m);
            }
            None => params = json!({"_meta": m}),
        }
    }
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

fn notification(method: &str) -> Value {
    json!({"jsonrpc":"2.0","method":method,"params":{}})
}

#[derive(Debug)]
pub enum CallError {
    Timeout,
    Failed(String),
}

impl CallError {
    pub fn words(&self) -> String {
        match self {
            CallError::Timeout => "didn't answer in time".to_string(),
            CallError::Failed(e) => e.clone(),
        }
    }
}

// ------------------------------------------------------------------- stdio

/// A shared command server, started on first use.
pub struct Running {
    pub id: String,
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
    pub stderr: Arc<Mutex<VecDeque<String>>>,
    pub last_used: Instant,
    next_id: u64,
    pub era: Option<Era>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Running {
    fn raw_request(
        &mut self,
        method: &str,
        params: Value,
        era: &Era,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        self.last_used = Instant::now();
        let id = self.next_id;
        self.next_id += 1;
        let body = request_body(era, id, method, params);
        self.send(&body)?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(CallError::Timeout);
            }
            match self.rx.recv_timeout(left) {
                Ok(line) => {
                    let v: Value = match serde_json::from_str(&line) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    if v.get("id").and_then(Value::as_u64) == Some(id)
                        && (v.get("result").is_some() || v.get("error").is_some())
                    {
                        return Ok(v);
                    }
                    // A legacy server may ask for roots or sampling. Gimbal
                    // has none to give and never answers such requests.
                    if v.get("method").is_some() && v.get("id").is_some() {
                        let answer = json!({"jsonrpc":"2.0","id":v["id"],
                            "error":{"code":-32601,"message":"Method not found"}});
                        let _ = self.send(&answer);
                    }
                }
                Err(RecvTimeoutError::Timeout) => return Err(CallError::Timeout),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(CallError::Failed("The tool server stopped.".into()));
                }
            }
        }
    }

    fn send(&mut self, v: &Value) -> Result<(), CallError> {
        let mut line = serde_json::to_vec(v).map_err(|e| CallError::Failed(e.to_string()))?;
        line.push(b'\n');
        self.stdin
            .write_all(&line)
            .and_then(|()| self.stdin.flush())
            .map_err(|_| CallError::Failed("The tool server stopped.".into()))
    }

    fn ready(&mut self, timeout: Duration) -> Result<Era, CallError> {
        if let Some(era) = &self.era {
            return Ok(era.clone());
        }
        let era = discover(timeout, |method, params, t| {
            self.raw_request(method, params, &Era::Modern(MODERN.into()), t)
        })?;
        if let Era::Legacy(v) = &era {
            self.initialize(v, timeout)?;
        }
        self.era = Some(era.clone());
        Ok(era)
    }

    fn initialize(&mut self, version: &str, timeout: Duration) -> Result<(), CallError> {
        let params = json!({"protocolVersion": version, "capabilities": {},
                            "clientInfo": {"name":"gimbal-ai","version":env!("CARGO_PKG_VERSION")}});
        let r = self.raw_request("initialize", params, &Era::Legacy(version.into()), timeout)?;
        if r.get("error").is_some() {
            let old = json!({"protocolVersion": LEGACY_OLD, "capabilities": {},
                             "clientInfo": {"name":"gimbal-ai","version":env!("CARGO_PKG_VERSION")}});
            let r =
                self.raw_request("initialize", old, &Era::Legacy(LEGACY_OLD.into()), timeout)?;
            if r.get("error").is_some() {
                return Err(CallError::Failed(
                    "The tool server refused to start.".into(),
                ));
            }
        }
        self.send(&notification("notifications/initialized"))?;
        Ok(())
    }

    pub fn list(&mut self, timeout: Duration) -> Result<Vec<Value>, CallError> {
        let era = self.ready(timeout)?;
        let r = self.raw_request("tools/list", json!({}), &era, timeout)?;
        if let Some(e) = r.get("error") {
            return Err(CallError::Failed(
                e.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("The tool server refused the list.")
                    .to_string(),
            ));
        }
        Ok(r.get("result")
            .and_then(|r| r.get("tools"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    pub fn call(
        &mut self,
        tool: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        let era = self.ready(timeout)?;
        let r = self.raw_request(
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
            &era,
            timeout,
        )?;
        if let Some(e) = r.get("error") {
            return Err(CallError::Failed(
                e.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("The tool call failed.")
                    .to_string(),
            ));
        }
        Ok(r.get("result").cloned().unwrap_or_else(|| json!({})))
    }

    pub fn last_error(&self) -> String {
        let lines = self.stderr.lock().unwrap();
        lines
            .iter()
            .rev()
            .find(|l| !l.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| "it stopped without saying why".into())
    }
}

/// A modern `server/discover` first; anything that doesn't answer with a
/// modern result falls back to the session handshake.
fn discover(
    timeout: Duration,
    mut call: impl FnMut(&str, Value, Duration) -> Result<Value, CallError>,
) -> Result<Era, CallError> {
    let supported = |v: &Value| -> Vec<String> {
        v.get("result")
            .and_then(|r| r.get("supportedVersions"))
            .or_else(|| {
                v.get("error")
                    .and_then(|e| e.get("data"))
                    .and_then(|d| d.get("supported"))
            })
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    match call("server/discover", json!({}), timeout) {
        Ok(v) => {
            let s = supported(&v);
            if s.iter().any(|v| v == MODERN) {
                Ok(Era::Modern(MODERN.into()))
            } else {
                Ok(Era::Legacy(if s.iter().any(|v| v == LEGACY) {
                    LEGACY.into()
                } else {
                    LEGACY_OLD.into()
                }))
            }
        }
        // A legacy server may ignore an unknown method and never answer:
        // still try the handshake (the spec's stdio probe falls back on a
        // timeout too).
        Err(CallError::Timeout) => Ok(Era::Legacy(LEGACY.into())),
        Err(CallError::Failed(_)) => Ok(Era::Legacy(LEGACY.into())),
    }
}

/// Starts a shared command server with its plain environment and its keyring
/// values (in the environment, never on the command line).
pub fn start(dir: &Director, shared: &Shared) -> Result<Running, String> {
    let program = PathBuf::from(&shared.command);
    if !program.exists() {
        return Err(format!("{} isn't there any more.", shared.title));
    }
    let mut c = Command::new(&program);
    c.args(&shared.args)
        .current_dir(&dir.world.dirs.home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in &shared.env {
        c.env(k, v);
    }
    for name in &shared.env_keys {
        let Some(key) = dir.tool_key(&shared.id, name) else {
            return Err(format!(
                "A key for {} is missing from the keyring: {name}.",
                shared.title
            ));
        };
        c.env(name, key);
    }
    let mut child = c
        .spawn()
        .map_err(|e| format!("{} couldn't start ({e}).", shared.title))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = Vec::new();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    while line.last() == Some(&b'\n') || line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    if tx
                        .send(String::from_utf8_lossy(&line).into_owned())
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });
    let errors = Arc::new(Mutex::new(VecDeque::new()));
    let keep = errors.clone();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let mut k = keep.lock().unwrap();
                    k.push_back(line.trim_end().to_string());
                    while k.len() > 50 {
                        k.pop_front();
                    }
                }
            }
        }
    });
    Ok(Running {
        id: shared.id.clone(),
        child,
        stdin,
        rx,
        stderr: errors,
        last_used: Instant::now(),
        next_id: 1,
        era: None,
    })
}

// -------------------------------------------------------------------- HTTP

fn http_headers_for(
    dir: &Director,
    id: &str,
    title: &str,
    headers: &BTreeMap<String, String>,
    header_keys: &[String],
) -> Result<BTreeMap<String, String>, String> {
    let mut h = headers.clone();
    h.insert(
        "Accept".into(),
        "application/json, text/event-stream".into(),
    );
    h.insert("Content-Type".into(), "application/json".into());
    for name in header_keys {
        let Some(key) = dir.tool_key(id, name) else {
            return Err(format!(
                "A key for {title} is missing from the keyring: {name}."
            ));
        };
        let placeholder = format!("{{{name}}}");
        let mut used = false;
        for v in h.values_mut() {
            if v.contains(&placeholder) {
                *v = v.replace(&placeholder, &key);
                used = true;
            }
        }
        if !used {
            match h.get_mut(name) {
                Some(v) if !v.is_empty() => {
                    // A header named after its setting holds the whole value.
                    if v.contains("Bearer ") || v.contains(' ') {
                        // Leave a template's plain prefix alone only when it
                        // had a placeholder; here the whole value is the key.
                    }
                    *v = key;
                }
                Some(v) => *v = key,
                None => {
                    h.insert(name.clone(), key);
                }
            }
        }
    }
    Ok(h)
}

fn http_headers(dir: &Director, shared: &Shared) -> Result<BTreeMap<String, String>, String> {
    http_headers_for(
        dir,
        &shared.id,
        &shared.title,
        &shared.headers,
        &shared.header_keys,
    )
}

fn parse_rpc(reply: net::Reply) -> Result<(Value, Option<String>), String> {
    let session = reply.headers.get("mcp-session-id").cloned();
    let body = if reply.body.trim_start().starts_with("data:") {
        reply
            .body
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
            .next_back()
            .unwrap_or(Value::Null)
    } else {
        serde_json::from_str(&reply.body).unwrap_or(Value::Null)
    };
    Ok((body, session))
}

fn http_rpc(
    url: &str,
    headers: &BTreeMap<String, String>,
    era: &Era,
    session: Option<&str>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<(Value, Option<String>), String> {
    let id = 1;
    let body = request_body(era, id, method, params);
    let mut h = headers.clone();
    match era {
        Era::Modern(v) => {
            h.insert("MCP-Protocol-Version".into(), v.clone());
            h.insert("Mcp-Method".into(), method.to_string());
            if method == "tools/call"
                && let Some(name) = body["params"]["name"].as_str()
            {
                h.insert("Mcp-Name".into(), name.to_string());
            }
        }
        Era::Legacy(v) => {
            h.insert("MCP-Protocol-Version".into(), v.clone());
        }
    }
    if let Some(s) = session {
        h.insert("Mcp-Session-Id".into(), s.to_string());
    }
    let reply = net::request(
        "POST",
        url,
        &h,
        Some(&serde_json::to_string(&body).unwrap_or_default()),
        timeout,
    )?;
    if reply.status == 202 {
        return Ok((Value::Null, None));
    }
    if reply.status >= 400 && reply.body.is_empty() {
        return Err(format!("The tool server answered {}.", reply.status));
    }
    parse_rpc(reply)
}

fn http_ready(
    url: &str,
    headers: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<(Era, Option<String>), String> {
    // Modern first; a 400 whose body is a modern error means modern with a
    // version this director doesn't have, or a header fault; otherwise fall
    // back to the session handshake.
    let era = Era::Modern(MODERN.into());
    if let Ok((v, session)) = http_rpc(
        url,
        headers,
        &era,
        None,
        "server/discover",
        json!({}),
        timeout,
    ) {
        {
            let supported: Vec<String> = v
                .get("result")
                .and_then(|r| r.get("supportedVersions"))
                .or_else(|| {
                    v.get("error")
                        .and_then(|e| e.get("data"))
                        .and_then(|d| d.get("supported"))
                })
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if supported.iter().any(|v| v == MODERN) {
                return Ok((Era::Modern(MODERN.into()), session));
            }
            if !supported.is_empty() {
                let v = if supported.iter().any(|v| v == LEGACY) {
                    LEGACY
                } else {
                    LEGACY_OLD
                };
                return http_initialize(url, headers, v, timeout);
            }
            if v.get("error")
                .and_then(|e| e.get("code"))
                .and_then(Value::as_i64)
                == Some(-32022)
            {
                return http_initialize(url, headers, LEGACY, timeout);
            }
        }
    }
    http_initialize(url, headers, LEGACY, timeout)
}

fn http_initialize(
    url: &str,
    headers: &BTreeMap<String, String>,
    version: &str,
    timeout: Duration,
) -> Result<(Era, Option<String>), String> {
    let era = Era::Legacy(version.to_string());
    let params = json!({"protocolVersion": version, "capabilities": {},
                        "clientInfo": {"name":"gimbal-ai","version":env!("CARGO_PKG_VERSION")}});
    let (v, session) = http_rpc(url, headers, &era, None, "initialize", params, timeout)?;
    if v.get("error").is_some() {
        if version != LEGACY_OLD {
            return http_initialize(url, headers, LEGACY_OLD, timeout);
        }
        return Err("The tool server refused to start.".into());
    }
    let mut h = headers.clone();
    if let Some(s) = &session {
        h.insert("Mcp-Session-Id".into(), s.clone());
    }
    h.insert("MCP-Protocol-Version".into(), version.into());
    let _ = net::request(
        "POST",
        url,
        &h,
        Some(&notification("notifications/initialized").to_string()),
        timeout,
    )?;
    Ok((era, session))
}

fn http_tools_with(
    url: &str,
    headers: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<Vec<Value>, String> {
    let (era, session) = http_ready(url, headers, timeout)?;
    let (v, _) = http_rpc(
        url,
        headers,
        &era,
        session.as_deref(),
        "tools/list",
        json!({}),
        timeout,
    )?;
    if let Some(e) = v.get("error") {
        return Err(e
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("The tool server refused the list.")
            .to_string());
    }
    Ok(v.get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn http_tools(dir: &Director, shared: &Shared, timeout: Duration) -> Result<Vec<Value>, String> {
    let url = shared.url.as_deref().ok_or("no address")?;
    let headers = http_headers(dir, shared)?;
    http_tools_with(url, &headers, timeout)
}

fn http_call_with(
    url: &str,
    headers: &BTreeMap<String, String>,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let (era, session) = http_ready(url, headers, timeout)?;
    let (v, _) = http_rpc(
        url,
        headers,
        &era,
        session.as_deref(),
        "tools/call",
        json!({"name":tool,"arguments":arguments}),
        timeout,
    )?;
    if let Some(e) = v.get("error") {
        return Err(e
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("The tool call failed.")
            .to_string());
    }
    Ok(v.get("result").cloned().unwrap_or_else(|| json!({})))
}

fn http_call(
    dir: &Director,
    shared: &Shared,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let url = shared.url.as_deref().ok_or("no address")?;
    let headers = http_headers(dir, shared)?;
    http_call_with(url, &headers, tool, arguments, timeout)
}

// ------------------------------------------------------------------ cache

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Cache {
    #[serde(default)]
    entries: BTreeMap<String, Vec<Value>>,
}

fn cache_key(shared: &Shared) -> String {
    let mut what = if let Some(url) = &shared.url {
        format!("url:{url}")
    } else {
        format!("cmd:{}:{}", shared.command, shared.args.join("\u{1f}"))
    };
    if let Ok(m) = std::fs::metadata(&shared.command)
        && let Ok(t) = m.modified()
        && let Ok(d) = t.duration_since(std::time::UNIX_EPOCH)
    {
        what.push_str(&format!(":{}-{}", d.as_secs(), d.subsec_nanos()));
    }
    what.push_str(&format!(
        ":{}:{}:{}",
        shared.env_keys.join(","),
        shared.header_keys.join(","),
        shared.headers.len()
    ));
    format!("{}\u{1f}{}", shared.id, what)
}

fn load_cache(dir: &Director) -> Cache {
    std::fs::read_to_string(dir.world.dirs.tool_lists())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_cache(dir: &Director, cache: &Cache) {
    if let Ok(text) = serde_json::to_string(cache) {
        let _ = crate::dirs::write_whole(&dir.world.dirs.tool_lists(), &text);
    }
}

/// The server's slot: started on first use. The map's lock is held only to
/// find or insert (F4).
fn slot(dir: &Director, shared: &Shared) -> Result<Arc<Mutex<Running>>, String> {
    let mut servers = dir
        .tool_servers
        .lock()
        .map_err(|_| "The tool servers are busy.".to_string())?;
    if let Some(s) = servers.get(&shared.id) {
        return Ok(s.clone());
    }
    let started = start(dir, shared);
    let running = match started {
        Ok(r) => Arc::new(Mutex::new(r)),
        Err(e) => {
            note_error(dir, &shared.id, e.clone());
            return Err(e);
        }
    };
    servers.insert(shared.id.clone(), running.clone());
    Ok(running)
}

fn note_error(dir: &Director, id: &str, message: String) {
    if let Ok(mut e) = dir.tool_errors.lock() {
        e.insert(id.to_string(), message);
    }
}

fn clear_error(dir: &Director, id: &str) {
    if let Ok(mut e) = dir.tool_errors.lock() {
        e.remove(id);
    }
}

/// The tools a shared server offers, from the cache when the command (and its
/// file's modification time) hasn't changed.
pub fn tools_for(dir: &Director, shared: &Shared, timeout: Duration) -> Result<Vec<Value>, String> {
    let key = cache_key(shared);
    let mut cache = load_cache(dir);
    if let Some(tools) = cache.entries.get(&key) {
        return Ok(tools.clone());
    }
    let result = if shared.url.is_some() {
        http_tools(dir, shared, timeout)
    } else {
        let running = slot(dir, shared)?;
        running
            .lock()
            .map_err(|_| "The tool server is busy.".to_string())?
            .list(timeout)
            .map_err(|e| e.words())
    };
    match result {
        Ok(tools) => {
            clear_error(dir, &shared.id);
            cache.entries.insert(key, tools.clone());
            save_cache(dir, &cache);
            Ok(tools)
        }
        Err(e) => {
            note_error(dir, &shared.id, e.clone());
            // A previous answer still describes this server: better than
            // losing its tools while it is being fixed.
            if let Some(old) = cache
                .entries
                .iter()
                .find(|(k, _)| k.starts_with(&format!("{}\u{1f}", shared.id)))
                .map(|(_, v)| v.clone())
            {
                Ok(old)
            } else {
                Err(e)
            }
        }
    }
}

/// A forwarded `tools/call`; the arguments are passed to the server as given.
/// Only its own server's lock is held, and only while it answers (F4).
pub fn call(
    dir: &Director,
    shared: &Shared,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<Value, String> {
    if shared.url.is_some() {
        return http_call(dir, shared, tool, arguments, timeout)
            .inspect_err(|e| note_error(dir, &shared.id, e.clone()));
    }
    let running = slot(dir, shared)?;
    let first = running
        .lock()
        .map_err(|_| "The tool server is busy.".to_string())?
        .call(tool, arguments.clone(), timeout);
    let answer = match first {
        // A server that died is started again once, then the call fails
        // with its last error lines.
        Err(CallError::Failed(e)) if e.contains("stopped") => {
            let last = running.lock().map(|r| r.last_error()).unwrap_or_default();
            stop(dir, &shared.id);
            let fresh = slot(dir, shared)?;
            let r = fresh
                .lock()
                .map_err(|_| "The tool server is busy.".to_string())?
                .call(tool, arguments, timeout);
            if r.is_ok() {
                clear_error(dir, &shared.id);
                r
            } else {
                Err(CallError::Failed(if last.is_empty() {
                    e
                } else {
                    format!("{e} ({last})")
                }))
            }
        }
        other => other,
    };
    match answer {
        Err(CallError::Timeout) => {
            // A timed-out exchange must not leave half a conversation: start
            // this server again next time.
            stop(dir, &shared.id);
            let message = "The tool server didn't answer in time.".to_string();
            note_error(dir, &shared.id, message.clone());
            Err(message)
        }
        Err(e) => {
            let last = running.lock().map(|r| r.last_error()).unwrap_or_default();
            let message = e.words();
            let message = if last.is_empty() {
                message
            } else {
                format!("{message} ({last})")
            };
            note_error(dir, &shared.id, message.clone());
            Err(message)
        }
        Ok(v) => {
            clear_error(dir, &shared.id);
            Ok(v)
        }
    }
}

/// Starts a server for Test, answers with its tool count, and stops it again
/// when it wasn't in use before.
pub fn test(dir: &Director, shared: &Shared, timeout: Duration) -> Result<usize, String> {
    if shared.url.is_some() {
        return http_tools(dir, shared, timeout).map(|t| t.len());
    }
    let was_running = dir
        .tool_servers
        .lock()
        .map_err(|_| "The tool servers are busy.".to_string())?
        .contains_key(&shared.id);
    let tools = tools_for(dir, shared, timeout);
    if !was_running {
        stop(dir, &shared.id);
    }
    tools.map(|t| t.len())
}

pub fn stop(dir: &Director, id: &str) {
    if let Ok(mut servers) = dir.tool_servers.lock() {
        servers.remove(id);
    }
}

pub fn stop_all(dir: &Director) {
    if let Ok(mut servers) = dir.tool_servers.lock() {
        servers.clear();
    }
}

/// Stops servers nobody used for 10 minutes, and drops keys past their
/// minute (F10). It locks one server at a time.
pub fn stop_idle(dir: &Director) {
    let servers: Vec<(String, Arc<Mutex<Running>>)> = dir
        .tool_servers
        .lock()
        .map(|s| s.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    let idle: Vec<String> = servers
        .iter()
        .filter(|(_, s)| {
            // A server in the middle of a call isn't idle; try_lock keeps the
            // loop from waiting on its lock (G2).
            s.try_lock()
                .is_ok_and(|r| r.last_used.elapsed() >= Duration::from_secs(10 * 60))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in idle {
        stop(dir, &id);
    }
}

/// `tools` for Test and the Tools section: a server's state and its last
/// failure (F9).
pub fn state(dir: &Director, shared: &Shared) -> (bool, Option<String>) {
    let running = dir
        .tool_servers
        .lock()
        .map(|s| s.contains_key(&shared.id))
        .unwrap_or(false);
    let error = dir
        .tool_errors
        .lock()
        .ok()
        .and_then(|e| e.get(&shared.id).cloned());
    (running, error)
}

/// Something ready with the given key is set up; used by the Tools section.
pub fn keyed(ready: &Ready) -> bool {
    ready.key
}

/// A failure as a socket error (the director's socket methods use it).
pub fn fail(message: String) -> Fail {
    Fail::new(500, "tool", message)
}

// -------------------------------------------------------------- added (AI8b)

/// One added tool's answer and whether it looked like the sandbox blocked a
/// local connection (decision 5a).
#[derive(Debug, Clone)]
pub struct AddedAnswer {
    pub result: Result<Value, String>,
    pub blocked_local: bool,
}

fn tool_program(key: &str, name: &str) -> String {
    sandbox::program_path(key, name).display().to_string()
}

fn node_program() -> String {
    tool_program("GIMBAL_NODE", "node")
}

fn docker_program() -> String {
    tool_program("GIMBAL_DOCKER", "docker")
}

fn desktop_socket() -> Option<PathBuf> {
    let rt = std::env::var_os("XDG_RUNTIME_DIR")?;
    let d = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
    let p = PathBuf::from(rt).join(d);
    p.exists().then_some(p)
}

fn spawn_child(mut c: Command, id: &str, title: &str) -> Result<Running, String> {
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c
        .spawn()
        .map_err(|e| format!("{title} couldn't start ({e})."))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = Vec::new();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    while line.last() == Some(&b'\n') || line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    if tx
                        .send(String::from_utf8_lossy(&line).into_owned())
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });
    let errors = Arc::new(Mutex::new(VecDeque::new()));
    let keep = errors.clone();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let mut k = keep.lock().unwrap();
                    k.push_back(line.trim_end().to_string());
                    while k.len() > 50 {
                        k.pop_front();
                    }
                }
            }
        }
    });
    Ok(Running {
        id: id.to_string(),
        child,
        stdin,
        rx,
        stderr: errors,
        last_used: Instant::now(),
        next_id: 1,
        era: None,
    })
}

/// Starts an added tool: through the sandbox (or docker run), unless its
/// id and exact pin are in the root-owned unsandboxed list.
pub fn start_added(dir: &Director, added: &Added) -> Result<Running, String> {
    let tool_dir = dir.world.dirs.added_tool(&added.id);
    let env = sandbox::resolve_env(added, &|name| dir.tool_key(&added.id, name))?;
    if added.kind == "oci" {
        let pin = tools::install::load_pin(&tool_dir);
        let image = pin
            .and_then(|p| p.docker_digest)
            .or_else(|| {
                let p = added.package.clone();
                p.contains('@').then_some(p)
            })
            .unwrap_or_else(|| added.package.clone());
        let docker = docker_program();
        let empty = tool_dir.join(".gimbal-empty");
        if !empty.exists() {
            let _ = std::fs::write(&empty, "");
        }
        let argv = sandbox::docker_argv(
            Path::new(&docker),
            added,
            &image,
            &dir.world.dirs.home,
            &tool_dir,
        );
        let mut c = Command::new(&argv[0]);
        c.args(&argv[1..]).current_dir(&tool_dir);
        for (k, v) in &env {
            c.env(k, v);
        }
        return spawn_child(c, &added.id, &added.title);
    }
    let (program, args) = match added.kind.as_str() {
        "npm" => {
            let p = node_program();
            (p, added.args.clone())
        }
        "pypi" => {
            let p = if added.command.starts_with('/') {
                added.command.clone()
            } else {
                tool_dir.join(&added.command).display().to_string()
            };
            (p, added.args.clone())
        }
        _ => (added.command.clone(), added.args.clone()),
    };
    if program.is_empty() {
        return Err(format!("{} has no command to run.", added.title));
    }
    if added.kind != "pypi" && !Path::new(&program).exists() {
        return Err(format!("{} isn't there any more.", added.title));
    }
    if added.kind == "program" && !Path::new(&program).exists() {
        return Err(format!("{} isn't there any more.", added.title));
    }
    let unsandboxed = sandbox::unsandboxed(&dir.world.ai_tools, &tool_dir, added);
    if unsandboxed {
        let mut c = Command::new(&program);
        c.args(&args).current_dir(&tool_dir);
        for (k, v) in &env {
            c.env(k, v);
        }
        return spawn_child(c, &added.id, &added.title);
    }
    let resolv = dir
        .world
        .dirs
        .cache_home
        .join("gimbal-ai/sandbox")
        .join(format!("{}.resolv.conf", added.id));
    let paths = sandbox::real_paths(&tool_dir, &resolv)?;
    let spec = sandbox::SandboxSpec {
        tool_dir: tool_dir.clone(),
        real_home: dir.world.dirs.home.clone(),
        grants: added.grants.clone(),
        program: program.clone(),
        args,
        env,
        desktop_socket: desktop_socket(),
        bind_program: (added.kind == "program").then(|| PathBuf::from(&program)),
        runtime_dir: Some(dir.world.dirs.runtime.clone()),
    };
    let cmd = sandbox::sandbox_command(&paths, &spec);
    let mut c = Command::new(&cmd.argv[0]);
    c.args(&cmd.argv[1..]).env_clear();
    for (k, v) in &cmd.env {
        c.env(k, v);
    }
    spawn_child(c, &added.id, &added.title)
}

fn added_cache_key(dir: &Director, added: &Added) -> String {
    let dir = dir.world.dirs.added_tool(&added.id);
    let pin = tools::install::load_pin(&dir)
        .map(|p| p.pin)
        .unwrap_or_else(|| added.version.clone());
    format!(
        "{}\u{1f}added:{}:{}:{}:{}:{}:{}:{}:{}:{}",
        added.id,
        pin,
        added.kind,
        added.package,
        added.command,
        added.args.join("\u{1f}"),
        added.env.keys().cloned().collect::<Vec<_>>().join(","),
        added.env_keys.join(","),
        added.header_keys.join(","),
        added.url.clone().unwrap_or_default()
    )
}

fn added_eligible(dir: &Director, added: &Added) -> bool {
    if added.kind == "url" || added.grants.local_network {
        return false;
    }
    let tool_dir = dir.world.dirs.added_tool(&added.id);
    !sandbox::unsandboxed(&dir.world.ai_tools, &tool_dir, added)
}

fn blocked_message(dir: &Director, added: &Added, text: &str) -> bool {
    if !added_eligible(dir, added) || !sandbox::looks_blocked(text) {
        return false;
    }
    note_error(dir, &added.id, sandbox::BLOCKED_ROW.to_string());
    true
}

fn content_text(v: &Value) -> String {
    v.get("content")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|c| c.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn append_model_line(v: &mut Value, line: &str) {
    if let Some(content) = v.get_mut("content").and_then(Value::as_array_mut) {
        content.push(json!({"type":"text","text":line}));
    } else {
        v["content"] = json!([{"type":"text","text":line}]);
    }
}

fn http_headers_added(dir: &Director, added: &Added) -> Result<BTreeMap<String, String>, String> {
    http_headers_for(
        dir,
        &added.id,
        &added.title,
        &added.headers,
        &added.header_keys,
    )
}

fn slot_added(dir: &Director, added: &Added) -> Result<Arc<Mutex<Running>>, String> {
    let mut servers = dir
        .tool_servers
        .lock()
        .map_err(|_| "The tool servers are busy.".to_string())?;
    if let Some(s) = servers.get(&added.id) {
        return Ok(s.clone());
    }
    let started = start_added(dir, added);
    let running = match started {
        Ok(r) => Arc::new(Mutex::new(r)),
        Err(e) => {
            if blocked_message(dir, added, &e) {
                note_error(dir, &added.id, sandbox::BLOCKED_ROW.to_string());
            } else {
                note_error(dir, &added.id, e.clone());
            }
            return Err(e);
        }
    };
    servers.insert(added.id.clone(), running.clone());
    Ok(running)
}

/// The tools an added server offers, from the cache when the pin and
/// settings haven't changed.
pub fn tools_for_added(
    dir: &Director,
    added: &Added,
    timeout: Duration,
) -> Result<Vec<Value>, String> {
    let key = added_cache_key(dir, added);
    let mut cache = load_cache(dir);
    if let Some(tools) = cache.entries.get(&key) {
        return Ok(tools.clone());
    }
    let result = if let Some(url) = &added.url {
        http_headers_added(dir, added).and_then(|h| http_tools_with(url, &h, timeout))
    } else {
        let running = slot_added(dir, added)?;
        running
            .lock()
            .map_err(|_| "The tool server is busy.".to_string())?
            .list(timeout)
            .map_err(|e| e.words())
    };
    match result {
        Ok(tools) => {
            clear_error(dir, &added.id);
            cache.entries.insert(key, tools.clone());
            save_cache(dir, &cache);
            Ok(tools)
        }
        Err(e) => {
            if blocked_message(dir, added, &e) {
                note_error(dir, &added.id, sandbox::BLOCKED_ROW.to_string());
            } else {
                note_error(dir, &added.id, e.clone());
            }
            if let Some(old) = cache
                .entries
                .iter()
                .find(|(k, _)| k.starts_with(&format!("{}\u{1f}", added.id)))
                .map(|(_, v)| v.clone())
            {
                Ok(old)
            } else {
                Err(e)
            }
        }
    }
}

/// A forwarded call to an added server, with decision 5a's guess at a
/// blocked local connection.
pub fn call_added(
    dir: &Director,
    added: &Added,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> AddedAnswer {
    if let Some(url) = &added.url {
        let r = http_headers_added(dir, added)
            .and_then(|h| http_call_with(url, &h, tool, arguments, timeout));
        if let Err(e) = &r {
            note_error(dir, &added.id, e.clone());
        } else {
            clear_error(dir, &added.id);
        }
        return AddedAnswer {
            result: r,
            blocked_local: false,
        };
    }
    let running = match slot_added(dir, added) {
        Ok(r) => r,
        Err(e) => {
            let blocked = blocked_message(dir, added, &e);
            let result = Err(if blocked {
                format!("{e}\n\n{}", sandbox::blocked_model_line(&e))
            } else {
                e
            });
            return AddedAnswer {
                result,
                blocked_local: blocked,
            };
        }
    };
    let first = match running.lock() {
        Ok(mut r) => r.call(tool, arguments.clone(), timeout),
        Err(_) => {
            return AddedAnswer {
                result: Err("The tool server is busy.".to_string()),
                blocked_local: false,
            };
        }
    };
    let answer = match first {
        Err(CallError::Failed(e)) if e.contains("stopped") => {
            let last = running.lock().map(|r| r.last_error()).unwrap_or_default();
            stop(dir, &added.id);
            match slot_added(dir, added) {
                Err(err) => Err(CallError::Failed(err)),
                Ok(fresh) => {
                    let r = match fresh.lock() {
                        Ok(mut r) => r.call(tool, arguments, timeout),
                        Err(_) => Err(CallError::Failed("The tool server is busy.".into())),
                    };
                    if r.is_ok() {
                        clear_error(dir, &added.id);
                        r
                    } else if last.is_empty() {
                        Err(CallError::Failed(e))
                    } else {
                        Err(CallError::Failed(format!("{e} ({last})")))
                    }
                }
            }
        }
        other => other,
    };
    match answer {
        Err(CallError::Timeout) => {
            stop(dir, &added.id);
            let message = "The tool server didn't answer in time.".to_string();
            note_error(dir, &added.id, message.clone());
            AddedAnswer {
                result: Err(message),
                blocked_local: false,
            }
        }
        Err(e) => {
            let last = running.lock().map(|r| r.last_error()).unwrap_or_default();
            let message = e.words();
            let message = if last.is_empty() {
                message
            } else {
                format!("{message} ({last})")
            };
            let blocked = blocked_message(dir, added, &message);
            let result = Err(if blocked {
                format!("{message}\n\n{}", sandbox::blocked_model_line(&message))
            } else {
                message
            });
            if !blocked {
                note_error(dir, &added.id, result.clone().unwrap_err());
            }
            AddedAnswer {
                result,
                blocked_local: blocked,
            }
        }
        Ok(mut v) => {
            let is_error = v.get("isError").and_then(Value::as_bool).unwrap_or(false);
            let text = content_text(&v);
            if is_error && blocked_message(dir, added, &text) {
                let line = sandbox::blocked_model_line(&text);
                append_model_line(&mut v, &line);
                AddedAnswer {
                    result: Ok(v),
                    blocked_local: true,
                }
            } else {
                clear_error(dir, &added.id);
                AddedAnswer {
                    result: Ok(v),
                    blocked_local: false,
                }
            }
        }
    }
}

/// Starts an added server for Test, answers with its tool count, and stops
/// it again when it wasn't in use before.
pub fn test_added(dir: &Director, added: &Added, timeout: Duration) -> Result<usize, String> {
    if added.url.is_some() {
        let headers = http_headers_added(dir, added)?;
        return http_tools_with(added.url.as_deref().ok_or("no address")?, &headers, timeout)
            .map(|t| t.len());
    }
    let was_running = dir
        .tool_servers
        .lock()
        .map_err(|_| "The tool servers are busy.".to_string())?
        .contains_key(&added.id);
    let tools = tools_for_added(dir, added, timeout);
    if !was_running {
        stop(dir, &added.id);
    }
    tools.map(|t| t.len())
}

/// An added tool's running state and last failure, for the Tools section.
pub fn added_state(dir: &Director, added: &Added) -> (bool, Option<String>) {
    let running = if added.url.is_some() {
        true
    } else {
        dir.tool_servers
            .lock()
            .map(|s| s.contains_key(&added.id))
            .unwrap_or(false)
    };
    let tool_dir = dir.world.dirs.added_tool(&added.id);
    let error = if sandbox::pin_changed(&tool_dir, added) {
        Some(sandbox::PIN_CHANGED_ROW.to_string())
    } else {
        dir.tool_errors
            .lock()
            .ok()
            .and_then(|e| e.get(&added.id).cloned())
    };
    (running, error)
}

/// Clears a tool's cached list entries (after remove/update).
pub fn forget_tool_lists(dir: &Director, id: &str) {
    let mut cache = load_cache(dir);
    cache
        .entries
        .retain(|k, _| !k.starts_with(&format!("{id}\u{1f}")));
    save_cache(dir, &cache);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use std::os::unix::fs::PermissionsExt;

    fn script(root: &std::path::Path) -> std::path::PathBuf {
        let p = root.join("fake-mcp.py");
        std::fs::write(
            &p,
            r#"#!/usr/bin/env python3
import json, os, sys
open(os.environ["COUNT"], "a").write("start\n")
def send(o): print(json.dumps(o), flush=True)
for line in sys.stdin:
    m = json.loads(line); i = m.get("id"); method = m.get("method")
    if method == "server/discover":
        send({"jsonrpc":"2.0","id":i,"result":{"resultType":"complete","supportedVersions":["2026-07-28"],"capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1"}}})
    elif method == "tools/list":
        send({"jsonrpc":"2.0","id":i,"result":{"tools":[{"name":"echo","title":"Echo","description":"E.","inputSchema":{"type":"object"}}]}})
    elif method == "tools/call":
        if (m.get("params") or {}).get("name") == "die":
            sys.stderr.write("it died on purpose\n"); sys.stderr.flush(); sys.exit(1)
        send({"jsonrpc":"2.0","id":i,"result":{"content":[{"type":"text","text":"echoed"}],"isError":False}})
    elif i is not None:
        send({"jsonrpc":"2.0","id":i,"error":{"code":-32601,"message":"no"}})
"#,
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn director(
        root: &std::path::Path,
        cmd: &std::path::Path,
        count: &std::path::Path,
    ) -> Arc<Director> {
        let dirs = Dirs::under(root);
        std::fs::create_dir_all(dirs.config_home.join("gimbal-ai")).unwrap();
        std::fs::create_dir_all(dirs.config_home.join("gimbal")).unwrap();
        std::fs::write(dirs.agents(), r#"{"enabled":true}"#).unwrap();
        let mut tools = crate::tools::Tools::default();
        tools.shared.push(crate::tools::Shared {
            id: "fake".into(),
            title: "Fake".into(),
            from: "other".into(),
            command: cmd.display().to_string(),
            env: [("COUNT".to_string(), count.display().to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        });
        tools.save(&dirs.tools()).unwrap();
        let world = crate::director::World {
            run: Arc::new(crate::sys::System),
            http: Arc::new(crate::sys::System),
            dirs,
            apps_json: root.join("apps.json"),
            root: root.to_path_buf(),
            ai_tools: root.join("ai-tools.json"),
            secret_tool: None,
            endpoints: crate::director::Endpoints::default(),
            agent_bin_dir: None,
            hf_program: None,
        };
        Director::with(
            crate::director::Config::default(),
            world,
            Vec::new(),
            Box::new(|_, _| crate::Found::default()),
        )
    }

    fn starts(count: &std::path::Path) -> usize {
        std::fs::read_to_string(count)
            .map(|t| t.lines().count())
            .unwrap_or(0)
    }

    /// F5: a shared stdio server is started, listed, called, restarted once
    /// after dying, and stopped after idle; the tool list is kept until the
    /// command's file changes.
    #[test]
    fn a_shared_server_starts_lists_calls_and_restarts() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-client-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let cmd = script(&root);
        let count = root.join("starts");
        let d = director(&root, &cmd, &count);
        let shared = d.tools_config().shared_named("fake").cloned().unwrap();
        let tools = tools_for(&d, &shared, Duration::from_secs(5)).unwrap();
        assert_eq!(tools[0]["name"], "echo");
        assert_eq!(starts(&count), 1);
        // The list is cached: no second process.
        let again = tools_for(&d, &shared, Duration::from_secs(5)).unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(starts(&count), 1);
        let v = call(
            &d,
            &shared,
            "echo",
            serde_json::json!({}),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(v["content"][0]["text"], "echoed");
        // A tool list from a changed command is read again.
        let future = std::time::SystemTime::now() + Duration::from_secs(5);
        let f = std::fs::File::options().write(true).open(&cmd).unwrap();
        f.set_modified(future).unwrap();
        drop(f);
        let _ = tools_for(&d, &shared, Duration::from_secs(5)).unwrap();
        assert_eq!(starts(&count), 1, "the running server answered");
        // A server that dies is started again once, then says why.
        let err = call(
            &d,
            &shared,
            "die",
            serde_json::json!({}),
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(err.contains("stopped") || err.contains("died"), "{err}");
        assert!(err.contains("it died on purpose"), "{err}");
        assert!(starts(&count) >= 2, "{}", starts(&count));
        // Idle: a server nobody used is stopped.
        {
            let servers = d.tool_servers.lock().unwrap();
            for s in servers.values() {
                s.lock().unwrap().last_used -= Duration::from_secs(11 * 60);
            }
        }
        stop_idle(&d);
        assert!(d.tool_servers.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// F4: a slow call to one server doesn't hold up another's.
    #[test]
    fn one_slow_server_does_not_hold_up_another() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-client2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // One server: a tool that sleeps 5 s. Another: it answers at once.
        let slow = root.join("slow.py");
        std::fs::write(
            &slow,
            r#"#!/usr/bin/env python3
import json, sys, time
def send(o): print(json.dumps(o), flush=True)
for line in sys.stdin:
    m = json.loads(line); i = m.get("id")
    if m.get("method") == "server/discover":
        send({"jsonrpc":"2.0","id":i,"result":{"resultType":"complete","supportedVersions":["2026-07-28"],"capabilities":{"tools":{}},"serverInfo":{"name":"s","version":"1"}}})
    elif m.get("method") == "tools/call":
        time.sleep(5); send({"jsonrpc":"2.0","id":i,"result":{"content":[{"type":"text","text":"slow"}],"isError":False}})
    elif i is not None:
        send({"jsonrpc":"2.0","id":i,"result":{"tools":[]}})
"#,
        )
        .unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let quick = root.join("quick.py");
        std::fs::write(
            &quick,
            r#"#!/usr/bin/env python3
import json, sys
def send(o): print(json.dumps(o), flush=True)
for line in sys.stdin:
    m = json.loads(line); i = m.get("id")
    if m.get("method") == "server/discover":
        send({"jsonrpc":"2.0","id":i,"result":{"resultType":"complete","supportedVersions":["2026-07-28"],"capabilities":{"tools":{}},"serverInfo":{"name":"q","version":"1"}}})
    elif m.get("method") == "tools/call":
        send({"jsonrpc":"2.0","id":i,"result":{"content":[{"type":"text","text":"quick"}],"isError":False}})
    elif i is not None:
        send({"jsonrpc":"2.0","id":i,"result":{"tools":[]}})
"#,
        )
        .unwrap();
        std::fs::set_permissions(&quick, std::fs::Permissions::from_mode(0o755)).unwrap();
        let d = director(&root, &slow, &root.join("n1"));
        // Add the second server to tools.json.
        let dirs = d.world.dirs.clone();
        crate::tools::Tools::update(&dirs.tools(), |t| {
            t.shared.push(crate::tools::Shared {
                id: "quick".into(),
                title: "Quick".into(),
                from: "other".into(),
                command: quick.display().to_string(),
                ..Default::default()
            });
        })
        .unwrap();
        let cfg = d.tools_config();
        let s1 = cfg.shared_named("fake").unwrap().clone();
        let s2 = cfg.shared_named("quick").unwrap().clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let d1 = d.clone();
        let h = std::thread::spawn(move || {
            tx.send(
                call(
                    &d1,
                    &s1,
                    "slow",
                    serde_json::json!({}),
                    Duration::from_secs(10),
                )
                .is_ok(),
            )
            .unwrap();
        });
        // While the slow one runs, the quick one answers.
        let start = std::time::Instant::now();
        let q = call(
            &d,
            &s2,
            "quick",
            serde_json::json!({}),
            Duration::from_secs(5),
        );
        assert!(q.is_ok(), "{q:?}");
        assert!(
            rx.try_recv().is_err() && start.elapsed() < Duration::from_secs(4),
            "the quick server waited for the slow one"
        );
        assert!(rx.recv().unwrap());
        h.join().unwrap();
        stop_all(&d);
        let _ = std::fs::remove_dir_all(&root);
    }
}
