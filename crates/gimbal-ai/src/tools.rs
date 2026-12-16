// SPDX-License-Identifier: GPL-3.0-or-later
//! The tools address's shared data (AI8, AI-D16 to AI-D22).
//!
//! `~/.config/gimbal-ai/tools.json` says which tools are set up, which tool
//! backs `web_search` and `read_page`, which servers the person shares, and
//! each app's switches. It holds no key: keys live in the desktop keyring
//! (`service=gimbal-ai-tool`). This module has no GTK and no glib, so the
//! director, Gimbal Manager and the tests use the same shapes.
//!
//! It also reads other apps' tool-server settings (Found on this computer)
//! without ever writing them, and the address guard that keeps `read_page`
//! and the browser away from this computer and the home network.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 2;

pub mod install;
pub mod paste;
pub mod plan;
pub mod registry;
pub mod sandbox;
pub const SEARXNG_PORT: u16 = 13301;
/// AI8c: Firecrawl on this computer has its own entry in `ready`, apart
/// from online Firecrawl's `firecrawl` (which only ever has a key).
pub const FIRECRAWL_LOCAL: &str = "firecrawl-local";
pub const CAMOFOX_PORT: u16 = 13302;
pub const SEARCH_ORDER: [&str; 5] = ["searxng", "tavily", "brave", "exa", "firecrawl"];
pub const READ_ORDER: [&str; 5] = ["firecrawl-local", "camofox", "firecrawl", "tavily", "exa"];
pub const APPS: [&str; 4] = ["opencode", "claude-code", "hermes", "other"];

/// One ready-made tool's state in `tools.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ready {
    /// A local tool is installed and switched on; an online one is set up.
    #[serde(default)]
    pub on: bool,
    /// A keyring entry exists (the value is never in this file).
    #[serde(default)]
    pub key: bool,
    /// `firecrawl-local`'s address (AI8c): `unix:<socket>` for Gimbal's own
    /// stack, or the `http(s)://` address of the person's own Firecrawl.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// A tool server the person shared from another app (or, in AI8b, added).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub from: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Plain environment values (paths, numbers); secret values are named in
    /// `env_keys` and kept in the keyring.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_keys: Vec<String>,
    /// An HTTP tool server's address, instead of a command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Plain HTTP headers; secret values are in `header_keys`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Header names whose values live in the keyring.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_keys: Vec<String>,
}

/// A folder a sandboxed tool may see (AI8b decision 5).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantedFolder {
    pub path: String,
    #[serde(default)]
    pub write: bool,
}

/// What a sandboxed tool may use besides its own folder and the internet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grants {
    #[serde(default)]
    pub folders: Vec<GrantedFolder>,
    #[serde(default)]
    pub desktop: bool,
    #[serde(default)]
    pub local_network: bool,
}

/// A tool added from the MCP Registry or pasted in (AI8b, tools.json schema
/// 2). `pin` is the director's own copy of the installed pin, outside the
/// sandbox; the tool's folder also holds `pin.json`, which the sandbox binds
/// read-only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Added {
    pub id: String,
    pub title: String,
    /// `registry` or `pasted`.
    pub source: String,
    #[serde(default)]
    pub registry_name: String,
    pub version: String,
    /// The exact installed pin, set by the director after install, update
    /// and change, and compared against `/etc/gimbal/ai-tools.json`.
    #[serde(default)]
    pub pin: String,
    /// `npm`, `pypi`, `oci`, `program` or `url`.
    pub kind: String,
    #[serde(default)]
    pub package: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_keys: Vec<String>,
    #[serde(default)]
    pub grants: Grants,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppTools {
    /// Tool names switched off for this app; everything else is on.
    #[serde(default)]
    pub off: Vec<String>,
    /// AI8d: for Gimbal's assistant (`gimbal`), the shared and added tools
    /// switched on. They start off for it: a stranger's tool talking to the
    /// assistant is the person's choice.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<String>,
}

/// AI8d: Gimbal's assistant's name on the tools address (`/mcp/gimbal`).
pub const ASSISTANT_APP: &str = "gimbal";

/// The director's own tools (all of them use the web): `web_search`,
/// `read_page` and the browser's.
pub fn is_own_tool(name: &str) -> bool {
    name == "web_search" || name == "read_page" || name.starts_with("browser_")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tools {
    #[serde(default = "schema")]
    pub schema: u32,
    #[serde(default)]
    pub ready: BTreeMap<String, Ready>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_search: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_read: Option<String>,
    #[serde(default)]
    pub shared: Vec<Shared>,
    #[serde(default)]
    pub added: Vec<Added>,
    #[serde(default)]
    pub apps: BTreeMap<String, AppTools>,
}

fn schema() -> u32 {
    SCHEMA
}

impl Default for Tools {
    fn default() -> Self {
        Tools {
            schema: SCHEMA,
            ready: BTreeMap::new(),
            default_search: None,
            default_read: None,
            shared: Vec::new(),
            added: Vec::new(),
            apps: BTreeMap::new(),
        }
    }
}

fn lock_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".lock");
    PathBuf::from(s)
}

impl Tools {
    pub fn load(path: &Path) -> Tools {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Tools>(&t).ok())
            .filter(|t| t.schema <= SCHEMA)
            .map(|mut t| {
                // A schema-1 file loads as schema 2 with added: [].
                t.schema = SCHEMA;
                t.move_firecrawl_address();
                t
            })
            .unwrap_or_default()
    }

    /// A schema-2 file saved by 9a9fb3a has no `pin` on its added entries:
    /// take it once from each tool's own `pin.json`. Returns whether
    /// anything changed.
    pub fn adopt_missing_pins(&mut self, added_tools_root: &Path) -> bool {
        let mut changed = false;
        for a in &mut self.added {
            if a.pin.is_empty() {
                let text =
                    std::fs::read_to_string(added_tools_root.join(&a.id).join("pin.json")).ok();
                let pin = text
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                    .and_then(|v| v.get("pin")?.as_str().map(str::to_string));
                if let Some(pin) = pin.filter(|p| !p.is_empty()) {
                    a.pin = pin;
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut t = self.clone();
        t.schema = SCHEMA;
        let text = serde_json::to_string_pretty(&t).map_err(std::io::Error::other)?;
        crate::dirs::write_whole(path, &(text + "\n"))
    }

    /// Reads, changes and writes under `tools.json.lock`, like settings.json.
    pub fn update<R>(
        path: &Path,
        change: impl FnOnce(&mut Tools) -> R,
    ) -> std::io::Result<(Tools, R)> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_path(path))?;
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive)?;
        let mut t = Tools::load(path);
        let r = change(&mut t);
        let saved = t.save(path);
        let _ = rustix::fs::flock(&lock, rustix::fs::FlockOperation::Unlock);
        saved.map(|()| (t, r))
    }

    /// AI8c: a self-hosted address kept on online Firecrawl's entry (0.56.0
    /// to 0.59.0 read it there; nothing wrote it) moves to `firecrawl-local`,
    /// so online Firecrawl's key can never go to it.
    fn move_firecrawl_address(&mut self) {
        let Some(old) = self.ready.get_mut("firecrawl") else {
            return;
        };
        let Some(url) = old.url.take() else {
            return;
        };
        let on = std::mem::take(&mut old.on);
        let local = self.ready.entry(FIRECRAWL_LOCAL.to_string()).or_default();
        if local.url.is_none() {
            local.url = Some(url);
            local.on = on;
        }
    }

    /// Whether Firecrawl on this computer (or the person's own) can read
    /// pages: switched on with an address.
    pub fn firecrawl_local_ready(&self) -> bool {
        self.ready
            .get(FIRECRAWL_LOCAL)
            .is_some_and(|r| r.on && r.url.is_some())
    }

    pub fn ready(&self, id: &str) -> Ready {
        self.ready.get(id).cloned().unwrap_or_default()
    }

    /// Whether a tool is switched on for `app`.
    pub fn on_for(&self, app: &str, tool: &str) -> bool {
        if app == ASSISTANT_APP && !is_own_tool(tool) {
            return self
                .apps
                .get(app)
                .is_some_and(|a| a.on.iter().any(|t| t == tool));
        }
        !self
            .apps
            .get(app)
            .is_some_and(|a| a.off.iter().any(|t| t == tool))
    }

    /// Switches `tool` on or off for `app` (Choose tools…, and the
    /// assistant's Tools list).
    pub fn set_tool(&mut self, app: &str, tool: &str, on: bool) {
        let a = self.apps.entry(app.to_string()).or_default();
        if app == ASSISTANT_APP && !is_own_tool(tool) {
            a.on.retain(|n| n != tool);
            if on {
                a.on.push(tool.to_string());
            }
            return;
        }
        a.off.retain(|n| n != tool);
        if !on {
            a.off.push(tool.to_string());
        }
    }

    /// The search tool that backs `web_search`: the person's pick when it can
    /// search, else SearXNG, then the keyed tools in order.
    pub fn search_backend(&self) -> Option<String> {
        let can = |id: &str| match id {
            "searxng" => self.ready(id).on,
            _ => self.ready(id).key,
        };
        if let Some(d) = &self.default_search
            && SEARCH_ORDER.contains(&d.as_str())
            && can(d)
        {
            return Some(d.clone());
        }
        SEARCH_ORDER
            .iter()
            .find(|id| can(id))
            .map(|s| s.to_string())
    }

    /// The page reader that backs `read_page`: local first (AI8c's
    /// Firecrawl on this computer or the person's own, then Camofox), then
    /// online Firecrawl, Tavily, Exa.
    pub fn read_backend(&self) -> Option<String> {
        let can = |id: &str| match id {
            FIRECRAWL_LOCAL => self.firecrawl_local_ready(),
            "camofox" => self.ready("camofox").on,
            _ => self.ready(id).key,
        };
        if let Some(d) = &self.default_read
            && READ_ORDER.contains(&d.as_str())
            && can(d)
        {
            return Some(d.clone());
        }
        READ_ORDER.iter().find(|id| can(id)).map(|s| s.to_string())
    }

    pub fn shared_named(&self, id: &str) -> Option<&Shared> {
        self.shared.iter().find(|s| s.id == id)
    }

    pub fn added_named(&self, id: &str) -> Option<&Added> {
        self.added.iter().find(|s| s.id == id)
    }

    /// A new id that no shared or added server uses: `time`, `time_2`, …
    pub fn unique_id(&self, base: &str) -> String {
        let clean = clean_id(base);
        let used = |id: &str| {
            self.added.iter().any(|a| a.id == id) || self.shared.iter().any(|s| s.id == id)
        };
        if !used(&clean) {
            return clean;
        }
        for n in 2..1000 {
            let c = format!("{clean}_{n}");
            if !used(&c) {
                return c;
            }
        }
        format!("{clean}_{}", std::process::id())
    }

    /// Whether an added tool is allowed outside the sandbox: its id and its
    /// current pin must both be in the root-owned `/etc/gimbal/ai-tools.json`.
    pub fn unsandboxed_listed(&self, id: &str, pin: &str, ai_tools: &Path) -> bool {
        let Ok(text) = std::fs::read_to_string(ai_tools) else {
            return false;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            return false;
        };
        v.get("unsandboxed")
            .and_then(|u| u.as_array())
            .is_some_and(|a| {
                a.iter().any(|e| {
                    e.get("id").and_then(|x| x.as_str()) == Some(id)
                        && e.get("pin").and_then(|x| x.as_str()) == Some(pin)
                })
            })
    }
}

/// A keyring entry's attributes, or its name for errors (never its value).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyName {
    pub tool: String,
    pub name: String,
}

pub fn key_name(tool: &str, name: &str) -> KeyName {
    KeyName {
        tool: tool.to_string(),
        name: name.to_string(),
    }
}

fn secret_tool(args: &[&str], stdin: Option<&str>) -> std::io::Result<std::process::Output> {
    let mut c = Command::new("secret-tool");
    c.args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn()?;
    if let Some(text) = stdin {
        child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("no stdin"))?
            .write_all(text.as_bytes())?;
    }
    child.wait_with_output()
}

/// Reads a tool key from the desktop keyring. Returns None when there is no
/// entry, or when the keyring isn't available.
pub fn key_lookup(tool: &str, name: &str) -> Option<String> {
    let out = secret_tool(
        &[
            "lookup",
            "service",
            "gimbal-ai-tool",
            "tool",
            tool,
            "name",
            name,
        ],
        None,
    )
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let key = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    (!key.is_empty()).then_some(key)
}

pub fn key_store(tool: &str, name: &str, label: &str, key: &str) -> Result<(), String> {
    let out = secret_tool(
        &[
            "store",
            "--label",
            label,
            "service",
            "gimbal-ai-tool",
            "tool",
            tool,
            "name",
            name,
        ],
        Some(key),
    )
    .map_err(|e| format!("Couldn't start the keyring: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err("Couldn't save the key in the keyring.".to_string())
    }
}

pub fn key_clear(tool: &str, name: &str) -> Result<(), String> {
    let out = secret_tool(
        &[
            "clear",
            "service",
            "gimbal-ai-tool",
            "tool",
            tool,
            "name",
            name,
        ],
        None,
    )
    .map_err(|e| format!("Couldn't start the keyring: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err("Couldn't remove the key from the keyring.".to_string())
    }
}

/// Tool names from a shared server are `<server>_<tool>`: ASCII letters,
/// digits and `_`, at most 64 characters (the shape the apps in use accept).
pub fn tool_name(server: &str, tool: &str) -> String {
    let mut s: String = format!("{server}_{tool}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    s.truncate(64);
    while s.ends_with('_') {
        s.pop();
    }
    if s.is_empty() { "tool".to_string() } else { s }
}

// --------------------------------------------------------------------- found

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundServer {
    pub app: String,
    pub id: String,
    pub title: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub env_keys: Vec<String>,
    pub url: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub header_keys: Vec<String>,
    /// The values that go to the keyring when the person shares this server.
    /// They stay inside the process: `tools.found` over the socket sends them
    /// only to Gimbal Manager, never to an agent.
    pub secret_env: BTreeMap<String, String>,
    pub secret_headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub servers: Vec<FoundServer>,
    /// Plain sentences for a file that couldn't be read (never its contents).
    pub errors: Vec<String>,
}

fn plain_value(v: &str) -> bool {
    let v = v.trim();
    v.parse::<f64>().is_ok()
        || v.starts_with('/')
        || v.starts_with("./")
        || v.starts_with("../")
        || v.starts_with('~')
}

fn split_env(values: &BTreeMap<String, String>) -> (BTreeMap<String, String>, Vec<String>) {
    let mut plain = BTreeMap::new();
    let mut keys = Vec::new();
    for (k, v) in values {
        if plain_value(v) {
            plain.insert(k.clone(), v.clone());
        } else {
            keys.push(k.clone());
        }
    }
    keys.sort();
    (plain, keys)
}

fn with_secrets(
    mut s: FoundServer,
    env: &BTreeMap<String, String>,
    headers: &BTreeMap<String, String>,
) -> FoundServer {
    s.secret_env = env
        .iter()
        .filter(|(k, _)| s.env_keys.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    s.secret_headers = headers
        .iter()
        .filter(|(k, _)| s.header_keys.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    s
}

/// Cleans a tool id: ASCII letters, digits and `_` (like AI8's tool names), at most 40 chars,
/// starting with a letter or digit. Empty becomes `tool`.
pub fn clean_id(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out.truncate(40);
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "tool".to_string()
    } else {
        out
    }
}

fn title_from(id: &str) -> String {
    let mut out = String::new();
    for (n, part) in id.split(['-', '_']).filter(|p| !p.is_empty()).enumerate() {
        if n > 0 {
            out.push(' ');
        }
        let mut cs = part.chars();
        if let Some(f) = cs.next() {
            out.extend(f.to_uppercase());
            out.push_str(cs.as_str());
        }
    }
    if out.is_empty() { id.to_string() } else { out }
}

/// Reads Claude Code's user-level `mcpServers`, OpenCode's `mcp` and Hermes's
/// `mcp_servers`. A server that points back at the director is skipped.
pub fn found(dirs: &crate::dirs::Dirs) -> Found {
    let mut out = Found::default();
    let mut one = |app: &str, id: String, title: String, server: serde_json::Value| {
        if let Some(s) = server_from_json(app, id, title, &server) {
            out.servers.push(s);
        }
    };
    let claude = dirs.home.join(".claude.json");
    if claude.exists() {
        match read_json(&claude)
            .ok()
            .and_then(|v| v.get("mcpServers")?.as_object().cloned())
        {
            Some(servers) => {
                for (id, v) in servers {
                    one("claude-code", id.clone(), title_from(&id), v);
                }
            }
            None => out
                .errors
                .push("Couldn't read Claude Code's settings.".into()),
        }
    }
    for name in ["opencode.json", "opencode.jsonc"] {
        let p = dirs.config_home.join("opencode").join(name);
        if !p.exists() {
            continue;
        }
        match read_jsonc(&p)
            .ok()
            .and_then(|v| v.get("mcp")?.as_object().cloned())
        {
            Some(servers) => {
                for (id, v) in servers {
                    if v.get("enabled").and_then(|e| e.as_bool()) == Some(false) {
                        continue;
                    }
                    one("opencode", id.clone(), title_from(&id), v);
                }
            }
            None => out.errors.push("Couldn't read OpenCode's settings.".into()),
        }
        break;
    }
    let hermes = dirs.home.join(".hermes/config.yaml");
    if hermes.exists() {
        match read_yaml_mcp(&hermes) {
            Ok(servers) => {
                for (id, v) in servers {
                    one("hermes", id.clone(), title_from(&id), v);
                }
            }
            Err(_) => out.errors.push("Couldn't read Hermes's settings.".into()),
        }
    }
    out.servers.retain(|s| !points_at_director(s));
    out
}

fn read_json(path: &Path) -> Result<serde_json::Value, String> {
    let text = std::fs::read_to_string(path).map_err(|_| "couldn't read it".to_string())?;
    serde_json::from_str(&text).map_err(|_| "couldn't read it".to_string())
}

/// JSONC: comments and trailing commas, nothing else. Strings are respected.
pub fn read_jsonc(path: &Path) -> Result<serde_json::Value, String> {
    let text = std::fs::read_to_string(path).map_err(|_| "couldn't read it".to_string())?;
    serde_json::from_str(&strip_jsonc(&text)).map_err(|_| "couldn't read it".to_string())
}

pub fn strip_jsonc(text: &str) -> String {
    let b: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    while i < b.len() {
        let c = b[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
                i += 1;
            }
            '/' if i + 1 < b.len() && b[i + 1] == '/' => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            }
            '/' if i + 1 < b.len() && b[i + 1] == '*' => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(b.len());
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    // Trailing commas before } or ].
    let b: Vec<char> = out.chars().collect();
    let mut clean = String::with_capacity(out.len());
    let mut in_string = false;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if in_string {
            clean.push(c);
            if c == '\\' && i + 1 < b.len() {
                clean.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_string = true;
            clean.push(c);
            i += 1;
        } else if c == ',' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_whitespace() {
                j += 1;
            }
            if j < b.len() && (b[j] == '}' || b[j] == ']') {
                i += 1;
            } else {
                clean.push(c);
                i += 1;
            }
        } else {
            clean.push(c);
            i += 1;
        }
    }
    clean
}

fn server_from_json(
    app: &str,
    id: String,
    title: String,
    v: &serde_json::Value,
) -> Option<FoundServer> {
    if app == "opencode" {
        match v.get("type").and_then(|t| t.as_str()) {
            Some("remote") => {
                let url = v.get("url")?.as_str()?.to_string();
                let mut headers = BTreeMap::new();
                if let Some(h) = v.get("headers").and_then(|h| h.as_object()) {
                    for (k, val) in h {
                        if let Some(val) = val.as_str() {
                            headers.insert(k.clone(), val.to_string());
                        }
                    }
                }
                let (plain, header_keys) = split_env(&headers);
                let server = FoundServer {
                    app: app.into(),
                    id,
                    title,
                    url: Some(url),
                    headers: plain,
                    header_keys,
                    ..Default::default()
                };
                return Some(with_secrets(server, &BTreeMap::new(), &headers));
            }
            _ => {
                let mut command: Vec<String> = v
                    .get("command")?
                    .as_array()?
                    .iter()
                    .filter_map(|c| c.as_str().map(str::to_string))
                    .collect();
                if command.is_empty() {
                    return None;
                }
                let first = command.remove(0);
                let mut env = BTreeMap::new();
                if let Some(e) = v.get("environment").and_then(|e| e.as_object()) {
                    for (k, val) in e {
                        if let Some(val) = val.as_str() {
                            env.insert(k.clone(), val.to_string());
                        }
                    }
                }
                let (plain, env_keys) = split_env(&env);
                let server = FoundServer {
                    app: app.into(),
                    id,
                    title,
                    command: first,
                    args: command,
                    env: plain,
                    env_keys,
                    ..Default::default()
                };
                return Some(with_secrets(server, &env, &BTreeMap::new()));
            }
        }
    }
    // Claude Code and Hermes: command/args/env, or type:http with url/headers.
    if let Some(url) = v.get("url").and_then(|u| u.as_str()) {
        let mut headers = BTreeMap::new();
        if let Some(h) = v.get("headers").and_then(|h| h.as_object()) {
            for (k, val) in h {
                if let Some(val) = val.as_str() {
                    headers.insert(k.clone(), val.to_string());
                }
            }
        }
        let (plain, header_keys) = split_env(&headers);
        let server = FoundServer {
            app: app.into(),
            id,
            title,
            url: Some(url.to_string()),
            headers: plain,
            header_keys,
            ..Default::default()
        };
        return Some(with_secrets(server, &BTreeMap::new(), &headers));
    }
    let command = v.get("command")?.as_str()?.to_string();
    let args = v
        .get("args")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut env = BTreeMap::new();
    if let Some(e) = v.get("env").and_then(|e| e.as_object()) {
        for (k, val) in e {
            if let Some(val) = val.as_str() {
                env.insert(k.clone(), val.to_string());
            }
        }
    }
    let (plain, env_keys) = split_env(&env);
    let server = FoundServer {
        app: app.into(),
        id,
        title,
        command,
        args,
        env: plain,
        env_keys,
        ..Default::default()
    };
    Some(with_secrets(server, &env, &BTreeMap::new()))
}

fn points_at_director(s: &FoundServer) -> bool {
    if let Some(url) = &s.url
        && let Ok((host, port, path)) = parse_http_url(url)
        && (host == "127.0.0.1" || host == "localhost")
        && port == crate::protocol::PORT
        && path.starts_with("/mcp")
    {
        return true;
    }
    s.command.ends_with("/gimbal-ai") || s.command == "gimbal-ai"
}

/// A small YAML reader for Hermes's `mcp_servers` only: nested maps, lists of
/// scalars, inline `[a, b]` / `{K: v}`, and quoted scalars. It is not a
/// general YAML parser (AI8 T3: no YAML crate was in Cargo.lock).
pub fn read_yaml_mcp(path: &Path) -> Result<Vec<(String, serde_json::Value)>, String> {
    let text = std::fs::read_to_string(path).map_err(|_| "couldn't read it".to_string())?;
    let mut in_servers = false;
    let mut base_indent = 0usize;
    let mut lines: Vec<(usize, String)> = Vec::new();
    for raw in text.lines() {
        if raw.trim().is_empty() || raw.trim_start().starts_with('#') {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        let line = raw.trim_end().to_string();
        if !in_servers {
            if line.trim() == "mcp_servers:" {
                in_servers = true;
                base_indent = indent;
            }
            continue;
        }
        if indent <= base_indent {
            break;
        }
        lines.push((indent, line));
    }
    if !in_servers {
        return Ok(Vec::new());
    }
    // Top-level entries are the ids at the smallest indentation.
    let Some(top) = lines.iter().map(|(i, _)| *i).min() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let (indent, line) = &lines[i];
        if *indent != top {
            i += 1;
            continue;
        }
        let t = line.trim();
        let Some(id) = t.strip_suffix(':').map(|s| unquote(s.trim())) else {
            i += 1;
            continue;
        };
        let start = i + 1;
        let mut end = start;
        while end < lines.len() && lines[end].0 > top {
            end += 1;
        }
        let body = parse_yaml_map(&lines[start..end], top)?;
        out.push((id, body));
        i = end;
    }
    Ok(out)
}

fn parse_yaml_map(lines: &[(usize, String)], parent: usize) -> Result<serde_json::Value, String> {
    let Some(indent) = lines.iter().map(|(i, _)| *i).min() else {
        return Ok(serde_json::json!({}));
    };
    let mut map = serde_json::Map::new();
    let mut i = 0;
    while i < lines.len() {
        let (ind, line) = &lines[i];
        if *ind != indent {
            i += 1;
            continue;
        }
        let t = line.trim();
        let Some((k, rest)) = t.split_once(':') else {
            i += 1;
            continue;
        };
        let key = unquote(k.trim());
        let rest = rest.trim();
        let start = i + 1;
        let mut end = start;
        while end < lines.len() && lines[end].0 > indent {
            end += 1;
        }
        let value = if !rest.is_empty() {
            parse_yaml_scalar(rest)
        } else if start < end && lines[start].0 > indent {
            // A list when the child lines start with "-", else a map.
            if lines[start].1.trim_start().starts_with('-') {
                let mut a = Vec::new();
                for (_, l) in &lines[start..end] {
                    if l.trim_start().starts_with('-') {
                        a.push(parse_yaml_scalar(l.trim_start()[1..].trim()));
                    }
                }
                serde_json::Value::Array(a)
            } else {
                parse_yaml_map(&lines[start..end], indent)?
            }
        } else {
            serde_json::Value::Null
        };
        map.insert(key, value);
        i = end;
    }
    let _ = parent;
    Ok(serde_json::Value::Object(map))
}

fn parse_yaml_scalar(s: &str) -> serde_json::Value {
    let s = s.trim();
    if s == "null" || s == "~" {
        return serde_json::Value::Null;
    }
    if s == "true" || s == "false" {
        return serde_json::Value::Bool(s == "true");
    }
    if let Some(inner) = s.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
        return serde_json::Value::Array(
            split_flow(inner)
                .into_iter()
                .map(|x| parse_yaml_scalar(&x))
                .collect(),
        );
    }
    if let Some(inner) = s.strip_prefix('{').and_then(|x| x.strip_suffix('}')) {
        let mut m = serde_json::Map::new();
        for part in split_flow(inner) {
            if let Some((k, v)) = part.split_once(':') {
                m.insert(unquote(k.trim()), parse_yaml_scalar(v.trim()));
            }
        }
        return serde_json::Value::Object(m);
    }
    serde_json::Value::String(unquote(s))
}

fn split_flow(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    for c in s.chars() {
        match quote {
            Some(q) => {
                cur.push(c);
                if c == q {
                    quote = None;
                }
            }
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                cur.push(c);
            }
            None if c == ',' => out.push(std::mem::take(&mut cur)),
            None => cur.push(c),
        }
    }
    if !cur.trim().is_empty() || !out.is_empty() {
        out.push(cur);
    }
    out
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

/// `http://host[:port]/path`, read the way a browser reads it before the
/// check (F2): tab, CR and LF are dropped; `\` ends the host for http and
/// https, as `/` does; a `@` (a user name or password) is refused; an
/// all-digit or `0x` host is the IPv4 address it stands for; a trailing dot
/// is dropped. The host comes back canonical, and [`clean_url`] rebuilds the
/// address from these parts, so Camofox is given exactly what was checked.
pub fn parse_http_url(url: &str) -> Result<(String, u16, String), String> {
    let cleaned: String = url
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .map(|c| if c == '\\' { '/' } else { c })
        .collect();
    let (scheme, rest) = cleaned.split_once("://").ok_or("not an http address")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("only http and https".into());
    }
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.contains('@') {
        return Err("a user name or password".into());
    }
    let (host, port) = if let Some(a) = authority.strip_prefix('[') {
        let (h, tail) = a.split_once(']').ok_or("bad IPv6 address")?;
        let port = match tail.strip_prefix(':') {
            Some(p) if !p.is_empty() => p.parse().map_err(|_| "bad port")?,
            Some(_) => return Err("bad port".into()),
            None if tail.is_empty() => {
                if scheme == "https" {
                    443
                } else {
                    80
                }
            }
            None => return Err("bad IPv6 address".into()),
        };
        (h.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !h.is_empty() => {
                if p.is_empty() {
                    return Err("bad port".into());
                }
                (h.to_string(), p.parse().map_err(|_| "bad port")?)
            }
            _ => (
                authority.to_string(),
                if scheme == "https" { 443 } else { 80 },
            ),
        }
    };
    let host = clean_host(&host)?;
    Ok((host, port, path.to_string()))
}

/// The checked parts as one address: `scheme://host[:port]/path`.
pub fn clean_url(url: &str) -> Result<String, String> {
    let (host, port, path) = parse_http_url(url)?;
    let scheme = if url.to_ascii_lowercase().starts_with("https") {
        "https"
    } else {
        "http"
    };
    let default = if scheme == "https" { 443 } else { 80 };
    let authority = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    Ok(if port == default {
        format!("{scheme}://{authority}{path}")
    } else {
        format!("{scheme}://{authority}:{port}{path}")
    })
}

fn clean_host(host: &str) -> Result<String, String> {
    if host.is_empty() {
        return Err("no host".into());
    }
    // A percent sign, space or control character isn't a host a browser
    // would keep as text.
    if host
        .chars()
        .any(|c| c == '%' || c.is_whitespace() || c.is_control())
    {
        return Err("bad host".into());
    }
    if let Some(v6) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return v6
            .parse::<Ipv6Addr>()
            .map(|a| a.to_string())
            .map_err(|_| "bad IPv6 address".into());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(ip.to_string());
    }
    // 2130706433 and 0x7f000001 are 127.0.0.1 to a browser.
    if let Ok(n) = host.parse::<u32>() {
        return Ok(Ipv4Addr::from(n).to_string());
    }
    if let Some(hex) = host.strip_prefix("0x").or_else(|| host.strip_prefix("0X"))
        && let Ok(n) = u32::from_str_radix(hex, 16)
    {
        return Ok(Ipv4Addr::from(n).to_string());
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err("no host".into());
    }
    Ok(host)
}

fn blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let n = u32::from(a);
            let in_range = |base: [u8; 4], bits: u32| {
                let mask = if bits == 0 {
                    0
                } else {
                    u32::MAX << (32 - bits)
                };
                n & mask == u32::from(Ipv4Addr::from(base)) & mask
            };
            in_range([0, 0, 0, 0], 8)
                || in_range([10, 0, 0, 0], 8)
                || in_range([100, 64, 0, 0], 10)
                || in_range([127, 0, 0, 0], 8)
                || in_range([169, 254, 0, 0], 16)
                || in_range([172, 16, 0, 0], 12)
                || in_range([192, 0, 0, 0], 24)
                || in_range([192, 0, 2, 0], 24)
                || in_range([192, 88, 99, 0], 24)
                || in_range([192, 168, 0, 0], 16)
                || in_range([198, 18, 0, 0], 15)
                || in_range([198, 51, 100, 0], 24)
                || in_range([203, 0, 113, 0], 24)
                || in_range([224, 0, 0, 0], 4)
                || in_range([240, 0, 0, 0], 4)
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return blocked_ip(IpAddr::V4(v4));
            }
            let n = u128::from(a);
            let in_range = |base: Ipv6Addr, bits: u32| {
                let mask = if bits == 0 {
                    0
                } else {
                    u128::MAX << (128 - bits)
                };
                n & mask == u128::from(base) & mask
            };
            a.is_unspecified()
                || a.is_loopback()
                || in_range("fc00::".parse().unwrap(), 7)
                || in_range("fe80::".parse().unwrap(), 10)
                || in_range("ff00::".parse().unwrap(), 8)
                || in_range("2001:db8::".parse().unwrap(), 32)
                || in_range("64:ff9b:1::".parse().unwrap(), 48)
                || in_range("100::".parse().unwrap(), 64)
        }
    }
}

/// Decision 6: only an address the model asked for is checked. Loopback,
/// link-local, private and Tailscale ranges are refused; every address a
/// host resolves to must be public. Gimbal's own connections to tools are
/// never put through this.
pub fn check_public_url(url: &str, timeout: Duration) -> Result<(), String> {
    let (host, port, _) = parse_http_url(url).map_err(|e| match e.as_str() {
        "only http and https" => "Only http and https pages can be opened.".to_string(),
        _ => "That isn't a web address Gimbal can open.".to_string(),
    })?;
    let refuse =
        || "Gimbal's tools don't open pages on this computer or your home network.".to_string();
    let addrs: Vec<IpAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![ip]
    } else {
        let (tx, rx) = std::sync::mpsc::channel();
        let h = host.clone();
        std::thread::spawn(move || {
            let _ = tx.send(
                (h.as_str(), port)
                    .to_socket_addrs()
                    .map(|a| a.map(|sa| sa.ip()).collect()),
            );
        });
        match rx.recv_timeout(timeout) {
            Ok(Ok(a)) => a,
            _ => return Err("That page's address couldn't be found.".to_string()),
        }
    };
    if addrs.is_empty() || addrs.iter().any(|ip| blocked_ip(*ip)) {
        return Err(refuse());
    }
    Ok(())
}

/// Whether a setting's name, description or format says its value is an
/// address (AI8b r1, F5).
pub fn setting_names_address(name: &str, description: &str, format: &str) -> bool {
    let text = format!("{name} {description}").to_ascii_lowercase();
    ["url", "host", "address", "server", "endpoint"]
        .iter()
        .any(|w| text.contains(w))
        || format.eq_ignore_ascii_case("uri")
}

fn plausible_hostname(h: &str) -> bool {
    !h.is_empty()
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && h.chars().any(|c| c.is_ascii_alphabetic())
}

/// The host of a value that looks like an address, without DNS. `None` for
/// `UTC`, `8080`, `true`, `config.yaml` and other values that aren't
/// addresses.
fn address_host(text: &str, address_context: bool) -> Option<String> {
    let t = text.trim();
    if t.is_empty() || t.chars().any(char::is_whitespace) {
        return None;
    }
    if t.contains("://") {
        let (host, _port, _path) = parse_http_url(t).ok()?;
        return Some(host);
    }
    if let Ok(ip) = t.parse::<IpAddr>() {
        return Some(ip.to_string());
    }
    if let Some((h, port)) = t.rsplit_once(':')
        && !h.is_empty()
        && !port.is_empty()
        && port.chars().all(|c| c.is_ascii_digit())
        && let Ok((host, _p, _path)) = parse_http_url(&format!("http://{t}"))
    {
        return Some(host);
    }
    let lower = t.trim_end_matches('.').to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".local") {
        return Some(lower);
    }
    if address_context && plausible_hostname(&lower) {
        return Some(lower);
    }
    None
}

fn host_is_local(host: &str, address_context: bool) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return blocked_ip(ip);
    }
    // Names without a dot count as local only for a setting that says it
    // holds an address.
    !h.contains('.') && address_context && plausible_hostname(&h)
}

/// The lookup-free local-address check: whether `text` looks like an
/// address and points at this computer, the home network or Tailscale.
/// Dotless names only count when `address_context` is set.
pub fn is_local_address_with_context(text: &str, address_context: bool) -> bool {
    address_host(text, address_context).is_some_and(|host| host_is_local(&host, address_context))
}

/// Whether `text` points at this computer, the home network or Tailscale,
/// without context about the setting (no lookup, no DNS).
pub fn is_local_address(text: &str) -> bool {
    is_local_address_with_context(text, false)
}

/// Whether a setting's value points at this computer, the home network or
/// Tailscale, only for addresses and only for non-secret settings.
pub fn is_local_address_for_setting(
    value: &str,
    name: &str,
    description: &str,
    format: &str,
    secret: bool,
) -> bool {
    if secret {
        return false;
    }
    let context = setting_names_address(name, description, format);
    is_local_address_with_context(value, context)
}

/// The same check for the director's plan time: a public-looking hostname
/// is looked up once (up to 500 ms); Gimbal Manager never does this.
pub fn is_local_address_resolved(
    value: &str,
    name: &str,
    description: &str,
    format: &str,
    secret: bool,
) -> bool {
    if secret {
        return false;
    }
    let context = setting_names_address(name, description, format);
    let Some(host) = address_host(value, context) else {
        return false;
    };
    if host_is_local(&host, context) {
        return true;
    }
    if !host.contains('.') || host.parse::<IpAddr>().is_ok() {
        return false;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(
            (host.as_str(), 80u16)
                .to_socket_addrs()
                .map(|a| a.map(|sa| sa.ip()).collect::<Vec<_>>()),
        );
    });
    if let Ok(Ok(addrs)) = rx.recv_timeout(Duration::from_millis(500))
        && !addrs.is_empty()
    {
        return addrs.iter().any(|ip| blocked_ip(*ip));
    }
    false
}

/// The message shown when a folder grant names a system folder (or one
/// holding the runtime folder), AI8b r1 F4.
pub const GRANT_REFUSED_MESSAGE: &str = "Gimbal can't give a tool this folder: it holds parts of the system the sandbox keeps away from tools.";

fn clean_grant_path(path: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(path) {
        return c;
    }
    let mut out = PathBuf::new();
    for c in path.components() {
        use std::path::Component::*;
        match c {
            CurDir => {}
            ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Whether a folder grant must be refused: one of the system folders, `/run`
/// and everything inside it except drives under `/run/media/<user>/<drive>`,
/// or a folder that is or contains `XDG_RUNTIME_DIR`.
pub fn grant_refused(path: &str, runtime_dir: &Path) -> bool {
    let p = clean_grant_path(Path::new(path));
    let rt = clean_grant_path(runtime_dir);
    if !p.is_absolute() {
        return false;
    }
    for sys in ["/", "/proc", "/sys", "/dev", "/nix", "/etc"] {
        let s = Path::new(sys);
        if p == s || (sys != "/" && p.starts_with(s)) {
            return true;
        }
    }
    let run = Path::new("/run");
    if p == run || p.starts_with(run) {
        // udisks mounts other drives at /run/media/<user>/<drive>; only a
        // path at the drive level or below is a person's folder (AI8b r2, G1).
        let comps: Vec<&std::ffi::OsStr> = p
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s),
                _ => None,
            })
            .collect();
        let drive_or_below = comps.len() >= 4 && comps[0] == "run" && comps[1] == "media";
        if !drive_or_below {
            return true;
        }
    }
    p == rt || rt.starts_with(&p)
}

/// A key never reaches an error message or a log.
pub fn redact(text: &str, key: Option<&str>) -> String {
    match key {
        Some(k) if !k.is_empty() => text.replace(k, "[key]"),
        _ => text.to_string(),
    }
}

/// Values that look like secrets: anything that isn't a path or a plain
/// number, as decision 11 says.
pub fn secret_env_values(values: &BTreeMap<String, String>) -> BTreeSet<String> {
    values
        .iter()
        .filter(|(_, v)| !plain_value(v))
        .map(|(k, _)| k.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;

    #[test]
    fn the_assistant_gets_shared_and_added_tools_only_when_switched_on() {
        let mut t = Tools::default();
        // Other apps: everything on until switched off.
        assert!(t.on_for("opencode", "artcraft_generate_image"));
        t.set_tool("opencode", "artcraft_generate_image", false);
        assert!(!t.on_for("opencode", "artcraft_generate_image"));
        t.set_tool("opencode", "artcraft_generate_image", true);
        assert!(t.on_for("opencode", "artcraft_generate_image"));
        // The assistant: the director's own tools on, others off.
        assert!(t.on_for(ASSISTANT_APP, "web_search"));
        assert!(t.on_for(ASSISTANT_APP, "browser_open"));
        assert!(!t.on_for(ASSISTANT_APP, "artcraft_generate_image"));
        t.set_tool(ASSISTANT_APP, "artcraft_generate_image", true);
        t.set_tool(ASSISTANT_APP, "web_search", false);
        assert!(t.on_for(ASSISTANT_APP, "artcraft_generate_image"));
        assert!(!t.on_for(ASSISTANT_APP, "web_search"));
        let text = serde_json::to_string(&t).unwrap();
        let back: Tools = serde_json::from_str(&text).unwrap();
        assert_eq!(back, t);
        assert!(
            !serde_json::to_string(&t.apps["opencode"])
                .unwrap()
                .contains("\"on\""),
            "other apps' entries keep their old shape"
        );
    }

    #[test]
    fn default_backends_are_local_first_and_follow_the_choice() {
        let mut t = Tools::default();
        assert_eq!(t.search_backend(), None);
        t.ready.insert(
            "tavily".into(),
            Ready {
                key: true,
                ..Default::default()
            },
        );
        t.ready.insert(
            "brave".into(),
            Ready {
                key: true,
                ..Default::default()
            },
        );
        assert_eq!(t.search_backend().as_deref(), Some("tavily"));
        t.default_search = Some("brave".into());
        assert_eq!(t.search_backend().as_deref(), Some("brave"));
        t.ready.insert(
            "searxng".into(),
            Ready {
                on: true,
                ..Default::default()
            },
        );
        assert_eq!(t.search_backend().as_deref(), Some("brave"));
        t.default_search = None;
        assert_eq!(t.search_backend().as_deref(), Some("searxng"));
        t.ready.insert(
            "camofox".into(),
            Ready {
                on: true,
                ..Default::default()
            },
        );
        t.ready.insert(
            "firecrawl".into(),
            Ready {
                key: true,
                ..Default::default()
            },
        );
        assert_eq!(t.read_backend().as_deref(), Some("camofox"));
        t.default_read = Some("firecrawl".into());
        assert_eq!(t.read_backend().as_deref(), Some("firecrawl"));
    }

    #[test]
    fn firecrawl_on_this_computer_reads_first_and_has_its_own_entry() {
        let mut t = Tools::default();
        for (id, ready) in [
            (
                "camofox",
                Ready {
                    on: true,
                    ..Default::default()
                },
            ),
            (
                "firecrawl",
                Ready {
                    key: true,
                    ..Default::default()
                },
            ),
        ] {
            t.ready.insert(id.into(), ready);
        }
        assert_eq!(t.read_backend().as_deref(), Some("camofox"));
        // Switched on but no address: not ready.
        t.ready.insert(
            FIRECRAWL_LOCAL.into(),
            Ready {
                on: true,
                ..Default::default()
            },
        );
        assert!(!t.firecrawl_local_ready());
        assert_eq!(t.read_backend().as_deref(), Some("camofox"));
        t.ready.get_mut(FIRECRAWL_LOCAL).unwrap().url =
            Some("unix:/run/user/1000/gimbal-firecrawl/api.sock".into());
        assert!(t.firecrawl_local_ready());
        assert_eq!(t.read_backend().as_deref(), Some(FIRECRAWL_LOCAL));
        // Online Firecrawl's key alone never makes the local one ready.
        t.ready.remove(FIRECRAWL_LOCAL);
        assert!(!t.firecrawl_local_ready());
    }

    #[test]
    fn an_old_self_hosted_address_moves_off_online_firecrawl() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai8c-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("tools.json");
        std::fs::write(
            &p,
            r#"{"schema":2,"ready":{"firecrawl":{"on":true,"key":true,"url":"http://192.168.1.5:3002"}}}"#,
        )
        .unwrap();
        let t = Tools::load(&p);
        let online = t.ready("firecrawl");
        assert!(online.key);
        assert!(!online.on);
        assert_eq!(online.url, None);
        let local = t.ready(FIRECRAWL_LOCAL);
        assert!(local.on);
        assert_eq!(local.url.as_deref(), Some("http://192.168.1.5:3002"));
        assert_eq!(t.read_backend().as_deref(), Some(FIRECRAWL_LOCAL));
        // An entry already there wins over the old address.
        std::fs::write(
            &p,
            r#"{"ready":{"firecrawl":{"url":"http://old:1"},"firecrawl-local":{"on":true,"url":"unix:/s/api.sock"}}}"#,
        )
        .unwrap();
        let t = Tools::load(&p);
        assert_eq!(
            t.ready(FIRECRAWL_LOCAL).url.as_deref(),
            Some("unix:/s/api.sock")
        );
        assert_eq!(t.ready("firecrawl").url, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tool_names_are_clean_and_short() {
        assert_eq!(
            tool_name("ArtCraft", "generate image!"),
            "ArtCraft_generate_image"
        );
        assert_eq!(tool_name("a", &"x".repeat(80)).len(), 64);
        assert!(
            tool_name("a", "π")
                .chars()
                .all(|c| c == '_' || c.is_ascii_alphanumeric())
        );
    }

    #[test]
    fn jsonc_loses_comments_and_trailing_commas_only_outside_strings() {
        let s = r#"{
          // hi
          "mcp": { "x": { "command": ["a",], "url": "http://x/a//b", }, },
        }"#;
        let v = serde_json::from_str::<serde_json::Value>(&strip_jsonc(s)).unwrap();
        assert_eq!(v["mcp"]["x"]["url"], "http://x/a//b");
    }

    #[test]
    fn found_reads_each_shape_and_skips_the_director() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai8-found-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = Dirs::under(&dir);
        std::fs::create_dir_all(d.home.join(".config/opencode")).unwrap();
        std::fs::create_dir_all(d.home.join(".hermes")).unwrap();
        std::fs::write(
            d.home.join(".claude.json"),
            r#"{"mcpServers":{"art":{"command":"/bin/a","args":["--stdio"],"env":{"TOK":"sekret","P":"/x"}},"self":{"url":"http://127.0.0.1:13300/mcp/claude-code"}}}"#,
        )
        .unwrap();
        std::fs::write(
            d.config_home.join("opencode/opencode.jsonc"),
            r#"{ // c
              "mcp": {"remote": {"type":"remote","url":"https://example.com/mcp","headers":{"Authorization":"Bearer x"}},}
            }"#,
        )
        .unwrap();
        std::fs::write(
            d.home.join(".hermes/config.yaml"),
            "mcp_servers:\n  h:\n    command: /bin/h\n    args: [--stdio, x]\n    env:\n      API_KEY: abc\n",
        )
        .unwrap();
        let f = found(&d);
        assert_eq!(f.servers.len(), 3, "{:?}", f.errors);
        let art = f.servers.iter().find(|s| s.id == "art").unwrap();
        assert_eq!(art.env_keys, ["TOK"]);
        assert_eq!(art.env["P"], "/x");
        let h = f.servers.iter().find(|s| s.id == "h").unwrap();
        assert_eq!(h.args, ["--stdio", "x"]);
        assert_eq!(h.env_keys, ["API_KEY"]);
        let r = f.servers.iter().find(|s| s.id == "remote").unwrap();
        assert_eq!(r.header_keys, ["Authorization"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn yaml_handles_nested_maps_lists_and_inline() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai8-yaml-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.yaml");
        std::fs::write(&p, "model: x\nmcp_servers:\n  one:\n    command: /bin/x\n    args:\n      - --a\n      - b\n    env:\n      K: v\n      N: 12\n  two:\n    url: https://example.com\n    headers: {Authorization: 'Bearer z'}\nother: y\n").unwrap();
        let v = read_yaml_mcp(&p).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].1["args"][1], "b");
        assert_eq!(v[0].1["env"]["N"], "12");
        assert_eq!(v[1].1["headers"]["Authorization"], "Bearer z");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn address_guard_refuses_local_ranges_and_allows_public() {
        for u in [
            "http://127.0.0.1:13300/mcp",
            "http://10.1.2.3/",
            "http://172.16.0.1/",
            "http://172.31.255.255/",
            "http://192.168.1.1/",
            "http://169.254.1.1/",
            "http://100.64.0.1/",
            "http://[::1]/",
            "http://[fd00::1]/",
            "http://[fe80::1]/",
            "file:///etc/passwd",
        ] {
            assert!(check_public_url(u, Duration::from_secs(1)).is_err(), "{u}");
        }
        // A name is looked up and its addresses checked: localhost comes
        // from the hosts file, so this needs no network (a public name
        // would, and failed when the lookup was slow).
        assert!(check_public_url("http://localhost:13300/", Duration::from_secs(5)).is_err());
        assert!(check_public_url("http://8.8.8.8/", Duration::from_secs(1)).is_ok());
    }

    /// F2: the address is read the way a browser reads it, and Camofox is
    /// handed the checked form.
    #[test]
    fn addresses_are_read_like_a_browser() {
        for u in [
            "http://127.0.0.1\\@example.com/",
            "http://example.com@127.0.0.1/",
            "http://127.0.0.1%09/",
            "http://[::ffff:127.0.0.1]/",
            "http://2130706433/",
            "http://localhost./",
            "http://0x7f000001/",
            "http://user:pass@example.com/",
        ] {
            assert!(check_public_url(u, Duration::from_secs(1)).is_err(), "{u}");
        }
        assert_eq!(
            clean_url("HTTPS://Example.COM./a?b=1").unwrap(),
            "https://example.com/a?b=1"
        );
        assert_eq!(
            clean_url("http://127.0.0.1:8080/x").unwrap(),
            "http://127.0.0.1:8080/x"
        );
        assert_eq!(
            clean_url("http://[::1]:8080/x").unwrap(),
            "http://[::1]:8080/x"
        );
        // A backslash is a slash, and tabs are dropped, as a browser does.
        assert_eq!(
            clean_url("http://example.com\\a\tb").unwrap(),
            "http://example.com/ab"
        );
    }

    #[test]
    fn schema_one_loads_as_schema_two_with_no_added() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai8b-s12-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("tools.json");
        std::fs::write(
            &p,
            r#"{"schema":1,"ready":{"tavily":{"key":true}},"shared":[],"apps":{}}"#,
        )
        .unwrap();
        let t = Tools::load(&p);
        assert_eq!(t.schema, 2);
        assert!(t.added.is_empty());
        assert!(t.ready("tavily").key);
        t.save(&p).unwrap();
        assert!(
            std::fs::read_to_string(&p)
                .unwrap()
                .contains("\"schema\": 2")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_addresses_are_recognised_for_the_setting_note() {
        for u in [
            "http://localhost:8080",
            "http://127.0.0.1:8123",
            "http://192.168.1.50:8123",
            "http://10.0.0.5",
            "http://100.75.147.32",
            "http://notes.local:1234",
            "192.168.1.2:80",
            "localhost:8123",
            "192.168.1.5",
            "notes.local",
        ] {
            assert!(is_local_address(u), "{u}");
        }
        for u in [
            "https://example.com",
            "https://api.example.com/mcp",
            "http://8.8.8.8/",
            "UTC",
            "8080",
            "true",
            "sk-abc123",
            "config.yaml",
            "info",
        ] {
            assert!(!is_local_address(u), "{u}");
        }
        // The names-without-a-dot rule only holds when the setting says it
        // is an address.
        assert!(is_local_address_with_context("http://homeserver", true));
        assert!(is_local_address_for_setting(
            "homeassistant",
            "HA_URL",
            "",
            "",
            false
        ));
        assert!(is_local_address_for_setting(
            "homeassistant",
            "NOTES",
            "server address",
            "",
            false
        ));
        assert!(is_local_address_for_setting(
            "homeassistant",
            "TARGET",
            "",
            "uri",
            false
        ));
        assert!(!is_local_address_for_setting(
            "homeassistant",
            "LOG_LEVEL",
            "",
            "",
            false
        ));
        for (value, name, desc) in [
            ("UTC", "TZ", "Time zone"),
            ("8080", "PORT", ""),
            ("true", "ENABLED", ""),
            ("sk-abc123", "TOKEN", ""),
            ("config.yaml", "CONFIG", ""),
            ("info", "LOG_LEVEL", ""),
        ] {
            assert!(
                !is_local_address_for_setting(value, name, desc, "", false),
                "{value} ({name})"
            );
        }
        // A secret is never checked.
        assert!(!is_local_address_for_setting(
            "http://192.168.1.5",
            "API_URL",
            "server address",
            "uri",
            true
        ));
        // The director's resolved check also does not treat plain values as
        // addresses, and does not look up a secret.
        for value in ["UTC", "8080", "true", "sk-abc123", "config.yaml"] {
            assert!(!is_local_address_resolved(
                value,
                "LOG_LEVEL",
                "",
                "",
                false
            ));
        }
    }

    #[test]
    fn refused_folder_grants_name_system_folders_and_the_runtime_folder() {
        let rt = Path::new("/run/user/1000");
        for p in [
            "/",
            "/proc",
            "/sys",
            "/dev",
            "/run",
            "/run/user/1000",
            "/run/user",
            "/run/wrappers",
            "/run/media",
            "/run/media/kyle",
            "/etc",
            "/etc/nixos",
            "/etc/ssl",
            "/nix",
            "/nix/store",
            "/run/user/1000/gimbal-ai",
        ] {
            assert!(grant_refused(p, rt), "{p}");
        }
        for p in [
            "/home/person",
            "/home/person/Notes",
            "/tmp/work",
            "/run/media/kyle/Nvme-Storage-1",
            "/run/media/kyle/Nvme-Storage-1/Notes",
        ] {
            assert!(!grant_refused(p, rt), "{p}");
        }
    }

    #[test]
    fn added_pins_are_adopted_once_from_the_tool_folder() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai8b-pin-mig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tools_root = dir.join("tools");
        let tool = tools_root.join("time");
        std::fs::create_dir_all(&tool).unwrap();
        std::fs::write(tool.join("pin.json"), r#"{"pin":"1.0:abc"}"#).unwrap();
        let mut t = Tools::default();
        t.added.push(Added {
            id: "time".into(),
            version: "1.0".into(),
            ..Default::default()
        });
        assert!(t.adopt_missing_pins(&tools_root));
        assert_eq!(t.added[0].pin, "1.0:abc");
        assert!(!t.adopt_missing_pins(&tools_root));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tools_json_is_locked_and_never_carries_keys() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai8-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("gimbal-ai/tools.json");
        let mut t = Tools::default();
        t.ready.insert(
            "tavily".into(),
            Ready {
                key: true,
                ..Default::default()
            },
        );
        t.save(&p).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("\"key\": true"));
        assert!(!text.contains("tvly-"));
        assert_eq!(Tools::load(&p), t);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// End of tools.rs.
