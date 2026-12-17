// SPDX-License-Identifier: GPL-3.0-or-later
//! AI5's Connect, Update and Disconnect data: what Gimbal writes into
//! OpenCode's, Claude Code's and Hermes's settings, the byte-for-byte rule
//! for OpenCode's JSON, the list of connected apps, and the key for other
//! devices. No toolkit, no commands: `gm-system::other_apps` runs the
//! commands and touches the files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub const OPENCODE: &str = "opencode";
pub const CLAUDE_CODE: &str = "claude-code";
pub const HERMES: &str = "hermes";

pub const LOCAL_NAME: &str = "local";
pub const GIMBAL_NAME: &str = "gimbal";
pub const LOCAL_DISPLAY: &str = "Local AI (Gimbal)";

/// One model as Connect lists it to OpenCode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectModel {
    pub name: String,
    pub title: String,
    pub context: u64,
    /// Has a picture reader (a projector).
    pub attachment: bool,
}

impl ConnectModel {
    pub fn output(&self) -> u64 {
        (self.context / 2).min(65_536)
    }
}

/// A small ordered JSON tree and pretty printer, so OpenCode's file keeps
/// every other key in its own order and every byte outside Gimbal's two
/// entries. serde_json without `preserve_order` sorts keys and would
/// reorder the person's providers; this tree only accepts what serde_json
/// parses strictly, and writes the same two-space pretty form.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn parse(text: &str) -> Option<Json> {
        let mut p = Parser {
            s: text.as_bytes(),
            i: 0,
        };
        p.ws();
        let v = p.value()?;
        p.ws();
        (p.i == p.s.len()).then_some(v)
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(o) => o.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn get_path(&self, path: &[&str]) -> Option<&Json> {
        let mut cur = self;
        for key in path {
            cur = cur.get(key)?;
        }
        Some(cur)
    }

    fn object_mut(&mut self) -> Option<&mut Vec<(String, Json)>> {
        match self {
            Json::Object(o) => Some(o),
            _ => None,
        }
    }

    fn set(&mut self, key: &str, value: Json) {
        if let Json::Object(o) = self {
            if let Some((_, v)) = o.iter_mut().find(|(k, _)| k == key) {
                *v = value;
            } else {
                o.push((key.to_string(), value));
            }
        }
    }

    fn remove(&mut self, key: &str) -> Option<Json> {
        if let Json::Object(o) = self
            && let Some(i) = o.iter().position(|(k, _)| k == key)
        {
            return Some(o.remove(i).1);
        }
        None
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    fn to_value(&self) -> Value {
        match self {
            Json::Null => Value::Null,
            Json::Bool(b) => Value::Bool(*b),
            Json::Number(n) => serde_json::from_str::<Value>(n).unwrap_or(Value::Null),
            Json::String(s) => Value::String(s.clone()),
            Json::Array(a) => Value::Array(a.iter().map(Json::to_value).collect()),
            Json::Object(o) => {
                let mut m = Map::new();
                for (k, v) in o {
                    m.insert(k.clone(), v.to_value());
                }
                Value::Object(m)
            }
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn string(&mut self) -> Option<String> {
        if self.peek() != Some(b'"') {
            return None;
        }
        let start = self.i;
        self.i += 1;
        loop {
            let b = *self.s.get(self.i)?;
            self.i += 1;
            if b == b'\\' {
                self.i += 1;
            } else if b == b'"' {
                break;
            }
        }
        let raw = std::str::from_utf8(&self.s[start..self.i]).ok()?;
        serde_json::from_str::<String>(raw).ok()
    }

    fn value(&mut self) -> Option<Json> {
        self.ws();
        match self.peek()? {
            b'{' => {
                self.i += 1;
                self.ws();
                let mut out = Vec::new();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Some(Json::Object(out));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.ws();
                    if self.peek() != Some(b':') {
                        return None;
                    }
                    self.i += 1;
                    let v = self.value()?;
                    out.push((k, v));
                    self.ws();
                    match self.peek()? {
                        b',' => self.i += 1,
                        b'}' => {
                            self.i += 1;
                            break;
                        }
                        _ => return None,
                    }
                }
                Some(Json::Object(out))
            }
            b'[' => {
                self.i += 1;
                self.ws();
                let mut out = Vec::new();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Some(Json::Array(out));
                }
                loop {
                    let v = self.value()?;
                    out.push(v);
                    self.ws();
                    match self.peek()? {
                        b',' => self.i += 1,
                        b']' => {
                            self.i += 1;
                            break;
                        }
                        _ => return None,
                    }
                }
                Some(Json::Array(out))
            }
            b'"' => Some(Json::String(self.string()?)),
            b't' => {
                if self.s[self.i..].starts_with(b"true") {
                    self.i += 4;
                    Some(Json::Bool(true))
                } else {
                    None
                }
            }
            b'f' => {
                if self.s[self.i..].starts_with(b"false") {
                    self.i += 5;
                    Some(Json::Bool(false))
                } else {
                    None
                }
            }
            b'n' => {
                if self.s[self.i..].starts_with(b"null") {
                    self.i += 4;
                    Some(Json::Null)
                } else {
                    None
                }
            }
            b'-' | b'0'..=b'9' => {
                let start = self.i;
                if self.peek() == Some(b'-') {
                    self.i += 1;
                }
                match self.peek()? {
                    b'0' => self.i += 1,
                    b'1'..=b'9' => {
                        self.i += 1;
                        while matches!(self.peek(), Some(b'0'..=b'9')) {
                            self.i += 1;
                        }
                    }
                    _ => return None,
                }
                if self.peek() == Some(b'.') {
                    self.i += 1;
                    if !matches!(self.peek(), Some(b'0'..=b'9')) {
                        return None;
                    }
                    while matches!(self.peek(), Some(b'0'..=b'9')) {
                        self.i += 1;
                    }
                }
                if matches!(self.peek(), Some(b'e' | b'E')) {
                    self.i += 1;
                    if matches!(self.peek(), Some(b'+' | b'-')) {
                        self.i += 1;
                    }
                    if !matches!(self.peek(), Some(b'0'..=b'9')) {
                        return None;
                    }
                    while matches!(self.peek(), Some(b'0'..=b'9')) {
                        self.i += 1;
                    }
                }
                let raw = std::str::from_utf8(&self.s[start..self.i]).ok()?;
                Some(Json::Number(raw.to_string()))
            }
            _ => None,
        }
    }
}

fn push_indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_pretty(v: &Json, level: usize, out: &mut String) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Number(n) => out.push_str(n),
        Json::String(s) => {
            out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()));
        }
        Json::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (i, item) in a.iter().enumerate() {
                push_indent(out, level + 1);
                write_pretty(item, level + 1, out);
                if i + 1 < a.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, level);
            out.push(']');
        }
        Json::Object(o) => {
            if o.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            for (i, (k, val)) in o.iter().enumerate() {
                push_indent(out, level + 1);
                out.push_str(&serde_json::to_string(k).unwrap_or_else(|_| "\"\"".into()));
                out.push_str(": ");
                write_pretty(val, level + 1, out);
                if i + 1 < o.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, level);
            out.push('}');
        }
    }
}

fn pretty_ordered(v: &Json) -> String {
    let mut out = String::new();
    write_pretty(v, 0, &mut out);
    out
}

fn local_block_json(base_url: &str, models: &[ConnectModel]) -> Json {
    let mut sorted: Vec<&ConnectModel> = models.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut entries = Vec::new();
    for m in sorted {
        let mut entry = Vec::new();
        entry.push(("name".to_string(), Json::String(m.title.clone())));
        entry.push(("tool_call".to_string(), Json::Bool(true)));
        entry.push((
            "limit".to_string(),
            Json::Object(vec![
                ("context".into(), Json::Number(m.context.to_string())),
                ("output".into(), Json::Number(m.output().to_string())),
            ]),
        ));
        if m.attachment {
            entry.push(("attachment".to_string(), Json::Bool(true)));
            entry.push((
                "modalities".to_string(),
                Json::Object(vec![
                    (
                        "input".into(),
                        Json::Array(vec![
                            Json::String("text".into()),
                            Json::String("image".into()),
                        ]),
                    ),
                    (
                        "output".into(),
                        Json::Array(vec![Json::String("text".into())]),
                    ),
                ]),
            ));
        }
        entries.push((m.name.clone(), Json::Object(entry)));
    }
    Json::Object(vec![
        (
            "npm".into(),
            Json::String("@ai-sdk/openai-compatible".into()),
        ),
        ("name".into(), Json::String(LOCAL_DISPLAY.into())),
        (
            "options".into(),
            Json::Object(vec![("baseURL".into(), Json::String(base_url.into()))]),
        ),
        ("models".into(), Json::Object(entries)),
    ])
}

fn mcp_entry_json(tools_url: &str) -> Json {
    Json::Object(vec![
        ("type".into(), Json::String("remote".into())),
        ("url".into(), Json::String(tools_url.into())),
    ])
}

fn added_json(base_url: &str, tools_url: &str, models: &[ConnectModel]) -> Json {
    Json::Object(vec![
        (
            "provider".into(),
            Json::Object(vec![(
                LOCAL_NAME.into(),
                local_block_json(base_url, models),
            )]),
        ),
        (
            "mcp".into(),
            Json::Object(vec![(
                "servers".into(),
                Json::Object(vec![(GIMBAL_NAME.into(), mcp_entry_json(tools_url))]),
            )]),
        ),
    ])
}

/// The value under `provider.local` in OpenCode's file.
pub fn opencode_local_block(base_url: &str, models: &[ConnectModel]) -> Value {
    local_block_json(base_url, models).to_value()
}

/// The value under `mcp.gimbal` in OpenCode's file.
pub fn opencode_mcp_entry(tools_url: &str) -> Value {
    mcp_entry_json(tools_url).to_value()
}

/// The exact entries Connect adds, as plain data.
pub fn opencode_added(base_url: &str, tools_url: &str, models: &[ConnectModel]) -> Value {
    added_json(base_url, tools_url, models).to_value()
}

/// The exact entries Connect adds, pretty-printed in their own order for
/// the dialog and the fallback's Copy.
pub fn opencode_added_text(base_url: &str, tools_url: &str, models: &[ConnectModel]) -> String {
    pretty_ordered(&added_json(base_url, tools_url, models))
}

pub fn pretty_json(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// Claude Code's own command: tools only.
pub fn claude_add_args(tools_url: &str) -> Vec<String> {
    [
        "mcp",
        "add",
        "--scope",
        "user",
        "--transport",
        "http",
        GIMBAL_NAME,
        tools_url,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

pub fn claude_remove_args() -> Vec<String> {
    vec![
        "mcp".into(),
        "remove".into(),
        "--scope".into(),
        "user".into(),
        GIMBAL_NAME.into(),
    ]
}

/// Hermes's own config commands: the model address and name, then the
/// tools. `web_off` also turns off Hermes's own web toolset (which it
/// writes in `agent.disabled_toolsets`, never in `.env`).
pub fn hermes_base_commands(base_url: &str, web_off: bool) -> Vec<Vec<String>> {
    let mut out = vec![
        vec![
            "config".into(),
            "set".into(),
            "providers.local.base_url".into(),
            base_url.into(),
        ],
        vec![
            "config".into(),
            "set".into(),
            "providers.local.name".into(),
            LOCAL_DISPLAY.into(),
        ],
    ];
    if web_off {
        out.push(vec![
            "config".into(),
            "set".into(),
            "agent.disabled_toolsets".into(),
            "[\"web\"]".into(),
        ]);
    }
    out
}

pub fn hermes_mcp_add_args(tools_url: &str) -> Vec<String> {
    vec![
        "mcp".into(),
        "add".into(),
        GIMBAL_NAME.into(),
        "--url".into(),
        tools_url.into(),
    ]
}

pub fn hermes_mcp_remove_args() -> Vec<String> {
    vec!["mcp".into(), "remove".into(), GIMBAL_NAME.into()]
}

pub fn hermes_provider_unset_args() -> Vec<String> {
    vec!["config".into(), "unset".into(), "providers.local".into()]
}

pub fn hermes_web_restore_args(remaining: &[String]) -> Vec<String> {
    if remaining.is_empty() {
        vec![
            "config".into(),
            "unset".into(),
            "agent.disabled_toolsets".into(),
        ]
    } else {
        let list = serde_json::to_string(remaining).unwrap_or_else(|_| "[]".into());
        vec![
            "config".into(),
            "set".into(),
            "agent.disabled_toolsets".into(),
            list,
        ]
    }
}

/// A command as a line to show and copy.
pub fn command_line(program: &str, args: &[String]) -> String {
    let quote = |s: &str| -> String {
        if s.is_empty()
            || s.chars()
                .any(|c| c.is_whitespace() || "'\"\\$`!*?[]{}()#&;|<>".contains(c))
        {
            format!("'{}'", s.replace('\'', "'\\''"))
        } else {
            s.to_string()
        }
    };
    std::iter::once(quote(program))
        .chain(args.iter().map(|a| quote(a)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// One model's limit change between two OpenCode blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub context_changed: Vec<String>,
}

impl ListChanges {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.context_changed.is_empty()
    }

    /// "2 models added, 1 removed" (the app's name is put in front).
    pub fn words(&self) -> String {
        let mut parts = Vec::new();
        if !self.added.is_empty() {
            parts.push(format!(
                "{} {} added",
                self.added.len(),
                if self.added.len() == 1 {
                    "model"
                } else {
                    "models"
                }
            ));
        }
        if !self.removed.is_empty() {
            parts.push(format!("{} removed", self.removed.len()));
        }
        if !self.context_changed.is_empty() {
            parts.push(format!(
                "{} context {} changed",
                self.context_changed.len(),
                if self.context_changed.len() == 1 {
                    "size"
                } else {
                    "sizes"
                }
            ));
        }
        parts.join(", ")
    }

    /// The row's line, e.g. "OpenCode's list is out of date: 2 models added, 1 removed".
    pub fn line(&self, app_title: &str) -> Option<String> {
        (!self.is_empty()).then(|| format!("{app_title}'s list is out of date: {}", self.words()))
    }
}

fn model_map(block: &Value) -> Option<&Map<String, Value>> {
    block.get("models")?.as_object()
}

/// What changed in OpenCode's model list: added or removed models, or a new
/// context size. Titles and other fields don't count.
pub fn opencode_changes(old_local: &Value, new_local: &Value) -> ListChanges {
    let mut c = ListChanges::default();
    let (Some(old), Some(new)) = (model_map(old_local), model_map(new_local)) else {
        return c;
    };
    for name in new.keys() {
        match old.get(name) {
            None => c.added.push(name.clone()),
            Some(o) => {
                let oc = o.pointer("/limit/context").and_then(Value::as_u64);
                let nc = new
                    .get(name)
                    .and_then(|n| n.pointer("/limit/context").and_then(Value::as_u64));
                if oc != nc {
                    c.context_changed.push(name.clone());
                }
            }
        }
    }
    for name in old.keys() {
        if !new.contains_key(name) {
            c.removed.push(name.clone());
        }
    }
    c
}

fn serialize_like(original: Option<&str>, v: &Json) -> String {
    let mut out = pretty_ordered(v);
    let newline = original.map(|t| t.ends_with('\n')).unwrap_or(true);
    if newline {
        out.push('\n');
    }
    out
}

/// Whether a file parses strictly and writes back byte for byte with the
/// two-space pretty form (keeping its trailing newline as it was).
pub fn json_round_trips(text: &str) -> bool {
    let Some(v) = Json::parse(text) else {
        return false;
    };
    serialize_like(Some(text), &v) == text
}

pub fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// Which of Gimbal's names already exist in an OpenCode file.
pub fn opencode_existing(text: &str) -> (bool, bool) {
    let Some(v) = Json::parse(text) else {
        return (false, false);
    };
    let local = v
        .get_path(&["provider", LOCAL_NAME])
        .is_some_and(|x| !matches!(x, Json::Null));
    let gimbal = v
        .get_path(&["mcp", "servers", GIMBAL_NAME])
        .is_some_and(|x| !matches!(x, Json::Null));
    (local, gimbal)
}

/// Why OpenCode's file can't be edited in place, if it can't.
pub fn opencode_fallback_reason(text: Option<&str>) -> Option<String> {
    let text = text?;
    if !json_round_trips(text) {
        return Some(
            "OpenCode's file has comments or other formatting Gimbal can't keep. Add these lines by hand:"
                .into(),
        );
    }
    match Json::parse(text) {
        Some(Json::Object(_)) => None,
        Some(_) => Some("OpenCode's file isn't a JSON object. Add these lines by hand:".into()),
        None => Some("OpenCode's file couldn't be read. Add these lines by hand:".into()),
    }
}

pub fn opencode_apply(
    text: Option<&str>,
    base_url: &str,
    tools_url: &str,
    models: &[ConnectModel],
) -> Result<String, String> {
    if let Some(reason) = opencode_fallback_reason(text) {
        return Err(reason);
    }
    let mut v = match text {
        Some(t) => Json::parse(t).ok_or("OpenCode's file couldn't be read.")?,
        None => Json::Object(Vec::new()),
    };
    if !matches!(v, Json::Object(_)) {
        return Err("OpenCode's file isn't a JSON object.".into());
    }
    let local = local_block_json(base_url, models);
    match v.get("provider") {
        None => {
            v.set("provider", Json::Object(vec![(LOCAL_NAME.into(), local)]));
        }
        Some(Json::Object(_)) => {
            let p = v.get("provider").unwrap().clone();
            let mut p = p;
            p.set(LOCAL_NAME, local);
            v.set("provider", p);
        }
        Some(_) => return Err("OpenCode's file has a provider entry Gimbal can't read.".into()),
    }
    let entry = mcp_entry_json(tools_url);
    match v.get("mcp") {
        None => {
            v.set(
                "mcp",
                Json::Object(vec![(
                    "servers".into(),
                    Json::Object(vec![(GIMBAL_NAME.into(), entry)]),
                )]),
            );
        }
        Some(Json::Object(_)) => {
            let mut m = v.get("mcp").unwrap().clone();
            let mut servers = m
                .get("servers")
                .cloned()
                .unwrap_or(Json::Object(Vec::new()));
            if !matches!(servers, Json::Object(_)) {
                return Err("OpenCode's file has an mcp.servers entry Gimbal can't read.".into());
            }
            servers.set(GIMBAL_NAME, entry);
            m.set("servers", servers);
            v.set("mcp", m);
        }
        Some(_) => return Err("OpenCode's file has an mcp entry Gimbal can't read.".into()),
    }
    Ok(serialize_like(text, &v))
}

/// Removes only Gimbal's own entries from OpenCode's file.
pub fn opencode_remove(text: &str) -> Result<String, String> {
    if let Some(reason) = opencode_fallback_reason(Some(text)) {
        return Err(reason);
    }
    let mut v = Json::parse(text).ok_or("OpenCode's file couldn't be read.")?;
    if !matches!(v, Json::Object(_)) {
        return Err("OpenCode's file isn't a JSON object.".into());
    }
    let mut changed = false;
    if let Some(p) = v.get("provider").cloned() {
        if let Json::Object(ref o) = p
            && o.is_empty()
        {
            // nothing
        } else if matches!(p, Json::Object(_)) {
            let mut p = p;
            if p.remove(LOCAL_NAME).is_some() {
                changed = true;
                let empty = p.object_mut().is_some_and(|o| o.is_empty());
                if empty {
                    v.remove("provider");
                } else {
                    v.set("provider", p);
                }
            }
        }
    }
    if let Some(m) = v.get("mcp").cloned()
        && matches!(m, Json::Object(_))
    {
        let mut m = m;
        let mut changed_here = false;
        if let Some(mut servers) = m.get("servers").cloned()
            && matches!(servers, Json::Object(_))
            && servers.remove(GIMBAL_NAME).is_some()
        {
            changed = true;
            changed_here = true;
            let empty_servers = servers.object_mut().is_some_and(|o| o.is_empty());
            if empty_servers {
                m.remove("servers");
            } else {
                m.set("servers", servers);
            }
        }
        if changed_here {
            let empty = m.object_mut().is_some_and(|o| o.is_empty());
            if empty {
                v.remove("mcp");
            } else {
                v.set("mcp", m);
            }
        }
    }
    if !changed {
        return Ok(text.to_string());
    }
    Ok(serialize_like(Some(text), &v))
}

/// What OpenCode's dialog shows for the model line warning about Maya's
/// own address: if any provider's options.baseURL is 127.0.0.1:8080.
pub fn opencode_maya_warning(text: &str) -> Option<String> {
    let v = Json::parse(text)?;
    let provider = match v.get("provider")? {
        Json::Object(o) => o,
        _ => return None,
    };
    let mut names: Vec<String> = Vec::new();
    for (name, p) in provider {
        if name == LOCAL_NAME {
            continue;
        }
        let base = p
            .get_path(&["options", "baseURL"])
            .or_else(|| p.get_path(&["settings", "baseURL"]))
            .and_then(Json::as_str)
            .unwrap_or("");
        if base.contains("127.0.0.1:8080") {
            names.push(name.clone());
        }
    }
    if names.is_empty() {
        return None;
    }
    Some(format!(
        "You also have Maya's own address here ({}). Through Local AI, the same model shows under Local AI (Gimbal), along with the rest.",
        names.join(", ")
    ))
}

/// Checks what is in the file against what connected.json says Gimbal
/// wrote.
pub fn opencode_hand_edited(text: &str, recorded_block: &Value) -> bool {
    let Some(v) = Json::parse(text) else {
        return true;
    };
    let actual_local = v.get_path(&["provider", LOCAL_NAME]).map(Json::to_value);
    let actual_mcp = v
        .get_path(&["mcp", "servers", GIMBAL_NAME])
        .map(Json::to_value);
    let old_local = recorded_block.pointer("/provider/local").cloned();
    let old_mcp = recorded_block.pointer("/mcp/servers/gimbal").cloned();
    actual_local != old_local || actual_mcp != old_mcp
}

/// `~/.config/gimbal-ai/connected.json`, schema 1, under an `flock` on
/// `connected.json.lock`. Records what Gimbal wrote per app: never a key.
pub const CONNECTED_SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ConnectedApp {
    /// Seconds since the epoch.
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    /// What was written: OpenCode's `{"provider":{"local":…},"mcp":{"gimbal":…}}`
    /// or Hermes's small summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<Value>,
    /// Commands run as `[program, args…]`, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<Vec<String>>,
    /// Hermes: Gimbal turned off Hermes's own web toolset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_off: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Connected {
    pub schema: u32,
    #[serde(default)]
    pub apps: BTreeMap<String, ConnectedApp>,
}

impl Default for Connected {
    fn default() -> Self {
        Connected {
            schema: CONNECTED_SCHEMA,
            apps: BTreeMap::new(),
        }
    }
}

pub fn connected_lock_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".lock");
    PathBuf::from(s)
}

impl Connected {
    pub fn load(path: &Path) -> Connected {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Connected>(&t).ok())
            .filter(|c| c.schema <= CONNECTED_SCHEMA)
            .map(|mut c| {
                c.schema = CONNECTED_SCHEMA;
                c
            })
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        text.push('\n');
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tmp = path
            .parent()
            .unwrap_or(Path::new("."))
            .join(format!(".{name}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }

    /// Reads, changes and writes under the lock; returns what was written.
    pub fn update<R>(
        path: &Path,
        change: impl FnOnce(&mut Connected) -> R,
    ) -> std::io::Result<(Connected, R)> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(connected_lock_path(path))?;
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive)?;
        let mut c = Connected::load(path);
        let r = change(&mut c);
        c.schema = CONNECTED_SCHEMA;
        let saved = c.save(path);
        let _ = rustix::fs::flock(&lock, rustix::fs::FlockOperation::Unlock);
        saved.map(|()| (c, r))
    }
}

/// 32 random bytes, base64url (no padding), with `gai-` in front.
pub fn new_tailnet_key() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("The key couldn't be made ({e})."))?;
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::from("gai-");
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i] as u32;
        let b1 = bytes.get(i + 1).copied().unwrap_or(0) as u32;
        let b2 = bytes.get(i + 2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        if i + 1 < bytes.len() {
            out.push(B64[(n >> 6) as usize & 63] as char);
        }
        if i + 2 < bytes.len() {
            out.push(B64[n as usize & 63] as char);
        }
        i += 3;
    }
    Ok(out)
}

/// The SHA-256 of a key or a token, in lowercase hex.
pub fn sha256_hex(text: &str) -> String {
    let d = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for b in d.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// A hex string of 64 characters (a SHA-256).
pub fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn models() -> Vec<ConnectModel> {
        vec![
            ConnectModel {
                name: "qwen4-35b-a3b-q4".into(),
                title: "Qwen4-35B-A3B".into(),
                context: 262_144,
                attachment: true,
            },
            ConnectModel {
                name: "gemma-4-e4b-q4".into(),
                title: "Gemma 4 E4B".into(),
                context: 131_072,
                attachment: false,
            },
        ]
    }

    #[test]
    fn opencode_block_has_the_limits_and_attachment() {
        let b = opencode_local_block("http://127.0.0.1:13300/v1", &models());
        assert_eq!(b["npm"], "@ai-sdk/openai-compatible");
        assert_eq!(b["name"], "Local AI (Gimbal)");
        assert_eq!(b["options"]["baseURL"], "http://127.0.0.1:13300/v1");
        let q = &b["models"]["qwen4-35b-a3b-q4"];
        assert_eq!(q["name"], "Qwen4-35B-A3B");
        assert_eq!(q["tool_call"], true);
        assert_eq!(q["limit"]["context"], 262_144);
        assert_eq!(q["limit"]["output"], 65_536);
        assert_eq!(q["attachment"], true);
        assert_eq!(q["modalities"]["input"], json!(["text", "image"]));
        let g = &b["models"]["gemma-4-e4b-q4"];
        assert_eq!(g["limit"]["output"], 65_536);
        assert!(g.get("attachment").is_none());
    }

    #[test]
    fn output_is_half_the_context_below_65536() {
        let m = ConnectModel {
            name: "small".into(),
            title: "Small".into(),
            context: 32_768,
            attachment: false,
        };
        assert_eq!(m.output(), 16_384);
        let m2 = ConnectModel {
            context: 1_048_576,
            ..m
        };
        assert_eq!(m2.output(), 65_536);
    }

    /// A file with Kyle's real shape, made-up values; parsing and writing
    /// gives the same bytes, and adding our entries leaves every other
    /// provider and model alone.
    #[test]
    fn opencode_roundtrip_and_only_gimbals_entries_change() {
        let original = "{\n  \"$schema\": \"https://opencode.ai/config.json\",\n  \"provider\": {\n    \"maya\": {\n      \"npm\": \"@ai-sdk/openai-compatible\",\n      \"name\": \"Project Maya (local)\",\n      \"options\": {\n        \"baseURL\": \"http://127.0.0.1:8080/v1\"\n      },\n      \"models\": {\n        \"qwen4-35b-a3b\": {\n          \"name\": \"Qwen4 35B-A3B (Maya, 1M)\",\n          \"tool_call\": true,\n          \"limit\": {\n            \"context\": 1048576,\n            \"output\": 65536\n          }\n        }\n      }\n    },\n    \"maya-q4\": {\n      \"npm\": \"@ai-sdk/openai-compatible\",\n      \"options\": {\n        \"baseURL\": \"http://127.0.0.1:8080/v1\"\n      }\n    }\n  }\n}\n";
        assert!(json_round_trips(original));
        let new = opencode_apply(
            Some(original),
            "http://127.0.0.1:13300/v1",
            "http://127.0.0.1:13300/mcp/opencode",
            &models(),
        )
        .unwrap();
        assert!(new.contains("\"local\": {"));
        assert!(new.contains("Local AI (Gimbal)"));
        assert!(new.contains("\"gimbal\": {"));
        assert!(new.contains("http://127.0.0.1:13300/mcp/opencode"));
        // mahya still there and unchanged
        let v = parse_json(&new).unwrap();
        assert_eq!(
            v["provider"]["maya"]["options"]["baseURL"],
            "http://127.0.0.1:8080/v1"
        );
        assert_eq!(
            v["provider"]["maya-q4"]["options"]["baseURL"],
            "http://127.0.0.1:8080/v1"
        );
        // Every original JSON line appears in the new one (apart from the
        // comma that separates the new provider.local and mcp.servers.gimbal keys).
        for line in original.lines() {
            let trimmed = line.trim_end();
            let present = new.lines().any(|l| {
                l.trim_end() == trimmed
                    || l.trim_end() == format!("{},", trimmed)
                    || l.trim_end() == trimmed.trim_end_matches(',')
            });
            assert!(present, "missing line {line:?}");
        }
        // Reparsing the new file roundtrips too, and returning to the old
        // entries removes only Gimbal's own.
        assert!(json_round_trips(&new));
        let side = opencode_maya_warning(&new).unwrap();
        assert!(side.contains("maya, maya-q4"), "{side}");
    }

    #[test]
    fn comments_fall_back() {
        let with_comments = "{\n  // keep me\n  \"provider\": {}\n}\n";
        assert!(!json_round_trips(with_comments));
        let r = opencode_apply(
            Some(with_comments),
            "http://127.0.0.1:13300/v1",
            "http://127.0.0.1:13300/mcp/opencode",
            &models(),
        );
        assert!(r.is_err());
        assert!(opencode_fallback_reason(Some(with_comments)).is_some());
    }

    #[test]
    fn removing_takes_out_only_gimbals_entries() {
        let original =
            "{\n  \"provider\": {\n    \"other\": {\n      \"name\": \"Other\"\n    }\n  }\n}\n";
        let connected = opencode_apply(
            Some(original),
            "http://127.0.0.1:13300/v1",
            "http://127.0.0.1:13300/mcp/opencode",
            &models(),
        )
        .unwrap();
        let back = opencode_remove(&connected).unwrap();
        let v = parse_json(&back).unwrap();
        assert_eq!(v["provider"]["other"]["name"], "Other");
        assert!(v.pointer("/provider/local").is_none());
        assert!(v.pointer("/mcp/servers/gimbal").is_none());
        assert!(v.get("mcp").is_none());
    }

    #[test]
    fn out_of_date_counts_added_removed_and_context() {
        let old = opencode_local_block(
            "http://127.0.0.1:13300/v1",
            &[
                ConnectModel {
                    name: "a".into(),
                    title: "A".into(),
                    context: 8192,
                    attachment: false,
                },
                ConnectModel {
                    name: "b".into(),
                    title: "B".into(),
                    context: 16_384,
                    attachment: false,
                },
            ],
        );
        let new = opencode_local_block(
            "http://127.0.0.1:13300/v1",
            &[
                ConnectModel {
                    name: "a".into(),
                    title: "A".into(),
                    context: 32_768,
                    attachment: false,
                },
                ConnectModel {
                    name: "c".into(),
                    title: "C".into(),
                    context: 16_384,
                    attachment: false,
                },
            ],
        );
        let c = opencode_changes(&old, &new);
        assert_eq!(c.added, ["c"]);
        assert_eq!(c.removed, ["b"]);
        assert_eq!(c.context_changed, ["a"]);
        assert_eq!(
            c.line("OpenCode").unwrap(),
            "OpenCode's list is out of date: 1 model added, 1 removed, 1 context size changed"
        );
        assert!(opencode_changes(&old, &old).is_empty());
    }

    #[test]
    fn hand_edited_is_seen() {
        let recorded = json!({
            "provider": { "local": opencode_local_block("http://127.0.0.1:13300/v1", &models()) },
            "mcp": { "servers": { "gimbal": opencode_mcp_entry("http://127.0.0.1:13300/mcp/opencode") } },
        });
        let text = opencode_apply(
            Some("{\n  \"provider\": {}\n}\n"),
            "http://127.0.0.1:13300/v1",
            "http://127.0.0.1:13300/mcp/opencode",
            &models(),
        )
        .unwrap();
        // recorded has provider.local but no other providers; text has same local/mcp
        assert!(!opencode_hand_edited(&text, &recorded));
        let edited = text.replace("Local AI (Gimbal)", "My Local");
        assert!(opencode_hand_edited(&edited, &recorded));
    }

    #[test]
    fn connected_json_is_locked_and_keeps_its_fields() {
        let dir = std::env::temp_dir().join(format!("gimbal-connect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("connected.json");
        let (c, _) = Connected::update(&path, |c| {
            c.apps.insert(
                OPENCODE.into(),
                ConnectedApp {
                    at: 1_797_111_724,
                    backup: Some("/tmp/opencode.json.gimbal-20261217-120000".into()),
                    block: Some(json!({"provider":{"local": {}}})),
                    commands: vec![],
                    web_off: None,
                },
            );
        })
        .unwrap();
        assert_eq!(c.schema, 1);
        assert_eq!(Connected::load(&path), c);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"schema\": 1"));
        assert!(text.contains("\"opencode\""));
        assert!(!text.contains("gai-"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_are_gai_base64url_and_sha_is_hex() {
        let k = new_tailnet_key().unwrap();
        assert!(k.starts_with("gai-"));
        assert_eq!(k.len(), 47);
        assert!(
            k[4..]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
        assert_ne!(k, new_tailnet_key().unwrap());
        let h = sha256_hex("gai-test");
        assert!(is_sha256_hex(&h));
        assert_eq!(
            sha256_hex(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
