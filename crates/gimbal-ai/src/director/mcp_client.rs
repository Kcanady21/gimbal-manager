// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8's client side of MCP, for the tool servers the director shares
//! (AI-D18). A command server is a child process speaking newline-delimited
//! JSON-RPC on stdin/stdout; an address server is called over HTTP. Both the
//! stateless revision (2026-07-28) and the session revisions (2025-11-25,
//! 2025-06-18) are spoken. No key is ever on a command line: a shared
//! server's keyring values are given to it in its environment.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::net;
use super::{Director, Fail};
use crate::tools::{Ready, Shared};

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

fn http_headers(dir: &Director, shared: &Shared) -> Result<BTreeMap<String, String>, String> {
    let mut h = shared.headers.clone();
    h.insert(
        "Accept".into(),
        "application/json, text/event-stream".into(),
    );
    h.insert("Content-Type".into(), "application/json".into());
    for name in &shared.header_keys {
        let Some(key) = dir.tool_key(&shared.id, name) else {
            return Err(format!(
                "A key for {} is missing from the keyring: {name}.",
                shared.title
            ));
        };
        h.insert(name.clone(), key);
    }
    Ok(h)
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

fn http_tools(dir: &Director, shared: &Shared, timeout: Duration) -> Result<Vec<Value>, String> {
    let url = shared.url.as_deref().ok_or("no address")?;
    let headers = http_headers(dir, shared)?;
    let (era, session) = http_ready(url, &headers, timeout)?;
    let (v, _) = http_rpc(
        url,
        &headers,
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

fn http_call(
    dir: &Director,
    shared: &Shared,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let url = shared.url.as_deref().ok_or("no address")?;
    let headers = http_headers(dir, shared)?;
    let (era, session) = http_ready(url, &headers, timeout)?;
    let (v, _) = http_rpc(
        url,
        &headers,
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
