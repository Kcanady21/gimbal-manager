// SPDX-License-Identifier: GPL-3.0-or-later
//! The director (AI4): one address for every local model
//! (`http://127.0.0.1:13300/v1`, AI-D3), one big model at a time (AI-D4),
//! and a control socket for managing it (AI-D11). `gimbal-ai serve` runs
//! it; `docs/director.md` is its contract.
//!
//! **The swap queue (T4):** one queue in arrival order. A request for a
//! loaded model goes straight through (engines handle several at once). A
//! request for another model waits; the doors close on the old model (new
//! requests for it queue behind the swap, so a busy client can't hold it
//! off); the answers in progress finish (at most `stop_wait`, 120 s); the
//! old model unloads (unless it may stay beside others), the new one loads
//! after the memory check (T5), and everything queued for it goes out.
//!
//! Engines are called through their adapters on blocking threads; the
//! state is one `Mutex`, never held across an await.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, broadcast, oneshot, watch};

use crate::dirs::Dirs;
use crate::engines::{self, Adapter, EngineState, Loaded, Place};
use crate::finder::Found;
use crate::memory::{self, Need, Source};
use crate::model::{EngineId, Model};
use crate::names::{self, Names};
use crate::protocol::{self, LoadedModel, ModelInfo, Status, Swap, Waiting};
use crate::settings::{self, Settings};
use crate::sys::{Fetch, Runner, Sys};

pub mod added;
pub mod assistant;
pub mod calibrate;
pub mod control;
pub mod download;
pub mod files;
pub mod http;
pub mod maya_job;
pub mod mcp;
pub mod mcp_client;
pub mod net;
pub mod speech;
pub mod tailnet;

/// Where the tools' backends answer. The real ones, or a test's local fake
/// HTTP server (F5).
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub searxng: String,
    pub camofox: String,
    pub tavily: String,
    pub brave: String,
    pub exa: String,
    pub firecrawl: String,
    /// The assistant's online providers (AI8d).
    pub anthropic: String,
    pub openai: String,
    /// The Hugging Face Hub (AI7); `GIMBAL_AI_HF_URL` for a test's fake.
    pub hf: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            searxng: format!("http://127.0.0.1:{}", crate::tools::SEARXNG_PORT),
            camofox: format!("http://127.0.0.1:{}", crate::tools::CAMOFOX_PORT),
            tavily: "https://api.tavily.com".into(),
            brave: "https://api.search.brave.com".into(),
            exa: "https://api.exa.ai".into(),
            firecrawl: "https://api.firecrawl.dev".into(),
            anthropic: "https://api.anthropic.com".into(),
            openai: "https://api.openai.com".into(),
            hf: std::env::var("GIMBAL_AI_HF_URL")
                .ok()
                .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                .unwrap_or_else(|| crate::hf::HUB.to_string()),
        }
    }
}

/// What the director reads and runs: the real computer, or a test's.
pub struct World {
    pub run: Arc<dyn Runner>,
    pub http: Arc<dyn Fetch>,
    pub dirs: Dirs,
    pub apps_json: PathBuf,
    /// Where `/proc` and `/sys` are read (`/`).
    pub root: PathBuf,
    /// `/etc/gimbal/ai-tools.json`: root-owned, the local-pages switch
    /// (decision 6). The director only reads it.
    pub ai_tools: PathBuf,
    /// Tests' stand-in for `secret-tool`; None: look it up on PATH.
    pub secret_tool: Option<PathBuf>,
    /// Where the tools' backends answer.
    pub endpoints: Endpoints,
    /// Tests' folder of stand-in agent programs (`claude`, `opencode`);
    /// None: look in the usual places (AI8d).
    pub agent_bin_dir: Option<PathBuf>,
    /// Tests' stand-in for `hf` (AI7); None: `hf` on PATH.
    pub hf_program: Option<PathBuf>,
}

impl World {
    pub fn sys(&self) -> Sys<'_> {
        Sys {
            run: self.run.as_ref(),
            http: self.http.as_ref(),
            dirs: &self.dirs,
            apps_json: self.apps_json.clone(),
        }
    }

    pub fn real() -> World {
        World {
            run: Arc::new(crate::sys::System),
            http: Arc::new(crate::sys::System),
            dirs: Dirs::from_env(),
            apps_json: PathBuf::from("/etc/nixos/apps.json"),
            root: PathBuf::from("/"),
            ai_tools: std::env::var_os("GIMBAL_AI_TOOLS_FILE")
                .or_else(|| std::env::var_os("GIMBAL_AI_TOOLS"))
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/etc/gimbal/ai-tools.json")),
            secret_tool: None,
            endpoints: Endpoints::default(),
            agent_bin_dir: None,
            // AI7: the Nix module's hf (GIMBAL_HF), else hf on PATH.
            hf_program: std::env::var_os("GIMBAL_HF")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        }
    }
}

/// AI5: who is at the other end of the tailnet door. The real check reads
/// the connecting socket's owner from `/proc/net/tcp`; tests pass a fixed
/// uid (0 for tailscaled, 1000 for anyone else). The arguments are the
/// peer's address and our listening port.
type PeerFn = dyn Fn(std::net::SocketAddr, u16) -> Option<u32> + Send + Sync;

#[derive(Clone, Default)]
pub struct PeerCheck(pub Option<Arc<PeerFn>>);

impl std::fmt::Debug for PeerCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "PeerCheck(custom)"
        } else {
            "PeerCheck(proc_net_tcp)"
        })
    }
}

impl PeerCheck {
    /// Tests: every caller has this uid.
    pub fn fixed(uid: u32) -> PeerCheck {
        PeerCheck(Some(Arc::new(move |_, _| Some(uid))))
    }
}

/// The director's numbers; tests shorten the waits.
#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    /// Ports for engines the director starts.
    pub engine_ports: (u16, u16),
    /// The longest a load may take.
    pub load_timeout: Duration,
    pub load_poll: Duration,
    /// How long a swap waits for answers in progress.
    pub stop_wait: Duration,
    /// SSE comments while a streaming request waits for a load.
    pub keepalive: Duration,
    /// How often what's loaded is read from the engines, while anything is.
    pub loaded_poll: Duration,
    /// How often the director looks for models again while idle.
    pub rescan_every: Duration,
    /// How often the AI switch (and settings.json) is read.
    pub ai_check: Duration,
    /// The scheduler's tick.
    pub tick: Duration,
    /// `gimbal-ai.service` when the director runs as it.
    pub bind_to: Option<String>,
    /// A request body's limit (pictures): 64 MiB.
    pub body_limit: usize,
    /// Calibration starts (or carries on) after this long with no request
    /// (AI4b: a quiet minute).
    pub quiet: Duration,
    /// How often the cards and RAM are read while calibration loads or
    /// fills (AI4b: every second).
    pub calib_poll: Duration,
    /// AI8d: how long a change waits for the person's answer (10 minutes),
    /// and how long one question may take (10 minutes).
    pub approve_wait: Duration,
    pub assistant_limit: Duration,
    /// AI5: the peer's uid on the tailnet door; None: /proc/net/tcp.
    pub peer_check: PeerCheck,
    /// AI5: how often a failed start tries the tailnet door again (30 s).
    pub tailnet_retry: Duration,
    /// AI7: a download with no growth this long is retried without Xet
    /// (2 minutes), and how often its bytes are read (1 s).
    pub stall_after: Duration,
    pub download_poll: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            port: protocol::PORT,
            engine_ports: (13310, 13399),
            load_timeout: Duration::from_secs(20 * 60),
            load_poll: Duration::from_millis(500),
            stop_wait: Duration::from_secs(120),
            keepalive: Duration::from_secs(10),
            loaded_poll: Duration::from_secs(5),
            rescan_every: Duration::from_secs(10 * 60),
            ai_check: Duration::from_secs(3),
            tick: Duration::from_secs(1),
            bind_to: running_as_unit().then(|| "gimbal-ai.service".to_string()),
            body_limit: 64 << 20,
            quiet: Duration::from_secs(60),
            calib_poll: Duration::from_secs(1),
            approve_wait: Duration::from_secs(10 * 60),
            assistant_limit: Duration::from_secs(10 * 60),
            peer_check: PeerCheck::default(),
            tailnet_retry: Duration::from_secs(30),
            stall_after: Duration::from_secs(120),
            download_poll: Duration::from_secs(1),
        }
    }
}

/// Whether this process runs in `gimbal-ai.service` (its cgroup says so):
/// only then are engines bound to it (a director started by hand has no
/// unit to bind to).
pub fn running_as_unit() -> bool {
    std::fs::read_to_string("/proc/self/cgroup").is_ok_and(|c| c.contains("/gimbal-ai.service"))
}

/// A failure, as the chat endpoint and the socket say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fail {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub data: Option<serde_json::Value>,
}

impl Fail {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Fail {
        Fail {
            status,
            code,
            message: message.into(),
            data: None,
        }
    }
}

/// A test clock: the real one, moved forward by tests (idle unload).
#[derive(Default)]
pub struct Clock {
    ahead: Mutex<Duration>,
}

impl Clock {
    pub fn now(&self) -> Instant {
        Instant::now() + *self.ahead.lock().unwrap()
    }
    pub fn advance(&self, by: Duration) {
        *self.ahead.lock().unwrap() += by;
    }
}

/// How models are found (the real finder, or a test's list).
pub type Scanner = Box<dyn Fn(&World, &Settings) -> Found + Send + Sync>;

/// The real finder, on the drives mounted now.
pub fn real_scanner() -> Scanner {
    Box::new(|world, settings| {
        let drives = crate::drives::Drives::read();
        crate::finder::find(
            &world.sys(),
            settings,
            &drives,
            Some(&world.dirs.catalog()),
            &mut |_| {},
        )
    })
}

/// What each load used, kept for the next (`measured.json`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    pub context: u64,
    /// The engine's own count (Ollama's `/api/ps` size).
    #[serde(default)]
    pub engine_mib: Option<u64>,
    /// Free memory before the load less free memory after it.
    #[serde(default)]
    pub delta_mib: Option<u64>,
    #[serde(default)]
    pub load_s: f64,
}

#[derive(Debug, Clone)]
struct Slot {
    name: String,
    engine: EngineId,
    loaded: Loaded,
    context: u64,
    since: SystemTime,
    in_flight: usize,
    last_used: Instant,
    doors_closed: bool,
    beside: bool,
    /// Loaded outside the director.
    outside: bool,
    uses_mib: Option<u64>,
}

enum Kind {
    Load {
        model: String,
        anyway: bool,
    },
    Unload {
        name: Option<String>,
    },
    /// Ollama's own size for a model (AI4b T6): waits like a swap when the
    /// model is answering.
    Context {
        model: String,
        context: Option<u64>,
    },
}

/// The queue's head, as `step` works on it.
enum Head {
    Load(String, bool),
    Unload(u64),
    Context(u64),
}

struct Job {
    id: u64,
    kind: Kind,
    reply: Option<oneshot::Sender<Result<Option<Ticket>, Fail>>>,
}

impl Job {
    fn gone(&self) -> bool {
        self.reply.as_ref().is_some_and(|r| r.is_closed())
    }
    fn model(&self) -> Option<&str> {
        match &self.kind {
            Kind::Load { model, .. } => Some(model),
            Kind::Unload { .. } | Kind::Context { .. } => None,
        }
    }
}

struct Inner {
    models: Vec<Model>,
    names: Names,
    engines: Vec<EngineState>,
    settings: Settings,
    measured: BTreeMap<String, Measure>,
    slots: Vec<Slot>,
    queue: VecDeque<Job>,
    busy: bool,
    loading: Option<String>,
    load_step: Option<protocol::LoadStep>,
    last_swap: Option<Swap>,
    next_id: u64,
    usable_mib: u64,
    swap_wait: Option<(String, Instant)>,
    last_poll: Instant,
    last_scan: Instant,
    last_check: Instant,
    closing: bool,
    /// Calibration (AI4b).
    cal: calibrate::CalState,
    /// When a request last came in or ended (calibration's quiet minute).
    last_request: Option<Instant>,
    /// Ollama sizes to set when Ollama answers again (AI4b T6).
    ollama_pending: BTreeMap<String, Option<u64>>,
    last_pending: Instant,
}

pub struct Director {
    pub cfg: Config,
    pub world: World,
    pub clock: Clock,
    adapters: Vec<Arc<dyn Adapter>>,
    scanner: Scanner,
    inner: Mutex<Inner>,
    wake: Notify,
    events: broadcast::Sender<serde_json::Value>,
    stop_tx: watch::Sender<bool>,
    pub version: String,
    /// Tool keys read from the keyring, kept for at most 60 seconds.
    tool_keys: Mutex<BTreeMap<(String, String), (Instant, String)>>,
    /// Shared command tool servers, started on first use (AI8). One lock
    /// per server, so a slow call holds up only its own (F4).
    pub tool_servers: Mutex<BTreeMap<String, Arc<Mutex<mcp_client::Running>>>>,
    /// Each shared server's last failure, for the Tools section (F9).
    pub tool_errors: Mutex<BTreeMap<String, String>>,
    /// Camofox tabs: (app, tab id) → last use (AI8).
    pub camofox_tabs: Mutex<BTreeMap<(String, String), Instant>>,
    /// Job numbers for Add a tool…'s progress events (AI8b).
    next_tool_job: std::sync::atomic::AtomicU64,
    /// Gimbal's assistant's running questions and waiting changes (AI8d).
    pub assistant: assistant::State,
    /// AI5: the tailnet door's runtime state (never persisted here).
    pub tailnet: Mutex<tailnet::Runtime>,
    /// AI5: serializes the door's check/open/off operations, so a retry and
    /// a person's switch never bind the socket twice.
    pub tailnet_op: tokio::sync::Mutex<()>,
    /// AI5: false while the first tailnet start attempt runs; tailnet.get
    /// waits for it so the state is never half read.
    pub tailnet_started: watch::Sender<bool>,
    /// AI7: the Hugging Face downloads.
    pub downloads: download::State,
    /// AI9: speech to text and reading aloud.
    pub speech: speech::State,
}

/// A model to send a request to, held while the answer is in progress:
/// dropping it ends the request (the swap queue counts these).
pub struct Ticket {
    pub name: String,
    pub engine: EngineId,
    pub address: String,
    pub engine_name: String,
    pub key: Option<String>,
    dir: Arc<Director>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let now = self.dir.clock.now();
        if let Ok(mut i) = self.dir.inner.lock() {
            i.last_request = Some(now);
            if let Some(s) = i.slots.iter_mut().find(|s| s.name == self.name) {
                s.in_flight = s.in_flight.saturating_sub(1);
                s.last_used = now;
            }
        }
        self.dir.wake.notify_one();
    }
}

/// Takes a waiting job out of the queue when its request goes away.
struct Dequeue {
    dir: Arc<Director>,
    id: u64,
}

impl Drop for Dequeue {
    fn drop(&mut self) {
        let removed = {
            let mut i = self.dir.inner.lock().unwrap();
            let before = i.queue.len();
            i.queue.retain(|j| j.id != self.id);
            before != i.queue.len()
        };
        if removed {
            self.dir.emit_queue();
            self.dir.wake.notify_one();
        }
    }
}

fn epoch(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unit_name(engine: EngineId, name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("gimbal-ai-{}-{safe}", engine.id())
}

/// The engine that runs a model: the one it's registered with, else the
/// first installed one that can open it.
pub fn engine_for(m: &Model) -> Option<EngineId> {
    m.registered
        .first()
        .map(|r| r.engine)
        .or_else(|| m.engines.first().copied())
}

impl Director {
    pub fn new(cfg: Config, world: World) -> Arc<Director> {
        Self::with(
            cfg,
            world,
            engines::all().into_iter().map(Arc::from).collect(),
            real_scanner(),
        )
    }

    pub fn with(
        cfg: Config,
        world: World,
        adapters: Vec<Arc<dyn Adapter>>,
        scanner: Scanner,
    ) -> Arc<Director> {
        let settings = Settings::load(&world.dirs.settings());
        // AI8b r1, F1: a tools.json from 9a9fb3a has no pin copy; take it
        // once from each tool's own pin.json.
        {
            let tools_path = world.dirs.tools();
            let mut cfg = crate::tools::Tools::load(&tools_path);
            if cfg.adopt_missing_pins(&world.dirs.added_tools_root()) {
                let _ = cfg.save(&tools_path);
            }
        }
        let measured = std::fs::read_to_string(world.dirs.measured())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let names = Names::load(&world.dirs.names());
        let (events, _) = broadcast::channel(256);
        let (stop_tx, _) = watch::channel(false);
        let now = Instant::now();
        let dir = Arc::new(Director {
            cfg,
            clock: Clock::default(),
            adapters,
            scanner,
            inner: Mutex::new(Inner {
                models: Vec::new(),
                names,
                engines: Vec::new(),
                settings,
                measured,
                slots: Vec::new(),
                queue: VecDeque::new(),
                busy: false,
                loading: None,
                load_step: None,
                last_swap: None,
                next_id: 1,
                usable_mib: 0,
                swap_wait: None,
                last_poll: now,
                last_scan: now,
                last_check: now,
                closing: false,
                cal: calibrate::CalState::default(),
                last_request: None,
                ollama_pending: BTreeMap::new(),
                last_pending: now,
            }),
            wake: Notify::new(),
            events,
            stop_tx,
            world,
            version: env!("CARGO_PKG_VERSION").to_string(),
            tool_keys: Mutex::new(BTreeMap::new()),
            tool_servers: Mutex::new(BTreeMap::new()),
            tool_errors: Mutex::new(BTreeMap::new()),
            camofox_tabs: Mutex::new(BTreeMap::new()),
            next_tool_job: std::sync::atomic::AtomicU64::new(1),
            assistant: assistant::State::default(),
            tailnet: Mutex::new(tailnet::Runtime::default()),
            tailnet_op: tokio::sync::Mutex::new(()),
            tailnet_started: watch::channel(true).0,
            downloads: download::State::default(),
            speech: speech::State::default(),
        });
        download::restore(&dir);
        dir
    }

    /// The settings as last read (AI6: whether the card is hidden).
    pub fn settings_now(&self) -> Settings {
        self.inner.lock().unwrap().settings.clone()
    }

    /// Whether the scan found `id` installed (AI7: vLLM for safetensors).
    pub fn engine_installed(&self, id: EngineId) -> bool {
        self.inner
            .lock()
            .unwrap()
            .engines
            .iter()
            .any(|e| e.id == id && e.installed)
    }

    /// Forgets a tool's keys held in memory, so the keyring is read again
    /// (AI7: a Hugging Face token just saved).
    pub fn forget_tool_key(&self, tool: &str) {
        if let Ok(mut keys) = self.tool_keys.lock() {
            keys.retain(|(t, _), _| t != tool);
        }
    }

    fn adapter(&self, id: EngineId) -> Option<Arc<dyn Adapter>> {
        self.adapters.iter().find(|a| a.id() == id).cloned()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<serde_json::Value> {
        self.events.subscribe()
    }

    pub fn emit(&self, v: serde_json::Value) {
        let _ = self.events.send(v);
    }

    /// A load's step (AI8e F3): kept for `status` and sent as a `loading`
    /// event, only when it changes.
    fn load_step(&self, model: &str, step: &str, other: Option<&str>) {
        let next = protocol::LoadStep {
            model: model.to_string(),
            step: step.to_string(),
            other: other.map(str::to_string),
        };
        {
            let mut i = self.inner.lock().unwrap();
            if i.load_step.as_ref() == Some(&next) {
                return;
            }
            i.load_step = Some(next);
        }
        let mut ev = serde_json::json!({ "event": "loading", "model": model, "step": step });
        if let Some(o) = other {
            ev["other"] = serde_json::json!(o);
        }
        self.emit(ev);
    }

    fn emit_queue(&self) {
        let q = self.queue_counts();
        self.emit(serde_json::json!({ "event": "queue", "queue": q }));
    }

    fn queue_counts(&self) -> Vec<Waiting> {
        let i = self.inner.lock().unwrap();
        let mut out: Vec<Waiting> = Vec::new();
        for j in &i.queue {
            if let Some(m) = j.model() {
                match out.iter_mut().find(|w| w.model == m) {
                    Some(w) => w.count += 1,
                    None => out.push(Waiting {
                        model: m.to_string(),
                        count: 1,
                    }),
                }
            }
        }
        out
    }

    pub fn log(&self, kind: &str, fields: &[(&str, String)]) {
        crate::log::event(&self.world.dirs.log(), kind, fields);
    }

    /// AI8's `tools.json`, read when it changes (the next call simply reads
    /// it again).
    pub fn tools_config(&self) -> crate::tools::Tools {
        crate::tools::Tools::load(&self.world.dirs.tools())
    }

    /// Drops tool keys that are past their minute (F10).
    pub fn prune_tool_keys(&self) {
        if let Ok(mut keys) = self.tool_keys.lock() {
            keys.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(60));
        }
    }

    /// A tool's key from the desktop keyring, held in memory for at most 60
    /// seconds (decision 7). It is never logged or put in an error.
    pub fn tool_key(&self, tool: &str, name: &str) -> Option<String> {
        let id = (tool.to_string(), name.to_string());
        if let Some((at, key)) = self.tool_keys.lock().unwrap().get(&id)
            && at.elapsed() < Duration::from_secs(60)
        {
            return Some(key.clone());
        }
        let key = match &self.world.secret_tool {
            None => crate::tools::key_lookup(tool, name),
            Some(program) => {
                let out = std::process::Command::new(program)
                    .args([
                        "lookup",
                        "service",
                        "gimbal-ai-tool",
                        "tool",
                        tool,
                        "name",
                        name,
                    ])
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let k = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
                (!k.is_empty()).then_some(k)
            }
        }?;
        self.tool_keys
            .lock()
            .unwrap()
            .insert(id, (Instant::now(), key.clone()));
        Some(key)
    }

    pub fn next_tool_job(&self) -> u64 {
        self.next_tool_job
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    }

    /// Drops a tool's cached keyring values (after its settings change).
    pub fn forget_tool_keys(&self, id: &str) {
        if let Ok(mut keys) = self.tool_keys.lock() {
            keys.retain(|(tool, _), _| tool != id);
        }
    }

    /// Resolves after `stop` (AI off, or a signal's shutdown).
    pub async fn stopped(&self) {
        let mut rx = self.stop_tx.subscribe();
        while !*rx.borrow() {
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    // ---------------------------------------------------------------- models

    /// Looks for models (blocking: the finder runs commands).
    pub fn scan_blocking(&self) {
        let settings = Settings::load(&self.world.dirs.settings());
        let found = (self.scanner)(&self.world, &settings);
        let free = memory::free(&self.world.root, Some(&self.world.sys()));
        let mut i = self.inner.lock().unwrap();
        let mut names = i.names.clone();
        if names.assign(&found.models) {
            let _ = names.save(&self.world.dirs.names());
        }
        let uses: u64 = i.slots.iter().filter_map(|s| s.uses_mib).sum();
        i.usable_mib = free.usable_mib(settings.reserve_mib) + uses;
        i.names = names;
        i.models = found.models;
        i.engines = found.engines;
        i.settings = settings;
        i.last_scan = Instant::now();
        let n = i.models.len();
        drop(i);
        self.emit(serde_json::json!({ "event": "scan", "models": n }));
    }

    /// The stable name for a request's `model`.
    pub fn resolve(&self, wanted: Option<&str>) -> Result<String, Fail> {
        let i = self.inner.lock().unwrap();
        let wanted = wanted
            .map(str::trim)
            .filter(|w| !w.is_empty() && *w != "default");
        let m = match wanted {
            None => {
                let by_default = i
                    .settings
                    .default_model
                    .as_deref()
                    .and_then(|d| names::resolve(&i.names, &i.models, d));
                let name = by_default
                    .and_then(|m| i.names.of(m).map(str::to_string))
                    .or_else(|| i.slots.first().map(|s| s.name.clone()));
                return name.ok_or_else(|| {
                    Fail::new(
                        400,
                        "no_default",
                        "No model was named, and no default model is set. Choose a default model in Gimbal Manager → AI → Local AI.",
                    )
                });
            }
            Some(w) => names::resolve(&i.names, &i.models, w).ok_or_else(|| {
                let known: Vec<String> = i
                    .models
                    .iter()
                    .filter(|m| !m.offline)
                    .filter_map(|m| i.names.of(m).map(str::to_string))
                    .take(10)
                    .collect();
                Fail::new(
                    404,
                    "unknown",
                    if known.is_empty() {
                        format!("No model named {w}: Local AI has no models.")
                    } else {
                        format!("No model named {w}. Models here: {}.", known.join(", "))
                    },
                )
            })?,
        };
        let name = i.names.of(m).unwrap_or(&m.name).to_string();
        if m.offline {
            let drive = m
                .drive
                .as_ref()
                .map(|d| {
                    if d.name.is_empty() {
                        d.mount.display().to_string()
                    } else {
                        d.name.clone()
                    }
                })
                .unwrap_or_else(|| "a drive".into());
            return Err(Fail::new(
                409,
                "offline",
                format!("{name} is on a drive that isn't connected: {drive}."),
            ));
        }
        if engine_for(m).is_none() {
            return Err(Fail::new(
                409,
                "no_engine",
                format!("No installed engine runs {name}."),
            ));
        }
        Ok(name)
    }

    fn model_named<'a>(i: &'a Inner, name: &str) -> Option<&'a Model> {
        i.models.iter().find(|m| i.names.of(m) == Some(name))
    }

    /// What the last scan said about `name` being loaded, corrected after
    /// a load or an unload (AI8e F4): `models()` ORs it in for models
    /// loaded outside Gimbal, so a stale `true` kept "Loaded" on the page.
    fn mark_loaded(i: &mut Inner, name: &str, loaded: bool) {
        let names = &i.names;
        if let Some(m) = i.models.iter_mut().find(|m| names.of(m) == Some(name)) {
            m.loaded = loaded;
        }
    }

    /// The context `name` loads at.
    fn context_for(&self, i: &Inner, m: &Model, name: &str, usable: u64) -> u64 {
        // Ollama's size is the model's own `num_ctx` (AI4b T6): what
        // `/api/show` says now, even when it was changed outside Gimbal; 0
        // is Ollama's own default.
        if engine_for(m) == Some(EngineId::Ollama) {
            return m.context.unwrap_or(0);
        }
        let fixed = engine_for(m)
            .and_then(|e| self.adapter(e))
            .is_some_and(|a| a.context_fixed().is_some());
        if fixed {
            return m.context.unwrap_or(0);
        }
        memory::default_context(m, i.settings.model(name).context, usable)
    }

    /// What `name` needs at `context`: the engine's own number, else what
    /// its last load at this size used, else the files' estimate.
    fn need(&self, i: &Inner, m: &Model, name: &str, context: u64) -> Option<Need> {
        if let Some(x) = i
            .measured
            .get(name)
            .filter(|x| x.context == context || x.context == 0)
        {
            if let Some(mib) = x.engine_mib {
                return Some(Need {
                    mib,
                    source: Source::Engine,
                });
            }
            if let Some(mib) = x.delta_mib {
                return Some(Need {
                    mib,
                    source: Source::Measured,
                });
            }
        }
        let a = engine_for(m).and_then(|e| self.adapter(e))?;
        a.estimate(m, context).map(|mib| Need {
            mib,
            source: Source::Estimate,
        })
    }

    /// The models as `models` and `/v1/models` list them.
    pub fn models(&self) -> Vec<ModelInfo> {
        let i = self.inner.lock().unwrap();
        let mut out = Vec::new();
        for m in &i.models {
            let Some(name) = i.names.of(m) else { continue };
            let engine = engine_for(m);
            let adapter = engine.and_then(|e| self.adapter(e));
            let context = self.context_for(&i, m, name, i.usable_mib);
            let slot = i.slots.iter().find(|s| s.name == name);
            let mut aliases: Vec<String> = m.registered.iter().map(|r| r.name.clone()).collect();
            aliases.extend(m.aliases.iter().cloned());
            out.push(ModelInfo {
                name: name.to_string(),
                key: m.key.clone(),
                title: m.name.clone(),
                engine: engine.map(|e| e.id().to_string()),
                context: slot.map_or(context, |s| s.context),
                trained_context: m.trained_context,
                fits_context: memory::fits_context(m, i.usable_mib),
                need_mib: self.need(&i, m, name, context).map(|n| n.mib),
                context_fixed: adapter
                    .as_ref()
                    .and_then(|a| a.context_fixed())
                    .map(str::to_string),
                loaded: slot.is_some() || m.loaded,
                offline: m.offline,
                default: i.settings.default_model.as_deref() == Some(name),
                settings: i.settings.model(name),
                aliases,
                calibration_off: adapter.and_then(|a| match a.calibration() {
                    engines::Calib::NotOffered(w) => Some(w.to_string()),
                    _ => None,
                }),
                projector: m.files.iter().any(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.to_lowercase().contains("mmproj"))
                }),
                kind: m.format.kind(),
            });
        }
        out
    }

    /// `status` (blocking: it reads the cards).
    pub fn status_blocking(&self) -> Status {
        let free = memory::free(&self.world.root, Some(&self.world.sys()));
        let queue = self.queue_counts();
        let (calibration, calibration_waiting) = self.calibration_status();
        let i = self.inner.lock().unwrap();
        Status {
            version: self.version.clone(),
            address: format!("http://127.0.0.1:{}/v1", self.cfg.port),
            loaded: i
                .slots
                .iter()
                .map(|s| LoadedModel {
                    name: s.name.clone(),
                    engine: s.engine.id().to_string(),
                    context: s.context,
                    since: epoch(s.since),
                    uses_mib: s.uses_mib,
                    outside: s.outside,
                    answering: s.in_flight,
                    beside_others: s.beside,
                })
                .collect(),
            loading: i.loading.clone(),
            load_step: i.load_step.clone(),
            queue,
            last_swap: i.last_swap.clone(),
            engines: i
                .engines
                .iter()
                .map(|e| protocol::EngineLine {
                    engine: e.id.id().to_string(),
                    name: e.id.name().to_string(),
                    installed: e.installed,
                    running: e.running || i.slots.iter().any(|s| s.engine == e.id),
                    version: e.version.clone(),
                })
                .collect(),
            memory: protocol::Memory {
                ram_free_mib: free.ram_mib,
                cards: free.cards,
                reserve_mib: i.settings.reserve_mib,
            },
            settings: i.settings.clone(),
            calibration,
            calibration_waiting,
            tailnet: self.tailnet_status(),
            speech: speech::status(self, &i),
        }
    }

    // ----------------------------------------------------------- the queue

    /// A ticket straight away when the model is loaded and its doors are
    /// open.
    pub fn try_acquire(self: &Arc<Self>, name: &str) -> Option<Ticket> {
        let mut i = self.inner.lock().unwrap();
        if i.closing {
            return None;
        }
        // A real request comes first (AI4b): calibration gives way.
        self.calibration_yield(&mut i);
        let s = i
            .slots
            .iter_mut()
            .find(|s| s.name == name && !s.doors_closed)?;
        s.in_flight += 1;
        Some(Ticket {
            name: s.name.clone(),
            engine: s.engine,
            address: s.loaded.address.clone(),
            engine_name: s.loaded.engine_name.clone(),
            key: s.loaded.key.clone(),
            dir: self.clone(),
        })
    }

    /// A ticket for `name`: at once when it's loaded, else after its turn
    /// in the queue and its load. Dropping the future leaves the queue.
    pub async fn acquire(self: &Arc<Self>, name: &str, anyway: bool) -> Result<Ticket, Fail> {
        if let Some(t) = self.try_acquire(name) {
            return Ok(t);
        }
        let r = self
            .enqueue(Kind::Load {
                model: name.to_string(),
                anyway,
            })
            .await?;
        r.ok_or_else(|| Fail::new(500, "bad", "No ticket came back."))
    }

    /// Unloads `name` (or every model) once its answers in progress finish.
    pub async fn unload(self: &Arc<Self>, name: Option<String>) -> Result<(), Fail> {
        self.enqueue(Kind::Unload { name }).await.map(|_| ())
    }

    async fn enqueue(self: &Arc<Self>, kind: Kind) -> Result<Option<Ticket>, Fail> {
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut i = self.inner.lock().unwrap();
            if i.closing {
                return Err(Fail::new(503, "stopping", "Local AI is stopping."));
            }
            self.calibration_yield(&mut i);
            let id = i.next_id;
            i.next_id += 1;
            i.queue.push_back(Job {
                id,
                kind,
                reply: Some(tx),
            });
            id
        };
        let _guard = Dequeue {
            dir: self.clone(),
            id,
        };
        self.emit_queue();
        self.wake.notify_one();
        rx.await
            .unwrap_or_else(|_| Err(Fail::new(503, "stopping", "Local AI is stopping.")))
    }

    fn ticket(self: &Arc<Self>, s: &mut Slot) -> Ticket {
        s.in_flight += 1;
        Ticket {
            name: s.name.clone(),
            engine: s.engine,
            address: s.loaded.address.clone(),
            engine_name: s.loaded.engine_name.clone(),
            key: s.loaded.key.clone(),
            dir: self.clone(),
        }
    }

    /// Everything queued for `name` goes out (it's loaded).
    fn grant_all(self: &Arc<Self>, i: &mut Inner, name: &str) {
        let mut keep = VecDeque::new();
        let jobs: Vec<Job> = i.queue.drain(..).collect();
        for mut j in jobs {
            if j.model() == Some(name) {
                if let Some(reply) = j.reply.take()
                    && !reply.is_closed()
                    && let Some(s) = i.slots.iter_mut().find(|s| s.name == name)
                {
                    let t = self.ticket(s);
                    // A ticket sent to a request that just left is dropped
                    // with it.
                    let _ = reply.send(Ok(Some(t)));
                }
            } else {
                keep.push_back(j);
            }
        }
        i.queue = keep;
    }

    /// Everything queued for `name` gets `fail`.
    fn fail_all(i: &mut Inner, name: &str, fail: &Fail) {
        let mut keep = VecDeque::new();
        for mut j in i.queue.drain(..) {
            if j.model() == Some(name) {
                if let Some(r) = j.reply.take() {
                    let _ = r.send(Err(fail.clone()));
                }
            } else {
                keep.push_back(j);
            }
        }
        i.queue = keep;
    }

    /// The scheduler: one job at a time, in arrival order.
    pub async fn run(self: Arc<Self>) {
        loop {
            if *self.stop_tx.borrow() {
                return;
            }
            self.housekeeping().await;
            self.step().await;
            tokio::select! {
                _ = self.wake.notified() => {}
                _ = tokio::time::sleep(self.cfg.tick) => {}
            }
        }
    }

    async fn step(self: &Arc<Self>) {
        loop {
            let head = {
                let mut i = self.inner.lock().unwrap();
                i.queue.retain(|j| !j.gone());
                // Calibration is stopping for this request: it wakes the
                // queue once its test model is gone.
                if i.busy || i.cal.active {
                    return;
                }
                // Doors close only for the swap at the head: when that
                // request left (or the queue emptied), they open again.
                let head_key = i.queue.front().map(|j| match &j.kind {
                    Kind::Load { model, .. } => model.clone(),
                    Kind::Unload { .. } => format!("unload#{}", j.id),
                    Kind::Context { .. } => format!("context#{}", j.id),
                });
                if i.swap_wait
                    .as_ref()
                    .is_some_and(|(n, _)| Some(n) != head_key.as_ref())
                {
                    i.swap_wait = None;
                    for s in i.slots.iter_mut() {
                        s.doors_closed = false;
                    }
                }
                match i.queue.front() {
                    None => return,
                    Some(j) => match &j.kind {
                        Kind::Load { model, anyway } => Head::Load(model.clone(), *anyway),
                        Kind::Unload { .. } => Head::Unload(j.id),
                        Kind::Context { .. } => Head::Context(j.id),
                    },
                }
            };
            let done = match head {
                Head::Load(model, anyway) => self.do_load(&model, anyway).await,
                Head::Unload(id) => self.do_unload(id).await,
                Head::Context(id) => self.do_context(id).await,
            };
            if !done {
                return;
            }
        }
    }

    /// Closes the doors on `victims` and says whether their answers in
    /// progress are done; past `stop_wait`, gives up on `name`'s requests.
    async fn victims_idle(self: &Arc<Self>, name: &str, victims: &[String]) -> Option<bool> {
        let (counts, checks) = {
            let mut i = self.inner.lock().unwrap();
            let mut busy = false;
            let mut checks = Vec::new();
            for s in i.slots.iter_mut().filter(|s| victims.contains(&s.name)) {
                s.doors_closed = true;
                busy |= s.in_flight > 0;
                checks.push((s.engine, s.loaded.clone()));
            }
            if i.swap_wait.as_ref().is_none_or(|(n, _)| n != name) {
                i.swap_wait = Some((name.to_string(), Instant::now()));
            }
            (busy, checks)
        };
        let mut idle = !counts;
        if idle && !checks.is_empty() {
            let dir = self.clone();
            idle = tokio::task::spawn_blocking(move || {
                let sys = dir.world.sys();
                let i = dir.inner.lock().unwrap();
                let engines = i.engines.clone();
                drop(i);
                checks.iter().all(|(e, l)| {
                    let st = engines
                        .iter()
                        .find(|s| s.id == *e)
                        .cloned()
                        .unwrap_or_else(|| EngineState::missing(*e));
                    dir.adapter(*e).is_none_or(|a| a.idle(&sys, &st, l))
                })
            })
            .await
            .unwrap_or(true);
        }
        if idle {
            return Some(true);
        }
        let mut i = self.inner.lock().unwrap();
        let waited = i
            .swap_wait
            .as_ref()
            .map_or(Duration::ZERO, |(_, t)| t.elapsed());
        if waited < self.cfg.stop_wait {
            let other = victims.first().cloned();
            drop(i);
            self.load_step(name, "queued", other.as_deref());
            return Some(false);
        }
        i.swap_wait = None;
        i.load_step = None;
        for s in i.slots.iter_mut().filter(|s| victims.contains(&s.name)) {
            s.doors_closed = false;
        }
        let fail = Fail::new(
            503,
            "busy",
            "The model in use didn't finish its answer in time; try again.",
        );
        Self::fail_all(&mut i, name, &fail);
        drop(i);
        self.emit(serde_json::json!({ "event": "error", "model": name, "message": fail.message }));
        self.emit_queue();
        None
    }

    /// Works on the queue's head, a load. True when it's done with it.
    async fn do_load(self: &Arc<Self>, name: &str, anyway: bool) -> bool {
        let victims: Vec<String> = {
            let mut i = self.inner.lock().unwrap();
            if i.slots.iter().any(|s| s.name == name && !s.doors_closed) {
                self.grant_all(&mut i, name);
                drop(i);
                self.emit_queue();
                return true;
            }
            let Some(m) = Self::model_named(&i, name) else {
                Self::fail_all(
                    &mut i,
                    name,
                    &Fail::new(404, "unknown", format!("No model named {name}.")),
                );
                return true;
            };
            let engine = engine_for(m);
            let beside = i.settings.model(name).beside_others;
            if beside || engine == Some(EngineId::Strata) {
                Vec::new()
            } else {
                i.slots
                    .iter()
                    .filter(|s| !s.beside && s.name != name && s.engine != EngineId::Strata)
                    .map(|s| s.name.clone())
                    .collect()
            }
        };
        match self.victims_idle(name, &victims).await {
            None => return true,
            Some(false) => return false,
            Some(true) => {}
        }
        {
            let mut i = self.inner.lock().unwrap();
            i.swap_wait = None;
            i.busy = true;
            i.loading = Some(name.to_string());
            i.load_step = None;
        }
        self.load_step(name, "memory", None);
        let from = victims.first().cloned();
        let started = Instant::now();
        let dir = self.clone();
        let n = name.to_string();
        let v = victims.clone();
        let result = tokio::task::spawn_blocking(move || dir.load_blocking(&n, &v, anyway))
            .await
            .unwrap_or_else(|_| Err(Fail::new(500, "engine", "The load stopped unexpectedly.")));
        let mut i = self.inner.lock().unwrap();
        i.busy = false;
        i.loading = None;
        i.load_step = None;
        match result {
            Ok(slot) => {
                let event = serde_json::json!({
                    "event": "loaded", "model": name, "engine": slot.engine.id(),
                    "context": slot.context, "seconds": started.elapsed().as_secs_f64(),
                });
                i.slots.retain(|s| s.name != name);
                i.slots.push(slot);
                Self::mark_loaded(&mut i, name, true);
                i.last_swap = Some(Swap {
                    from,
                    to: name.to_string(),
                    seconds: (started.elapsed().as_secs_f64() * 10.0).round() / 10.0,
                });
                self.grant_all(&mut i, name);
                drop(i);
                self.emit(event);
            }
            Err(fail) => {
                for s in i.slots.iter_mut().filter(|s| victims.contains(&s.name)) {
                    s.doors_closed = false;
                }
                Self::fail_all(&mut i, name, &fail);
                drop(i);
                self.emit(serde_json::json!({
                    "event": "error", "model": name, "code": fail.code, "message": fail.message,
                }));
            }
        }
        self.emit_queue();
        true
    }

    /// Unloads `slot` through its adapter, and logs it.
    fn unload_slot_blocking(&self, slot: &Slot) -> Result<(), Fail> {
        let sys = self.world.sys();
        let (st, model) = {
            let i = self.inner.lock().unwrap();
            (
                i.engines
                    .iter()
                    .find(|e| e.id == slot.engine)
                    .cloned()
                    .unwrap_or_else(|| EngineState::missing(slot.engine)),
                Self::model_named(&i, &slot.name).cloned(),
            )
        };
        let a = self
            .adapter(slot.engine)
            .ok_or_else(|| Fail::new(502, "engine", "No adapter for this engine."))?;
        let before = memory::free(&self.world.root, Some(&sys));
        let t = Instant::now();
        let model = model.unwrap_or_else(|| Model::stub(&slot.name));
        a.unload_loaded(&sys, &st, &model, &slot.loaded)
            .map_err(|e| Fail::new(502, "engine", format!("{}: {e}", slot.engine.name())))?;
        let after = memory::free(&self.world.root, Some(&sys));
        self.log(
            "unload",
            &[
                ("engine", slot.engine.id().to_string()),
                ("model", slot.name.clone()),
                ("context", slot.context.to_string()),
                ("seconds", format!("{:.1}", t.elapsed().as_secs_f64())),
                (
                    "free_before_mib",
                    (before.ram_mib + before.vram_mib()).to_string(),
                ),
                (
                    "free_after_mib",
                    (after.ram_mib + after.vram_mib()).to_string(),
                ),
            ],
        );
        {
            let mut i = self.inner.lock().unwrap();
            i.slots.retain(|s| s.name != slot.name);
            Self::mark_loaded(&mut i, &slot.name, false);
        }
        self.emit(serde_json::json!({ "event": "unloaded", "model": slot.name }));
        Ok(())
    }

    /// The load itself: the memory check, the old models out, the new one
    /// in, measured.
    fn load_blocking(
        self: &Arc<Self>,
        name: &str,
        victims: &[String],
        anyway: bool,
    ) -> Result<Slot, Fail> {
        let sys = self.world.sys();
        let (m, st, victim_slots, set, reserve) = {
            let i = self.inner.lock().unwrap();
            let m = Self::model_named(&i, name)
                .cloned()
                .ok_or_else(|| Fail::new(404, "unknown", format!("No model named {name}.")))?;
            let e = engine_for(&m).ok_or_else(|| {
                Fail::new(
                    409,
                    "no_engine",
                    format!("No installed engine runs {name}."),
                )
            })?;
            let st = i
                .engines
                .iter()
                .find(|x| x.id == e)
                .cloned()
                .unwrap_or_else(|| EngineState::missing(e));
            let vs: Vec<Slot> = i
                .slots
                .iter()
                .filter(|s| victims.contains(&s.name))
                .cloned()
                .collect();
            (m, st, vs, i.settings.model(name), i.settings.reserve_mib)
        };
        let engine = st.id;
        let a = self
            .adapter(engine)
            .ok_or_else(|| Fail::new(502, "engine", "No adapter for this engine."))?;
        if engine == EngineId::Strata {
            // Strata manages itself: forwarded only when it has the model.
            let loaded = a
                .load(&sys, &st, &m, 0, &self.place(name, engine, 0, &[]))
                .map_err(|e| Fail::new(409, "strata", e))?;
            return Ok(Slot {
                name: name.to_string(),
                engine,
                loaded,
                context: m.context.unwrap_or(0),
                since: SystemTime::now(),
                in_flight: 0,
                last_used: self.clock.now(),
                doors_closed: false,
                beside: true,
                outside: true,
                uses_mib: None,
            });
        }
        // The memory check, counting what the old models free.
        let free = memory::free(&self.world.root, Some(&sys));
        let frees: u64 = {
            let i = self.inner.lock().unwrap();
            victim_slots
                .iter()
                .map(|v| {
                    v.uses_mib.unwrap_or_else(|| {
                        Self::model_named(&i, &v.name)
                            .and_then(|vm| self.need(&i, vm, &v.name, v.context))
                            .map_or(0, |n| n.mib)
                    })
                })
                .sum()
        };
        let usable = free.usable_mib(reserve) + frees;
        let (context, need) = {
            let i = self.inner.lock().unwrap();
            let c = self.context_for(&i, &m, name, usable);
            (c, self.need(&i, &m, name, c))
        };
        let verdict = memory::check(need, &free, reserve, frees);
        if !verdict.fits && !anyway && !set.always_load {
            let mut f = Fail::new(
                507,
                "memory",
                format!(
                    "{name} may not fit. {} Load it from Gimbal Manager → AI → Local AI to load it anyway.",
                    verdict.sentence
                ),
            );
            f.data = serde_json::to_value(protocol::MemoryCheck {
                need_mib: verdict.need_mib,
                usable_mib: verdict.usable_mib,
                sentence: verdict.sentence,
            })
            .ok();
            return Err(f);
        }
        for v in &victim_slots {
            self.load_step(name, "unloading", Some(&v.name));
            self.unload_slot_blocking(v)?;
        }
        let before = memory::free(&self.world.root, Some(&sys));
        let place = {
            let i = self.inner.lock().unwrap();
            let used: Vec<u16> = i
                .slots
                .iter()
                .filter_map(|s| s.loaded.address.rsplit(':').next()?.parse().ok())
                .collect();
            drop(i);
            self.place(name, engine, reserve, &used)
        };
        if place.port == 0 && matches!(engine, EngineId::LlamaCpp | EngineId::Vllm) {
            return Err(Fail::new(
                503,
                "engine",
                format!(
                    "No free port for {} between {} and {}.",
                    engine.name(),
                    self.cfg.engine_ports.0,
                    self.cfg.engine_ports.1
                ),
            ));
        }
        self.load_step(name, "starting", None);
        let t = Instant::now();
        let loaded = a.load(&sys, &st, &m, context, &place).map_err(|e| {
            self.log(
                "load-failed",
                &[
                    ("engine", engine.id().to_string()),
                    ("model", name.to_string()),
                    ("context", context.to_string()),
                ],
            );
            Fail::new(
                502,
                "engine",
                format!("{} couldn't load {name}: {e}", engine.name()),
            )
        })?;
        let secs = t.elapsed().as_secs_f64();
        let after = memory::free(&self.world.root, Some(&sys));
        let total = |f: &memory::Free| f.ram_mib + f.vram_mib();
        let delta = total(&before).saturating_sub(total(&after));
        let engine_mib = a.footprint(&sys, &st, &loaded);
        let uses = engine_mib.or((delta > 0).then_some(delta));
        {
            let mut i = self.inner.lock().unwrap();
            i.measured.insert(
                name.to_string(),
                Measure {
                    context,
                    engine_mib,
                    delta_mib: (delta > 0).then_some(delta),
                    load_s: (secs * 10.0).round() / 10.0,
                },
            );
            if let Ok(text) = serde_json::to_string_pretty(&i.measured) {
                let _ = crate::dirs::write_whole(&self.world.dirs.measured(), &(text + "\n"));
            }
        }
        self.log(
            "load",
            &[
                ("engine", engine.id().to_string()),
                ("model", name.to_string()),
                ("context", context.to_string()),
                ("seconds", format!("{secs:.1}")),
                ("free_before_mib", total(&before).to_string()),
                ("free_after_mib", total(&after).to_string()),
                ("checked", (!anyway && !set.always_load).to_string()),
            ],
        );
        Ok(Slot {
            name: name.to_string(),
            engine,
            loaded,
            context,
            since: SystemTime::now(),
            in_flight: 0,
            last_used: self.clock.now(),
            doors_closed: false,
            beside: set.beside_others,
            outside: false,
            uses_mib: uses,
        })
    }

    /// Where an engine the director starts goes: a free port, its unit,
    /// the slice, the fit targets.
    fn place(&self, name: &str, engine: EngineId, reserve: u64, used: &[u16]) -> Place {
        let (lo, hi) = self.cfg.engine_ports;
        let port = (lo..=hi)
            .find(|p| !used.contains(p) && std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok())
            .unwrap_or(0);
        let slow = self.inner.lock().unwrap().settings.slow_when_busy;
        Place {
            name: name.to_string(),
            port,
            unit: unit_name(engine, name),
            bind_to: self.cfg.bind_to.clone(),
            slow,
            fit_target: fit_target(&self.world.root, reserve),
            timeout: self.cfg.load_timeout,
            poll: self.cfg.load_poll,
        }
    }

    /// Works on an unload job at the queue's head.
    async fn do_unload(self: &Arc<Self>, id: u64) -> bool {
        let targets: Vec<String> = {
            let i = self.inner.lock().unwrap();
            let Some(Job {
                kind: Kind::Unload { name },
                ..
            }) = i.queue.iter().find(|j| j.id == id)
            else {
                return true;
            };
            i.slots
                .iter()
                .filter(|s| name.as_ref().is_none_or(|n| *n == s.name))
                .filter(|s| s.engine != EngineId::Strata)
                .map(|s| s.name.clone())
                .collect()
        };
        let key = format!("unload#{id}");
        match self.victims_idle(&key, &targets).await {
            None => {
                let mut i = self.inner.lock().unwrap();
                if let Some(pos) = i.queue.iter().position(|j| j.id == id)
                    && let Some(mut j) = i.queue.remove(pos)
                    && let Some(r) = j.reply.take()
                {
                    let _ = r.send(Err(Fail::new(
                        503,
                        "busy",
                        "The model in use didn't finish its answer in time; try again.",
                    )));
                }
                return true;
            }
            Some(false) => return false,
            Some(true) => {}
        }
        {
            let mut i = self.inner.lock().unwrap();
            i.swap_wait = None;
            i.busy = true;
        }
        let dir = self.clone();
        let t2 = targets.clone();
        let result = tokio::task::spawn_blocking(move || {
            let slots: Vec<Slot> = {
                let i = dir.inner.lock().unwrap();
                i.slots
                    .iter()
                    .filter(|s| t2.contains(&s.name))
                    .cloned()
                    .collect()
            };
            for s in &slots {
                dir.unload_slot_blocking(s)?;
            }
            Ok(())
        })
        .await
        .unwrap_or_else(|_| Err(Fail::new(500, "engine", "The unload stopped unexpectedly.")));
        let mut i = self.inner.lock().unwrap();
        i.busy = false;
        for s in i.slots.iter_mut().filter(|s| targets.contains(&s.name)) {
            s.doors_closed = false;
        }
        if let Some(pos) = i.queue.iter().position(|j| j.id == id)
            && let Some(mut j) = i.queue.remove(pos)
            && let Some(r) = j.reply.take()
        {
            let _ = r.send(result.map(|()| None));
        }
        true
    }

    /// Queues Ollama's own size for a model (AI4b T6).
    fn queue_context(&self, model: &str, context: Option<u64>) {
        {
            let mut i = self.inner.lock().unwrap();
            i.ollama_pending.remove(model);
            // The person's own change: calibration gives way, as for a
            // request.
            self.calibration_yield(&mut i);
            let id = i.next_id;
            i.next_id += 1;
            i.queue.push_back(Job {
                id,
                kind: Kind::Context {
                    model: model.to_string(),
                    context,
                },
                reply: None,
            });
        }
        self.wake.notify_one();
    }

    /// Works on a context job at the queue's head: once the model's answers
    /// in progress are done (it waits like a swap), the size is set on the
    /// model in Ollama; the next request loads it at that size.
    async fn do_context(self: &Arc<Self>, id: u64) -> bool {
        let (model, context) = {
            let i = self.inner.lock().unwrap();
            match i.queue.iter().find(|j| j.id == id) {
                Some(Job {
                    kind: Kind::Context { model, context },
                    ..
                }) => (model.clone(), *context),
                _ => return true,
            }
        };
        let victims: Vec<String> = {
            let i = self.inner.lock().unwrap();
            i.slots
                .iter()
                .filter(|s| s.name == model)
                .map(|s| s.name.clone())
                .collect()
        };
        let key = format!("context#{id}");
        let remove = |dir: &Arc<Self>| {
            let mut i = dir.inner.lock().unwrap();
            i.queue.retain(|j| j.id != id);
        };
        match self.victims_idle(&key, &victims).await {
            None => {
                // The model stayed busy past the wait: tried again later.
                remove(self);
                let mut i = self.inner.lock().unwrap();
                i.ollama_pending.insert(model, context);
                return true;
            }
            Some(false) => return false,
            Some(true) => {}
        }
        {
            let mut i = self.inner.lock().unwrap();
            i.swap_wait = None;
            i.busy = true;
        }
        let dir = self.clone();
        let m2 = model.clone();
        let r = tokio::task::spawn_blocking(move || dir.set_context_blocking(&m2, context))
            .await
            .unwrap_or_else(|_| Err("It stopped unexpectedly.".into()));
        {
            let mut i = self.inner.lock().unwrap();
            i.busy = false;
            for s in i.slots.iter_mut().filter(|s| victims.contains(&s.name)) {
                s.doors_closed = false;
            }
            i.queue.retain(|j| j.id != id);
            if r.as_ref()
                .is_err_and(|e| e == crate::engines::ollama::NOT_RUNNING)
            {
                i.ollama_pending.insert(model.clone(), context);
            }
        }
        match r {
            Ok(()) => self.emit(serde_json::json!({
                "event": "context", "model": model, "context": context,
            })),
            Err(e) => self.emit(serde_json::json!({
                "event": "error", "model": model, "code": "context", "message": e,
            })),
        }
        true
    }

    /// `set_context` through the model's adapter, then the director's own
    /// copy of the size.
    fn set_context_blocking(&self, name: &str, context: Option<u64>) -> Result<(), String> {
        let sys = self.world.sys();
        let (m, st) = {
            let i = self.inner.lock().unwrap();
            let m = Self::model_named(&i, name)
                .cloned()
                .ok_or_else(|| format!("No model named {name}."))?;
            let e = engine_for(&m).ok_or("No engine runs it.")?;
            let st = i
                .engines
                .iter()
                .find(|x| x.id == e)
                .cloned()
                .unwrap_or_else(|| EngineState::missing(e));
            (m, st)
        };
        let a = self.adapter(st.id).ok_or("No adapter for this engine.")?;
        let r = a.set_context(&sys, &st, &m, context);
        self.log(
            "context",
            &[
                ("engine", st.id.id().to_string()),
                ("model", name.to_string()),
                ("context", context.map_or("own".into(), |c| c.to_string())),
                (
                    "result",
                    match &r {
                        Ok(()) => "set".to_string(),
                        Err(e) => e.clone(),
                    },
                ),
            ],
        );
        r?;
        let mut i = self.inner.lock().unwrap();
        let idx = i.models.iter().position(|x| x.key == m.key);
        if let Some(k) = idx {
            i.models[k].context = context;
        }
        for s in i.slots.iter_mut().filter(|s| s.name == name) {
            s.context = context.unwrap_or(0);
        }
        Ok(())
    }

    /// Ollama sizes set while Ollama wasn't running are tried again every
    /// 10 s (two of `loaded_poll`).
    fn ollama_retry(&self) {
        let pending: Vec<(String, Option<u64>)> = {
            let mut i = self.inner.lock().unwrap();
            if i.ollama_pending.is_empty() || i.last_pending.elapsed() < self.cfg.loaded_poll * 2 {
                return;
            }
            i.last_pending = Instant::now();
            std::mem::take(&mut i.ollama_pending).into_iter().collect()
        };
        for (m, c) in pending {
            self.queue_context(&m, c);
        }
    }

    // ------------------------------------------------------- housekeeping

    async fn housekeeping(self: &Arc<Self>) {
        let now = Instant::now();
        let (check, poll, rescan, idle) = {
            let mut i = self.inner.lock().unwrap();
            let check = now.duration_since(i.last_check) >= self.cfg.ai_check;
            if check {
                i.last_check = now;
            }
            let quiet = !i.busy && i.queue.is_empty();
            let poll = quiet
                && !i.slots.is_empty()
                && now.duration_since(i.last_poll) >= self.cfg.loaded_poll;
            if poll {
                i.last_poll = now;
            }
            let rescan = quiet
                && i.slots.iter().all(|s| s.in_flight == 0)
                && now.duration_since(i.last_scan) >= self.cfg.rescan_every;
            (check, poll, rescan, quiet)
        };
        if check {
            if !self.world.dirs.ai_on() {
                self.log("stop", &[("why", "AI was turned off".into())]);
                self.shutdown().await;
                return;
            }
            let s = Settings::load(&self.world.dirs.settings());
            self.inner.lock().unwrap().settings = s;
        }
        if poll {
            let dir = self.clone();
            let _ = tokio::task::spawn_blocking(move || dir.poll_loaded_blocking()).await;
        }
        if rescan {
            let dir = self.clone();
            let _ = tokio::task::spawn_blocking(move || dir.scan_blocking()).await;
        }
        if idle {
            self.idle_unload();
        }
        self.calibration_tick();
        self.ollama_retry();
        speech::tick(self).await;
        // Shared servers and Camofox tabs: their locks and HTTP calls must
        // not block the loop (F4).
        let d = self.clone();
        let _ = tokio::task::spawn_blocking(move || mcp::tick(&d)).await;
    }

    /// Idle unload: a model nobody used for the set minutes goes.
    fn idle_unload(self: &Arc<Self>) {
        let minutes = {
            let i = self.inner.lock().unwrap();
            memory::idle_minutes(i.settings.idle_unload_min, &self.world.root)
        };
        let Some(minutes) = minutes else { return };
        let now = self.clock.now();
        let stale: Vec<String> = {
            let i = self.inner.lock().unwrap();
            let queued: Vec<&str> = i
                .queue
                .iter()
                .filter_map(|j| match &j.kind {
                    Kind::Unload { name: Some(n) } => Some(n.as_str()),
                    _ => None,
                })
                .collect();
            i.slots
                .iter()
                .filter(|s| !s.outside && s.in_flight == 0 && !queued.contains(&s.name.as_str()))
                .filter(|s| {
                    now.duration_since(s.last_used) >= Duration::from_secs(u64::from(minutes) * 60)
                })
                .map(|s| s.name.clone())
                .collect()
        };
        for name in stale {
            self.log(
                "idle-unload",
                &[("model", name.clone()), ("minutes", minutes.to_string())],
            );
            let dir = self.clone();
            tokio::spawn(async move {
                let _ = dir.unload(Some(name)).await;
            });
        }
    }

    /// Reads what each engine has loaded now: a model the director loaded
    /// that's gone is dropped; one loaded outside it is counted.
    pub fn poll_loaded_blocking(&self) {
        let sys = self.world.sys();
        let (engines, slots) = {
            let i = self.inner.lock().unwrap();
            if i.busy {
                return;
            }
            (i.engines.clone(), i.slots.clone())
        };
        let mut live: Vec<(EngineId, engines::Live)> = Vec::new();
        for st in engines.iter().filter(|e| e.installed) {
            if let Some(a) = self.adapter(st.id) {
                live.extend(a.loaded(&sys, st).into_iter().map(|l| (st.id, l)));
            }
        }
        let mut gone = Vec::new();
        let mut i = self.inner.lock().unwrap();
        if i.busy {
            return;
        }
        for s in &slots {
            let here = live.iter().any(|(e, l)| {
                *e == s.engine
                    && (l.unit.is_some() && l.unit == s.loaded.unit
                        || l.name == s.loaded.engine_name
                        || l.name == format!("{}:latest", s.loaded.engine_name))
            });
            if !here {
                gone.push(s.name.clone());
            }
        }
        i.slots
            .retain(|s| !gone.contains(&s.name) || s.in_flight > 0);
        for g in &gone {
            Self::mark_loaded(&mut i, g, false);
        }
        for (e, l) in &live {
            if l.unit.is_some()
                && l.unit
                    .as_deref()
                    .is_some_and(|u| u.starts_with("gimbal-ai-"))
            {
                continue;
            }
            let m = i.models.iter().find(|m| {
                m.registered.iter().any(|r| {
                    r.engine == *e && (r.name == l.name || format!("{}:latest", r.name) == l.name)
                })
            });
            let Some(m) = m else { continue };
            let Some(name) = i.names.of(m).map(str::to_string) else {
                continue;
            };
            if i.slots.iter().any(|s| s.name == name) {
                continue;
            }
            let beside = i.settings.model(&name).beside_others || *e == EngineId::Strata;
            let context = m.context.unwrap_or(0);
            let now = self.clock.now();
            i.slots.push(Slot {
                name: name.clone(),
                engine: *e,
                loaded: Loaded {
                    address: l.address.clone(),
                    engine_name: l.name.clone(),
                    unit: l.unit.clone(),
                    key: None,
                },
                context,
                since: SystemTime::now(),
                in_flight: 0,
                last_used: now,
                doors_closed: false,
                beside,
                outside: true,
                uses_mib: None,
            });
            Self::mark_loaded(&mut i, &name, true);
            self.emit(serde_json::json!({ "event": "loaded", "model": name, "engine": e.id(), "outside": true }));
        }
        drop(i);
        for g in gone {
            self.emit(serde_json::json!({ "event": "unloaded", "model": g, "outside": true }));
        }
    }

    /// Stops: no new requests, the answers in progress finish (at most
    /// `stop_wait`), then what the director loaded unloads.
    pub async fn shutdown(self: &Arc<Self>) {
        {
            let mut i = self.inner.lock().unwrap();
            if i.closing {
                return;
            }
            i.closing = true;
            for mut j in i.queue.drain(..) {
                if let Some(r) = j.reply.take() {
                    let _ = r.send(Err(Fail::new(503, "stopping", "Local AI is stopping.")));
                }
            }
        }
        // Downloads pause; they come back as Paused next time (AI7).
        download::stop_all(self);
        {
            // Calibration stops too, and lets go of its test model.
            let i = self.inner.lock().unwrap();
            i.cal.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let start = Instant::now();
        loop {
            let busy = {
                let i = self.inner.lock().unwrap();
                i.busy || i.cal.active || i.slots.iter().any(|s| s.in_flight > 0)
            };
            if !busy || start.elapsed() > self.cfg.stop_wait {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let dir = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let own: Vec<Slot> = {
                let i = dir.inner.lock().unwrap();
                i.slots.iter().filter(|s| !s.outside).cloned().collect()
            };
            for s in &own {
                let _ = dir.unload_slot_blocking(s);
            }
        })
        .await;
        speech::shutdown(self).await;
        let dir = self.clone();
        let _ = tokio::task::spawn_blocking(move || mcp::stop_all(&dir)).await;
        self.tailnet_shutdown().await;
        let _ = self.stop_tx.send(true);
        self.wake.notify_one();
    }

    /// The director's own engine units left from a director that stopped
    /// without unloading (a crash): idle by definition, so they're stopped.
    pub fn stop_leftovers_blocking(&self) {
        let sys = self.world.sys();
        for e in [EngineId::LlamaCpp, EngineId::Vllm] {
            for u in engines::own_units(&sys, e) {
                let _ = engines::systemctl(&sys, &["stop", &u]);
                self.log("leftover-stopped", &[("unit", u)]);
            }
        }
        speech::stop_leftovers(self);
    }

    // -------------------------------------------------------------- settings

    /// `settings.set`: checked, then written under the lock.
    pub fn set_settings(&self, params: &serde_json::Value) -> Result<Settings, Fail> {
        let bad = |m: &str| Fail::new(400, "bad", m.to_string());
        let known: Vec<String> = {
            let i = self.inner.lock().unwrap();
            i.models
                .iter()
                .filter_map(|m| i.names.of(m).map(str::to_string))
                .collect()
        };
        let obj = params
            .as_object()
            .ok_or_else(|| bad("settings.set takes an object."))?;
        for k in obj.keys() {
            if ![
                "default_model",
                "models",
                "idle_unload_min",
                "reserve_mib",
                "slow_when_busy",
                "hide_recommendation",
                "speech",
            ]
            .contains(&k.as_str())
            {
                return Err(bad(&format!("{k} isn't a setting the director keeps.")));
            }
        }
        let default = match obj.get("default_model") {
            None => None,
            Some(serde_json::Value::Null) => Some(None),
            Some(serde_json::Value::String(n)) if known.contains(n) => Some(Some(n.clone())),
            Some(v) => return Err(bad(&format!("{v} isn't one of the models."))),
        };
        let mut per: Vec<(String, serde_json::Map<String, serde_json::Value>)> = Vec::new();
        if let Some(ms) = obj.get("models") {
            let ms = ms
                .as_object()
                .ok_or_else(|| bad("models is an object by model name."))?;
            for (n, v) in ms {
                if !known.contains(n) {
                    return Err(bad(&format!("{n} isn't one of the models.")));
                }
                let v = v
                    .as_object()
                    .ok_or_else(|| bad("a model's settings are an object."))?;
                for (k, x) in v {
                    let ok = match k.as_str() {
                        "context" => {
                            x.is_null()
                                || x.as_u64().is_some_and(|c| (512..=16_777_216).contains(&c))
                        }
                        "always_load" | "beside_others" => x.is_boolean(),
                        _ => false,
                    };
                    if !ok {
                        return Err(bad(&format!("{n}: {k} = {x} isn't allowed.")));
                    }
                }
                per.push((n.clone(), v.clone()));
            }
        }
        let idle = match obj.get("idle_unload_min") {
            None => None,
            Some(serde_json::Value::Null) => Some(None),
            Some(v) => match v.as_u64().filter(|m| *m <= 24 * 60) {
                Some(m) => Some(Some(m as u32)),
                None => return Err(bad("idle_unload_min is minutes, 0 to 1440, or null.")),
            },
        };
        let reserve = match obj.get("reserve_mib") {
            None => None,
            Some(v) => Some(
                v.as_u64()
                    .filter(|r| *r <= 64 * 1024)
                    .ok_or_else(|| bad("reserve_mib is 0 to 65536."))?,
            ),
        };
        let slow = match obj.get("slow_when_busy") {
            None => None,
            Some(v) => Some(
                v.as_bool()
                    .ok_or_else(|| bad("slow_when_busy is true or false."))?,
            ),
        };
        let speech_set = match obj.get("speech") {
            None => Vec::new(),
            Some(v) => {
                let known: Vec<(String, crate::model::Format, PathBuf)> = {
                    let i = self.inner.lock().unwrap();
                    i.models
                        .iter()
                        .filter_map(|m| {
                            i.names
                                .of(m)
                                .map(|n| (n.to_string(), m.format, m.main.clone()))
                        })
                        .collect()
                };
                speech::check_settings(self, v, &known)?
            }
        };
        let hide = match obj.get("hide_recommendation") {
            None => None,
            Some(v) => Some(
                v.as_bool()
                    .ok_or_else(|| bad("hide_recommendation is true or false."))?,
            ),
        };
        // Ollama's models keep their size on the model itself (AI4b T6):
        // their own size now, to record the first time Gimbal changes it.
        let ollama_own: BTreeMap<String, Option<u64>> = {
            let i = self.inner.lock().unwrap();
            per.iter()
                .filter(|(_, v)| v.contains_key("context"))
                .filter_map(|(n, _)| {
                    let m = Self::model_named(&i, n)?;
                    (engine_for(m) == Some(EngineId::Ollama)).then(|| (n.clone(), m.context))
                })
                .collect()
        };
        let (saved, to_ollama) = settings::update(&self.world.dirs.settings(), |s| {
            let mut to_ollama: Vec<(String, Option<u64>)> = Vec::new();
            if let Some(d) = default {
                s.default_model = d;
            }
            for (n, v) in &per {
                let e = s.models.entry(n.clone()).or_default();
                if let Some(c) = v.get("context") {
                    if let Some(own) = ollama_own.get(n) {
                        match c.as_u64() {
                            Some(size) => {
                                if e.ollama_own_ctx.is_none() {
                                    e.ollama_own_ctx = Some(*own);
                                }
                                to_ollama.push((n.clone(), Some(size)));
                            }
                            // Use Ollama's own size: what Gimbal recorded.
                            None => {
                                if let Some(back) = e.ollama_own_ctx.take() {
                                    to_ollama.push((n.clone(), back));
                                }
                            }
                        }
                    }
                    e.context = c.as_u64();
                }
                if let Some(b) = v.get("always_load").and_then(|b| b.as_bool()) {
                    e.always_load = b;
                }
                if let Some(b) = v.get("beside_others").and_then(|b| b.as_bool()) {
                    e.beside_others = b;
                }
            }
            if let Some(m) = idle {
                s.idle_unload_min = m;
            }
            if let Some(r) = reserve {
                s.reserve_mib = r;
            }
            if let Some(b) = slow {
                s.slow_when_busy = b;
            }
            if let Some(h) = hide {
                s.hide_recommendation = h;
            }
            for (which, v) in &speech_set {
                let sw = match which {
                    crate::speech::Which::ToText => &mut s.speech.to_text,
                    crate::speech::Which::Aloud => &mut s.speech.aloud,
                };
                if let Some(b) = v.get("on").and_then(|b| b.as_bool()) {
                    sw.on = b;
                }
                if let Some(m) = v.get("model") {
                    sw.model = m.as_str().map(str::to_string);
                }
                if let Some(x) = v.get("voice") {
                    sw.voice = x.as_str().map(str::to_string);
                }
            }
            to_ollama
        })
        .map_err(|e| Fail::new(500, "bad", format!("The settings couldn't be saved ({e}).")))?;
        for (n, c) in to_ollama {
            self.queue_context(&n, c);
        }
        {
            let mut i = self.inner.lock().unwrap();
            i.settings = saved.clone();
            for s in i.slots.iter_mut() {
                s.beside = saved.model(&s.name).beside_others || s.engine == EngineId::Strata;
            }
        }
        self.emit(serde_json::json!({ "event": "settings" }));
        if !speech_set.is_empty() {
            speech::settings_changed(self);
        }
        Ok(saved)
    }
}

/// Runs the director until it stops: AI off at the start exits at once
/// (Ok, with a log line); port 13300 taken is an error, never another port.
pub async fn serve(dir: Arc<Director>) -> Result<(), String> {
    if !dir.world.dirs.ai_on() {
        dir.log(
            "start",
            &[("why", "AI is off, so Local AI doesn't run".into())],
        );
        eprintln!("gimbal-ai: AI is off (Gimbal Manager → AI), so Local AI doesn't run.");
        return Ok(());
    }
    let port = dir.cfg.port;
    let tcp = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| {
            format!("127.0.0.1:{port} is taken by another program, so Local AI can't use it ({e}).")
        })?;
    serve_on(dir, tcp).await
}

/// `serve` after the address is bound: the tests bind their own port and
/// keep it, so no other test can take it in between.
pub(crate) async fn serve_on(
    dir: Arc<Director>,
    tcp: tokio::net::TcpListener,
) -> Result<(), String> {
    let port = dir.cfg.port;
    let socket = dir.world.dirs.socket();
    let unix = control::bind(&socket).map_err(|e| {
        format!(
            "The control socket {} couldn't be made ({e}).",
            socket.display()
        )
    })?;
    {
        let d = dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            d.stop_leftovers_blocking();
            d.scan_blocking();
        })
        .await;
    }
    dir.log(
        "start",
        &[("address", format!("http://127.0.0.1:{port}/v1"))],
    );
    let _ = dir.tailnet_started.send(false);
    tokio::spawn(http::serve(dir.clone(), tcp));
    tokio::spawn(control::serve(dir.clone(), unix));
    tokio::spawn(dir.clone().run());
    dir.tailnet_start().await;
    let _ = dir.tailnet_started.send(true);
    {
        let d = dir.clone();
        tokio::spawn(async move {
            use tokio::signal::unix::{SignalKind, signal};
            let (Ok(mut term), Ok(mut int)) = (
                signal(SignalKind::terminate()),
                signal(SignalKind::interrupt()),
            ) else {
                return;
            };
            tokio::select! {
                _ = term.recv() => {}
                _ = int.recv() => {}
            }
            d.log("stop", &[("why", "asked to stop".into())]);
            d.shutdown().await;
        });
    }
    dir.stopped().await;
    let _ = std::fs::remove_file(&socket);
    Ok(())
}

/// llama.cpp's `--fit-target`: MiB kept free per device in ROCm's device
/// order: the reserve on the display card, 1024 elsewhere, each plus what's
/// in use on that card already. ROCm's own free memory doesn't count other
/// programs (Dec 13: ROCm0 said 20,378 MiB free while the desktop used
/// 1.2 GB of it), so without that the screens would keep only the reserve
/// less the desktop's own use. Without the KFD topology (NVIDIA, Vulkan, no
/// card), one value for every device: the reserve where a screen is driven,
/// else 1024.
pub fn fit_target(root: &std::path::Path, reserve: u64) -> String {
    let order = memory::rocm_order(root);
    let displays = memory::display_pcis(root);
    let used = memory::used_mib(root);
    let reserve = reserve.max(1024);
    if order.is_empty() {
        return if displays.is_empty() {
            "1024".into()
        } else {
            reserve.to_string()
        };
    }
    order
        .iter()
        .map(|p| {
            let keep = if displays.contains(p) { reserve } else { 1024 };
            let busy = used.iter().find(|(c, _)| c == p).map_or(0, |(_, u)| *u);
            (keep + busy).to_string()
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod assistant_tests;
#[cfg(test)]
mod download_tests;
#[cfg(test)]
mod speech_tests;
#[cfg(test)]
mod tests;
