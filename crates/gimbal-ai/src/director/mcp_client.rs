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
        let mut servers = dir
            .tool_servers
            .lock()
            .map_err(|_| "The tool servers are busy.".to_string())?;
        if !servers.contains_key(&shared.id) {
            let running = start(dir, shared)?;
            servers.insert(shared.id.clone(), running);
        }
        let running = servers.get_mut(&shared.id).unwrap();
        running.list(timeout).map_err(|e| e.words())
    };
    match result {
        Ok(tools) => {
            cache.entries.insert(key, tools.clone());
            save_cache(dir, &cache);
            Ok(tools)
        }
        Err(e) => {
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
pub fn call(
    dir: &Director,
    shared: &Shared,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<Value, String> {
    if shared.url.is_some() {
        return http_call(dir, shared, tool, arguments, timeout);
    }
    let mut servers = dir
        .tool_servers
        .lock()
        .map_err(|_| "The tool servers are busy.".to_string())?;
    if !servers.contains_key(&shared.id) {
        let running = start(dir, shared)?;
        servers.insert(shared.id.clone(), running);
    }
    let first = servers
        .get_mut(&shared.id)
        .unwrap()
        .call(tool, arguments.clone(), timeout);
    let answer = match first {
        // A server that died is started again once, then the call fails
        // with its last error lines.
        Err(CallError::Failed(e)) if e.contains("stopped") => {
            servers.remove(&shared.id);
            let mut fresh = start(dir, shared)?;
            let r = fresh.call(tool, arguments, timeout);
            servers.insert(shared.id.clone(), fresh);
            r
        }
        other => other,
    };
    match answer {
        Err(CallError::Timeout) => {
            // A timed-out exchange must not leave half a conversation: start
            // this server again next time.
            servers.remove(&shared.id);
            Err("The tool server didn't answer in time.".into())
        }
        Err(e) => {
            let last = servers
                .get(&shared.id)
                .map(|r| r.last_error())
                .unwrap_or_default();
            let message = e.words();
            Err(if last.is_empty() {
                message
            } else {
                format!("{message} ({last})")
            })
        }
        Ok(v) => Ok(v),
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
    let tools = tools_for(dir, shared, timeout)?;
    if !was_running {
        stop(dir, &shared.id);
    }
    Ok(tools.len())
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

/// Stops servers nobody used for 10 minutes.
pub fn stop_idle(dir: &Director) {
    if let Ok(mut servers) = dir.tool_servers.lock() {
        let idle: Vec<String> = servers
            .iter()
            .filter(|(_, s)| s.last_used.elapsed() >= Duration::from_secs(10 * 60))
            .map(|(id, _)| id.clone())
            .collect();
        for id in idle {
            servers.remove(&id);
        }
    }
}

/// `tools` for Test and the Tools section: a server's state and any error.
pub fn state(dir: &Director, shared: &Shared) -> (bool, Option<String>) {
    // The page shows a server's state without starting it: the cache has its
    // tool count, and Test does the real start and list.
    let running = dir
        .tool_servers
        .lock()
        .map(|s| s.contains_key(&shared.id))
        .unwrap_or(false);
    (running, None)
}

/// Something ready with the given key is set up; used by the Tools section.
pub fn keyed(ready: &Ready) -> bool {
    ready.key
}

/// A failure as a socket error (the director's socket methods use it).
pub fn fail(message: String) -> Fail {
    Fail::new(500, "tool", message)
}
