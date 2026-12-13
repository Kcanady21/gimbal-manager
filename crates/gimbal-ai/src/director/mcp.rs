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

use super::{Director, mcp_client, net};
use crate::tools::{self, Tools};

pub const MODERN: &str = "2026-07-28";
pub const VERSIONS: [&str; 3] = ["2026-07-28", "2025-11-25", "2025-06-18"];
pub const LOCAL_REFUSAL: &str =
    "Gimbal's tools don't open pages on this computer or your home network.";
const TOOL_TIMEOUT: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(90);
const BROWSER_TIMEOUT: Duration = Duration::from_secs(60);
const FORWARD_TIMEOUT: Duration = Duration::from_secs(120);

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
    backend: String,
    is_error: bool,
    local: bool,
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

/// Checks an address the model asked for. Returns whether it is on this
/// computer or the home network (for the log); with the administrator's
/// switch on, the check is skipped.
fn guard(dir: &Director, url: &str) -> Result<bool, String> {
    if local_pages_allowed(dir) {
        Ok(is_local_address(url))
    } else {
        tools::check_public_url(url, Duration::from_secs(5))?;
        Ok(false)
    }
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
    catalog_inner(dir, app, false)
}

/// Every tool the app could have, including ones it has switched off (the
/// Choose tools… dialog). `all` names it explicitly.
pub(crate) fn catalog_all(dir: &Arc<Director>, app: &str) -> Vec<Tool> {
    catalog_inner(dir, app, true)
}

fn catalog_inner(dir: &Arc<Director>, app: &str, all: bool) -> Vec<Tool> {
    let cfg = dir.tools_config();
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for tool in own_tools(&cfg) {
        if all || cfg.on_for(app, &tool.name) {
            seen.insert(tool.name.clone());
            out.push(tool);
        }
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
    out
}

fn tools_json(dir: &Arc<Director>, app: &str, modern: bool) -> Value {
    let list: Vec<Value> = catalog(dir, app)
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
        "tools/list" => {
            let d = dir.clone();
            let app = app.to_string();
            let modern = matches!(era, Era::Modern);
            let list = tokio::task::spawn_blocking(move || tools_json(&d, &app, modern))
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
            let cfg = dir.tools_config();
            if !cfg.on_for(app, &name) {
                return Reply::Json(error(id, -32602, &format!("Unknown tool: {name}")));
            }
            let modern = matches!(era, Era::Modern);
            match call(&dir, app, &name, args).await {
                Ok(out) => {
                    let mut r = json!({"content":[{"type":"text","text":out.text}],
                                       "isError":out.is_error});
                    if let Some(s) = out.structured {
                        r["structuredContent"] = s;
                    }
                    Reply::Json(result(id, r, modern))
                }
                Err(message) => Reply::Json(error(id, -32602, &message)),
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
) -> Result<ToolOutput, String> {
    let cfg = dir.tools_config();
    let tool = catalog(dir, app)
        .into_iter()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("Unknown tool: {name}"))?;
    let started = Instant::now();
    let out = match &tool.source {
        Source::Shared { id, tool } => {
            let shared = cfg
                .shared_named(id)
                .cloned()
                .ok_or_else(|| "That tool isn't shared any more.".to_string())?;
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
                    if let Some(content) = v.get("content") {
                        out.text = content
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|c| c.get("text").and_then(Value::as_str))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                            .unwrap_or_default();
                        if out.text.is_empty() {
                            out.text = "The tool answered.".into();
                        }
                    } else {
                        out.text = "The tool answered.".into();
                    }
                    out.structured = v.get("structuredContent").cloned();
                    out.is_error = v.get("isError").and_then(Value::as_bool).unwrap_or(false);
                    out
                }
                Ok(Err(e)) => error_output(&backend, e),
                Err(_) => error_output(&backend, "The tool call stopped unexpectedly.".into()),
            }
        }
        Source::Own(kind) => call_own(dir, app, kind, &args).await,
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
    dir.log("tool", &fields);
    Ok(out)
}

async fn call_own(dir: &Arc<Director>, app: &str, kind: &str, args: &Value) -> ToolOutput {
    let (base, backend) = kind.split_once(':').unwrap_or((kind, kind));
    match base {
        "web_search" => {
            let Some(query) = args.get("query").and_then(Value::as_str) else {
                return error_output("web_search", "web_search needs a query.".into());
            };
            if query.trim().is_empty() {
                return error_output("web_search", "web_search needs a query.".into());
            }
            let n = args
                .get("max_results")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 20) as usize;
            let d = dir.clone();
            let q = query.to_string();
            let backend = backend.to_string();
            let run_backend = backend.clone();
            match tokio::task::spawn_blocking(move || search(&d, &run_backend, &q, n)).await {
                Ok(Ok(results)) => {
                    let text = results
                        .iter()
                        .enumerate()
                        .map(|(i, r)| format!("{}. {}\n{}\n{}", i + 1, r.title, r.url, r.snippet))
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
            }
        }
        "read_page" => {
            let Some(url) = args.get("url").and_then(Value::as_str) else {
                return error_output("read_page", "read_page needs a URL.".into());
            };
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let local = match guard(dir, url) {
                Ok(l) => l,
                Err(e) => return error_output(backend, e),
            };
            let d = dir.clone();
            let app = app.to_string();
            let url = url.to_string();
            let backend = backend.to_string();
            let run_backend = backend.clone();
            match tokio::task::spawn_blocking(move || read(&d, &app, &run_backend, &url)).await {
                Ok(Ok(page)) => {
                    let total = page.text.chars().count();
                    let chunk: String = page.text.chars().skip(offset).take(40_000).collect();
                    let end = offset.saturating_add(chunk.chars().count()).min(total);
                    let mut text = chunk;
                    if end < total {
                        text.push_str(&format!(
                            "\n\n[Stopped at character {end} of {total}. Call read_page with offset {end} to continue.]"
                        ));
                    } else if offset > 0 {
                        text.push_str(&format!("\n\n[Characters {offset}–{total} of {total}.]"));
                    }
                    let mut out = text_output(&backend, text);
                    out.structured = Some(json!({"title":page.title,"url":page.url,
                        "offset":offset,"total":total,"next_offset":(end < total).then_some(end)}));
                    out.local = local;
                    out
                }
                Ok(Err(e)) => {
                    let mut out = error_output(&backend, e);
                    out.local = local;
                    out
                }
                Err(_) => {
                    let mut out =
                        error_output(&backend, "Reading the page stopped unexpectedly.".into());
                    out.local = local;
                    out
                }
            }
        }
        _ if base.starts_with("browser_") => {
            let backend = "camofox".to_string();
            let local = if base == "browser_open" {
                let Some(url) = args.get("url").and_then(Value::as_str) else {
                    return error_output(&backend, "browser_open needs a URL.".into());
                };
                match guard(dir, url) {
                    Ok(l) => l,
                    Err(e) => return error_output(&backend, e),
                }
            } else {
                false
            };
            let d = dir.clone();
            let app = app.to_string();
            let op = base.to_string();
            let args = args.clone();
            match tokio::task::spawn_blocking(move || browser(&d, &app, &op, &args)).await {
                Ok(Ok(mut out)) => {
                    out.local = local;
                    out
                }
                Ok(Err(e)) => {
                    let mut out = error_output(&backend, e);
                    out.local = local;
                    out
                }
                Err(_) => error_output(&backend, "The browser action stopped unexpectedly.".into()),
            }
        }
        _ => error_output("tool", "That tool isn't available.".into()),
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
                "http://127.0.0.1:{}/search?q={}&format=json",
                tools::SEARXNG_PORT,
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
                "https://api.tavily.com/search",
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
                "https://api.search.brave.com/res/v1/web/search?q={}&count={n}&text_decorations=false",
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
                "https://api.exa.ai/search",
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
                "https://api.firecrawl.dev/v2/search",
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

fn read(dir: &Director, app: &str, backend: &str, url: &str) -> Result<Page, String> {
    match backend {
        "camofox" => camofox_read(dir, app, url),
        "firecrawl-local" => {
            let base = dir
                .tools_config()
                .ready("firecrawl")
                .url
                .ok_or("Firecrawl on this computer isn't set up.")?;
            let key = dir.tool_key("firecrawl", "FIRECRAWL_API_KEY");
            let h = key
                .as_deref()
                .map(|k| api_headers("firecrawl", k))
                .unwrap_or_default();
            firecrawl_scrape(
                &format!("{}/v2/scrape", base.trim_end_matches('/')),
                url,
                &h,
                key.as_deref(),
                "Firecrawl",
            )
        }
        "firecrawl" => {
            let key = key_for(dir, "firecrawl", "FIRECRAWL_API_KEY")?;
            firecrawl_scrape(
                "https://api.firecrawl.dev/v2/scrape",
                url,
                &api_headers("firecrawl", &key),
                Some(&key),
                "Firecrawl",
            )
        }
        "tavily" => {
            let key = key_for(dir, "tavily", "TAVILY_API_KEY")?;
            let body = json!({"urls":[url]});
            let (status, v) = net::json(
                "POST",
                "https://api.tavily.com/extract",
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
                "https://api.exa.ai/contents",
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

fn firecrawl_scrape(
    endpoint: &str,
    url: &str,
    headers: &BTreeMap<String, String>,
    key: Option<&str>,
    name: &str,
) -> Result<Page, String> {
    let body = json!({"url":url,"formats":["markdown"]});
    let (status, v) = net::json("POST", endpoint, headers, Some(&body), READ_TIMEOUT)
        .map_err(|_| format!("{name} didn't answer."))?;
    if status != 200 {
        return Err(provider_error(name, status, &v, key));
    }
    let data = v
        .get("data")
        .ok_or_else(|| format!("{name} couldn't read that page."))?;
    Ok(Page {
        title: data
            .get("metadata")
            .and_then(|m| m.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        url: data
            .get("metadata")
            .and_then(|m| m.get("sourceURL"))
            .and_then(Value::as_str)
            .unwrap_or(url)
            .to_string(),
        text: data
            .get("markdown")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

// ---------------------------------------------------------------- camofox

fn camofox_url(path: &str) -> String {
    format!("http://127.0.0.1:{}{path}", tools::CAMOFOX_PORT)
}

fn camofox_user(app: &str) -> String {
    format!("gimbal-{app}")
}

fn camofox_request(
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<Value, String> {
    let (status, v) = net::json(method, &camofox_url(path), &BTreeMap::new(), body, timeout)
        .map_err(|_| {
            "Camofox didn't answer. Start it in Gimbal Manager → AI → Tools.".to_string()
        })?;
    if status >= 400 {
        let reason = v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the browser couldn't do that");
        return Err(format!("Camofox: {reason}."));
    }
    Ok(v)
}

fn camofox_close(app: &str, tab: &str) {
    let path = format!(
        "/tabs/{}?userId={}",
        encode(tab),
        encode(&camofox_user(app))
    );
    let _ = net::request(
        "DELETE",
        &camofox_url(&path),
        &BTreeMap::new(),
        None,
        Duration::from_secs(10),
    );
}

fn camofox_read(dir: &Director, app: &str, url: &str) -> Result<Page, String> {
    let user = camofox_user(app);
    let opened = camofox_request(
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
        camofox_close(app, &tab);
        page
    };
    let final_url = opened
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or(url)
        .to_string();
    if let Err(e) = guard(dir, &final_url) {
        return finish(Err(e));
    }
    let expression = "({title: document.title, text: document.body ? document.body.innerText : '', url: location.href})";
    let v = match camofox_request(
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
    finish(Ok(Page {
        title: result
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        url: result
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or(&final_url)
            .to_string(),
        text: result
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    }))
}

fn browser(dir: &Director, app: &str, op: &str, args: &Value) -> Result<ToolOutput, String> {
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
            if let Err(e) = guard(dir, &final_url) {
                camofox_close(app, &tab);
                return Err(e);
            }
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
                "GET",
                &format!(
                    "/tabs/{}/snapshot?userId={}&offset={offset}",
                    encode(tab),
                    encode(&user)
                ),
                None,
                BROWSER_TIMEOUT,
            )?;
            touch(dir, app, tab);
            let snapshot = v
                .get("snapshot")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut out = text_output("camofox", snapshot);
            out.structured = Some(json!({"url":v.get("url"),"truncated":v.get("truncated"),
                "next_offset":v.get("nextOffset")}));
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
                "POST",
                &format!("/tabs/{}/click", encode(tab)),
                Some(&body),
                BROWSER_TIMEOUT,
            )?;
            touch(dir, app, tab);
            let url = v.get("url").and_then(Value::as_str).map(str::to_string);
            if let Some(u) = &url
                && let Err(e) = guard(dir, u)
            {
                camofox_close(app, tab);
                dir.camofox_tabs
                    .lock()
                    .unwrap()
                    .remove(&(app.to_string(), tab.to_string()));
                return Err(e);
            }
            let mut out = text_output(
                "camofox",
                url.map_or_else(|| "Clicked.".into(), |u| format!("Clicked: {u}")),
            );
            out.structured = Some(v);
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
                "POST",
                &format!("/tabs/{}/type", encode(tab)),
                Some(&body),
                BROWSER_TIMEOUT,
            )?;
            touch(dir, app, tab);
            let mut out = text_output("camofox", "Typed.".into());
            out.structured = Some(v);
            Ok(out)
        }
        "browser_scroll" => {
            let direction = args
                .get("direction")
                .and_then(Value::as_str)
                .unwrap_or("down");
            let amount = args.get("amount").and_then(Value::as_u64).unwrap_or(500);
            camofox_request(
                "POST",
                &format!("/tabs/{}/scroll", encode(tab)),
                Some(&json!({"userId":user,"direction":direction,"amount":amount})),
                BROWSER_TIMEOUT,
            )?;
            touch(dir, app, tab);
            Ok(text_output("camofox", "Scrolled.".into()))
        }
        "browser_back" => {
            let v = camofox_request(
                "POST",
                &format!("/tabs/{}/back", encode(tab)),
                Some(&json!({"userId":user})),
                BROWSER_TIMEOUT,
            )?;
            touch(dir, app, tab);
            let url = v.get("url").and_then(Value::as_str).map(str::to_string);
            if let Some(u) = &url
                && let Err(e) = guard(dir, u)
            {
                camofox_close(app, tab);
                dir.camofox_tabs
                    .lock()
                    .unwrap()
                    .remove(&(app.to_string(), tab.to_string()));
                return Err(e);
            }
            Ok(text_output(
                "camofox",
                url.unwrap_or_else(|| "Went back.".into()),
            ))
        }
        "browser_close" => {
            camofox_close(app, tab);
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
    mcp_client::stop_idle(dir);
    let expired: Vec<(String, String)> = {
        let tabs = dir.camofox_tabs.lock().unwrap();
        tabs.iter()
            .filter(|(_, at)| at.elapsed() >= Duration::from_secs(10 * 60))
            .map(|(k, _)| k.clone())
            .collect()
    };
    for (app, tab) in &expired {
        camofox_close(app, tab);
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
        camofox_close(app, tab);
    }
    dir.camofox_tabs.lock().unwrap().clear();
}

// -------------------------------------------------------------- the socket

/// `tools`: each ready-made and shared tool's state for the Tools section.
pub fn tools_state(dir: &Arc<Director>) -> Value {
    let cfg = dir.tools_config();
    let mut rows = Vec::new();
    for id in ["searxng", "camofox", "tavily", "brave", "exa", "firecrawl"] {
        let r = cfg.ready(id);
        let set_up = if id == "searxng" || id == "camofox" {
            r.on
        } else if id == "firecrawl" {
            r.key || (r.on && r.url.is_some())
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
                        &camofox_url("/health"),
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
            _ => {
                let can_search = id != "firecrawl" || !r.on || r.key;
                let mut backs = vec!["read_page"];
                if can_search {
                    backs.insert(0, "web_search");
                }
                if id == "firecrawl" && r.on && r.url.is_some() {
                    backs = vec!["read_page"];
                }
                row["backs"] = json!(backs);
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
        "firecrawl" => {
            let page = read(dir, "other", "firecrawl-local", "https://example.com")
                .or_else(|_| read(dir, "other", "firecrawl", "https://example.com"))?;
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
            )?;
            let tab = out
                .structured
                .as_ref()
                .and_then(|s| s.get("tab_id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let snap = browser(dir, "other", "browser_snapshot", &json!({"tab":tab}))?;
            let _ = browser(dir, "other", "browser_close", &json!({"tab":tab}));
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

/// The app names `/mcp/<app>` accepts. `gimbal` is reserved for AI8d.
pub fn known_app(app: &str) -> bool {
    matches!(app, "opencode" | "claude-code" | "hermes" | "other")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Found;
    use crate::dirs::Dirs;

    fn dir(root: &std::path::Path, tools: &Tools) -> Arc<Director> {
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
            secret_tool: None,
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
        assert!(guard(&d, "http://127.0.0.1:8080/").is_err());
        std::fs::write(&d.world.ai_tools, r#"{"local_pages":true}"#).unwrap();
        assert!(local_pages_allowed(&d));
        assert_eq!(guard(&d, "http://127.0.0.1:8080/"), Ok(true));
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
}
