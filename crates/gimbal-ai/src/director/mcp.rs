// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8's tools address: the director as an MCP server on `/mcp` and
//! `/mcp/<app>` (AI-D18). It is written directly on JSON-RPC, as AI8's
//! decision 1 says, because the director already owns its HTTP loop and the
//! protocol's revisions move faster than an SDK. Both the stateless
//! 2026-07-28 form and the session forms 2025-11-25 and 2025-06-18 are
//! answered on the same address. No session is issued; GET and DELETE are
//! 405.
//!
//! The director's own tools are `web_search`, `read_page` and Camofox's
//! browser tools, each only while something set up backs it. Every shared
//! tool server's tools are offered as `<server>_<tool>`. A key stays in the
//! director; the app only sees the result.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hyper::HeaderMap;
use serde_json::{Value, json};

use super::assistant::{self, Job, ToolDef};
use super::{Director, files, mcp_client, net};
use crate::tools::{self, Tools};

pub const MODERN: &str = "2026-07-28";
pub const VERSIONS: [&str; 3] = ["2026-07-28", "2025-11-25", "2025-06-18"];
pub const LOCAL_REFUSAL: &str =
    "Gimbal's tools don't open pages on this computer or your home network.";
/// AI8c: what the model and the Tools section are told about Firecrawl on
/// this computer (or the person's own).
pub const FIRECRAWL_NOT_RUNNING: &str = "Firecrawl on this computer isn't running. It starts with AI; check its row in Settings → AI & Agents → Tools.";
pub const FIRECRAWL_OWN_NO_ANSWER: &str =
    "Your own Firecrawl didn't answer at its address. Check it in Settings → AI & Agents → Tools.";
pub const FIRECRAWL_LOCAL_PAGES: &str = "Firecrawl on this computer can't open pages on this computer or your home network. Camofox can: set it up in Settings → AI & Agents → Tools.";
pub const MOVED_LOCAL: &str = "That page moved to an address on this computer or your home network, which tools may not open.";
const TOOL_TIMEOUT: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(90);
const BROWSER_TIMEOUT: Duration = Duration::from_secs(60);
const FORWARD_TIMEOUT: Duration = Duration::from_secs(120);

/// Who is calling the tools address: this computer, or the tailnet door
/// (the owner's device, or with the key). Tools called through the tailnet
/// never read pages on this computer or the home network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Local,
    TailnetOwner,
    TailnetKey,
}

impl Access {
    pub fn tailnet(self) -> bool {
        !matches!(self, Access::Local)
    }
    pub fn log_fields(self, fields: &mut Vec<(&'static str, String)>) {
        if self.tailnet() {
            fields.push(("via", "tailnet".into()));
            match self {
                Access::TailnetOwner => fields.push(("login", "owner".into())),
                Access::TailnetKey => fields.push(("key", "yes".into())),
                Access::Local => {}
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum Reply {
    Json(Value),
    Accepted,
    Status(u16, Value),
}

#[derive(Debug, Clone)]
enum Era {
    Modern,
    Legacy,
}

#[derive(Debug, Clone)]
enum Source {
    Own(String),
    Shared { id: String, tool: String },
    Added { id: String, tool: String },
}

impl Source {
    fn own(&self) -> bool {
        matches!(self, Source::Own(_))
    }
}

fn found_tools_allowed(dir: &Director) -> bool {
    dir.tailnet.lock().unwrap().found_tools
}

#[derive(Debug, Clone)]
pub(crate) struct Tool {
    name: String,
    title: String,
    description: String,
    schema: Value,
    annotations: Value,
    source: Source,
}

#[derive(Debug, Default)]
struct ToolOutput {
    text: String,
    structured: Option<Value>,
    /// A shared server's `content` array, given back unchanged (F3).
    content: Option<Value>,
    backend: String,
    is_error: bool,
    local: bool,
    blocked: bool,
}

/// A failed call: a JSON-RPC error's code and message.
#[derive(Debug)]
pub struct CallFail {
    pub code: i64,
    pub message: String,
}

impl CallFail {
    fn args(message: impl Into<String>) -> CallFail {
        CallFail {
            code: -32602,
            message: message.into(),
        }
    }
}

fn text_output(backend: &str, text: String) -> ToolOutput {
    ToolOutput {
        text,
        backend: backend.to_string(),
        ..Default::default()
    }
}

fn error_output(backend: &str, text: String) -> ToolOutput {
    ToolOutput {
        text,
        backend: backend.to_string(),
        is_error: true,
        ..Default::default()
    }
}

/// Decision 6's root-owned switch. Missing or unreadable is off. It is never
/// read from `tools.json` or anything else the person's account can write.
pub fn local_pages_allowed(dir: &Director) -> bool {
    std::fs::read_to_string(&dir.world.ai_tools)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("local_pages")?.as_bool())
        .unwrap_or(false)
}

fn is_local_address(url: &str) -> bool {
    tools::check_public_url(url, Duration::from_secs(5)).is_err_and(|e| e == LOCAL_REFUSAL)
}

/// Checks an address the model asked for and returns it in the form that
/// was checked (F2), plus whether it is on this computer or the home network
/// (for the log). With the administrator's switch on, the check is skipped.
fn guard(dir: &Director, url: &str, tailnet: bool) -> Result<(String, bool), String> {
    let clean = tools::clean_url(url).map_err(|e| match e.as_str() {
        "only http and https" => "Only http and https pages can be opened.".to_string(),
        "a user name or password" => {
            "Gimbal's tools don't open addresses with a user name or password.".to_string()
        }
        _ => "That isn't a web address Gimbal can open.".to_string(),
    })?;
    if !tailnet && local_pages_allowed(dir) {
        let local = is_local_address(&clean);
        Ok((clean, local))
    } else {
        tools::check_public_url(&clean, Duration::from_secs(5))?;
        Ok((clean, false))
    }
}

/// Checks an address Camofox reports (after a redirect, a click, Enter, a
/// script): refused, the tab is closed and forgotten, and the refusal is the
/// answer (F1).
fn check_tab_address(
    dir: &Director,
    app: &str,
    tab: &str,
    url: &str,
    tailnet: bool,
) -> Result<(), String> {
    if !tailnet && local_pages_allowed(dir) {
        return Ok(());
    }
    if tools::check_public_url(url, Duration::from_secs(5)).is_ok() {
        return Ok(());
    }
    camofox_close(dir, app, tab);
    dir.camofox_tabs
        .lock()
        .unwrap()
        .remove(&(app.to_string(), tab.to_string()));
    Err(LOCAL_REFUSAL.to_string())
}

fn default_search_description(backend: &str) -> String {
    match backend {
        "searxng" => "Searches the web with SearXNG on this computer.".into(),
        "tavily" => "Searches the web with Tavily.".into(),
        "brave" => "Searches the web with Brave Search.".into(),
        "exa" => "Searches the web with Exa.".into(),
        "firecrawl" => "Searches the web with Firecrawl.".into(),
        _ => "Searches the web.".into(),
    }
}

fn default_read_description(backend: &str) -> String {
    match backend {
        "firecrawl-local" => "Reads a web page with Firecrawl on this computer.".into(),
        "camofox" => "Reads a web page with Camofox on this computer.".into(),
        "firecrawl" => "Reads a web page with Firecrawl online (uses credits).".into(),
        "tavily" => "Reads a web page with Tavily (uses credits).".into(),
        "exa" => "Reads a web page with Exa (uses credits).".into(),
        _ => "Reads a web page.".into(),
    }
}

fn obj_schema(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required})
}

fn own_tool(name: &str, title: &str, description: String, schema: Value, read_only: bool) -> Tool {
    Tool {
        name: name.to_string(),
        title: title.to_string(),
        description,
        schema,
        annotations: json!({"readOnlyHint": read_only, "openWorldHint": true}),
        source: Source::Own(name.to_string()),
    }
}

fn own_tools(cfg: &Tools) -> Vec<Tool> {
    let mut out = Vec::new();
    if let Some(backend) = cfg.search_backend() {
        let mut t = own_tool(
            "web_search",
            "Web search",
            default_search_description(&backend),
            obj_schema(
                json!({"query":{"type":"string","description":"What to search for."},
                       "max_results":{"type":"integer","minimum":1,"maximum":20,"description":"How many results (default 5)."}}),
                &["query"],
            ),
            true,
        );
        t.source = Source::Own(format!("web_search:{backend}"));
        out.push(t);
    }
    if let Some(backend) = cfg.read_backend() {
        let mut t = own_tool(
            "read_page",
            "Read a web page",
            default_read_description(&backend),
            obj_schema(
                json!({"url":{"type":"string","description":"The http or https address to read."},
                       "offset":{"type":"integer","minimum":0,"description":"Character to start at; a long page says its next offset."}}),
                &["url"],
            ),
            true,
        );
        t.source = Source::Own(format!("read_page:{backend}"));
        out.push(t);
    }
    if cfg.ready("camofox").on {
        let browser = [
            (
                "browser_open",
                "Open a browser page",
                "Opens a page in Camofox and returns its tab id.",
                obj_schema(
                    json!({"url":{"type":"string","description":"The http or https address to open."}}),
                    &["url"],
                ),
                false,
            ),
            (
                "browser_snapshot",
                "Read the browser page",
                "Reads the open page's accessibility snapshot, with element refs to click or type into.",
                obj_schema(
                    json!({"tab":{"type":"string","description":"The tab id from browser_open."},
                           "offset":{"type":"integer","minimum":0,"description":"Character offset for a long snapshot."}}),
                    &["tab"],
                ),
                true,
            ),
            (
                "browser_click",
                "Click in the browser",
                "Clicks an element by its ref from browser_snapshot.",
                obj_schema(
                    json!({"tab":{"type":"string"},"ref":{"type":"string","description":"An element ref, such as e1."},
                           "selector":{"type":"string","description":"A CSS selector instead of a ref."}}),
                    &["tab"],
                ),
                false,
            ),
            (
                "browser_type",
                "Type in the browser",
                "Types text into an element, optionally pressing Enter.",
                obj_schema(
                    json!({"tab":{"type":"string"},"text":{"type":"string"},
                           "ref":{"type":"string"},"selector":{"type":"string"},
                           "press_enter":{"type":"boolean"}}),
                    &["tab", "text"],
                ),
                false,
            ),
            (
                "browser_scroll",
                "Scroll the browser page",
                "Scrolls the open page up, down, left or right.",
                obj_schema(
                    json!({"tab":{"type":"string"},
                           "direction":{"type":"string","enum":["up","down","left","right"]},
                           "amount":{"type":"integer","minimum":1,"maximum":5000}}),
                    &["tab"],
                ),
                false,
            ),
            (
                "browser_back",
                "Go back in the browser",
                "Goes back one page in the tab's history.",
                obj_schema(json!({"tab":{"type":"string"}}), &["tab"]),
                false,
            ),
            (
                "browser_close",
                "Close the browser tab",
                "Closes the tab.",
                obj_schema(json!({"tab":{"type":"string"}}), &["tab"]),
                false,
            ),
        ];
        for (name, title, desc, schema, read_only) in browser {
            out.push(own_tool(name, title, desc.into(), schema, read_only));
        }
    }
    out
}

fn unique_name(name: &str, seen: &mut BTreeSet<String>) -> String {
    if seen.insert(name.to_string()) {
        return name.to_string();
    }
    for n in 2..1000 {
        let suffix = format!("_{n}");
        let mut base = name.to_string();
        base.truncate(64 - suffix.len());
        let candidate = format!("{base}{suffix}");
        if seen.insert(candidate.clone()) {
            return candidate;
        }
    }
    name.to_string()
}

/// The app's tools: its own backed tools plus every shared server's, minus
/// the app's switched-off names. A server that cannot be listed is left out
/// (its Test shows why) rather than breaking the whole list.
pub(crate) fn catalog(dir: &Arc<Director>, app: &str) -> Vec<Tool> {
    catalog_inner(dir, app, false, false)
}

/// Every tool the app could have, including ones it has switched off (the
/// Choose tools… dialog). `all` names it explicitly.
pub(crate) fn catalog_all(dir: &Arc<Director>, app: &str) -> Vec<Tool> {
    catalog_inner(dir, app, true, false)
}

fn catalog_inner(dir: &Arc<Director>, app: &str, all: bool, own_only: bool) -> Vec<Tool> {
    let cfg = dir.tools_config();
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for tool in own_tools(&cfg) {
        if all || cfg.on_for(app, &tool.name) {
            seen.insert(tool.name.clone());
            out.push(tool);
        }
    }
    if own_only {
        return out;
    }
    for shared in &cfg.shared {
        let defs = match mcp_client::tools_for(dir, shared, Duration::from_secs(30)) {
            Ok(d) => d,
            Err(_) => continue,
        };
        for def in defs {
            let original = def.get("name").and_then(Value::as_str).unwrap_or("");
            if original.is_empty() {
                continue;
            }
            let name = unique_name(&tools::tool_name(&shared.id, original), &mut seen);
            if !all && !cfg.on_for(app, &name) {
                continue;
            }
            let description = def
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("{}'s {original} tool.", shared.title));
            let mut annotations = def.get("annotations").cloned().unwrap_or_else(|| json!({}));
            if annotations.get("openWorldHint").is_none() {
                annotations["openWorldHint"] = json!(true);
            }
            out.push(Tool {
                name: name.clone(),
                title: def
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(original)
                    .to_string(),
                description,
                schema: def
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type":"object"})),
                annotations,
                source: Source::Shared {
                    id: shared.id.clone(),
                    tool: original.to_string(),
                },
            });
        }
    }
    for added in &cfg.added {
        let defs = match mcp_client::tools_for_added(dir, added, Duration::from_secs(30)) {
            Ok(d) => d,
            Err(_) => continue,
        };
        for def in defs {
            let original = def.get("name").and_then(Value::as_str).unwrap_or("");
            if original.is_empty() {
                continue;
            }
            let name = unique_name(&tools::tool_name(&added.id, original), &mut seen);
            if !all && !cfg.on_for(app, &name) {
                continue;
            }
            let description = def
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("{}'s {original} tool.", added.title));
            let mut annotations = def.get("annotations").cloned().unwrap_or_else(|| json!({}));
            if annotations.get("openWorldHint").is_none() {
                annotations["openWorldHint"] = json!(true);
            }
            out.push(Tool {
                name: name.clone(),
                title: def
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(original)
                    .to_string(),
                description,
                schema: def
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type":"object"})),
                annotations,
                source: Source::Added {
                    id: added.id.clone(),
                    tool: original.to_string(),
                },
            });
        }
    }
    out
}

fn tools_json(dir: &Arc<Director>, app: &str, modern: bool, access: Access) -> Value {
    let own_only = access.tailnet() && !found_tools_allowed(dir);
    let list: Vec<Value> = catalog_inner(dir, app, false, own_only)
        .into_iter()
        .map(|t| {
            json!({"name":t.name,"title":t.title,"description":t.description,
                   "inputSchema":t.schema,"annotations":t.annotations})
        })
        .collect();
    let mut result = json!({"tools": list});
    if modern {
        result["resultType"] = json!("complete");
    }
    result
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn result(id: Value, mut result: Value, modern: bool) -> Value {
    if modern {
        result["resultType"] = json!("complete");
        // The 2026-07-28 results carry how long they may be cached (the
        // apps in use today check for both fields).
        if result.get("ttlMs").is_none() {
            result["ttlMs"] = json!(60_000);
        }
        if result.get("cacheScope").is_none() {
            result["cacheScope"] = json!("private");
        }
    }
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn discover(id: Value) -> Value {
    let server_info = json!({"name":"gimbal-ai","version":env!("CARGO_PKG_VERSION")});
    result(
        id,
        json!({"supportedVersions": VERSIONS,
               "capabilities": {"tools": {}},
               // The 2026-07-28 shape, and the plain field older readers
               // and this brief look for.
               "_meta": {"io.modelcontextprotocol/serverInfo": server_info},
               "serverInfo": server_info}),
        true,
    )
}

fn initialize(id: Value, params: &Value, dir: &Director) -> Value {
    let asked = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(LEGACY);
    let negotiated = match asked {
        "2025-06-18" => "2025-06-18",
        _ => LEGACY,
    };
    result(
        id,
        json!({"protocolVersion": negotiated,
               "capabilities": {"tools": {}},
               "serverInfo": {"name":"gimbal-ai","version":dir.version},
               "instructions": "Gimbal's tools: web search, reading pages and a browser."}),
        false,
    )
}

const LEGACY: &str = "2025-11-25";

/// The MCP POST. `app` is "other" for `/mcp`, or the known app in
/// `/mcp/<app>`; the HTTP layer has already checked Host and Origin.
pub async fn post(dir: Arc<Director>, app: &str, headers: &HeaderMap, body: &[u8]) -> Reply {
    post_for(dir, app, None, headers, body, Access::Local).await
}

/// `post`, for `/mcp/gimbal` too: `job` is the running question whose
/// token the request carried (the HTTP layer refuses `/mcp/gimbal`
/// without one).
pub async fn post_for(
    dir: Arc<Director>,
    app: &str,
    job: Option<Arc<Job>>,
    headers: &HeaderMap,
    body: &[u8],
    access: Access,
) -> Reply {
    let v: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => {
            return Reply::Status(400, error(Value::Null, -32700, "That isn't valid JSON."));
        }
    };
    if v.is_array() {
        return Reply::Status(
            400,
            error(Value::Null, -32600, "One request at a time, please."),
        );
    }
    let Some(obj) = v.as_object() else {
        return Reply::Status(
            400,
            error(Value::Null, -32600, "That isn't a JSON-RPC request."),
        );
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Reply::Status(
            400,
            error(
                obj.get("id").cloned().unwrap_or(Value::Null),
                -32600,
                "jsonrpc must be \"2.0\".",
            ),
        );
    }
    let method = obj.get("method").and_then(Value::as_str).unwrap_or("");
    let id = obj.get("id").cloned();
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
    let header_version = headers
        .get("MCP-Protocol-Version")
        .and_then(|h| h.to_str().ok())
        .map(str::to_string);
    if let Some(v) = &header_version
        && !VERSIONS.contains(&v.as_str())
    {
        return Reply::Status(
            400,
            json!({"jsonrpc":"2.0","id":id.clone().unwrap_or(Value::Null),
                   "error":{"code":-32022,"message":"Unsupported protocol version",
                            "data":{"supported":VERSIONS,"requested":v}}}),
        );
    }
    let modern_meta = params
        .get("_meta")
        .and_then(|m| m.get("io.modelcontextprotocol/protocolVersion"))
        .and_then(Value::as_str)
        .is_some_and(|v| v == MODERN);
    let era = if method == "initialize"
        || method.starts_with("notifications/")
        || header_version
            .as_deref()
            .is_some_and(|v| v.starts_with("2025-"))
    {
        Era::Legacy
    } else if modern_meta
        || header_version.as_deref() == Some(MODERN)
        || method == "server/discover"
    {
        Era::Modern
    } else {
        Era::Legacy
    };
    if let Era::Modern = era {
        if let Some(hm) = headers.get("Mcp-Method").and_then(|h| h.to_str().ok())
            && hm != method
        {
            return Reply::Status(
                400,
                error(
                    id.clone().unwrap_or(Value::Null),
                    -32020,
                    "Mcp-Method doesn't match the request.",
                ),
            );
        }
        if method == "tools/call"
            && let Some(hn) = headers.get("Mcp-Name").and_then(|h| h.to_str().ok())
            && params.get("name").and_then(Value::as_str) != Some(hn)
        {
            return Reply::Status(
                400,
                error(
                    id.clone().unwrap_or(Value::Null),
                    -32020,
                    "Mcp-Name doesn't match the request.",
                ),
            );
        }
    }
    let Some(id) = id else {
        // Notifications, including notifications/initialized.
        return Reply::Accepted;
    };
    if method.starts_with("notifications/") {
        return Reply::Accepted;
    }
    match method {
        "server/discover" => Reply::Json(discover(id)),
        "initialize" => Reply::Json(initialize(id, &params, &dir)),
        "ping" => Reply::Json(result(id, json!({}), matches!(era, Era::Modern))),
        "tools/list" if job.is_some() => {
            let job = job.clone().expect("checked");
            let modern = matches!(era, Era::Modern);
            let list: Vec<Value> = gimbal_tools(&dir, &job)
                .await
                .into_iter()
                .map(|t| json!({"name":t.name,"description":t.description,"inputSchema":t.schema}))
                .collect();
            let mut r = json!({"tools": list});
            if modern {
                r["resultType"] = json!("complete");
            }
            Reply::Json(result(id, r, modern))
        }
        "tools/list" => {
            let d = dir.clone();
            let app = app.to_string();
            let modern = matches!(era, Era::Modern);
            let list = tokio::task::spawn_blocking(move || tools_json(&d, &app, modern, access))
                .await
                .unwrap_or_else(|_| json!({"tools": []}));
            Reply::Json(result(id, list, modern))
        }
        "tools/call" => {
            let name = match params.get("name").and_then(Value::as_str) {
                Some(n) => n.to_string(),
                None => {
                    return Reply::Json(error(id, -32602, "tools/call needs a tool name."));
                }
            };
            let args = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(v) if v.is_object() => v.clone(),
                Some(_) => {
                    return Reply::Json(error(id, -32602, "A tool's arguments must be an object."));
                }
            };
            let modern = matches!(era, Era::Modern);
            if let Some(job) = &job {
                let (text, is_error) = call_for_job(&dir, job, &name, args).await;
                return Reply::Json(result(
                    id,
                    json!({"content":[{"type":"text","text":text}],"isError":is_error}),
                    modern,
                ));
            }
            let cfg = dir.tools_config();
            if !cfg.on_for(app, &name) {
                return Reply::Json(error(id, -32602, &format!("Unknown tool: {name}")));
            }
            match call(&dir, app, &name, args, access).await {
                Ok(out) => {
                    let content = out
                        .content
                        .unwrap_or_else(|| json!([{"type":"text","text":out.text}]));
                    let mut r = json!({"content":content,"isError":out.is_error});
                    if let Some(s) = out.structured {
                        r["structuredContent"] = s;
                    }
                    Reply::Json(result(id, r, modern))
                }
                Err(f) => Reply::Json(error(id, f.code, &f.message)),
            }
        }
        _ => Reply::Json(error(id, -32601, &format!("Method not found: {method}"))),
    }
}

async fn call(
    dir: &Arc<Director>,
    app: &str,
    name: &str,
    args: Value,
    access: Access,
) -> Result<ToolOutput, CallFail> {
    let cfg = dir.tools_config();
    let own_only = access.tailnet() && !found_tools_allowed(dir);
    let tool = match catalog_inner(dir, app, false, own_only)
        .into_iter()
        .find(|t| t.name == name)
    {
        Some(t) => t,
        None => {
            if own_only
                && catalog_inner(dir, app, false, false)
                    .into_iter()
                    .any(|t| t.name == name && !t.source.own())
            {
                let mut fields = vec![
                    ("app", app.to_string()),
                    ("tool", name.to_string()),
                    ("answered", "-".to_string()),
                    ("ms", "0".to_string()),
                    ("ok", "error".to_string()),
                    ("refused", "found_tools".to_string()),
                ];
                access.log_fields(&mut fields);
                dir.log("tool", &fields);
            }
            return Err(CallFail::args(format!("Unknown tool: {name}")));
        }
    };
    let started = Instant::now();
    let out = match &tool.source {
        Source::Shared { id, tool } => {
            let shared = cfg
                .shared_named(id)
                .cloned()
                .ok_or_else(|| CallFail::args("That tool isn't shared any more."))?;
            let id = id.clone();
            let tool = tool.clone();
            let args2 = args.clone();
            let d = dir.clone();
            let backend = id.clone();
            match tokio::task::spawn_blocking(move || {
                mcp_client::call(&d, &shared, &tool, args2, FORWARD_TIMEOUT)
            })
            .await
            {
                Ok(Ok(v)) => {
                    let mut out = ToolOutput {
                        backend: id,
                        ..Default::default()
                    };
                    // The server's content goes back as it came: pictures,
                    // audio, resource links and embedded resources too.
                    out.content = Some(v.get("content").cloned().unwrap_or_else(|| json!([])));
                    out.text = out
                        .content
                        .as_ref()
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|c| c.get("text").and_then(Value::as_str))
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default();
                    out.structured = v.get("structuredContent").cloned();
                    out.is_error = v.get("isError").and_then(Value::as_bool).unwrap_or(false);
                    out
                }
                Ok(Err(e)) => error_output(&backend, e),
                Err(_) => error_output(&backend, "The tool call stopped unexpectedly.".into()),
            }
        }
        Source::Added { id, tool } => {
            let added = cfg
                .added_named(id)
                .cloned()
                .ok_or_else(|| CallFail::args("That tool was removed."))?;
            let id = id.clone();
            let tool = tool.clone();
            let args2 = args.clone();
            let d = dir.clone();
            let backend = id.clone();
            match tokio::task::spawn_blocking(move || {
                mcp_client::call_added(&d, &added, &tool, args2, FORWARD_TIMEOUT)
            })
            .await
            {
                Ok(answer) => match answer.result {
                    Ok(v) => {
                        let mut out = ToolOutput {
                            backend: id,
                            blocked: answer.blocked_local,
                            ..Default::default()
                        };
                        out.content = Some(v.get("content").cloned().unwrap_or_else(|| json!([])));
                        out.text = out
                            .content
                            .as_ref()
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(|c| c.get("text").and_then(Value::as_str))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                            .unwrap_or_default();
                        out.structured = v.get("structuredContent").cloned();
                        out.is_error = v.get("isError").and_then(Value::as_bool).unwrap_or(false);
                        out
                    }
                    Err(e) => {
                        let mut o = error_output(&backend, e);
                        o.blocked = answer.blocked_local;
                        o
                    }
                },
                Err(_) => error_output(&backend, "The tool call stopped unexpectedly.".into()),
            }
        }
        Source::Own(kind) => call_own(dir, app, kind, &args, access).await?,
    };
    let ms = started.elapsed().as_millis();
    let code = if out.is_error { "error" } else { "ok" };
    let mut fields = vec![
        ("app", app.to_string()),
        ("tool", name.to_string()),
        ("answered", out.backend.clone()),
        ("ms", ms.to_string()),
        ("ok", code.to_string()),
    ];
    if out.local {
        fields.push(("local", "true".into()));
    }
    if out.blocked {
        fields.push(("blocked", "local".into()));
    }
    access.log_fields(&mut fields);
    dir.log("tool", &fields);
    Ok(out)
}

async fn call_own(
    dir: &Arc<Director>,
    app: &str,
    kind: &str,
    args: &Value,
    access: Access,
) -> Result<ToolOutput, CallFail> {
    let (base, backend) = kind.split_once(':').unwrap_or((kind, kind));
    match base {
        "web_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .filter(|q| !q.trim().is_empty())
                .ok_or_else(|| CallFail::args("web_search needs a query."))?;
            let n = args
                .get("max_results")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 20) as usize;
            let d = dir.clone();
            let q = query.to_string();
            let backend = backend.to_string();
            let run_backend = backend.clone();
            Ok(
                match tokio::task::spawn_blocking(move || search(&d, &run_backend, &q, n)).await {
                    Ok(Ok(results)) => {
                        let text = results
                            .iter()
                            .enumerate()
                            .map(|(i, r)| {
                                format!("{}. {}\n{}\n{}", i + 1, r.title, r.url, r.snippet)
                            })
                            .collect::<Vec<_>>()
                            .join("\n\n");
                        let structured = json!({"results": results.iter().map(|r| json!({
                        "title":r.title,"url":r.url,"snippet":r.snippet
                    })).collect::<Vec<_>>()});
                        ToolOutput {
                            text: if text.is_empty() {
                                "No results.".into()
                            } else {
                                text
                            },
                            structured: Some(structured),
                            backend: backend.to_string(),
                            ..Default::default()
                        }
                    }
                    Ok(Err(e)) => error_output(&backend, e),
                    Err(_) => error_output(&backend, "The search stopped unexpectedly.".into()),
                },
            )
        }
        "read_page" => {
            let url = args
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| CallFail::args("read_page needs a URL."))?
                .to_string();
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let d = dir.clone();
            let app = app.to_string();
            let backend = backend.to_string();
            let run_backend = backend.clone();
            // The guard's DNS lookup runs away from the async workers too.
            let tailnet = access.tailnet();
            let work = move || -> Result<(Page, bool, String), String> {
                let (url, local) = guard(&d, &url, tailnet)?;
                let (page, used) = read_routed(&d, &app, &run_backend, &url, local, tailnet)?;
                Ok((page, local, used))
            };
            Ok(match tokio::task::spawn_blocking(work).await {
                Ok(Ok((page, local, used))) => {
                    let backend = used;
                    let total = page.text.chars().count();
                    let chunk: String = page.text.chars().skip(offset).take(40_000).collect();
                    let end = offset.saturating_add(chunk.chars().count()).min(total);
                    let mut text = chunk.clone();
                    if end < total {
                        text.push_str(&format!(
                            "\n\n[Stopped at character {end} of {total}. Call read_page with offset {end} to continue.]"
                        ));
                    } else if offset > 0 {
                        text.push_str(&format!("\n\n[Characters {offset}–{total} of {total}.]"));
                    }
                    let mut out = text_output(&backend, text);
                    // The structured answer holds everything the text does
                    // (Claude Code shows it in place of the text).
                    out.structured = Some(json!({"title":page.title,"url":page.url,
                        "text":chunk,"offset":offset,"total":total,
                        "next_offset":(end < total).then_some(end)}));
                    out.local = local;
                    out
                }
                Ok(Err(e)) => error_output(&backend, e),
                Err(_) => error_output(&backend, "Reading the page stopped unexpectedly.".into()),
            })
        }
        _ if base.starts_with("browser_") => {
            let backend = "camofox".to_string();
            if base != "browser_open" && args.get("tab").and_then(Value::as_str).is_none() {
                return Err(CallFail::args(format!(
                    "{base} needs the tab id from browser_open."
                )));
            }
            if base == "browser_open" && args.get("url").and_then(Value::as_str).is_none() {
                return Err(CallFail::args("browser_open needs a URL."));
            }
            let mut args = args.clone();
            let d = dir.clone();
            let app = app.to_string();
            let op = base.to_string();
            let tailnet = access.tailnet();
            let work = move || -> Result<(ToolOutput, bool), String> {
                let mut local = false;
                if op == "browser_open" {
                    let url = args.get("url").and_then(Value::as_str).unwrap_or("");
                    let (clean, l) = guard(&d, url, tailnet)?;
                    args["url"] = json!(clean);
                    local = l;
                }
                browser(&d, &app, &op, &args, tailnet).map(|out| (out, local))
            };
            Ok(match tokio::task::spawn_blocking(work).await {
                Ok(Ok((mut out, local))) => {
                    out.local = local;
                    out
                }
                Ok(Err(e)) => error_output(&backend, e),
                Err(_) => error_output(&backend, "The browser action stopped unexpectedly.".into()),
            })
        }
        _ => Err(CallFail::args("That tool isn't available.")),
    }
}

// --------------------------------------------------------------- backends

#[derive(Debug, Clone)]
struct SearchResult {
    title: String,
    url: String,
    snippet: String,
}

fn provider_error(name: &str, status: u16, body: &Value, key: Option<&str>) -> String {
    let detail = body
        .get("detail")
        .and_then(|d| d.get("error"))
        .and_then(Value::as_str)
        .or_else(|| body.get("error").and_then(Value::as_str))
        .or_else(|| body.get("message").and_then(Value::as_str))
        .unwrap_or("");
    let detail = tools::redact(detail, key);
    let detail: String = detail.chars().take(200).collect();
    match status {
        401 | 403 => format!("{name} refused the key: check it in Gimbal Manager → AI → Tools."),
        402 | 429 | 432 | 433 => {
            if detail.is_empty() {
                format!("{name} is at its limit or out of credit.")
            } else {
                format!("{name} is at its limit or out of credit: {detail}")
            }
        }
        _ if status >= 500 => format!("{name} isn't working right now (HTTP {status})."),
        _ => {
            if detail.is_empty() {
                format!("{name} couldn't answer (HTTP {status}).")
            } else {
                format!("{name} couldn't answer (HTTP {status}): {detail}")
            }
        }
    }
}

fn api_headers(kind: &str, key: &str) -> BTreeMap<String, String> {
    let mut h = BTreeMap::new();
    match kind {
        "brave" => {
            h.insert("X-Subscription-Token".into(), key.to_string());
        }
        "exa" => {
            h.insert("x-api-key".into(), key.to_string());
        }
        _ => {
            h.insert("Authorization".into(), format!("Bearer {key}"));
        }
    }
    h
}

fn key_for(dir: &Director, id: &str, name: &str) -> Result<String, String> {
    dir.tool_key(id, name).ok_or_else(|| {
        format!("{name}'s key is missing from the keyring. Add it in Gimbal Manager → AI → Tools.")
    })
}

fn search(
    dir: &Director,
    backend: &str,
    query: &str,
    n: usize,
) -> Result<Vec<SearchResult>, String> {
    match backend {
        "searxng" => {
            let url = format!(
                "{}/search?q={}&format=json",
                dir.world.endpoints.searxng,
                encode(query)
            );
            let (status, body) = net::json("GET", &url, &BTreeMap::new(), None, TOOL_TIMEOUT)
                .map_err(|_| {
                    "SearXNG didn't answer. Start it in Gimbal Manager → AI → Tools.".to_string()
                })?;
            if status != 200 {
                return Err(format!("SearXNG couldn't search (HTTP {status})."));
            }
            Ok(body
                .get("results")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(n)
                .filter_map(|r| {
                    Some(SearchResult {
                        title: r.get("title")?.as_str()?.to_string(),
                        url: r.get("url")?.as_str()?.to_string(),
                        snippet: r
                            .get("content")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect())
        }
        "tavily" => {
            let key = key_for(dir, "tavily", "TAVILY_API_KEY")?;
            let body = json!({"query":query,"max_results":n});
            let (status, v) = net::json(
                "POST",
                &format!("{}/search", dir.world.endpoints.tavily),
                &api_headers("tavily", &key),
                Some(&body),
                TOOL_TIMEOUT,
            )
            .map_err(|_| "Tavily didn't answer.".to_string())?;
            if status != 200 {
                return Err(provider_error("Tavily", status, &v, Some(&key)));
            }
            Ok(v.get("results")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(n)
                .filter_map(|r| {
                    Some(SearchResult {
                        title: r.get("title")?.as_str()?.to_string(),
                        url: r.get("url")?.as_str()?.to_string(),
                        snippet: r
                            .get("content")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect())
        }
        "brave" => {
            let key = key_for(dir, "brave", "BRAVE_API_KEY")?;
            let url = format!(
                "{}/res/v1/web/search?q={}&count={n}&text_decorations=false",
                dir.world.endpoints.brave,
                encode(query)
            );
            let (status, v) =
                net::json("GET", &url, &api_headers("brave", &key), None, TOOL_TIMEOUT)
                    .map_err(|_| "Brave Search didn't answer.".to_string())?;
            if status != 200 {
                return Err(provider_error("Brave Search", status, &v, Some(&key)));
            }
            Ok(v.get("web")
                .and_then(|w| w.get("results"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(n)
                .filter_map(|r| {
                    Some(SearchResult {
                        title: r.get("title")?.as_str()?.to_string(),
                        url: r.get("url")?.as_str()?.to_string(),
                        snippet: r
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect())
        }
        "exa" => {
            let key = key_for(dir, "exa", "EXA_API_KEY")?;
            let body = json!({"query":query,"numResults":n,
                              "contents":{"text":{"maxCharacters":600}}});
            let (status, v) = net::json(
                "POST",
                &format!("{}/search", dir.world.endpoints.exa),
                &api_headers("exa", &key),
                Some(&body),
                TOOL_TIMEOUT,
            )
            .map_err(|_| "Exa didn't answer.".to_string())?;
            if status != 200 {
                return Err(provider_error("Exa", status, &v, Some(&key)));
            }
            Ok(v.get("results")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(n)
                .filter_map(|r| {
                    Some(SearchResult {
                        title: r
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        url: r.get("url")?.as_str()?.to_string(),
                        snippet: r
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect())
        }
        "firecrawl" => {
            let key = key_for(dir, "firecrawl", "FIRECRAWL_API_KEY")?;
            let body = json!({"query":query,"limit":n});
            let (status, v) = net::json(
                "POST",
                &format!("{}/v2/search", dir.world.endpoints.firecrawl),
                &api_headers("firecrawl", &key),
                Some(&body),
                TOOL_TIMEOUT,
            )
            .map_err(|_| "Firecrawl didn't answer.".to_string())?;
            if status != 200 {
                return Err(provider_error("Firecrawl", status, &v, Some(&key)));
            }
            Ok(v.get("data")
                .and_then(|d| d.get("web"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(n)
                .filter_map(|r| {
                    Some(SearchResult {
                        title: r
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        url: r.get("url")?.as_str()?.to_string(),
                        snippet: r
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect())
        }
        _ => Err("That search tool isn't set up.".into()),
    }
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Debug, Clone)]
struct Page {
    title: String,
    url: String,
    text: String,
}

/// AI8c: with the administrator's local-pages switch on, a page on this
/// computer or the home network can't go to Gimbal's own Firecrawl (in
/// Docker, "this computer" is the container, and its browser refuses them
/// anyway): Camofox reads it when it's set up. The person's own Firecrawl
/// gets it as it is. Answers the page and the backend that read it.
fn read_routed(
    dir: &Director,
    app: &str,
    backend: &str,
    url: &str,
    local: bool,
    tailnet: bool,
) -> Result<(Page, String), String> {
    if local && backend == tools::FIRECRAWL_LOCAL {
        let cfg = dir.tools_config();
        let gimbals = cfg
            .ready(tools::FIRECRAWL_LOCAL)
            .url
            .is_some_and(|u| u.starts_with("unix:"));
        if gimbals {
            if cfg.ready("camofox").on {
                return camofox_read(dir, app, url, tailnet).map(|p| (p, "camofox".to_string()));
            }
            return Err(FIRECRAWL_LOCAL_PAGES.to_string());
        }
    }
    read(dir, app, backend, url, tailnet).map(|p| (p, backend.to_string()))
}

fn read(
    dir: &Director,
    app: &str,
    backend: &str,
    url: &str,
    tailnet: bool,
) -> Result<Page, String> {
    match backend {
        "camofox" => camofox_read(dir, app, url, tailnet),
        tools::FIRECRAWL_LOCAL => firecrawl_local_read(dir, url, tailnet),
        "firecrawl" => {
            let key = key_for(dir, "firecrawl", "FIRECRAWL_API_KEY")?;
            firecrawl_scrape(
                &format!("{}/v2/scrape", dir.world.endpoints.firecrawl),
                url,
                &api_headers("firecrawl", &key),
                Some(&key),
                "Firecrawl",
                "Firecrawl didn't answer.",
            )
        }
        "tavily" => {
            let key = key_for(dir, "tavily", "TAVILY_API_KEY")?;
            let body = json!({"urls":[url]});
            let (status, v) = net::json(
                "POST",
                &format!("{}/extract", dir.world.endpoints.tavily),
                &api_headers("tavily", &key),
                Some(&body),
                READ_TIMEOUT,
            )
            .map_err(|_| "Tavily didn't answer.".to_string())?;
            if status != 200 {
                return Err(provider_error("Tavily", status, &v, Some(&key)));
            }
            let r = v
                .get("results")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .ok_or("Tavily couldn't read that page.")?;
            Ok(Page {
                title: r
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                url: r
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or(url)
                    .to_string(),
                text: r
                    .get("raw_content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            })
        }
        "exa" => {
            let key = key_for(dir, "exa", "EXA_API_KEY")?;
            let body = json!({"urls":[url],"text":{"maxCharacters":200_000}});
            let (status, v) = net::json(
                "POST",
                &format!("{}/contents", dir.world.endpoints.exa),
                &api_headers("exa", &key),
                Some(&body),
                READ_TIMEOUT,
            )
            .map_err(|_| "Exa didn't answer.".to_string())?;
            if status != 200 {
                return Err(provider_error("Exa", status, &v, Some(&key)));
            }
            let r = v
                .get("results")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .ok_or("Exa couldn't read that page.")?;
            Ok(Page {
                title: r
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                url: r
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or(url)
                    .to_string(),
                text: r
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            })
        }
        _ => Err("That page reader isn't set up.".into()),
    }
}

/// AI8c: Firecrawl on this computer (`unix:` its gate's socket) or the
/// person's own (an `http(s)://` address). Only an own Firecrawl gets a key,
/// its own (`firecrawl-local`/`FIRECRAWL_API_KEY`): online Firecrawl's key
/// never goes anywhere but Firecrawl's own servers. Where the page ended up
/// is checked too: a second check behind the stand-in's guard, and the only
/// one for an own Firecrawl.
fn firecrawl_local_read(dir: &Director, url: &str, tailnet: bool) -> Result<Page, String> {
    let base = dir
        .tools_config()
        .ready(tools::FIRECRAWL_LOCAL)
        .url
        .ok_or("Firecrawl on this computer isn't set up.")?;
    let own = !base.starts_with("unix:");
    let key = if own {
        dir.tool_key(tools::FIRECRAWL_LOCAL, "FIRECRAWL_API_KEY")
    } else {
        None
    };
    let headers = key
        .as_deref()
        .map(|k| api_headers("firecrawl", k))
        .unwrap_or_default();
    let (name, no_answer) = if own {
        ("Your Firecrawl", FIRECRAWL_OWN_NO_ANSWER)
    } else {
        ("Firecrawl on this computer", FIRECRAWL_NOT_RUNNING)
    };
    let page = firecrawl_scrape(
        &format!("{}/v2/scrape", base.trim_end_matches('/')),
        url,
        &headers,
        key.as_deref(),
        name,
        no_answer,
    )?;
    if (tailnet || !local_pages_allowed(dir)) && is_local_address(&page.url) {
        return Err(MOVED_LOCAL.to_string());
    }
    Ok(page)
}

fn firecrawl_scrape(
    endpoint: &str,
    url: &str,
    headers: &BTreeMap<String, String>,
    key: Option<&str>,
    name: &str,
    no_answer: &str,
) -> Result<Page, String> {
    let body = json!({"url":url,"formats":["markdown"],"onlyMainContent":true});
    let (status, v) = net::json("POST", endpoint, headers, Some(&body), READ_TIMEOUT)
        .map_err(|_| no_answer.to_string())?;
    if status != 200 {
        // Firecrawl names a page it couldn't read (not a fault of its own).
        match v.get("code").and_then(Value::as_str) {
            Some("SCRAPE_ALL_ENGINES_FAILED") => {
                return Err(format!(
                    "{name} couldn't read that page: the address may be wrong, or the site didn't answer."
                ));
            }
            Some("SCRAPE_TIMEOUT") => {
                return Err(format!(
                    "{name} gave up on that page: it took too long to load."
                ));
            }
            _ => return Err(provider_error(name, status, &v, key)),
        }
    }
    let data = v
        .get("data")
        .ok_or_else(|| format!("{name} couldn't read that page."))?;
    let meta = data.get("metadata");
    let text = data
        .get("markdown")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if text.is_empty() {
        // Firecrawl answers 200 with the page's own failure in metadata.
        let error = meta
            .and_then(|m| m.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if error.contains("navigation to private/internal") {
            return Err(MOVED_LOCAL.to_string());
        }
        if error.contains("private/internal") {
            return Err(LOCAL_REFUSAL.to_string());
        }
        let code = meta
            .and_then(|m| m.get("statusCode"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if code >= 400 {
            return Err(format!(
                "{name} couldn't read that page: the site answered {code}."
            ));
        }
    }
    // `url` is where the page ended up after redirects; `sourceURL` is only
    // the address asked for.
    let final_url = meta
        .and_then(|m| m.get("url").or_else(|| m.get("sourceURL")))
        .and_then(Value::as_str)
        .unwrap_or(url)
        .to_string();
    Ok(Page {
        title: meta
            .and_then(|m| m.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        url: final_url,
        text,
    })
}

// ---------------------------------------------------------------- camofox

fn camofox_url(dir: &Director, path: &str) -> String {
    format!("{}{path}", dir.world.endpoints.camofox)
}

fn camofox_user(app: &str) -> String {
    format!("gimbal-{app}")
}

/// Camofox's own key, when its first start made one (F8): every request
/// but `/health` carries it, so a web page in the person's browser can't
/// drive it through DNS rebinding.
fn camofox_headers(dir: &Director) -> BTreeMap<String, String> {
    let mut h = BTreeMap::new();
    if let Ok(key) = std::fs::read_to_string(dir.world.dirs.camofox_access_key()) {
        let key = key.trim();
        if !key.is_empty() {
            h.insert("Authorization".to_string(), format!("Bearer {key}"));
        }
    }
    h
}

fn camofox_request(
    dir: &Director,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<Value, String> {
    let (status, v) = net::json(
        method,
        &camofox_url(dir, path),
        &camofox_headers(dir),
        body,
        timeout,
    )
    .map_err(|_| "Camofox didn't answer. Start it in Gimbal Manager → AI → Tools.".to_string())?;
    if status >= 400 {
        let reason = v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the browser couldn't do that");
        return Err(format!("Camofox: {reason}."));
    }
    Ok(v)
}

fn camofox_close(dir: &Director, app: &str, tab: &str) {
    let path = format!(
        "/tabs/{}?userId={}",
        encode(tab),
        encode(&camofox_user(app))
    );
    let _ = net::request(
        "DELETE",
        &camofox_url(dir, &path),
        &camofox_headers(dir),
        None,
        Duration::from_secs(10),
    );
}

fn camofox_read(dir: &Director, app: &str, url: &str, tailnet: bool) -> Result<Page, String> {
    let user = camofox_user(app);
    let opened = camofox_request(
        dir,
        "POST",
        "/tabs",
        Some(&json!({"userId":user,"sessionKey":"gimbal-read","url":url})),
        READ_TIMEOUT,
    )?;
    let tab = opened
        .get("tabId")
        .and_then(Value::as_str)
        .ok_or("Camofox didn't give a tab id.")?
        .to_string();
    let finish = |page: Result<Page, String>| {
        camofox_close(dir, app, &tab);
        page
    };
    let final_url = opened
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or(url)
        .to_string();
    // `check_tab_address` closes and forgets the tab when it refuses.
    check_tab_address(dir, app, &tab, &final_url, tailnet)?;
    let expression = "({title: document.title, text: document.body ? document.body.innerText : '', url: location.href})";
    let v = match camofox_request(
        dir,
        "POST",
        &format!("/tabs/{}/evaluate", encode(&tab)),
        Some(&json!({"userId":camofox_user(app),"expression":expression,"timeoutMs":30_000})),
        READ_TIMEOUT,
    ) {
        Ok(v) => v,
        Err(e) => return finish(Err(e)),
    };
    let result = v.get("result").cloned().unwrap_or(Value::Null);
    let result = match result {
        Value::String(s) => serde_json::from_str(&s).unwrap_or(Value::Null),
        other => other,
    };
    // The page may have moved on since it opened (a script or a meta
    // refresh): its last address is checked before its text is given back.
    let last_url = result
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or(&final_url)
        .to_string();
    check_tab_address(dir, app, &tab, &last_url, tailnet)?;
    finish(Ok(Page {
        title: result
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        url: last_url,
        text: result
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    }))
}

fn browser(
    dir: &Director,
    app: &str,
    op: &str,
    args: &Value,
    tailnet: bool,
) -> Result<ToolOutput, String> {
    let user = camofox_user(app);
    let tab = args.get("tab").and_then(Value::as_str).unwrap_or("");
    if op != "browser_open" && tab.is_empty() {
        return Err("That browser tool needs the tab id from browser_open.".into());
    }
    match op {
        "browser_open" => {
            let url = args
                .get("url")
                .and_then(Value::as_str)
                .ok_or("browser_open needs a URL.")?;
            let opened = camofox_request(
                dir,
                "POST",
                "/tabs",
                Some(&json!({"userId":user,"sessionKey":"gimbal-browser","url":url})),
                BROWSER_TIMEOUT,
            )?;
            let tab = opened
                .get("tabId")
                .and_then(Value::as_str)
                .ok_or("Camofox didn't give a tab id.")?
                .to_string();
            let final_url = opened
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or(url)
                .to_string();
            check_tab_address(dir, app, &tab, &final_url, tailnet)?;
            dir.camofox_tabs
                .lock()
                .unwrap()
                .insert((app.to_string(), tab.clone()), Instant::now());
            Ok(ToolOutput {
                text: format!("Opened tab {tab}: {final_url}"),
                structured: Some(json!({"tab_id":tab,"url":final_url})),
                backend: "camofox".into(),
                ..Default::default()
            })
        }
        "browser_snapshot" => {
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0);
            let v = camofox_request(
                dir,
                "GET",
                &format!(
                    "/tabs/{}/snapshot?userId={}&offset={offset}",
                    encode(tab),
                    encode(&user)
                ),
                None,
                BROWSER_TIMEOUT,
            )?;
            if let Some(u) = v.get("url").and_then(Value::as_str)
                && let Err(e) = check_tab_address(dir, app, tab, u, tailnet)
            {
                return Err(e);
            }
            touch(dir, app, tab);
            let snapshot = v
                .get("snapshot")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut out = text_output("camofox", snapshot.clone());
            out.structured = Some(json!({"url":v.get("url"),"snapshot":snapshot,
                "truncated":v.get("truncated"),"next_offset":v.get("nextOffset")}));
            Ok(out)
        }
        "browser_click" => {
            let mut body = json!({"userId":user});
            if let Some(r) = args.get("ref") {
                body["ref"] = r.clone();
            }
            if let Some(s) = args.get("selector") {
                body["selector"] = s.clone();
            }
            let v = camofox_request(
                dir,
                "POST",
                &format!("/tabs/{}/click", encode(tab)),
                Some(&body),
                BROWSER_TIMEOUT,
            )?;
            touch(dir, app, tab);
            let url = v.get("url").and_then(Value::as_str).map(str::to_string);
            if let Some(u) = &url
                && let Err(e) = check_tab_address(dir, app, tab, u, tailnet)
            {
                return Err(e);
            }
            let mut out = text_output(
                "camofox",
                url.clone()
                    .map_or_else(|| "Clicked.".into(), |u| format!("Clicked: {u}")),
            );
            out.structured = Some(json!({"clicked":true,"url":url}));
            Ok(out)
        }
        "browser_type" => {
            let mut body = json!({"userId":user,
                "text":args.get("text").and_then(Value::as_str).unwrap_or("")});
            if let Some(r) = args.get("ref") {
                body["ref"] = r.clone();
            }
            if let Some(s) = args.get("selector") {
                body["selector"] = s.clone();
            }
            if let Some(p) = args.get("press_enter").and_then(Value::as_bool) {
                body["pressEnter"] = json!(p);
            }
            let v = camofox_request(
                dir,
                "POST",
                &format!("/tabs/{}/type", encode(tab)),
                Some(&body),
                BROWSER_TIMEOUT,
            )?;
            if let Some(u) = v.get("url").and_then(Value::as_str)
                && let Err(e) = check_tab_address(dir, app, tab, u, tailnet)
            {
                return Err(e);
            }
            touch(dir, app, tab);
            let mut out = text_output("camofox", "Typed.".into());
            out.structured = Some(json!({"typed":true,"url":v.get("url")}));
            Ok(out)
        }
        "browser_scroll" => {
            let direction = args
                .get("direction")
                .and_then(Value::as_str)
                .unwrap_or("down");
            let amount = args.get("amount").and_then(Value::as_u64).unwrap_or(500);
            let v = camofox_request(
                dir,
                "POST",
                &format!("/tabs/{}/scroll", encode(tab)),
                Some(&json!({"userId":user,"direction":direction,"amount":amount})),
                BROWSER_TIMEOUT,
            )?;
            if let Some(u) = v.get("url").and_then(Value::as_str)
                && let Err(e) = check_tab_address(dir, app, tab, u, tailnet)
            {
                return Err(e);
            }
            touch(dir, app, tab);
            Ok(text_output("camofox", "Scrolled.".into()))
        }
        "browser_back" => {
            let v = camofox_request(
                dir,
                "POST",
                &format!("/tabs/{}/back", encode(tab)),
                Some(&json!({"userId":user})),
                BROWSER_TIMEOUT,
            )?;
            touch(dir, app, tab);
            let url = v.get("url").and_then(Value::as_str).map(str::to_string);
            if let Some(u) = &url
                && let Err(e) = check_tab_address(dir, app, tab, u, tailnet)
            {
                return Err(e);
            }
            Ok(text_output(
                "camofox",
                url.unwrap_or_else(|| "Went back.".into()),
            ))
        }
        "browser_close" => {
            camofox_close(dir, app, tab);
            dir.camofox_tabs
                .lock()
                .unwrap()
                .remove(&(app.to_string(), tab.to_string()));
            Ok(text_output("camofox", format!("Closed tab {tab}.")))
        }
        _ => Err("That browser action isn't available.".into()),
    }
}

fn touch(dir: &Director, app: &str, tab: &str) {
    dir.camofox_tabs
        .lock()
        .unwrap()
        .insert((app.to_string(), tab.to_string()), Instant::now());
}

// ------------------------------------------------------------ maintenance

/// Called from the director's loop: shared servers and Camofox tabs stop
/// after 10 minutes unused.
pub fn tick(dir: &Arc<Director>) {
    dir.prune_tool_keys();
    mcp_client::stop_idle(dir);
    let expired: Vec<(String, String)> = {
        let tabs = dir.camofox_tabs.lock().unwrap();
        tabs.iter()
            .filter(|(_, at)| at.elapsed() >= Duration::from_secs(10 * 60))
            .map(|(k, _)| k.clone())
            .collect()
    };
    for (app, tab) in &expired {
        camofox_close(dir, app, tab);
    }
    if !expired.is_empty()
        && let Ok(mut tabs) = dir.camofox_tabs.lock()
    {
        for key in expired {
            tabs.remove(&key);
        }
    }
}

pub fn stop_all(dir: &Arc<Director>) {
    mcp_client::stop_all(dir);
    let tabs: Vec<(String, String)> = dir.camofox_tabs.lock().unwrap().keys().cloned().collect();
    for (app, tab) in &tabs {
        camofox_close(dir, app, tab);
    }
    dir.camofox_tabs.lock().unwrap().clear();
}

// -------------------------------------------------------------- the socket

/// `tools`: each ready-made and shared tool's state for the Tools section.
pub fn tools_state(dir: &Arc<Director>) -> Value {
    let cfg = dir.tools_config();
    let mut rows = Vec::new();
    for id in [
        "searxng",
        "camofox",
        tools::FIRECRAWL_LOCAL,
        "tavily",
        "brave",
        "exa",
        "firecrawl",
    ] {
        let r = cfg.ready(id);
        let set_up = if id == "searxng" || id == "camofox" {
            r.on
        } else if id == tools::FIRECRAWL_LOCAL {
            cfg.firecrawl_local_ready()
        } else {
            r.key
        };
        if !set_up {
            rows.push(json!({"id":id,"set_up":false}));
            continue;
        }
        let mut row = json!({"id":id,"set_up":true,"on":r.on,"key":r.key,"url":r.url});
        match id {
            "searxng" => {
                row["running"] = json!(
                    net::json(
                        "GET",
                        &format!("http://127.0.0.1:{}/health", tools::SEARXNG_PORT),
                        &BTreeMap::new(),
                        None,
                        Duration::from_secs(2)
                    )
                    .is_ok()
                );
                row["address"] = json!(format!("http://127.0.0.1:{}", tools::SEARXNG_PORT));
                row["backs"] = json!(["web_search"]);
            }
            "camofox" => {
                row["running"] = json!(
                    net::json(
                        "GET",
                        &camofox_url(dir, "/health"),
                        &BTreeMap::new(),
                        None,
                        Duration::from_secs(2)
                    )
                    .is_ok()
                );
                row["address"] = json!(format!("http://127.0.0.1:{}", tools::CAMOFOX_PORT));
                row["backs"] = json!([
                    "read_page",
                    "browser_open",
                    "browser_snapshot",
                    "browser_click",
                    "browser_type",
                    "browser_scroll",
                    "browser_back",
                    "browser_close"
                ]);
            }
            tools::FIRECRAWL_LOCAL => {
                // AI8c: Gimbal's own (its gate's socket) or the person's own.
                let url = r.url.clone().unwrap_or_default();
                let own = !url.starts_with("unix:");
                row["own"] = json!(own);
                row["address"] = if own { json!(url) } else { Value::Null };
                row["running"] = json!(
                    net::json(
                        "GET",
                        &format!("{}/health/liveness", url.trim_end_matches('/')),
                        &BTreeMap::new(),
                        None,
                        Duration::from_secs(2)
                    )
                    .is_ok_and(|(status, _)| status == 200)
                );
                row["backs"] = json!(["read_page"]);
            }
            _ => {
                // Online tools, as before AI8c (online Firecrawl now only
                // ever has a key, so it always searches too).
                row["backs"] = json!(["web_search", "read_page"]);
            }
        }
        rows.push(row);
    }
    for shared in &cfg.shared {
        let (running, error) = mcp_client::state(dir, shared);
        let key = format!("{}\u{1f}", shared.id);
        let count = std::fs::read_to_string(dir.world.dirs.tool_lists())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("entries")?.as_object().cloned())
            .and_then(|entries| {
                entries
                    .into_iter()
                    .find(|(k, _)| k.starts_with(&key))
                    .and_then(|(_, v)| v.as_array().map(|a| a.len()))
            });
        rows.push(json!({"id":shared.id,"title":shared.title,"shared":true,
                         "set_up":true,"running":running,"error":error,"tool_count":count,
                         "from":shared.from,"command":shared.command,"args":shared.args,
                         "url":shared.url}));
    }
    for added in &cfg.added {
        let (running, error) = mcp_client::added_state(dir, added);
        let key = format!("{}\u{1f}", added.id);
        let count = std::fs::read_to_string(dir.world.dirs.tool_lists())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("entries")?.as_object().cloned())
            .and_then(|entries| {
                entries
                    .into_iter()
                    .find(|(k, _)| k.starts_with(&key))
                    .and_then(|(_, v)| v.as_array().map(|a| a.len()))
            });
        let tool_dir = dir.world.dirs.added_tool(&added.id);
        let pin = tools::install::load_pin(&tool_dir);
        let sandboxed = added.kind != "url"
            && !tools::sandbox::unsandboxed(&dir.world.ai_tools, &tool_dir, added);
        let settings = pin.as_ref().map(|p| p.settings.clone()).unwrap_or_default();
        let values = pin.as_ref().map(|p| p.values.clone()).unwrap_or_default();
        let args_template = pin
            .as_ref()
            .map(|p| p.args_template.clone())
            .unwrap_or_default();
        let pin_s = if !added.pin.is_empty() {
            added.pin.clone()
        } else {
            pin.as_ref().map(|p| p.pin.clone()).unwrap_or_default()
        };
        rows.push(json!({
            "id": added.id, "title": added.title, "added": true, "set_up": true,
            "running": running, "error": error, "tool_count": count,
            "version": added.version, "kind": added.kind, "source": added.source,
            "registry_name": added.registry_name, "package": added.package,
            "command": added.command, "args": added.args, "url": added.url,
            "env_keys": added.env_keys, "header_keys": added.header_keys,
            "grants": added.grants, "pin": pin_s, "sandboxed": sandboxed,
            "settings": settings, "values": values, "args_template": args_template,
        }));
    }
    json!({"tools":rows,"default_search":cfg.search_backend(),"default_read":cfg.read_backend(),
           "address":format!("http://127.0.0.1:{}/mcp", dir.cfg.port),
           "local_pages":local_pages_allowed(dir)})
}

/// `tools.test {id}`: one real search, a page read, or a shared server's
/// start and list, in plain words.
pub fn test(dir: &Arc<Director>, id: &str) -> Result<Value, String> {
    let cfg = dir.tools_config();
    let started = Instant::now();
    let answer = match id {
        "searxng" | "tavily" | "brave" | "exa" => {
            let results = search(dir, id, "Gimbal OS", 3)?;
            let first = results
                .first()
                .map(|r| r.title.clone())
                .unwrap_or_else(|| "no results".into());
            json!({"ok":true,"message":format!("{} results; first: {first}", results.len())})
        }
        "firecrawl" | tools::FIRECRAWL_LOCAL => {
            let page = read(dir, "other", id, "https://example.com", false)?;
            let title = if page.title.is_empty() {
                "(no title)".to_string()
            } else {
                page.title
            };
            json!({"ok":true,"message":format!("Read https://example.com: {title}")})
        }
        "camofox" => {
            let out = browser(
                dir,
                "other",
                "browser_open",
                &json!({"url":"https://example.com"}),
                false,
            )?;
            let tab = out
                .structured
                .as_ref()
                .and_then(|s| s.get("tab_id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let snap = browser(dir, "other", "browser_snapshot", &json!({"tab":tab}), false)?;
            let _ = browser(dir, "other", "browser_close", &json!({"tab":tab}), false);
            let title = snap
                .structured
                .as_ref()
                .and_then(|s| s.get("url"))
                .and_then(Value::as_str)
                .unwrap_or("https://example.com");
            json!({"ok":true,"message":format!("Opened, read and closed {title}")})
        }
        _ => {
            if let Some(shared) = cfg.shared_named(id) {
                let n = mcp_client::test(dir, shared, Duration::from_secs(30))?;
                json!({"ok":true,"message":format!("{} offers {n} tools", shared.title)})
            } else if let Some(added) = cfg.added_named(id) {
                let n = mcp_client::test_added(dir, added, Duration::from_secs(30))?;
                json!({"ok":true,"message":format!("{} offers {n} tools", added.title)})
            } else {
                return Err("That tool isn't set up.".into());
            }
        }
    };
    let mut v = answer;
    v["ms"] = json!(started.elapsed().as_millis());
    Ok(v)
}

/// `tools.found`: the other apps' tool servers on this computer. It reads
/// their settings; it never writes them.
pub fn found_state(dir: &Arc<Director>) -> Value {
    let found = tools::found(&dir.world.dirs);
    let servers: Vec<Value> = found
        .servers
        .into_iter()
        .map(|s| {
            json!({"app":s.app,"id":s.id,"title":s.title,"command":s.command,
                   "args":s.args,"env":s.env,"env_keys":s.env_keys,
                   "url":s.url,"headers":s.headers,"header_keys":s.header_keys})
        })
        .collect();
    json!({"servers":servers,"errors":found.errors})
}

/// `tools.list {app}`: what an app gets, with description lengths for the
/// "about N tokens" line.
pub fn tools_for_app(dir: &Arc<Director>, app: &str, all: bool) -> Value {
    let cfg = dir.tools_config();
    let source = if all {
        catalog_all(dir, app)
    } else {
        catalog(dir, app)
    };
    let tools: Vec<Value> = source
        .into_iter()
        .map(|t| {
            json!({"name":t.name,"title":t.title,"description":t.description,
                   "description_chars":t.description.chars().count(),
                   "annotations":t.annotations,
                   "enabled":cfg.on_for(app, &t.name)})
        })
        .collect();
    let chars: usize = tools
        .iter()
        .filter_map(|t| t.get("description_chars").and_then(Value::as_u64))
        .map(|n| n as usize)
        .sum();
    json!({"app":app,"tools":tools,"count":tools.len(),"description_chars":chars,
           "about_tokens":chars.div_ceil(4)})
}

/// The app names `/mcp/<app>` accepts. `gimbal` is Gimbal's assistant's
/// (AI8d): the HTTP layer lets it in only with a running question's token.
pub fn known_app(app: &str) -> bool {
    matches!(
        app,
        "opencode" | "claude-code" | "hermes" | "other" | tools::ASSISTANT_APP
    )
}

// ------------------------------------------------------------ AI8d: gimbal

/// The tools one question may use: the `gimbal` switches' tools (the web
/// ones only when the question may use the web, decision 4), then the
/// file tools when the person gave any access (decision 5).
pub async fn gimbal_tools(dir: &Arc<Director>, job: &Arc<Job>) -> Vec<ToolDef> {
    let d = dir.clone();
    let web = job.web;
    tokio::task::spawn_blocking(move || {
        let mut out: Vec<ToolDef> = catalog(&d, tools::ASSISTANT_APP)
            .into_iter()
            .filter(|t| web || !tools::is_own_tool(&t.name))
            .map(|t| ToolDef {
                name: t.name,
                description: t.description,
                schema: t.schema,
            })
            .collect();
        out.extend(files::tools(&d));
        out
    })
    .await
    .unwrap_or_default()
}

/// The Ask page's line for a tool that isn't a file tool.
fn step_line(name: &str, args: &Value) -> String {
    let s = |k: &str| {
        args.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    match name {
        "web_search" => format!("Searched the web: {}", s("query")),
        "read_page" => format!("Read {}", s("url")),
        "browser_open" => format!("Opened {} in the browser", s("url")),
        n if n.starts_with("browser_") => "Used the browser".into(),
        n => format!("Used {n}"),
    }
}

/// One tool call for a running question, from `/mcp/gimbal` or the
/// director's own loop: the call limit, the step line, then the tool.
pub async fn call_for_job(
    dir: &Arc<Director>,
    job: &Arc<Job>,
    name: &str,
    args: Value,
) -> (String, bool) {
    if job.is_stopped() {
        return ("Stopped.".into(), true);
    }
    let n = job.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    if n > assistant::MAX_CALLS {
        return (
            "No more tool calls for this question: answer with what you have.".into(),
            true,
        );
    }
    if files::is_file_tool(name) {
        let (d, j, nm) = (dir.clone(), job.clone(), name.to_string());
        let out = tokio::task::spawn_blocking(move || files::call(&d, &j, &nm, &args)).await;
        return match out {
            Ok(o) => {
                assistant::step(dir, job, &o.step);
                (o.text, o.is_error)
            }
            Err(_) => ("The file tool stopped unexpectedly.".into(), true),
        };
    }
    if !gimbal_tools(dir, job).await.iter().any(|t| t.name == name) {
        return (format!("Unknown tool: {name}"), true);
    }
    assistant::step(dir, job, &step_line(name, &args));
    match call(dir, tools::ASSISTANT_APP, name, args, Access::Local).await {
        Ok(out) => (out.text, out.is_error),
        Err(f) => (f.message, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Found;
    use crate::dirs::Dirs;

    fn dir(root: &std::path::Path, tools: &Tools) -> Arc<Director> {
        dir_full(root, tools, crate::director::Endpoints::default(), None)
    }

    fn dir_full(
        root: &std::path::Path,
        tools: &Tools,
        endpoints: crate::director::Endpoints,
        secret_tool: Option<std::path::PathBuf>,
    ) -> Arc<Director> {
        let dirs = Dirs::under(root);
        std::fs::create_dir_all(dirs.config_home.join("gimbal-ai")).unwrap();
        std::fs::create_dir_all(dirs.config_home.join("gimbal")).unwrap();
        std::fs::write(dirs.agents(), r#"{"enabled":true}"#).unwrap();
        tools.save(&dirs.tools()).unwrap();
        let world = crate::director::World {
            run: Arc::new(crate::sys::System),
            http: Arc::new(crate::sys::System),
            dirs: dirs.clone(),
            apps_json: root.join("apps.json"),
            root: root.to_path_buf(),
            ai_tools: root.join("ai-tools.json"),
            secret_tool,
            endpoints,
            agent_bin_dir: None,
            hf_program: None,
        };
        Director::with(
            crate::director::Config {
                port: 13300,
                ..crate::director::Config::default()
            },
            world,
            Vec::new(),
            Box::new(|_, _| Found::default()),
        )
    }

    #[tokio::test]
    async fn both_revisions_list_only_backed_tools_and_switch_per_app() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "searxng".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        cfg.ready.insert(
            "camofox".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        cfg.apps.insert(
            "opencode".into(),
            crate::tools::AppTools {
                off: vec!["browser_open".into()],
                ..Default::default()
            },
        );
        let d = dir(&root, &cfg);
        let headers = HeaderMap::new();
        let list = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
        let Reply::Json(v) = post(d.clone(), "opencode", &headers, list).await else {
            panic!()
        };
        let names: Vec<&str> = v["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(names.contains(&"web_search"));
        assert!(names.contains(&"read_page"));
        assert!(names.contains(&"browser_snapshot"));
        assert!(!names.contains(&"browser_open"));
        let modern_body =
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":"d","method":"server/discover",
            "params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}))
            .unwrap();
        let Reply::Json(v) = post(d.clone(), "opencode", &headers, &modern_body).await else {
            panic!()
        };
        assert!(
            v["result"]["supportedVersions"]
                .as_array()
                .unwrap()
                .contains(&json!("2026-07-28"))
        );
        assert_eq!(v["result"]["serverInfo"]["name"], "gimbal-ai");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn protocol_errors_and_methods() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-mcp2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = dir(&root, &Tools::default());
        let headers = HeaderMap::new();
        let unknown = br#"{"jsonrpc":"2.0","id":1,"method":"resources/list","params":{}}"#;
        let Reply::Json(v) = post(d.clone(), "other", &headers, unknown).await else {
            panic!()
        };
        assert_eq!(v["error"]["code"], -32601);
        let bad = br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"nope","arguments":{}}}"#;
        let Reply::Json(v) = post(d.clone(), "other", &headers, bad).await else {
            panic!()
        };
        assert_eq!(v["error"]["code"], -32602);
        let mut h = HeaderMap::new();
        h.insert("MCP-Protocol-Version", "1900-01-01".parse().unwrap());
        let Reply::Status(status, v) = post(d.clone(), "other", &h, unknown).await else {
            panic!()
        };
        assert_eq!(status, 400);
        assert_eq!(v["error"]["code"], -32022);
        assert!(
            v["error"]["data"]["supported"]
                .as_array()
                .unwrap()
                .contains(&json!("2026-07-28"))
        );
        let note = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert!(matches!(
            post(d.clone(), "other", &headers, note).await,
            Reply::Accepted
        ));
        let init = br#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"x","version":"1"}}}"#;
        let Reply::Json(v) = post(d.clone(), "other", &headers, init).await else {
            panic!()
        };
        assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(v["result"]["capabilities"]["tools"], json!({}));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn local_pages_switch_comes_only_from_the_root_file() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "camofox".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        let d = dir(&root, &cfg);
        assert!(!local_pages_allowed(&d));
        assert!(guard(&d, "http://127.0.0.1:8080/", false).is_err());
        std::fs::write(&d.world.ai_tools, r#"{"local_pages":true}"#).unwrap();
        assert!(local_pages_allowed(&d));
        assert_eq!(
            guard(&d, "http://127.0.0.1:8080/", false).map(|(_, local)| local),
            Ok(true)
        );
        // The same setting in the person's tools.json is ignored.
        let mut t = Tools::load(&d.world.dirs.tools());
        t.ready.insert(
            "camofox".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        t.save(&d.world.dirs.tools()).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_chunks_are_counted_in_characters() {
        let text: String = "é".repeat(40_005);
        let chunk: String = text.chars().skip(40_000).take(40_000).collect();
        assert_eq!(chunk.chars().count(), 5);
    }

    // ------------------------------------------------ AI8 r1: the guard, backends

    use crate::tools::Shared;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A local HTTP server for the backends (F5): answers by method and
    /// path, records each request, and can be slow.
    pub struct FakeHttp {
        pub base: String,
        pub seen: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
    }

    impl Drop for FakeHttp {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    impl FakeHttp {
        fn start(routes: Vec<(&'static str, &'static str, u16, &'static str)>) -> FakeHttp {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
            let seen = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let s2 = seen.clone();
            let st = stop.clone();
            std::thread::spawn(move || {
                while !st.load(Ordering::SeqCst) {
                    let (mut stream, _) = match listener.accept() {
                        Ok(x) => x,
                        Err(_) => {
                            std::thread::sleep(std::time::Duration::from_millis(2));
                            continue;
                        }
                    };
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        let n = stream.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            break None;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(i + 4);
                        }
                    };
                    let Some(end) = header_end else { continue };
                    let head = String::from_utf8_lossy(&buf[..end]).to_string();
                    let len: usize = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse().ok())?
                        })
                        .unwrap_or(0);
                    while buf.len() < end + len {
                        let n = stream.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = String::from_utf8_lossy(&buf[end..]).to_string();
                    s2.lock().unwrap().push(format!("{head}\n{body}"));
                    let line = head.lines().next().unwrap_or("");
                    let mut it = line.split_whitespace();
                    let method = it.next().unwrap_or("");
                    let path = it.next().unwrap_or("").split('?').next().unwrap_or("");
                    let route = routes
                        .iter()
                        .find(|(m, p, _, _)| *m == method && *p == path);
                    let (status, reply) =
                        route.map(|(_, _, st, b)| (*st, *b)).unwrap_or((404, "{}"));
                    if status == 0 {
                        std::thread::sleep(std::time::Duration::from_secs(3));
                    }
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                }
            });
            FakeHttp { base, seen, stop }
        }

        fn endpoints(&self) -> crate::director::Endpoints {
            crate::director::Endpoints {
                searxng: self.base.clone(),
                camofox: self.base.clone(),
                tavily: self.base.clone(),
                brave: self.base.clone(),
                exa: self.base.clone(),
                firecrawl: self.base.clone(),
                anthropic: self.base.clone(),
                openai: self.base.clone(),
                hf: self.base.clone(),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.seen.lock().unwrap().clone()
        }

        fn any(&self, needle: &str) -> bool {
            self.calls().iter().any(|c| c.contains(needle))
        }
    }

    fn secret_script(root: &std::path::Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = root.join("fake-secret-tool");
        std::fs::write(&p, "#!/bin/sh\necho SECRET-KEY\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn keyed_tools() -> Tools {
        let mut cfg = Tools::default();
        for id in ["tavily", "brave", "exa"] {
            cfg.ready.insert(
                id.into(),
                crate::tools::Ready {
                    key: true,
                    ..Default::default()
                },
            );
        }
        cfg
    }

    async fn call_tool(d: &Arc<Director>, name: &str, args: Value) -> Value {
        let body = serde_json::to_vec(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":args}}))
        .unwrap();
        let Reply::Json(v) = post(d.clone(), "other", &HeaderMap::new(), &body).await else {
            panic!()
        };
        v
    }

    /// F5: each online backend's request shape, its key in its own header,
    /// and the plain-words answer for a bad key and an empty account.
    #[tokio::test]
    async fn backends_send_the_key_in_their_header_and_say_why_they_fail() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let ok = FakeHttp::start(vec![
            (
                "POST",
                "/search",
                200,
                r#"{"results":[{"title":"T","url":"https://t.example/","content":"c"}]}"#,
            ),
            (
                "POST",
                "/extract",
                200,
                r#"{"results":[{"url":"https://t.example/","raw_content":"page text","title":"T"}]}"#,
            ),
        ]);
        let mut cfg = keyed_tools();
        cfg.default_search = Some("tavily".into());
        let d = dir_full(&root, &cfg, ok.endpoints(), Some(secret_script(&root)));
        let v = call_tool(&d, "web_search", json!({"query":"Gimbal OS"})).await;
        assert_eq!(v["result"]["isError"], false, "{v}");
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("https://t.example/")
        );
        let seen = ok.calls().join("\n");
        assert!(seen.contains("Authorization: Bearer SECRET-KEY"), "{seen}");
        assert!(seen.contains("/search"), "{seen}");

        // A bad key: 401 with Tavily's own words.
        let bad = FakeHttp::start(vec![(
            "POST",
            "/search",
            401,
            r#"{"detail":{"error":"Unauthorized: missing or invalid API key."}}"#,
        )]);
        let mut cfg = keyed_tools();
        cfg.default_search = Some("tavily".into());
        let d = dir_full(&root, &cfg, bad.endpoints(), Some(secret_script(&root)));
        let v = call_tool(&d, "web_search", json!({"query":"x"})).await;
        assert_eq!(v["result"]["isError"], true, "{v}");
        let text = v["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("refused the key"), "{text}");
        assert!(!text.contains("SECRET-KEY"), "{text}");

        // Out of credit: 432.
        let empty = FakeHttp::start(vec![(
            "POST",
            "/search",
            432,
            r#"{"detail":{"error":"plan's usage limit"}}"#,
        )]);
        let mut cfg = keyed_tools();
        cfg.default_search = Some("tavily".into());
        let d = dir_full(&root, &cfg, empty.endpoints(), Some(secret_script(&root)));
        let v = call_tool(&d, "web_search", json!({"query":"x"})).await;
        let text = v["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("out of credit") || text.contains("at its limit"),
            "{text}"
        );
    }

    /// F5: Brave's and Exa's own headers, SearXNG's JSON, Firecrawl's read,
    /// and Tavily's extract.
    #[tokio::test]
    async fn the_other_backends_and_page_readers() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-back2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // Brave.
        let brave = FakeHttp::start(vec![(
            "GET",
            "/res/v1/web/search",
            200,
            r#"{"web":{"results":[{"title":"B","url":"https://b.example/","description":"d"}]}}"#,
        )]);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "brave".into(),
            crate::tools::Ready {
                key: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, brave.endpoints(), Some(secret_script(&root)));
        let v = call_tool(&d, "web_search", json!({"query":"x"})).await;
        assert_eq!(v["result"]["isError"], false, "{v}");
        assert!(brave.any("X-Subscription-Token: SECRET-KEY"));
        // Exa.
        let exa = FakeHttp::start(vec![
            (
                "POST",
                "/search",
                200,
                r#"{"results":[{"title":"E","url":"https://8.8.8.8/","text":"t"}]}"#,
            ),
            (
                "POST",
                "/contents",
                200,
                r#"{"results":[{"title":"E","url":"https://8.8.8.8/","text":"exa text"}]}"#,
            ),
        ]);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "exa".into(),
            crate::tools::Ready {
                key: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, exa.endpoints(), Some(secret_script(&root)));
        let v = call_tool(&d, "web_search", json!({"query":"x"})).await;
        assert_eq!(v["result"]["isError"], false, "{v}");
        assert!(exa.any("x-api-key: SECRET-KEY"));
        let v = call_tool(&d, "read_page", json!({"url":"https://8.8.8.8/"})).await;
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("exa text")
        );
        // SearXNG.
        let sx = FakeHttp::start(vec![(
            "GET",
            "/search",
            200,
            r#"{"results":[{"title":"S","url":"https://s.example/","content":"c"}]}"#,
        )]);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "searxng".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, sx.endpoints(), None);
        let v = call_tool(&d, "web_search", json!({"query":"x"})).await;
        assert_eq!(v["result"]["isError"], false, "{v}");
        assert!(sx.any("/search?q=x&format=json"));
        // Firecrawl online reads a page.
        let fc = FakeHttp::start(vec![(
            "POST",
            "/v2/scrape",
            200,
            r#"{"data":{"markdown":"fire text","metadata":{"title":"F","sourceURL":"https://f.example/"}}}"#,
        )]);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "firecrawl".into(),
            crate::tools::Ready {
                key: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, fc.endpoints(), Some(secret_script(&root)));
        let v = call_tool(&d, "read_page", json!({"url":"https://8.8.8.8/"})).await;
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("fire text")
        );
    }

    /// F5: a backend that doesn't answer in time says so in one sentence.
    #[tokio::test]
    async fn a_backend_that_does_not_answer() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-back3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let slow = FakeHttp::start(vec![("GET", "/search", 0, "{}")]);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "searxng".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, slow.endpoints(), None);
        let v = call_tool(&d, "web_search", json!({"query":"x"})).await;
        assert_eq!(v["result"]["isError"], true, "{v}");
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("didn't answer")
        );
    }

    /// F1: a page that moves a Camofox tab to a local address after it opens
    /// gives the refusal, not its text, and the tab is closed.
    #[test]
    fn a_page_that_moves_to_a_local_address_is_refused() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-f1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let fake = FakeHttp::start(vec![
            (
                "POST",
                "/tabs",
                200,
                r#"{"tabId":"t1","url":"https://8.8.8.8/"}"#,
            ),
            (
                "POST",
                "/tabs/t1/evaluate",
                200,
                r#"{"ok":true,"result":{"title":"Router","text":"admin","url":"http://192.168.1.1/"}}"#,
            ),
        ]);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "camofox".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, fake.endpoints(), None);
        let v = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(call_tool(
                &d,
                "read_page",
                json!({"url":"https://8.8.8.8/"}),
            ));
        assert_eq!(v["result"]["isError"], true, "{v}");
        let text = v["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("home network"), "{text}");
        assert!(!text.contains("admin"), "{text}");
        assert!(fake.any("DELETE /tabs/t1"), "{:?}", fake.calls());
    }

    /// F3: a shared server's content (a picture, a resource link) goes back
    /// as it came.
    #[test]
    fn shared_content_keeps_pictures_and_resource_links() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("gimbal-ai8-f3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let script = root.join("img-mcp.py");
        std::fs::write(
            &script,
            r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    m = json.loads(line); i = m.get("id")
    if m.get("method") == "server/discover":
        print(json.dumps({"jsonrpc":"2.0","id":i,"result":{"resultType":"complete","supportedVersions":["2026-07-28"],"capabilities":{"tools":{}},"serverInfo":{"name":"img","version":"1"}}}), flush=True)
    elif m.get("method") == "tools/list":
        print(json.dumps({"jsonrpc":"2.0","id":i,"result":{"tools":[{"name":"picture","description":"p","inputSchema":{"type":"object"}}]}}), flush=True)
    elif m.get("method") == "tools/call":
        print(json.dumps({"jsonrpc":"2.0","id":i,"result":{"content":[{"type":"image","data":"aGk=","mimeType":"image/png"},{"type":"resource_link","uri":"file:///x","name":"x"}],"isError":False}}), flush=True)
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut cfg = Tools::default();
        cfg.shared.push(Shared {
            id: "img".into(),
            title: "Img".into(),
            from: "other".into(),
            command: script.display().to_string(),
            ..Default::default()
        });
        let d = dir_full(&root, &cfg, crate::director::Endpoints::default(), None);
        let v = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(call_tool(&d, "img_picture", json!({"anything":true})));
        assert_eq!(v["result"]["isError"], false, "{v}");
        let content = v["result"]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2, "{v}");
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[1]["type"], "resource_link");
        stop_all(&d);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// F5: the HTTP routes' guards and methods, and the modern header check.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_mcp_routes_check_host_origin_and_methods() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-http-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // Bound once and kept, so no other test can take the port.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        let dirs = Dirs::under(&root);
        std::fs::create_dir_all(dirs.config_home.join("gimbal")).unwrap();
        std::fs::write(dirs.agents(), r#"{"enabled":true}"#).unwrap();
        let world = crate::director::World {
            run: Arc::new(crate::sys::System),
            http: Arc::new(crate::sys::System),
            dirs,
            apps_json: root.join("apps.json"),
            root: root.clone(),
            ai_tools: root.join("ai-tools.json"),
            secret_tool: None,
            endpoints: crate::director::Endpoints::default(),
            agent_bin_dir: None,
            hf_program: None,
        };
        let d = Director::with(
            crate::director::Config {
                port,
                ..crate::director::Config::default()
            },
            world,
            Vec::new(),
            Box::new(|_, _| Found::default()),
        );
        let listener = tokio::net::TcpListener::from_std(l).unwrap();
        tokio::spawn(super::super::http::serve(d.clone(), listener));
        let raw = |text: String| {
            use std::io::{Read, Write};
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            s.write_all(text.as_bytes()).unwrap();
            let mut out = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                match s.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => out.extend_from_slice(&buf[..n]),
                    Err(_) => break,
                }
            }
            String::from_utf8_lossy(&out).into_owned()
        };
        let host = format!("127.0.0.1:{port}");
        let ask = |method: &str, path: &str, extra: &str| {
            raw(format!(
                "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{extra}Connection: close\r\n\r\n"
            ))
        };
        assert!(ask("GET", "/mcp", "").starts_with("HTTP/1.1 405"));
        assert!(ask("DELETE", "/mcp", "").starts_with("HTTP/1.1 405"));
        assert!(ask("POST", "/mcp/nope", "Content-Length: 0\r\n").starts_with("HTTP/1.1 404"));
        let badhost = raw(
            "POST /mcp HTTP/1.1\r\nHost: evil.example\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_string(),
        );
        assert!(badhost.starts_with("HTTP/1.1 403"), "{badhost}");
        let badorigin = ask(
            "POST",
            "/mcp",
            "Origin: http://evil.example\r\nContent-Length: 0\r\n",
        );
        assert!(badorigin.starts_with("HTTP/1.1 403"), "{badorigin}");
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
        let mismatch = raw(format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nMCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        assert!(mismatch.starts_with("HTTP/1.1 400"), "{mismatch}");
        assert!(mismatch.contains("-32020"), "{mismatch}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// F5: OpenCode's first request, as recorded (2024-11-05), and a missing
    /// argument as -32602 (F7).
    #[tokio::test]
    async fn opencodes_initialize_and_argument_errors() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "searxng".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        let d = dir(&root, &cfg);
        let init = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"opencode","version":"2.4.4"}}}"#;
        let Reply::Json(v) = post(d.clone(), "opencode", &HeaderMap::new(), init).await else {
            panic!()
        };
        assert_eq!(v["result"]["protocolVersion"], "2025-11-25");
        let v = call_tool(&d, "web_search", json!({})).await;
        assert_eq!(v["error"]["code"], -32602, "{v}");
        let v = call_tool(&d, "read_page", json!({})).await;
        assert_eq!(v["error"]["code"], -32602, "{v}");
        let v = call_tool(&d, "browser_snapshot", json!({})).await;
        assert_eq!(v["error"]["code"], -32602, "{v}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// F5: the `tool` line never carries the query or a URL.
    #[tokio::test]
    async fn the_tool_line_has_no_query_or_url() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let fake = FakeHttp::start(vec![(
            "GET",
            "/search",
            200,
            r#"{"results":[{"title":"SecretResult","url":"https://secret.example/","content":"c"}]}"#,
        )]);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "searxng".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, fake.endpoints(), None);
        let v = call_tool(&d, "web_search", json!({"query":"SECRETQUERY"})).await;
        assert_eq!(v["result"]["isError"], false, "{v}");
        let log = std::fs::read_to_string(d.world.dirs.log()).unwrap();
        assert!(log.contains("\tevent\ttool\t"), "{log}");
        assert!(log.contains("answered=searxng"), "{log}");
        assert!(!log.contains("SECRETQUERY"), "{log}");
        assert!(!log.contains("secret.example"), "{log}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// F5: tools.json is read again when it changes.
    #[tokio::test]
    async fn tools_json_is_read_again_when_it_changes() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-reread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = dir(&root, &Tools::default());
        let names = |d: &Arc<Director>| -> Vec<String> {
            catalog(d, "other").into_iter().map(|t| t.name).collect()
        };
        assert!(names(&d).is_empty());
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "camofox".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        cfg.save(&d.world.dirs.tools()).unwrap();
        let now = names(&d);
        assert!(now.contains(&"read_page".to_string()), "{now:?}");
        assert!(now.contains(&"browser_open".to_string()), "{now:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// F9: `tools` reports a shared server's last failure.
    #[test]
    fn a_shared_servers_failure_is_reported() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-err-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = Tools::default();
        cfg.shared.push(Shared {
            id: "broken".into(),
            title: "Broken".into(),
            from: "other".into(),
            command: "/bin/sh".into(),
            args: vec!["-c".into(), "exit 1".into()],
            ..Default::default()
        });
        let d = dir_full(&root, &cfg, crate::director::Endpoints::default(), None);
        // Listing it fails (it exits at once), which is what the page shows.
        let shared = d.tools_config().shared_named("broken").cloned().unwrap();
        let _ = mcp_client::test(&d, &shared, std::time::Duration::from_secs(3));
        let state = tools_state(&d);
        let row = state["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "broken")
            .unwrap()
            .clone();
        assert_eq!(row["shared"], true);
        assert!(row["error"].is_string(), "{row}");
        assert_eq!(row["running"], false);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// F1: snapshot, type and scroll check the address Camofox answers with
    /// too, and close the tab when it's refused.
    #[test]
    fn every_browser_tool_checks_the_address_it_gets_back() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-f1b-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let fake = FakeHttp::start(vec![
            (
                "POST",
                "/tabs",
                200,
                r#"{"tabId":"t1","url":"https://8.8.8.8/"}"#,
            ),
            (
                "GET",
                "/tabs/t1/snapshot",
                200,
                r#"{"url":"http://10.0.0.1/","snapshot":"secret"}"#,
            ),
            (
                "POST",
                "/tabs/t1/type",
                200,
                r#"{"ok":true,"url":"http://10.0.0.2/"}"#,
            ),
            (
                "POST",
                "/tabs/t1/scroll",
                200,
                r#"{"ok":true,"url":"http://10.0.0.3/"}"#,
            ),
        ]);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "camofox".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, fake.endpoints(), None);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for (tool, args) in [
            ("browser_snapshot", json!({"tab":"t1"})),
            ("browser_type", json!({"tab":"t1","text":"x"})),
            ("browser_scroll", json!({"tab":"t1"})),
        ] {
            let v = rt.block_on(call_tool(&d, tool, args));
            assert_eq!(v["result"]["isError"], true, "{tool}: {v}");
            let text = v["result"]["content"][0]["text"].as_str().unwrap();
            assert!(text.contains("home network"), "{tool}: {text}");
            assert!(!text.contains("secret"), "{tool}: {text}");
        }
        let deletes = fake
            .calls()
            .iter()
            .filter(|c| c.starts_with("DELETE /tabs/t1"))
            .count();
        assert_eq!(deletes, 3, "{:?}", fake.calls());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// G1: a structured answer holds everything the text part says, for each
    /// of the director's own tools.
    #[test]
    fn structured_answers_hold_the_page_text_and_snapshot() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8-g1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let fake = FakeHttp::start(vec![
            (
                "GET",
                "/search",
                200,
                r#"{"results":[{"title":"T","url":"https://8.8.8.8/","content":"c"}]}"#,
            ),
            (
                "POST",
                "/tabs",
                200,
                r#"{"tabId":"t1","url":"https://8.8.8.8/"}"#,
            ),
            (
                "POST",
                "/tabs/t1/evaluate",
                200,
                r#"{"ok":true,"result":{"title":"T","text":"UNIQUE PAGE TEXT","url":"https://8.8.8.8/"}}"#,
            ),
            (
                "GET",
                "/tabs/t1/snapshot",
                200,
                r#"{"url":"https://8.8.8.8/","snapshot":"SNAP TEXT"}"#,
            ),
            ("POST", "/tabs/t1/click", 200, r#"{"ok":true}"#),
            ("DELETE", "/tabs/t1", 200, r#"{"ok":true}"#),
        ]);
        let mut cfg = Tools::default();
        cfg.ready.insert(
            "camofox".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        cfg.ready.insert(
            "searxng".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, fake.endpoints(), None);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        // web_search: results carry the text's words.
        let v = rt.block_on(call_tool(&d, "web_search", json!({"query":"x"})));
        let text = v["result"]["content"][0]["text"].as_str().unwrap();
        let sc = v["result"]["structuredContent"].to_string();
        assert!(sc.contains("https://8.8.8.8/"), "{sc}");
        assert!(text.contains("https://8.8.8.8/"));
        // read_page: the page text is in both.
        let v = rt.block_on(call_tool(
            &d,
            "read_page",
            json!({"url":"https://8.8.8.8/"}),
        ));
        assert_eq!(v["result"]["isError"], false, "{v}");
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("UNIQUE PAGE TEXT")
        );
        assert!(
            v["result"]["structuredContent"]["text"]
                .as_str()
                .unwrap()
                .contains("UNIQUE PAGE TEXT")
        );
        // browser_open, snapshot, click.
        let v = rt.block_on(call_tool(
            &d,
            "browser_open",
            json!({"url":"https://8.8.8.8/"}),
        ));
        assert_eq!(v["result"]["structuredContent"]["url"], "https://8.8.8.8/");
        let v = rt.block_on(call_tool(&d, "browser_snapshot", json!({"tab":"t1"})));
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("SNAP TEXT")
        );
        assert!(
            v["result"]["structuredContent"]["snapshot"]
                .as_str()
                .unwrap()
                .contains("SNAP TEXT")
        );
        let v = rt.block_on(call_tool(
            &d,
            "browser_click",
            json!({"tab":"t1","ref":"e1"}),
        ));
        assert_eq!(v["result"]["structuredContent"]["clicked"], true);
        let _ = std::fs::remove_dir_all(&root);
    }

    // ------------------------------------------------ AI8c: Firecrawl on this computer

    /// A fake Firecrawl behind a Unix socket, like the gate's (decision 5):
    /// answers by method and path and records each request.
    struct FakeSock {
        path: std::path::PathBuf,
        seen: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
    }

    impl Drop for FakeSock {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = std::fs::remove_file(&self.path);
        }
    }

    impl FakeSock {
        fn start(
            path: std::path::PathBuf,
            routes: Vec<(&'static str, &'static str, u16, String)>,
        ) -> FakeSock {
            use std::os::unix::net::UnixListener;
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).unwrap();
            listener.set_nonblocking(true).unwrap();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let (s2, st) = (seen.clone(), stop.clone());
            std::thread::spawn(move || {
                while !st.load(Ordering::SeqCst) {
                    let (mut stream, _) = match listener.accept() {
                        Ok(x) => x,
                        Err(_) => {
                            std::thread::sleep(std::time::Duration::from_millis(2));
                            continue;
                        }
                    };
                    stream.set_nonblocking(false).unwrap();
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let end = loop {
                        let n = stream.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            break None;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(i + 4);
                        }
                    };
                    let Some(end) = end else { continue };
                    let head = String::from_utf8_lossy(&buf[..end]).to_string();
                    let len: usize = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse().ok())?
                        })
                        .unwrap_or(0);
                    while buf.len() < end + len {
                        let n = stream.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = String::from_utf8_lossy(&buf[end..]).to_string();
                    s2.lock().unwrap().push(format!("{head}\n{body}"));
                    let line = head.lines().next().unwrap_or("");
                    let mut it = line.split_whitespace();
                    let (method, path) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                    let (status, reply) = routes
                        .iter()
                        .find(|(m, p, _, _)| *m == method && *p == path)
                        .map(|(_, _, st, b)| (*st, b.clone()))
                        .unwrap_or((404, "{}".into()));
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                }
            });
            FakeSock { path, seen, stop }
        }

        fn url(&self) -> String {
            format!("unix:{}", self.path.display())
        }

        fn calls(&self) -> Vec<String> {
            self.seen.lock().unwrap().clone()
        }
    }

    fn scraped(markdown: &str, url: &str, status: u16, error: Option<&str>) -> String {
        let mut meta =
            json!({"title":"A page","sourceURL":"https://8.8.8.8/","url":url,"statusCode":status});
        if let Some(e) = error {
            meta["error"] = json!(e);
        }
        json!({"success":true,"data":{"markdown":markdown,"metadata":meta}}).to_string()
    }

    fn local_firecrawl(url: &str, online_key: bool) -> Tools {
        let mut cfg = Tools::default();
        cfg.ready.insert(
            tools::FIRECRAWL_LOCAL.into(),
            crate::tools::Ready {
                on: true,
                url: Some(url.to_string()),
                ..Default::default()
            },
        );
        if online_key {
            cfg.ready.insert(
                "firecrawl".into(),
                crate::tools::Ready {
                    key: true,
                    ..Default::default()
                },
            );
        }
        cfg
    }

    /// A fake keyring that writes down each lookup and answers a key.
    fn logging_secret_script(root: &std::path::Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = root.join("fake-secret-tool");
        std::fs::write(
            &p,
            format!(
                "#!/bin/sh\necho \"$@\" >> {}\necho SECRET-KEY\n",
                root.join("lookups").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn block<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f)
    }

    /// Decision 7: Gimbal's own Firecrawl is read over its socket with no
    /// key at all (online Firecrawl's never leaves for anywhere but its own
    /// servers), first in the order, and the page's address is where it
    /// ended up, not where it started.
    #[test]
    fn gimbals_firecrawl_reads_over_its_socket_with_no_key() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8c-sock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let sock = FakeSock::start(
            root.join("api.sock"),
            vec![(
                "POST",
                "/v2/scrape",
                200,
                scraped("# Hello\nclean text", "https://8.8.8.8/final", 200, None),
            )],
        );
        let online = FakeHttp::start(vec![("POST", "/v2/scrape", 200, "{}")]);
        let d = dir_full(
            &root,
            &local_firecrawl(&sock.url(), true),
            online.endpoints(),
            Some(logging_secret_script(&root)),
        );
        let v = block(call_tool(
            &d,
            "read_page",
            json!({"url":"https://8.8.8.8/"}),
        ));
        assert_eq!(v["result"]["isError"], false, "{v}");
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("clean text")
        );
        assert_eq!(
            v["result"]["structuredContent"]["url"],
            "https://8.8.8.8/final"
        );
        let calls = sock.calls();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(calls[0].starts_with("POST /v2/scrape"), "{calls:?}");
        assert!(calls[0].contains("\"onlyMainContent\":true"), "{calls:?}");
        assert!(
            !calls[0].to_ascii_lowercase().contains("authorization"),
            "{calls:?}"
        );
        assert!(!calls[0].contains("SECRET-KEY"), "{calls:?}");
        assert!(online.calls().is_empty(), "{:?}", online.calls());
        assert!(!root.join("lookups").exists(), "no key was looked up");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Decision 8: the person's own Firecrawl (an address they typed, here on
    /// this computer) gets its own key, never online Firecrawl's.
    #[test]
    fn your_own_firecrawl_gets_only_its_own_key() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8c-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let own = FakeHttp::start(vec![(
            "POST",
            "/v2/scrape",
            200,
            r#"{"success":true,"data":{"markdown":"own text","metadata":{"url":"https://8.8.8.8/","statusCode":200}}}"#,
        )]);
        let online = FakeHttp::start(vec![]);
        let d = dir_full(
            &root,
            &local_firecrawl(&own.base, true),
            online.endpoints(),
            Some(logging_secret_script(&root)),
        );
        let v = block(call_tool(
            &d,
            "read_page",
            json!({"url":"https://8.8.8.8/"}),
        ));
        assert_eq!(v["result"]["isError"], false, "{v}");
        assert!(
            own.any("Authorization: Bearer SECRET-KEY"),
            "{:?}",
            own.calls()
        );
        let lookups = std::fs::read_to_string(root.join("lookups")).unwrap();
        assert!(
            lookups.contains("tool firecrawl-local name FIRECRAWL_API_KEY"),
            "{lookups}"
        );
        assert!(!lookups.contains("tool firecrawl name"), "{lookups}");
        assert!(online.calls().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The final address is checked, and Firecrawl's own refusals, a site's
    /// error and a stack that isn't running are said in plain words.
    #[test]
    fn firecrawl_failures_are_plain_and_local_pages_are_refused() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8c-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let cases: Vec<(String, &str)> = vec![
            (
                scraped("router admin", "http://192.168.1.1/", 200, None),
                MOVED_LOCAL,
            ),
            (
                scraped(
                    "",
                    "https://8.8.8.8/",
                    403,
                    Some(
                        "Blocked insecure target URL \"https://8.8.8.8/\": navigation to private/internal resource is not allowed",
                    ),
                ),
                MOVED_LOCAL,
            ),
            (
                scraped(
                    "",
                    "http://localtest.me/",
                    403,
                    Some(
                        "Blocked insecure target URL \"http://localtest.me/\": resolves to a private/internal address",
                    ),
                ),
                LOCAL_REFUSAL,
            ),
            (
                scraped("", "https://8.8.8.8/gone", 404, Some("Not Found")),
                "the site answered 404",
            ),
        ];
        for (i, (reply, want)) in cases.into_iter().enumerate() {
            let sock = FakeSock::start(
                root.join(format!("api{i}.sock")),
                vec![("POST", "/v2/scrape", 200, reply)],
            );
            let d = dir(&root, &local_firecrawl(&sock.url(), false));
            let v = block(call_tool(
                &d,
                "read_page",
                json!({"url":"https://8.8.8.8/"}),
            ));
            assert_eq!(v["result"]["isError"], true, "{v}");
            let text = v["result"]["content"][0]["text"].as_str().unwrap();
            assert!(text.contains(want), "{i}: {text}");
            assert!(!text.contains("router admin"), "{text}");
        }
        for (code, want) in [
            ("SCRAPE_ALL_ENGINES_FAILED", "the address may be wrong"),
            ("SCRAPE_TIMEOUT", "took too long"),
        ] {
            let reply = json!({"success":false,"code":code,"error":"x"}).to_string();
            let sock = FakeSock::start(
                root.join(format!("{code}.sock")),
                vec![("POST", "/v2/scrape", 500, reply)],
            );
            let d = dir(&root, &local_firecrawl(&sock.url(), false));
            let v = block(call_tool(
                &d,
                "read_page",
                json!({"url":"https://8.8.8.8/"}),
            ));
            let text = v["result"]["content"][0]["text"].as_str().unwrap();
            assert!(text.contains(want), "{code}: {text}");
            assert!(text.starts_with("Firecrawl on this computer"), "{text}");
        }
        let d = dir(
            &root,
            &local_firecrawl(&format!("unix:{}/missing.sock", root.display()), false),
        );
        let v = block(call_tool(
            &d,
            "read_page",
            json!({"url":"https://8.8.8.8/"}),
        ));
        assert_eq!(
            v["result"]["content"][0]["text"], FIRECRAWL_NOT_RUNNING,
            "{v}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// With the administrator's local-pages switch on, a page on the home
    /// network doesn't go to Gimbal's Firecrawl: Camofox reads it, or the
    /// model is told why not. The person's own Firecrawl gets it as it is.
    #[test]
    fn local_pages_go_to_camofox_not_gimbals_firecrawl() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8c-lp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("ai-tools.json"), r#"{"local_pages": true}"#).unwrap();
        let sock = FakeSock::start(
            root.join("api.sock"),
            vec![(
                "POST",
                "/v2/scrape",
                200,
                scraped("from firecrawl", "http://192.168.1.1/", 200, None),
            )],
        );
        let camofox = FakeHttp::start(vec![
            (
                "POST",
                "/tabs",
                200,
                r#"{"tabId":"t1","url":"http://192.168.1.1/"}"#,
            ),
            (
                "POST",
                "/tabs/t1/evaluate",
                200,
                r#"{"ok":true,"result":{"title":"Router","text":"from camofox","url":"http://192.168.1.1/"}}"#,
            ),
            ("DELETE", "/tabs/t1", 200, "{}"),
        ]);
        // Camofox not set up: the model is told why.
        let d = dir_full(
            &root,
            &local_firecrawl(&sock.url(), false),
            camofox.endpoints(),
            None,
        );
        let v = block(call_tool(
            &d,
            "read_page",
            json!({"url":"http://192.168.1.1/"}),
        ));
        assert_eq!(
            v["result"]["content"][0]["text"], FIRECRAWL_LOCAL_PAGES,
            "{v}"
        );
        assert!(sock.calls().is_empty());
        // Camofox set up: it reads the page.
        let mut cfg = local_firecrawl(&sock.url(), false);
        cfg.ready.insert(
            "camofox".into(),
            crate::tools::Ready {
                on: true,
                ..Default::default()
            },
        );
        let d = dir_full(&root, &cfg, camofox.endpoints(), None);
        let v = block(call_tool(
            &d,
            "read_page",
            json!({"url":"http://192.168.1.1/"}),
        ));
        assert_eq!(v["result"]["isError"], false, "{v}");
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("from camofox")
        );
        assert!(sock.calls().is_empty());
        // A public page still goes to Firecrawl.
        let v = block(call_tool(
            &d,
            "read_page",
            json!({"url":"https://8.8.8.8/"}),
        ));
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("from firecrawl"),
            "{v}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The Tools section's row: Gimbal's own has no address to show and is
    /// running when its health answers; online Firecrawl is only a key.
    #[test]
    fn the_state_row_for_firecrawl_on_this_computer() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8c-row-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let sock = FakeSock::start(
            root.join("api.sock"),
            vec![("GET", "/health/liveness", 200, r#"{"status":"ok"}"#.into())],
        );
        let d = dir(&root, &local_firecrawl(&sock.url(), true));
        let state = tools_state(&d);
        let rows = state["tools"].as_array().unwrap();
        let local = rows
            .iter()
            .find(|r| r["id"] == tools::FIRECRAWL_LOCAL)
            .unwrap();
        assert_eq!(local["set_up"], true, "{local}");
        assert_eq!(local["running"], true, "{local}");
        assert_eq!(local["own"], false);
        assert!(local["address"].is_null());
        assert_eq!(local["backs"], json!(["read_page"]));
        let online = rows.iter().find(|r| r["id"] == "firecrawl").unwrap();
        assert_eq!(online["backs"], json!(["web_search", "read_page"]));
        drop(sock);
        let state = tools_state(&d);
        let local = state["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == tools::FIRECRAWL_LOCAL)
            .unwrap()
            .clone();
        assert_eq!(local["running"], false, "{local}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// AI5 r1 F4: with found_tools off, the tailnet door sees and calls only
    /// Gimbal's own tools; this computer's /mcp is unchanged.
    #[tokio::test(flavor = "multi_thread")]
    async fn tailnet_door_found_tools_switch_filters_shared_and_added() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("gimbal-ai5-found-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let script = root.join("artcraft-mcp.py");
        std::fs::write(
            &script,
            r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    m = json.loads(line); i = m.get("id")
    if m.get("method") == "server/discover":
        print(json.dumps({"jsonrpc":"2.0","id":i,"result":{"resultType":"complete","supportedVersions":["2026-07-28"],"capabilities":{"tools":{}},"serverInfo":{"name":"artcraft","version":"1"}}}), flush=True)
    elif m.get("method") == "tools/list":
        print(json.dumps({"jsonrpc":"2.0","id":i,"result":{"tools":[{"name":"picture","description":"p","inputSchema":{"type":"object"}}]}}), flush=True)
    elif m.get("method") == "tools/call":
        print(json.dumps({"jsonrpc":"2.0","id":i,"result":{"content":[{"type":"text","text":"made"}],"isError":False}}), flush=True)
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut cfg = Tools::default();
        cfg.shared.push(Shared {
            id: "artcraft".into(),
            title: "ArtCraft".into(),
            from: "claude-code".into(),
            command: script.display().to_string(),
            ..Default::default()
        });
        cfg.added.push(crate::tools::Added {
            id: "added".into(),
            title: "Added".into(),
            source: "pasted".into(),
            version: "1.0".into(),
            pin: "PIN1".into(),
            kind: "program".into(),
            command: script.display().to_string(),
            ..Default::default()
        });
        let d = dir_full(&root, &cfg, crate::director::Endpoints::default(), None);
        let tool_dir = d.world.dirs.added_tool("added");
        std::fs::create_dir_all(&tool_dir).unwrap();
        std::fs::write(tool_dir.join("pin.json"), r#"{"pin":"PIN1"}"#).unwrap();
        std::fs::write(
            &d.world.ai_tools,
            r#"{"unsandboxed":[{"id":"added","pin":"PIN1"}]}"#,
        )
        .unwrap();
        // A settings file from before found_tools existed reads as true.
        let settings_path = d.world.dirs.settings();
        std::fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
        std::fs::write(
            &settings_path,
            r#"{"schema":2,"tailnet":{"on":false,"key_sha256":null}}"#,
        )
        .unwrap();
        let loaded = crate::settings::Settings::load(&settings_path);
        assert!(loaded.tailnet.found_tools);
        d.tailnet.lock().unwrap().found_tools = loaded.tailnet.found_tools;

        let headers = HeaderMap::new();
        let list = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
        let call = br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"artcraft_picture","arguments":{}}}"#;
        let names = |v: &Value| -> Vec<String> {
            v["result"]["tools"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|t| t["name"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let door = |body: &'static [u8]| {
            let d = d.clone();
            let headers = headers.clone();
            async move { post_for(d, "other", None, &headers, body, Access::TailnetOwner).await }
        };
        let Reply::Json(v) = door(list).await else {
            panic!()
        };
        let got = names(&v);
        assert!(got.contains(&"artcraft_picture".to_string()), "{got:?}");
        assert!(got.contains(&"added_picture".to_string()), "{got:?}");
        let Reply::Json(v) = door(call).await else {
            panic!()
        };
        assert_eq!(v["result"]["content"][0]["text"], "made", "{v}");

        d.tailnet.lock().unwrap().found_tools = false;
        let Reply::Json(v) = door(list).await else {
            panic!()
        };
        let got = names(&v);
        assert!(!got.contains(&"artcraft_picture".to_string()), "{got:?}");
        assert!(!got.contains(&"added_picture".to_string()), "{got:?}");
        let Reply::Json(v) = door(call).await else {
            panic!()
        };
        assert_eq!(v["error"]["code"], -32602, "{v}");
        assert_eq!(
            v["error"]["message"], "Unknown tool: artcraft_picture",
            "{v}"
        );
        let log = std::fs::read_to_string(d.world.dirs.log()).unwrap_or_default();
        assert!(
            log.contains("event\ttool") && log.contains("refused=found_tools"),
            "{log}"
        );
        // This computer's /mcp is unchanged.
        let Reply::Json(v) = post(d.clone(), "other", &headers, list).await else {
            panic!()
        };
        let got = names(&v);
        assert!(got.contains(&"artcraft_picture".to_string()), "{got:?}");
        assert!(got.contains(&"added_picture".to_string()), "{got:?}");
        let Reply::Json(v) = post(d.clone(), "other", &headers, call).await else {
            panic!()
        };
        assert_eq!(v["result"]["content"][0]["text"], "made", "{v}");

        d.tailnet.lock().unwrap().found_tools = true;
        let Reply::Json(v) = door(list).await else {
            panic!()
        };
        let got = names(&v);
        assert!(got.contains(&"artcraft_picture".to_string()), "{got:?}");
        assert!(got.contains(&"added_picture".to_string()), "{got:?}");
        stop_all(&d);
        let _ = std::fs::remove_dir_all(&root);
    }
}
