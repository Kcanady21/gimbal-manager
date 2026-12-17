// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8d: the director runs Gimbal's assistant (AI-D20, AI-D11). Two socket
//! jobs:
//! - `assistant.ask {messages, web}`: the Ask page's question, answered in
//!   words;
//! - `assistant.run {system, schema, user, web}`: one of Gimbal's fixed jobs
//!   (where a `.deb` publishes updates) when it may use the web through
//!   Gimbal's tools, answered in the job's own form.
//!
//! Each job gets a random token. `/mcp/gimbal` answers only a live token, so
//! the assistant's file tools exist only while one of its questions runs.
//! The provider comes from `~/.config/gimbal/agents.json` (D16's file), read
//! at each job:
//! - Anthropic, OpenAI, an OpenAI-compatible server and a Local AI model:
//!   the director runs the tool loop itself, calling the tools in-process;
//! - Claude Code and OpenCode: the program runs once in an empty folder of
//!   its own, its own tools off, with one MCP server, `/mcp/gimbal` and the
//!   job's token.
//!
//! Events, on the socket's `events` stream: `assistant.step {id, line}` per
//! tool used, `assistant.approve {id, ask, path, folder, diff, new}` before
//! a change (files.rs), then `assistant.done {id, text | value}` or
//! `assistant.failed {id, message}`. Keys come from the keyring each time
//! and are never logged, put in an event or given to a tool.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Director, Fail, mcp, net};

/// Most tool calls one question may make (decision 3).
pub const MAX_CALLS: usize = 25;
/// A tool's answer is cut to this many characters before the model sees it.
pub const RESULT_CHARS: usize = 20_000;
/// The default Claude model, as Gimbal Manager's (gm-core's `default_model`).
const ANTHROPIC_MODEL: &str = "claude-opus-5-5";
const ANTHROPIC_VERSION: &str = "2026-10-21";
pub const OPENCODE_AGENT: &str = "gimbal-assistant";

/// The Ask page's system prompt.
pub const ASK_SYSTEM: &str = "You are Gimbal's assistant on a computer running Gimbal OS, a desktop Linux built on NixOS, with the Mango window manager and the Noctalia shell. Gimbal Manager is its settings app. The person may not be a programmer: answer in plain, short words, and say exactly which file and which line when something needs changing.\n\
When you have file tools, look before you answer: never guess what a file says. System files (/etc, /nix and the like) aren't edited on Gimbal OS: their settings change through Gimbal Manager's Settings or `gimbal apply`, so say where the person makes the change instead. If a change belongs in a file you may write, propose it with files_edit (or files_write for a new file): the person sees the exact change and decides; if they say no, don't try again in another way. You can't run commands or delete files. When you used the web, say where an answer came from.";

/// One running question.
pub struct Job {
    pub id: String,
    pub token: String,
    /// The web tools are offered (decision 4).
    pub web: bool,
    pub stopped: AtomicBool,
    pub calls: AtomicUsize,
    pub started: Instant,
}

impl Job {
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

/// A person's answer to a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Once,
    Always(PathBuf),
    NotNow,
    Never(PathBuf),
}

struct Pending {
    job: String,
    path: PathBuf,
    tx: std::sync::mpsc::Sender<Answer>,
}

/// The director's assistant state: running jobs by token, and the changes
/// waiting for an answer.
#[derive(Default)]
pub struct State {
    jobs: Mutex<BTreeMap<String, Arc<Job>>>,
    asks: Mutex<BTreeMap<String, Pending>>,
    next: AtomicU64,
}

impl State {
    pub fn job_for_token(&self, token: &str) -> Option<Arc<Job>> {
        if token.is_empty() {
            return None;
        }
        self.jobs
            .lock()
            .unwrap()
            .get(token)
            .filter(|j| !j.is_stopped())
            .cloned()
    }

    pub fn job_by_id(&self, id: &str) -> Option<Arc<Job>> {
        self.jobs
            .lock()
            .unwrap()
            .values()
            .find(|j| j.id == id)
            .cloned()
    }

    pub fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Registers a change waiting for an answer; the receiver gets it.
    pub fn pending(&self, job: &str, path: &Path) -> (String, std::sync::mpsc::Receiver<Answer>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ask = format!("c{}", self.next_id());
        self.asks.lock().unwrap().insert(
            ask.clone(),
            Pending {
                job: job.to_string(),
                path: path.to_path_buf(),
                tx,
            },
        );
        (ask, rx)
    }

    pub fn forget_ask(&self, ask: &str) {
        self.asks.lock().unwrap().remove(ask);
    }
}

/// A random token: 32 bytes from the kernel, as hex.
fn token() -> String {
    let mut bytes = [0u8; 32];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut bytes);
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// ---------------------------------------------------------- the settings

/// The assistant's part of `agents.json` (gm-core's `AgentSettings`, with
/// the assistant's settings flattened in).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Agents {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub functions: BTreeMap<String, bool>,
    #[serde(default)]
    pub web: Value,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub thinking: String,
}

impl Agents {
    pub fn load(path: &Path) -> Agents {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// gm-core's default provider is Anthropic.
    pub fn provider(&self) -> &str {
        if self.provider.is_empty() {
            "anthropic"
        } else {
            &self.provider
        }
    }

    /// "never", "ask" or "always" (the older file's true and false too).
    pub fn web(&self) -> &str {
        match &self.web {
            Value::Bool(true) => "always",
            Value::String(s) if s == "never" || s == "always" => s,
            _ => "ask",
        }
    }

    /// "low" (gm-core's default), "off" or "auto".
    pub fn thinking(&self) -> &str {
        match self.thinking.as_str() {
            "off" | "auto" => &self.thinking,
            _ => "low",
        }
    }

    pub fn function_on(&self, id: &str) -> bool {
        self.functions.get(id).copied().unwrap_or(true)
    }

    /// What's missing before it can be asked, in plain words.
    pub fn problem(&self) -> Option<String> {
        match self.provider() {
            "compatible" if self.endpoint.trim().is_empty() => {
                Some("Enter the server's address on the Assistant page.".into())
            }
            "local-ai" if self.model.trim().is_empty() => {
                Some("Choose a Local AI model on the Assistant page.".into())
            }
            "openai" if self.model.trim().is_empty() => {
                Some("Choose a model on the Assistant page.".into())
            }
            "anthropic" | "openai" | "compatible" | "local-ai" | "claude-code" | "opencode" => None,
            p => Some(format!("Gimbal doesn't know the provider {p}.")),
        }
    }
}

// --------------------------------------------------------------- the jobs

/// What a job answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ask,
    Run,
}

/// One message of the Ask page's conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub role: String,
    pub text: String,
}

/// What the job was given.
#[derive(Debug, Clone)]
pub struct Question {
    pub kind: Kind,
    pub system: String,
    pub messages: Vec<Message>,
    pub schema: Option<Value>,
}

/// `assistant.ask` and `assistant.run`: checks, then starts the job on a
/// thread of its own and answers `{id}` at once.
pub fn start(dir: &Arc<Director>, params: &Value, kind: Kind) -> Result<Value, Fail> {
    let bad = |m: &str| Fail::new(400, "assistant", m.to_string());
    if !dir.world.dirs.ai_on() {
        return Err(bad("AI is off."));
    }
    let agents = Agents::load(&dir.world.dirs.agents());
    if kind == Kind::Ask && !agents.function_on("ask") {
        return Err(bad("Ask the assistant is switched off."));
    }
    if let Some(p) = agents.problem() {
        return Err(Fail::new(400, "assistant", p));
    }
    let question = match kind {
        Kind::Ask => {
            let messages: Vec<Message> = params
                .get("messages")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|m| {
                            let text = m.get("text").and_then(Value::as_str)?.trim();
                            let role = match m.get("role").and_then(Value::as_str)? {
                                "assistant" => "assistant",
                                _ => "user",
                            };
                            (!text.is_empty()).then(|| Message {
                                role: role.into(),
                                text: text.into(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            if messages.last().is_none_or(|m| m.role != "user") {
                return Err(bad("There's no question to answer."));
            }
            Question {
                kind,
                system: ASK_SYSTEM.into(),
                messages,
                schema: None,
            }
        }
        Kind::Run => {
            let system = params
                .get("system")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("assistant.run needs its system prompt."))?;
            let user = params
                .get("user")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("assistant.run needs its message."))?;
            let schema = params
                .get("schema")
                .filter(|s| s.is_object())
                .cloned()
                .ok_or_else(|| bad("assistant.run needs the answer's form."))?;
            Question {
                kind,
                system: system.into(),
                messages: vec![Message {
                    role: "user".into(),
                    text: user.into(),
                }],
                schema: Some(schema),
            }
        }
    };
    let web =
        params.get("web").and_then(Value::as_bool).unwrap_or(false) && agents.web() != "never";
    let id = format!("a{}", dir.assistant.next_id());
    let job = Arc::new(Job {
        id: id.clone(),
        token: token(),
        web,
        stopped: AtomicBool::new(false),
        calls: AtomicUsize::new(0),
        started: Instant::now(),
    });
    dir.assistant
        .jobs
        .lock()
        .unwrap()
        .insert(job.token.clone(), job.clone());
    let handle = tokio::runtime::Handle::current();
    let d = dir.clone();
    std::thread::spawn(move || run_job(d, job, handle, agents, question));
    Ok(json!({ "id": id, "job": id }))
}

/// `assistant.stop {id}`: the job ends now; a change waiting for an answer
/// is Not now; an agent program is stopped.
pub fn stop(dir: &Director, params: &Value) -> Result<Value, Fail> {
    let id = params
        .get("id")
        .or_else(|| params.get("job"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let Some(job) = dir.assistant.job_by_id(id) else {
        return Ok(json!({ "stopped": false }));
    };
    job.stopped.store(true, Ordering::SeqCst);
    let asks: Vec<std::sync::mpsc::Sender<Answer>> = dir
        .assistant
        .asks
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, p)| p.job == id)
        .map(|(_, p)| p.tx.clone())
        .collect();
    for tx in asks {
        let _ = tx.send(Answer::NotNow);
    }
    Ok(json!({ "stopped": true }))
}

/// `assistant.answer {id, ask, answer, folder?}`: once, always, not_now or
/// never. Always and Never are kept for the folder (the file's own, or a
/// folder above it in the home folder the person chose).
pub fn answer(dir: &Director, params: &Value) -> Result<Value, Fail> {
    let bad = |m: &str| Fail::new(400, "assistant", m.to_string());
    let ask = params
        .get("ask")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("assistant.answer needs the change's ask."))?;
    let pending = dir
        .assistant
        .asks
        .lock()
        .unwrap()
        .remove(ask)
        .ok_or_else(|| bad("That change isn't waiting any more."))?;
    let parent = pending
        .path
        .parent()
        .unwrap_or(Path::new("/"))
        .to_path_buf();
    let folder = match params.get("folder").and_then(Value::as_str) {
        Some(f) if !f.is_empty() => {
            let f = PathBuf::from(f);
            let home = &dir.world.dirs.home;
            let ok = f.is_absolute()
                && pending.path.starts_with(&f)
                && (f == parent || f.starts_with(home));
            if !ok {
                // Put it back: the answer wasn't usable.
                dir.assistant
                    .asks
                    .lock()
                    .unwrap()
                    .insert(ask.into(), pending);
                return Err(bad(
                    "The folder must hold the file, and be in your home folder.",
                ));
            }
            f
        }
        _ => parent,
    };
    let a = match params.get("answer").and_then(Value::as_str).unwrap_or("") {
        "once" => Answer::Once,
        "always" => Answer::Always(folder),
        "never" => Answer::Never(folder),
        _ => Answer::NotNow,
    };
    let _ = pending.tx.send(a);
    Ok(json!({ "answered": true }))
}

fn emit(dir: &Director, job: &Job, event: &str, mut v: Value) {
    v["event"] = json!(event);
    v["id"] = json!(job.id);
    v["job"] = json!(job.id);
    dir.emit(v);
}

/// A step line under the answer: what a tool did, in words.
pub fn step(dir: &Director, job: &Job, line: &str) {
    emit(dir, job, "assistant.step", json!({ "line": line }));
}

fn run_job(
    dir: Arc<Director>,
    job: Arc<Job>,
    handle: tokio::runtime::Handle,
    agents: Agents,
    question: Question,
) {
    let provider = agents.provider().to_string();
    let result = match provider.as_str() {
        "claude-code" | "opencode" => run_program(&dir, &job, &agents, &question),
        _ => run_http(&dir, &job, &handle, &agents, &question),
    };
    let stopped = job.is_stopped();
    dir.assistant.jobs.lock().unwrap().remove(&job.token);
    let _ = std::fs::remove_dir_all(dir.world.dirs.assistant_runs().join(&job.id));
    let ms = job.started.elapsed().as_millis();
    let calls = job.calls.load(Ordering::SeqCst);
    // A fixed job's answer must be in its form (decision 3).
    let result = match (result, question.kind, &question.schema) {
        (Ok(text), Kind::Run, Some(schema)) if !in_form(schema, &text) => {
            Err("The assistant didn't answer in the required form.".to_string())
        }
        (r, _, _) => r,
    };
    let ok = match (&result, stopped) {
        (_, true) => "stopped",
        (Ok(_), _) => "ok",
        (Err(_), _) => "error",
    };
    dir.log(
        "assistant",
        &[
            ("job", job.id.clone()),
            (
                "kind",
                match question.kind {
                    Kind::Ask => "ask".into(),
                    Kind::Run => "run".into(),
                },
            ),
            ("provider", provider),
            ("web", job.web.to_string()),
            ("calls", calls.to_string()),
            ("ms", ms.to_string()),
            ("ok", ok.into()),
        ],
    );
    if stopped {
        emit(
            &dir,
            &job,
            "assistant.failed",
            json!({ "message": "Stopped." }),
        );
        return;
    }
    match result {
        Ok(text) => match question.kind {
            Kind::Ask => emit(&dir, &job, "assistant.done", json!({ "text": text })),
            Kind::Run => match parse_json(&text) {
                Some(v) => emit(&dir, &job, "assistant.done", json!({ "value": v })),
                None => emit(
                    &dir,
                    &job,
                    "assistant.failed",
                    json!({ "message": "The assistant didn't answer in the required form." }),
                ),
            },
        },
        Err(message) => emit(
            &dir,
            &job,
            "assistant.failed",
            json!({ "message": message }),
        ),
    }
}

/// Whether a reply is an object with the form's required fields (a model
/// that used tools may answer in its own shape; it's then asked once more).
pub fn in_form(schema: &Value, text: &str) -> bool {
    let Some(v) = parse_json(text) else {
        return false;
    };
    schema
        .get("required")
        .and_then(Value::as_array)
        .is_none_or(|req| {
            req.iter()
                .filter_map(Value::as_str)
                .all(|k| v.get(k).is_some())
        })
}

/// An answer object from a reply that may wrap it in a ``` block or a
/// sentence.
pub fn parse_json(text: &str) -> Option<Value> {
    let t = text.trim();
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .map(|r| r.trim_end().trim_end_matches("```"))
        .unwrap_or(t)
        .trim();
    if let Ok(v) = serde_json::from_str::<Value>(t)
        && v.is_object()
    {
        return Some(v);
    }
    let (a, b) = (t.find('{')?, t.rfind('}')?);
    (b > a)
        .then(|| serde_json::from_str::<Value>(&t[a..=b]).ok())
        .flatten()
        .filter(Value::is_object)
}

// --------------------------------------------------- the tool loop (HTTP)

/// A tool the model may call: its name, words and input schema.
#[derive(Debug, Clone)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

fn cut(text: &str) -> String {
    if text.chars().count() <= RESULT_CHARS {
        return text.to_string();
    }
    let mut s: String = text.chars().take(RESULT_CHARS).collect();
    s.push_str("\n\n[Cut here to fit. Ask the tool for the next part with its offset.]");
    s
}

/// The provider's key from the desktop keyring, where Gimbal Manager keeps
/// it (`application gimbal-manager provider <id>`). Never logged.
fn provider_key(dir: &Director, provider: &str) -> Option<String> {
    let program = dir
        .world
        .secret_tool
        .clone()
        .unwrap_or_else(|| PathBuf::from("secret-tool"));
    let out = Command::new(program)
        .args([
            "lookup",
            "application",
            "gimbal-manager",
            "provider",
            provider,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let k = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    (!k.is_empty()).then_some(k)
}

/// `assistant.models {provider, endpoint}` (AI8e F2): the models a
/// provider offers, for the Assistant page's drop-down. A compatible
/// server is asked at its address as typed, then with `/v1` added; the
/// key (if one is saved) goes in a header through curl's standard input.
/// Answers `{"models": [...], "listed": bool, "endpoint": "..."}`.
pub fn models(dir: &Director, params: &Value) -> Result<Value, Fail> {
    let provider = params["provider"].as_str().unwrap_or("");
    let limit = Duration::from_secs(10);
    let mut headers = BTreeMap::new();
    let tries: Vec<(String, String)> = match provider {
        "compatible" => {
            let typed = params["endpoint"].as_str().unwrap_or("").trim();
            if typed.is_empty() {
                return Err(Fail::new(
                    400,
                    "assistant",
                    "Type the server's address first.",
                ));
            }
            let mut base = typed.trim_end_matches('/').to_string();
            for tail in ["/chat/completions", "/models"] {
                if let Some(b) = base.strip_suffix(tail) {
                    base = b.to_string();
                }
            }
            if !base.contains("://") {
                base = format!("http://{base}");
            }
            if let Some(k) = provider_key(dir, "compatible") {
                headers.insert("Authorization".to_string(), format!("Bearer {k}"));
            }
            let mut t = vec![(format!("{base}/models"), base.clone())];
            if !base.ends_with("/v1") {
                t.push((format!("{base}/v1/models"), format!("{base}/v1")));
            }
            t
        }
        "openai" => {
            let k = provider_key(dir, "openai")
                .ok_or_else(|| Fail::new(400, "assistant", "Save an OpenAI API key first."))?;
            headers.insert("Authorization".to_string(), format!("Bearer {k}"));
            let base = dir.world.endpoints.openai.clone();
            vec![(format!("{base}/v1/models"), String::new())]
        }
        "anthropic" => {
            let k = provider_key(dir, "anthropic")
                .ok_or_else(|| Fail::new(400, "assistant", "Save an Anthropic API key first."))?;
            headers.insert("x-api-key".to_string(), k);
            headers.insert(
                "anthropic-version".to_string(),
                ANTHROPIC_VERSION.to_string(),
            );
            let base = dir.world.endpoints.anthropic.clone();
            vec![(format!("{base}/v1/models?limit=1000"), String::new())]
        }
        _ => {
            return Err(Fail::new(
                400,
                "assistant",
                "This provider has no list of models to read.",
            ));
        }
    };
    let host = |url: &str| -> String {
        let rest = url.split_once("://").map_or(url, |(_, r)| r);
        rest.split('/').next().unwrap_or(rest).to_string()
    };
    let mut last: Option<(u16, String)> = None;
    for (url, endpoint) in &tries {
        let reply = net::request("GET", url, &headers, None, limit)
            .map_err(|_| Fail::new(502, "assistant", format!("Couldn't reach {}.", host(url))))?;
        match reply.status {
            200 => {
                let v: Value = serde_json::from_str(&reply.body).unwrap_or_default();
                let list = v
                    .get("data")
                    .or_else(|| v.get("models"))
                    .and_then(Value::as_array);
                let mut ids: Vec<String> = list
                    .map(|l| {
                        l.iter()
                            .filter_map(|m| {
                                m.get("id")
                                    .or_else(|| m.get("name"))
                                    .and_then(Value::as_str)
                                    .map(str::to_string)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                ids.sort();
                ids.dedup();
                return Ok(json!({
                    "models": ids,
                    "listed": list.is_some(),
                    "endpoint": endpoint,
                }));
            }
            401 | 403 => {
                return Err(Fail::new(502, "assistant", "The server refused the key."));
            }
            code => last = Some((code, reply.body)),
        }
    }
    let (code, _) = last.unwrap_or((0, String::new()));
    if code == 404 {
        // A server that answers but has no list.
        let endpoint = tries.first().map(|(_, e)| e.clone()).unwrap_or_default();
        return Ok(json!({ "models": [], "listed": false, "endpoint": endpoint }));
    }
    Err(Fail::new(
        502,
        "assistant",
        format!(
            "{} answered with an error ({code}).",
            tries.first().map_or(String::new(), |(u, _)| host(u))
        ),
    ))
}

fn service_error(status: u16, body: &str, key: Option<&str>) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let detail = v
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| v.get("error").and_then(Value::as_str))
        .unwrap_or("");
    let detail: String = crate::tools::redact(detail, key)
        .chars()
        .take(300)
        .collect();
    match status {
        401 | 403 => {
            "The assistant's service refused the key: check it on the Assistant page.".into()
        }
        429 | 402 => "The assistant's service is busy or out of credit. Try again later.".into(),
        _ if detail.is_empty() => {
            format!("The assistant's service couldn't answer (HTTP {status}).")
        }
        _ => format!("The assistant's service said: {detail}"),
    }
}

/// The model's context size in tokens: Local AI's from the director's own
/// list, otherwise a large online model's.
fn context_tokens(dir: &Director, agents: &Agents) -> usize {
    if agents.provider() == "local-ai" {
        let want = agents.model.trim();
        if let Some(m) = dir.models().into_iter().find(|m| m.name == want)
            && m.context > 0
        {
            return m.context as usize;
        }
        return 32_768;
    }
    200_000
}

/// Takes the oldest tool results out until the conversation fits in 80 %
/// of the model's context (about 4 characters a token). Returns whether
/// anything was taken out.
fn fit(messages: &mut [Value], context: usize, anthropic: bool) -> bool {
    let limit = context.saturating_mul(4) * 8 / 10;
    let size = |m: &[Value]| -> usize { m.iter().map(|v| v.to_string().len()).sum() };
    let mut trimmed = false;
    let mut i = 0;
    while size(messages) > limit && i < messages.len() {
        let m = &mut messages[i];
        if anthropic {
            if let Some(blocks) = m.get_mut("content").and_then(Value::as_array_mut) {
                for b in blocks {
                    if b.get("type").and_then(Value::as_str) == Some("tool_result")
                        && b.get("content").and_then(Value::as_str) != Some(REMOVED)
                    {
                        b["content"] = json!(REMOVED);
                        trimmed = true;
                    }
                }
            }
        } else if m.get("role").and_then(Value::as_str) == Some("tool")
            && m.get("content").and_then(Value::as_str) != Some(REMOVED)
        {
            m["content"] = json!(REMOVED);
            trimmed = true;
        }
        i += 1;
    }
    trimmed
}

const REMOVED: &str = "[Taken out to make room.]";

fn time_left(dir: &Director, job: &Job) -> Result<Duration, String> {
    let limit = dir.cfg.assistant_limit;
    let used = job.started.elapsed();
    if used >= limit {
        return Err(format!(
            "The assistant took longer than {} minutes, so Gimbal stopped it.",
            limit.as_secs().div_ceil(60)
        ));
    }
    Ok(limit - used)
}

/// Calls one tool for the model, in-process, through the same path as
/// `/mcp/gimbal` (step lines, the call limit, the log).
fn call_tool(
    dir: &Arc<Director>,
    job: &Arc<Job>,
    handle: &tokio::runtime::Handle,
    name: &str,
    args: Value,
) -> (String, bool) {
    let (text, is_error) = handle.block_on(mcp::call_for_job(dir, job, name, args));
    (cut(&text), is_error)
}

fn run_http(
    dir: &Arc<Director>,
    job: &Arc<Job>,
    handle: &tokio::runtime::Handle,
    agents: &Agents,
    q: &Question,
) -> Result<String, String> {
    let tools = handle.block_on(mcp::gimbal_tools(dir, job));
    let context = context_tokens(dir, agents);
    match agents.provider() {
        "anthropic" => anthropic_loop(dir, job, handle, agents, q, &tools, context),
        _ => openai_loop(dir, job, handle, agents, q, &tools, context),
    }
}

fn anthropic_loop(
    dir: &Arc<Director>,
    job: &Arc<Job>,
    handle: &tokio::runtime::Handle,
    agents: &Agents,
    q: &Question,
    tools: &[ToolDef],
    context: usize,
) -> Result<String, String> {
    let key = provider_key(dir, "anthropic")
        .ok_or("There's no Claude API key saved. Add it on the Assistant page.")?;
    let model = if agents.model.trim().is_empty() {
        ANTHROPIC_MODEL.to_string()
    } else {
        agents.model.trim().to_string()
    };
    let mut messages: Vec<Value> = q
        .messages
        .iter()
        .map(|m| json!({ "role": m.role, "content": m.text }))
        .collect();
    let tool_list: Vec<Value> = tools
        .iter()
        .map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema }))
        .collect();
    let mut headers = BTreeMap::new();
    headers.insert("x-api-key".to_string(), key.clone());
    headers.insert(
        "anthropic-version".to_string(),
        ANTHROPIC_VERSION.to_string(),
    );
    let url = format!("{}/v1/messages", dir.world.endpoints.anthropic);
    let mut offer_tools = !tool_list.is_empty();
    let mut asked_for_form = false;
    loop {
        if job.is_stopped() {
            return Err("Stopped.".into());
        }
        let left = time_left(dir, job)?;
        if fit(&mut messages, context, true) {
            step(
                dir,
                job,
                "Some earlier results were taken out to fit the model's memory.",
            );
        }
        let mut body = json!({
            "model": model,
            "max_tokens": 16000,
            "system": q.system,
            "messages": messages,
        });
        if offer_tools {
            body["tools"] = json!(tool_list);
        }
        if agents.thinking() != "auto" {
            body["output_config"] = json!({ "effort": "low" });
        }
        if let Some(schema) = &q.schema
            && (!offer_tools || asked_for_form)
        {
            body["output_config"]["format"] = json!({ "type": "json_schema", "schema": schema });
        }
        let reply = net::request(
            "POST",
            &url,
            &with_json(&headers),
            Some(&body.to_string()),
            left,
        )
        .map_err(|_| "The assistant's service didn't answer.".to_string())?;
        if reply.status != 200 {
            return Err(service_error(reply.status, &reply.body, Some(&key)));
        }
        let v: Value = serde_json::from_str(&reply.body)
            .map_err(|_| "The assistant's reply wasn't readable.".to_string())?;
        match v.get("stop_reason").and_then(Value::as_str) {
            Some("refusal") => return Err("The assistant declined to answer.".into()),
            Some("max_tokens") => {
                return Err("The assistant's answer was too long and got cut off.".into());
            }
            _ => {}
        }
        let content = v.get("content").cloned().unwrap_or_else(|| json!([]));
        let blocks = content.as_array().cloned().unwrap_or_default();
        let uses: Vec<&Value> = blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
            .collect();
        let text = blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        if uses.is_empty() {
            if let Some(schema) = &q.schema
                && !in_form(schema, &text)
                && !asked_for_form
            {
                // Tools first, then the form: ask once more, no tools.
                asked_for_form = true;
                offer_tools = false;
                messages.push(json!({ "role": "assistant", "content": content }));
                messages.push(json!({ "role": "user", "content": "Give your answer now, in the required form only." }));
                continue;
            }
            return Ok(text);
        }
        messages.push(json!({ "role": "assistant", "content": content }));
        let mut results = Vec::new();
        for u in uses {
            let name = u.get("name").and_then(Value::as_str).unwrap_or("");
            let args = u.get("input").cloned().unwrap_or_else(|| json!({}));
            let (out, is_error) = call_tool(dir, job, handle, name, args);
            results.push(json!({
                "type": "tool_result",
                "tool_use_id": u.get("id").cloned().unwrap_or(Value::Null),
                "content": out,
                "is_error": is_error,
            }));
        }
        messages.push(json!({ "role": "user", "content": results }));
        if job.calls.load(Ordering::SeqCst) >= MAX_CALLS {
            offer_tools = false;
        }
    }
}

fn with_json(h: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut h = h.clone();
    h.insert("Content-Type".into(), "application/json".into());
    h
}

/// The chat completions address for OpenAI, a compatible server, or the
/// director's own (Local AI).
fn openai_url(dir: &Director, agents: &Agents) -> String {
    match agents.provider() {
        "openai" => format!("{}/v1/chat/completions", dir.world.endpoints.openai),
        "local-ai" => format!("http://127.0.0.1:{}/v1/chat/completions", dir.cfg.port),
        _ => {
            let base = agents.endpoint.trim().trim_end_matches('/');
            if base.ends_with("/chat/completions") {
                base.to_string()
            } else {
                format!("{base}/chat/completions")
            }
        }
    }
}

fn openai_loop(
    dir: &Arc<Director>,
    job: &Arc<Job>,
    handle: &tokio::runtime::Handle,
    agents: &Agents,
    q: &Question,
    tools: &[ToolDef],
    context: usize,
) -> Result<String, String> {
    let provider = agents.provider();
    let key = match provider {
        "openai" => Some(
            provider_key(dir, "openai")
                .ok_or("There's no OpenAI API key saved. Add it on the Assistant page.")?,
        ),
        "compatible" => provider_key(dir, "compatible"),
        _ => None,
    };
    let mut headers = BTreeMap::new();
    if let Some(k) = &key {
        headers.insert("Authorization".to_string(), format!("Bearer {k}"));
    }
    let url = openai_url(dir, agents);
    let mut messages: Vec<Value> = vec![json!({ "role": "system", "content": q.system })];
    messages.extend(
        q.messages
            .iter()
            .map(|m| json!({ "role": m.role, "content": m.text })),
    );
    let tool_list: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({ "type": "function",
                    "function": { "name": t.name, "description": t.description, "parameters": t.schema } })
        })
        .collect();
    let mut offer_tools = !tool_list.is_empty();
    let mut asked_for_form = false;
    loop {
        if job.is_stopped() {
            return Err("Stopped.".into());
        }
        let left = time_left(dir, job)?;
        if fit(&mut messages, context, false) {
            step(
                dir,
                job,
                "Some earlier results were taken out to fit the model's memory.",
            );
        }
        let mut body = json!({ "model": agents.model.trim(), "messages": messages });
        if offer_tools {
            body["tools"] = json!(tool_list);
        }
        match agents.thinking() {
            "low" => body["reasoning_effort"] = json!("low"),
            "off" => body["reasoning_effort"] = json!("none"),
            _ => {}
        }
        if let Some(schema) = &q.schema
            && (!offer_tools || asked_for_form)
        {
            body["response_format"] = json!({ "type": "json_schema",
                "json_schema": { "name": "gimbal_answer", "strict": true, "schema": schema } });
        }
        let reply = net::request(
            "POST",
            &url,
            &with_json(&headers),
            Some(&body.to_string()),
            left,
        )
        .map_err(|_| {
            if provider == "local-ai" {
                "Local AI didn't answer.".to_string()
            } else {
                "The assistant's service didn't answer.".to_string()
            }
        })?;
        if reply.status != 200 {
            return Err(service_error(reply.status, &reply.body, key.as_deref()));
        }
        let v: Value = serde_json::from_str(&reply.body)
            .map_err(|_| "The assistant's reply wasn't readable.".to_string())?;
        let msg = v
            .pointer("/choices/0/message")
            .cloned()
            .ok_or("The assistant's reply had no answer in it.")?;
        let text = msg
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let calls = msg
            .get("tool_calls")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if calls.is_empty() {
            if q.schema.as_ref().is_some_and(|s| !in_form(s, &text)) && !asked_for_form {
                asked_for_form = true;
                offer_tools = false;
                messages.push(json!({ "role": "assistant", "content": text }));
                messages.push(json!({ "role": "user", "content": "Give your answer now, in the required form only." }));
                continue;
            }
            return Ok(text);
        }
        let mut kept = json!({ "role": "assistant", "content": msg.get("content").cloned().unwrap_or(Value::Null),
                               "tool_calls": calls });
        if let Some(r) = msg.get("reasoning_content") {
            kept["reasoning_content"] = r.clone();
        }
        messages.push(kept);
        for c in &calls {
            let name = c
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let args = c
                .pointer("/function/arguments")
                .map(|a| match a {
                    Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
                    other => other.clone(),
                })
                .unwrap_or_else(|| json!({}));
            let (out, _) = call_tool(dir, job, handle, name, args);
            messages.push(json!({ "role": "tool",
                                  "tool_call_id": c.get("id").cloned().unwrap_or(Value::Null),
                                  "content": out }));
        }
        if job.calls.load(Ordering::SeqCst) >= MAX_CALLS {
            offer_tools = false;
        }
    }
}

// ------------------------------------------------ Claude Code and OpenCode

/// Where an agent program is. The director runs as a user unit whose PATH
/// is short, so the system's and the person's usual folders are looked in
/// too. Tests point `agent_bin_dir` at stand-ins.
pub fn find_program(dir: &Director, name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let runs = |p: &Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if let Some(b) = &dir.world.agent_bin_dir {
        let p = b.join(name);
        return runs(&p).then_some(p);
    }
    let home = &dir.world.dirs.home;
    let user = std::env::var("USER").unwrap_or_default();
    let mut places: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    places.extend([
        home.join(".local/bin"),
        home.join(".opencode/bin"),
        home.join(".claude/local"),
        home.join(".npm-global/bin"),
        home.join(".bun/bin"),
        PathBuf::from(format!("/etc/profiles/per-user/{user}/bin")),
        PathBuf::from("/run/current-system/sw/bin"),
    ]);
    places.into_iter().map(|d| d.join(name)).find(|p| runs(p))
}

/// The conversation for a program that takes one message: earlier turns as
/// text, then the new question.
fn transcript(messages: &[Message]) -> String {
    if messages.len() <= 1 {
        return messages.last().map(|m| m.text.clone()).unwrap_or_default();
    }
    let mut out = String::from("The conversation so far:\n\n");
    for m in &messages[..messages.len() - 1] {
        let who = if m.role == "assistant" {
            "You"
        } else {
            "The person"
        };
        out.push_str(&format!("{who}: {}\n\n", m.text));
    }
    out.push_str(&format!(
        "The person's new message:\n{}",
        messages.last().map(|m| m.text.as_str()).unwrap_or("")
    ));
    out
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())
}

/// The arguments and files for one program run (decision 3).
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramRun {
    pub program: &'static str,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Files to write in the run's folder first (name, contents), 0600.
    pub files: Vec<(String, String)>,
}

/// Claude Code: no built-in tool, only `/mcp/gimbal`'s, nothing asked.
/// OpenCode: an agent whose rules deny everything but `gimbal`'s tools.
pub fn program_run(
    agents: &Agents,
    q: &Question,
    mcp_url: &str,
    token: &str,
    folder: &Path,
) -> ProgramRun {
    let model = agents.model.trim().to_string();
    match agents.provider() {
        "claude-code" => {
            let config = json!({ "mcpServers": { "gimbal": {
                "type": "http", "url": mcp_url,
                "headers": { "Authorization": format!("Bearer {token}") } } } });
            let config_path = folder.join("mcp.json");
            let mut args: Vec<String> = [
                "-p",
                "--tools",
                "",
                "--restricted",
                "--strict-mcp-config",
                "--mcp-config",
            ]
            .map(String::from)
            .to_vec();
            args.push(config_path.display().to_string());
            args.extend(
                [
                    "--allowedTools",
                    "mcp__gimbal",
                    "--disable-slash-commands",
                    "--permission-mode",
                    "dontAsk",
                    "--no-session-persistence",
                    "--output-format",
                    "json",
                    "--system-prompt",
                ]
                .map(String::from),
            );
            args.push(q.system.clone());
            if let Some(s) = &q.schema {
                args.extend(["--json-schema".into(), s.to_string()]);
            }
            if !model.is_empty() {
                args.extend(["--model".into(), model]);
            }
            if agents.thinking() != "auto" {
                args.extend(["--effort".into(), "low".into()]);
            }
            ProgramRun {
                program: "claude",
                args,
                env: Vec::new(),
                files: vec![("mcp.json".into(), config.to_string())],
            }
        }
        _ => {
            let prompt = match &q.schema {
                Some(s) => format!(
                    "{}\n\nThe JSON object must match this JSON Schema exactly, with no other text around it:\n{s}",
                    q.system
                ),
                None => q.system.clone(),
            };
            let config = json!({
                "$schema": "https://opencode.ai/config.json",
                "mcp": { "gimbal": { "type": "remote", "url": mcp_url, "enabled": true,
                                     "headers": { "Authorization": format!("Bearer {token}") } } },
                "agent": {
                    OPENCODE_AGENT: {
                        "mode": "primary",
                        "description": "Gimbal's assistant: only Gimbal's own tools",
                        "prompt": prompt,
                        "permission": { "*": "deny", "gimbal_*": "allow" }
                    },
                    "title": { "disable": true }
                }
            });
            let config_path = folder.join("opencode.json");
            let mut args: Vec<String> = [
                "run",
                "--standalone",
                "--archived",
                "--agent",
                OPENCODE_AGENT,
                "--format",
                "json",
            ]
            .map(String::from)
            .to_vec();
            if !model.is_empty() {
                args.extend(["--model".into(), model]);
            }
            ProgramRun {
                program: "opencode",
                args,
                env: vec![("OPENCODE_CONFIG".into(), config_path.display().to_string())],
                files: vec![("opencode.json".into(), config.to_string())],
            }
        }
    }
}

fn run_program(
    dir: &Arc<Director>,
    job: &Arc<Job>,
    agents: &Agents,
    q: &Question,
) -> Result<String, String> {
    let folder = dir.world.dirs.assistant_runs().join(&job.id);
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .map_err(|_| "Couldn't make the assistant's folder.".to_string())?;
    }
    let work = folder.join("work");
    let _ = std::fs::create_dir_all(&work);
    let url = format!("http://127.0.0.1:{}/mcp/gimbal", dir.cfg.port);
    let run = program_run(agents, q, &url, &job.token, &folder);
    for (name, text) in &run.files {
        write_private(&folder.join(name), text)
            .map_err(|_| "Couldn't write the assistant's settings.".to_string())?;
    }
    let who = if run.program == "claude" {
        "Claude Code"
    } else {
        "OpenCode"
    };
    let program = find_program(dir, run.program)
        .ok_or_else(|| format!("{who} isn't installed, or Gimbal can't find it."))?;
    let mut child = Command::new(program)
        .args(&run.args)
        .envs(run.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&work)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| format!("Couldn't start {who}."))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(transcript(&q.messages).as_bytes());
    }
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        s
    });
    let err_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = err_pipe.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        s
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {}
            Err(_) => break None,
        }
        if job.is_stopped() || time_left(dir, job).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_t.join();
            let _ = err_t.join();
            return Err(match time_left(dir, job) {
                Err(e) => e,
                Ok(_) => "Stopped.".into(),
            });
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let out = out_t.join().unwrap_or_default();
    let _err = err_t.join().unwrap_or_default();
    let text = if run.program == "claude" {
        claude_answer(&out, q.schema.is_some())?
    } else {
        opencode_answer(&out)?
    };
    if text.trim().is_empty() && status.is_some_and(|s| !s.success()) {
        return Err(format!("{who} stopped without an answer."));
    }
    Ok(text)
}

/// Claude Code's `--output-format json`: `result`, or `structured_output`
/// with `--json-schema`.
pub fn claude_answer(out: &str, form: bool) -> Result<String, String> {
    let v: Value = serde_json::from_str(out.trim())
        .map_err(|_| "Claude Code's reply wasn't readable.".to_string())?;
    let said = v.get("result").and_then(Value::as_str).unwrap_or("").trim();
    if v.get("is_error").and_then(Value::as_bool) == Some(true)
        || v.get("subtype")
            .and_then(Value::as_str)
            .is_some_and(|s| s != "success")
    {
        return Err(if said.is_empty() {
            "Claude Code couldn't answer.".into()
        } else {
            format!("Claude Code said: {said}")
        });
    }
    if form && let Some(o) = v.get("structured_output").filter(|s| s.is_object()) {
        return Ok(o.to_string());
    }
    Ok(said.to_string())
}

/// OpenCode's `--format json` lines: the text parts, in order; an error
/// line is the failure.
pub fn opencode_answer(out: &str) -> Result<String, String> {
    let mut parts: Vec<String> = Vec::new();
    for line in out.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match v.get("type").and_then(Value::as_str) {
            Some("error") => {
                let msg = v
                    .pointer("/error/message")
                    .or_else(|| v.pointer("/error/data/message"))
                    .and_then(Value::as_str)
                    .unwrap_or("it stopped with an error");
                return Err(format!("OpenCode said: {msg}"));
            }
            Some("text") => {
                if let Some(t) = v.pointer("/part/text").and_then(Value::as_str) {
                    parts.push(t.to_string());
                }
            }
            _ => {}
        }
    }
    if parts.is_empty() {
        return Err("OpenCode's reply had no answer in it.".into());
    }
    // The last text part is the answer; earlier ones are what it said
    // between tool calls.
    Ok(parts.last().cloned().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agents(provider: &str) -> Agents {
        Agents {
            enabled: true,
            provider: provider.into(),
            ..Agents::default()
        }
    }

    #[test]
    fn the_settings_read_like_gm_cores() {
        let a: Agents = serde_json::from_str(
            r#"{"enabled":true,"provider":"local-ai","model":"qwen","web":true,"thinking":"off","functions":{"ask":false}}"#,
        )
        .unwrap();
        assert_eq!(a.provider(), "local-ai");
        assert_eq!(a.web(), "always");
        assert_eq!(a.thinking(), "off");
        assert!(!a.function_on("ask"));
        assert!(a.function_on("update-sources"));
        assert_eq!(a.problem(), None);
        assert_eq!(Agents::default().provider(), "anthropic");
        assert_eq!(Agents::default().web(), "ask");
        assert_eq!(Agents::default().thinking(), "low");
        assert!(agents("local-ai").problem().is_some(), "needs a model");
        assert!(agents("compatible").problem().is_some(), "needs an address");
        assert!(agents("claude-code").problem().is_none());
    }

    #[test]
    fn claude_code_gets_only_gimbals_tools_and_the_token_stays_in_a_file() {
        let q = Question {
            kind: Kind::Ask,
            system: ASK_SYSTEM.into(),
            messages: vec![Message {
                role: "user".into(),
                text: "Where is my Mango config?".into(),
            }],
            schema: None,
        };
        let mut a = agents("claude-code");
        a.model = "haiku".into();
        let run = program_run(
            &a,
            &q,
            "http://127.0.0.1:13300/mcp/gimbal",
            "tok123",
            Path::new("/run/x"),
        );
        assert_eq!(run.program, "claude");
        let joined = run.args.join(" ");
        for wanted in [
            "--tools  --restricted --strict-mcp-config --mcp-config /run/x/mcp.json",
            "--allowedTools mcp__gimbal",
            "--permission-mode dontAsk",
            "--no-session-persistence",
            "--model haiku",
        ] {
            assert!(joined.contains(wanted), "{wanted} in {joined}");
        }
        assert!(
            !joined.contains("tok123"),
            "the token isn't on the command line"
        );
        assert!(run.files[0].1.contains("Bearer tok123"));
        let mut o = agents("opencode");
        o.model = "ollama-cloud/deepseek-v4.1-flash".into();
        let run = program_run(
            &o,
            &q,
            "http://127.0.0.1:13300/mcp/gimbal",
            "tok123",
            Path::new("/run/x"),
        );
        assert_eq!(run.program, "opencode");
        assert!(!run.args.join(" ").contains("tok123"));
        let config: Value = serde_json::from_str(&run.files[0].1).unwrap();
        assert_eq!(
            config.pointer(&format!("/agent/{OPENCODE_AGENT}/permission/*")),
            Some(&json!("deny"))
        );
        assert_eq!(
            config.pointer("/mcp/gimbal/headers/Authorization"),
            Some(&json!("Bearer tok123"))
        );
        assert_eq!(
            run.env,
            vec![(
                "OPENCODE_CONFIG".to_string(),
                "/run/x/opencode.json".to_string()
            )]
        );
    }

    #[test]
    fn a_conversation_becomes_one_message_for_a_program() {
        let m = |r: &str, t: &str| Message {
            role: r.into(),
            text: t.into(),
        };
        assert_eq!(transcript(&[m("user", "hi")]), "hi");
        let t = transcript(&[m("user", "a?"), m("assistant", "b."), m("user", "c?")]);
        assert!(t.contains("The person: a?") && t.contains("You: b."));
        assert!(t.ends_with("The person's new message:\nc?"));
    }

    #[test]
    fn answers_are_read_from_each_program() {
        assert_eq!(
            claude_answer(
                r#"{"type":"result","subtype":"success","result":"It's in ~/.config/mango."}"#,
                false
            )
            .unwrap(),
            "It's in ~/.config/mango."
        );
        assert!(claude_answer(r#"{"is_error":true,"result":"no"}"#, false).is_err());
        let oc = "{\"type\":\"text\",\"part\":{\"text\":\"Looking.\"}}\n{\"type\":\"tool_use\"}\n{\"type\":\"text\",\"part\":{\"text\":\"Here it is.\"}}\n";
        assert_eq!(opencode_answer(oc).unwrap(), "Here it is.");
        assert!(opencode_answer("{\"type\":\"error\",\"error\":{\"message\":\"x\"}}").is_err());
        assert_eq!(parse_json("```json\n{\"a\":1}\n```"), Some(json!({"a":1})));
        assert_eq!(parse_json("Sure: {\"a\":2} done"), Some(json!({"a":2})));
        assert_eq!(parse_json("no"), None);
        let schema = json!({"type":"object","required":["source","why"]});
        assert!(in_form(&schema, r#"{"source":null,"why":"x"}"#));
        assert!(!in_form(&schema, r#"{"app":"Slack"}"#), "its own shape");
        assert!(in_form(&json!({"type":"object"}), r#"{"a":1}"#));
    }

    #[test]
    fn old_tool_results_go_first_when_the_model_is_full() {
        let big = "x".repeat(10_000);
        let mut m = vec![
            json!({"role":"system","content":"s"}),
            json!({"role":"tool","tool_call_id":"1","content":big}),
            json!({"role":"tool","tool_call_id":"2","content":big}),
            json!({"role":"user","content":"q"}),
        ];
        assert!(fit(&mut m, 5_000, false));
        assert_eq!(m[1]["content"], json!(REMOVED));
        assert_eq!(m[2]["content"], json!(big), "only as many as needed");
        let mut a = vec![
            json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"1","content":big}]}),
        ];
        assert!(fit(&mut a, 1_000, true));
        assert_eq!(a[0]["content"][0]["content"], json!(REMOVED));
        assert!(!fit(
            &mut [json!({"role":"user","content":"q"})],
            1_000,
            false
        ));
    }
}
