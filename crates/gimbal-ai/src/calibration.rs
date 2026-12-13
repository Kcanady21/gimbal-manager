// SPDX-License-Identifier: GPL-3.0-or-later
//! Calibration (AI4b, AI-D14): the largest context size that fits on this
//! computer, measured instead of guessed. This module is the plain data and
//! the rules; the director runs it (`director/calibrate.rs`).
//!
//! - **Quick** loads the model at bigger and bigger sizes (the presets, 8K
//!   to 1M, up to its trained maximum), then one halfway step, and reads
//!   what each load took. Engines that can move part of the model to RAM
//!   (llama.cpp, Ollama) give two answers: the largest size with the whole
//!   model on the graphics cards (full speed), and the largest that fits at
//!   all. Project Maya isn't reloaded a dozen times: its own numbers
//!   (`/api/context`) give an estimate.
//! - **Thorough** fills a quarter, half and the whole context with generated
//!   text, checks an answer still comes back, and records the speeds.
//!
//! Results live in `~/.local/state/gimbal-ai/calibration.json` (schema 1,
//! written whole), one per model and engine, with what they were measured
//! against; a result whose engine, cards, RAM, reserve or model file has
//! changed since is **old** and never used silently. Nothing here changes
//! the context size: that's the person's **Use this size**.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::{EngineId, Model};

pub const SCHEMA: u32 = 1;

/// The sizes Quick tries, up to the model's trained maximum.
pub const PRESETS: [u64; 8] = [
    8192, 16_384, 32_768, 65_536, 131_072, 262_144, 524_288, 1_048_576,
];
/// Quick never loads more often than this.
pub const MAX_LOADS: usize = 12;
/// A step stops when RAM's `MemAvailable` falls under this.
pub const RAM_FLOOR_MIB: u64 = 2048;
/// Tokens left for the answer at Thorough's full length.
pub const ANSWER_ROOM: u64 = 1024;
/// Tokens Thorough asks the model to write at each length.
pub const GENERATE: u64 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Quick,
    Thorough,
}

impl Mode {
    pub fn id(self) -> &'static str {
        match self {
            Mode::Quick => "quick",
            Mode::Thorough => "thorough",
        }
    }
}

/// What one test load showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// Loaded with the whole model on the graphics cards.
    OnCards,
    /// Loaded with part of the model in RAM (slower).
    PartInRam,
    /// Loaded; the engine doesn't say where the layers went (LM Studio).
    Fits,
    /// Didn't load, or took memory past the reserve or the RAM floor.
    TooBig,
}

impl Outcome {
    pub fn loaded(self) -> bool {
        self != Outcome::TooBig
    }
}

/// One card's memory at a size.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardUse {
    pub pci: String,
    /// What the load took on it: free before less free after (sysfs).
    pub used_mib: u64,
    /// What was left free with the model loaded.
    pub free_mib: u64,
    #[serde(default)]
    pub display: bool,
}

/// One device as the engine's own log lines count it (llama.cpp).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceUse {
    /// `ROCm0`, `CPU`.
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pci: Option<String>,
    pub model_mib: u64,
    pub kv_mib: u64,
    pub compute_mib: u64,
}

impl DeviceUse {
    pub fn total(&self) -> u64 {
        self.model_mib + self.kv_mib + self.compute_mib
    }
}

/// One of Quick's loads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Try {
    pub context: u64,
    pub outcome: Outcome,
    pub seconds: f64,
    #[serde(default)]
    pub cards: Vec<CardUse>,
    /// RAM the load took (MiB).
    #[serde(default)]
    pub ram_used_mib: u64,
    #[serde(default)]
    pub engine: Vec<DeviceUse>,
    /// The screens' card's free memory with it loaded.
    #[serde(default)]
    pub screens_free_mib: Option<u64>,
    /// Why it's `TooBig`, or what else was seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One of the two answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fit {
    pub context: u64,
    /// From the engine's own numbers, not a load at this size (Maya).
    #[serde(default)]
    pub estimated: bool,
    #[serde(default)]
    pub cards: Vec<CardUse>,
    #[serde(default)]
    pub ram_used_mib: u64,
    #[serde(default)]
    pub engine: Vec<DeviceUse>,
    #[serde(default)]
    pub screens_free_mib: Option<u64>,
    /// The screens' card was left with less than the reserve.
    #[serde(default)]
    pub under_reserve: bool,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// One of Thorough's lengths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// The prompt's size Thorough aimed for (tokens).
    pub length: u64,
    /// What the engine counted.
    #[serde(default)]
    pub prompt_tokens: u64,
    /// Prompt tokens a second.
    #[serde(default)]
    pub prefill_tps: Option<f64>,
    /// Written tokens a second.
    #[serde(default)]
    pub generate_tps: Option<f64>,
    /// An answer came back.
    pub answered: bool,
    /// The answer had the number from the start of the text.
    #[serde(default)]
    pub found: bool,
    #[serde(default)]
    pub seconds: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What a result was measured against (decision 4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Against {
    #[serde(default)]
    pub engine_version: Option<String>,
    /// Each card's PCI address and its memory.
    #[serde(default)]
    pub cards: Vec<(String, u64)>,
    pub ram_total_mib: u64,
    pub reserve_mib: u64,
    pub model_bytes: u64,
    /// The model file's modification time (seconds).
    #[serde(default)]
    pub model_mtime: u64,
}

/// One model's calibration on one engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    /// The stable name when it was measured.
    pub name: String,
    pub key: String,
    pub engine: String,
    pub mode: Mode,
    /// It ran to the end (false: stopped, or still running).
    pub finished: bool,
    /// Seconds since the epoch.
    pub date: u64,
    #[serde(default)]
    pub on_cards: Option<Fit>,
    #[serde(default)]
    pub at_all: Option<Fit>,
    #[serde(default)]
    pub tries: Vec<Try>,
    /// The size Thorough filled.
    #[serde(default)]
    pub thorough_context: Option<u64>,
    #[serde(default)]
    pub rows: Vec<Row>,
    pub measured_against: Against,
    /// Things the person should know ("LM Studio doesn't say where…").
    #[serde(default)]
    pub notes: Vec<String>,
    /// Seconds Quick and Thorough took (while running, not paused).
    #[serde(default)]
    pub quick_s: f64,
    #[serde(default)]
    pub thorough_s: f64,
}

impl Calibration {
    pub fn new(m: &Model, name: &str, engine: EngineId, mode: Mode, against: Against) -> Self {
        Calibration {
            name: name.to_string(),
            key: m.key.clone(),
            engine: engine.id().to_string(),
            mode,
            finished: false,
            date: now(),
            on_cards: None,
            at_all: None,
            tries: Vec::new(),
            thorough_context: None,
            rows: Vec::new(),
            measured_against: against,
            notes: Vec::new(),
            quick_s: 0.0,
            thorough_s: 0.0,
        }
    }

    /// The answers from the tries so far: the largest on the cards and the
    /// largest that loaded at all.
    pub fn settle(&mut self, reserve_mib: u64) {
        let fit = |t: &Try| Fit {
            context: t.context,
            estimated: false,
            cards: t.cards.clone(),
            ram_used_mib: t.ram_used_mib,
            engine: t.engine.clone(),
            screens_free_mib: t.screens_free_mib,
            under_reserve: t.screens_free_mib.is_some_and(|f| f < reserve_mib),
            notes: mismatch(&t.engine, &t.cards).into_iter().collect(),
        };
        let best = |ok: &dyn Fn(Outcome) -> bool| {
            self.tries
                .iter()
                .filter(|t| ok(t.outcome))
                .max_by_key(|t| t.context)
        };
        self.on_cards = best(&|o| o == Outcome::OnCards).map(fit);
        self.at_all = best(&|o| o.loaded()).map(fit);
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// "Engine says … ; the cards say …": the log's count and sysfs' count
/// disagree by more than 10% (sysfs is the one that counts).
pub fn mismatch(engine: &[DeviceUse], cards: &[CardUse]) -> Option<String> {
    let logged: u64 = engine
        .iter()
        .filter(|d| d.device != "CPU" && !d.device.ends_with("_Host") && d.device != "CPU_Mapped")
        .map(DeviceUse::total)
        .sum();
    let seen: u64 = cards.iter().map(|c| c.used_mib).sum();
    if logged == 0 || seen == 0 {
        return None;
    }
    let diff = logged.abs_diff(seen) as f64 / seen as f64;
    (diff > 0.10).then(|| {
        format!(
            "The engine's own count ({}) and the cards' ({}) differ by {}%; the cards' count is the one used.",
            crate::memory::mem_words(logged),
            crate::memory::mem_words(seen),
            (diff * 100.0).round()
        )
    })
}

// ---------------------------------------------------------------- the file

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Store {
    pub schema: u32,
    #[serde(default)]
    pub results: BTreeMap<String, Calibration>,
}

/// A result's key: the model's key and the engine.
pub fn key(model_key: &str, engine: EngineId) -> String {
    format!("{model_key}|{}", engine.id())
}

impl Store {
    /// The file, or nothing when it's missing, unreadable or newer.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Store>(&t).ok())
            .filter(|s| s.schema <= SCHEMA)
            .unwrap_or(Store {
                schema: SCHEMA,
                results: BTreeMap::new(),
            })
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut s = self.clone();
        s.schema = SCHEMA;
        let text = serde_json::to_string_pretty(&s).map_err(std::io::Error::other)?;
        crate::dirs::write_whole(path, &(text + "\n"))
    }

    pub fn get(&self, model_key: &str, engine: EngineId) -> Option<&Calibration> {
        self.results.get(&key(model_key, engine))
    }

    pub fn put(&mut self, c: Calibration) {
        let engine = EngineId::ALL
            .into_iter()
            .find(|e| e.id() == c.engine)
            .unwrap_or(EngineId::LlamaCpp);
        self.results.insert(key(&c.key, engine), c);
    }
}

/// What a model is measured against now.
pub fn against_now(
    m: &Model,
    engine_version: Option<&str>,
    root: &Path,
    reserve_mib: u64,
) -> Against {
    let free = crate::memory::free(root, None);
    let mut cards: Vec<(String, u64)> = free
        .cards
        .iter()
        .map(|c| (c.pci.clone(), c.total_mib))
        .collect();
    cards.sort();
    let bytes = if m.size > 0 {
        m.size
    } else {
        m.files
            .iter()
            .filter_map(|f| f.metadata().ok())
            .map(|x| x.len())
            .sum()
    };
    let mtime = std::fs::metadata(&m.main)
        .and_then(|x| x.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Against {
        engine_version: engine_version.map(str::to_string),
        cards,
        ram_total_mib: crate::memory::ram_total_mib(root),
        reserve_mib,
        model_bytes: bytes,
        model_mtime: mtime,
    }
}

/// Why a result is old ("Measured before llama.cpp was updated"), or None
/// when it still holds.
pub fn old(c: &Calibration, now: &Against, engine_name: &str) -> Option<String> {
    let then = &c.measured_against;
    let why = if then.engine_version != now.engine_version {
        format!("{engine_name} was updated")
    } else if then.cards != now.cards {
        "the graphics cards changed".to_string()
    } else if then.ram_total_mib.abs_diff(now.ram_total_mib) > 512 {
        "the RAM changed".to_string()
    } else if then.reserve_mib != now.reserve_mib {
        "the memory kept for the screens changed".to_string()
    } else if then.model_bytes != now.model_bytes || then.model_mtime != now.model_mtime {
        "the model's file changed".to_string()
    } else {
        return None;
    };
    Some(format!("Measured before {why}; run it again."))
}

// ---------------------------------------------------------------- Quick's steps

/// The sizes Quick may try for a model trained for `trained` tokens: the
/// presets up to it, and the trained maximum itself when it isn't one.
pub fn candidates(trained: Option<u64>) -> Vec<u64> {
    let cap = trained.filter(|t| *t >= 4096).unwrap_or(131_072);
    let mut v: Vec<u64> = PRESETS.iter().copied().filter(|p| *p <= cap).collect();
    if v.last() != Some(&cap) {
        v.push(cap);
    }
    v
}

fn round_down(n: u64) -> u64 {
    n / 1024 * 1024
}

/// Quick's next size, from what it tried so far; None: it's done.
///
/// Up through the candidates until one doesn't load (or the trained
/// maximum loads); down instead while nothing has fitted yet; then one
/// halfway step between the largest on the cards and the smallest that
/// wasn't, and one between the largest that loaded and the smallest that
/// didn't, each rounded down to 1,024. `guess` (llama.cpp's own fit) is
/// tried first. At most [`MAX_LOADS`] loads. `placement`: the engine says
/// whether the model is all on the cards (else only "at all" is sought).
pub fn next_size(
    trained: Option<u64>,
    guess: Option<u64>,
    tries: &[Try],
    placement: bool,
) -> Option<u64> {
    if tries.len() >= MAX_LOADS {
        return None;
    }
    let cands = candidates(trained);
    let top = *cands.last()?;
    // Engines round the size a little (llama.cpp: 1,010,000 → 1,010,176):
    // within 1,024 tokens is the same size.
    let near = |a: u64, b: u64| a.abs_diff(b) <= 1024;
    let tried = |c: u64| tries.iter().any(|t| near(t.context, c));
    if tries.is_empty() {
        return Some(
            guess
                .map(round_down)
                .filter(|g| *g >= 4096)
                .map_or(cands[0], |g| g.min(top)),
        );
    }
    let best = |ok: &dyn Fn(Outcome) -> bool| {
        tries
            .iter()
            .filter(|t| ok(t.outcome))
            .map(|t| t.context)
            .max()
    };
    let least = |ok: &dyn Fn(Outcome) -> bool| {
        tries
            .iter()
            .filter(|t| ok(t.outcome))
            .map(|t| t.context)
            .min()
    };
    let at_all = best(&Outcome::loaded);
    let too_big = least(&|o| o == Outcome::TooBig);
    let on_cards = best(&|o| o == Outcome::OnCards);
    let not_cards = least(&|o| o != Outcome::OnCards);
    let lowest = tries.iter().map(|t| t.context).min().unwrap_or(0);
    // Nothing fitted yet (or, where placement is known, nothing on the
    // cards): down to the next smaller candidate.
    if at_all.is_none() || (placement && on_cards.is_none()) {
        if let Some(c) = cands.iter().rev().find(|c| **c < lowest && !tried(**c)) {
            return Some(*c);
        }
        at_all?;
    }
    // Up: the next candidate above the largest that loaded, below the
    // smallest that didn't.
    let floor = at_all.unwrap_or(0);
    if let Some(c) = cands
        .iter()
        .find(|c| **c > floor && too_big.is_none_or(|t| **c < t) && !tried(**c))
    {
        return Some(*c);
    }
    // One halfway step for each answer: the gaps are read from the
    // candidates (and the guess) alone; a halfway try inside a gap means
    // that gap's step was taken.
    let halfway = |t: &&Try| {
        !cands.iter().any(|c| near(*c, t.context)) && guess.is_none_or(|g| !near(g, t.context))
    };
    let base: Vec<&Try> = tries.iter().filter(|t| !halfway(t)).collect();
    let b_best = |ok: &dyn Fn(Outcome) -> bool| {
        base.iter()
            .filter(|t| ok(t.outcome))
            .map(|t| t.context)
            .max()
    };
    let b_least = |ok: &dyn Fn(Outcome) -> bool| {
        base.iter()
            .filter(|t| ok(t.outcome))
            .map(|t| t.context)
            .min()
    };
    let half = |gap: (Option<u64>, Option<u64>), now: (Option<u64>, Option<u64>)| {
        let (Some(glo), Some(ghi)) = gap else {
            return None;
        };
        if tries
            .iter()
            .filter(|t| halfway(t))
            .any(|t| t.context > glo && t.context < ghi)
        {
            return None;
        }
        let (lo, hi) = (now.0?, now.1?);
        let mid = round_down(lo + hi.saturating_sub(lo) / 2);
        (mid > lo && mid < hi && !near(mid, lo) && !near(mid, hi) && !tried(mid)).then_some(mid)
    };
    if placement
        && let Some(m) = half(
            (
                b_best(&|o| o == Outcome::OnCards),
                b_least(&|o| o != Outcome::OnCards),
            ),
            (on_cards, not_cards),
        )
    {
        return Some(m);
    }
    half(
        (b_best(&Outcome::loaded), b_least(&|o| o == Outcome::TooBig)),
        (at_all, too_big),
    )
}

// ---------------------------------------------------------------- llama.cpp's log

/// What `llama-server -lv 4` printed about memory (b12359's lines).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LlamaLog {
    /// `--fit` lowered the context: (from, to).
    pub reduced: Option<(u64, u64)>,
    /// `offloaded N/M layers to GPU`.
    pub offloaded: Option<(u32, u32)>,
    pub n_ctx: Option<u64>,
    pub devices: Vec<DeviceUse>,
}

fn mib_after(line: &str, marker: &str) -> Option<(String, u64)> {
    let i = line.find(marker)?;
    let before = line[..i].split_whitespace().last()?.to_string();
    let after = line[i + marker.len()..].trim_start();
    let after = after.trim_start_matches('=').trim_start();
    let n: f64 = after.split_whitespace().next()?.parse().ok()?;
    Some((before, n.round() as u64))
}

/// Reads the lines llama.cpp prints while it loads (the last count for each
/// device wins: `--fit` and a retried compute buffer print more than once).
pub fn parse_llama_log(text: &str) -> LlamaLog {
    let mut out = LlamaLog::default();
    let mut pcis: BTreeMap<String, String> = BTreeMap::new();
    let dev = |out: &mut LlamaLog, name: &str| -> usize {
        if let Some(i) = out.devices.iter().position(|d| d.device == name) {
            return i;
        }
        out.devices.push(DeviceUse {
            device: name.to_string(),
            ..DeviceUse::default()
        });
        out.devices.len() - 1
    };
    for line in text.lines() {
        if let Some(i) = line.find("context size reduced from ") {
            let mut w = line[i + "context size reduced from ".len()..].split_whitespace();
            let from = w.next().and_then(|n| n.parse().ok());
            let to = w.nth(1).and_then(|n| n.parse().ok());
            if let (Some(f), Some(t)) = (from, to) {
                out.reduced = Some((f, t));
            }
        } else if let Some(i) = line.find("load_tensors: offloaded ") {
            let rest = &line[i + "load_tensors: offloaded ".len()..];
            if let Some((n, m)) = rest
                .split_whitespace()
                .next()
                .and_then(|f| f.split_once('/'))
                && let (Ok(n), Ok(m)) = (n.parse(), m.parse())
            {
                out.offloaded = Some((n, m));
            }
        } else if line.contains("llama_context: n_ctx ") && !line.contains("n_ctx_") {
            out.n_ctx = line.rsplit('=').next().and_then(|n| n.trim().parse().ok());
        } else if let Some(i) = line.find("llama_prepare_model_devices: using device ") {
            let rest = &line[i + "llama_prepare_model_devices: using device ".len()..];
            let name = rest.split_whitespace().next().unwrap_or("").to_string();
            // "(AMD Radeon RX 7900 XT) (0000:03:00.0) - 20378 MiB free"
            if let Some(p) = rest
                .split(['(', ')'])
                .map(str::trim)
                .find(|s| s.len() == 12 && s.matches(':').count() == 2 && s.contains('.'))
            {
                pcis.insert(name, p.to_string());
            }
        } else if let Some((d, n)) = mib_after(line, "model buffer size") {
            let i = dev(&mut out, &d);
            out.devices[i].model_mib = n;
        } else if let Some((d, n)) = mib_after(line, "KV buffer size") {
            let i = dev(&mut out, &d);
            out.devices[i].kv_mib = n;
        } else if let Some((d, n)) = mib_after(line, "compute buffer size") {
            let i = dev(&mut out, &d);
            out.devices[i].compute_mib = n;
        }
    }
    for d in &mut out.devices {
        d.pci = pcis.get(&d.device).cloned();
    }
    out
}

/// The outcome of a llama.cpp load from its log: every layer on the cards,
/// or some in RAM.
pub fn llama_outcome(log: &LlamaLog) -> Outcome {
    match log.offloaded {
        Some((n, m)) if n >= m => Outcome::OnCards,
        Some(_) => Outcome::PartInRam,
        None => Outcome::Fits,
    }
}

// ---------------------------------------------------------------- Ollama

/// `/api/ps`'s entry for a model: the whole of `size` in VRAM is on the
/// cards; anything less is part in RAM.
pub fn ollama_outcome(size: u64, size_vram: u64) -> Outcome {
    if size > 0 && size_vram >= size {
        Outcome::OnCards
    } else {
        Outcome::PartInRam
    }
}

// ---------------------------------------------------------------- Maya

/// Maya's `GET /api/context` at the size it runs now.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MayaContext {
    pub context: u64,
    pub min: u64,
    pub max: u64,
    pub trained: Option<u64>,
    pub tested: Option<u64>,
    /// The cache's VRAM at `kv_ctx` tokens (GB, 2^30).
    pub kv_gb: Option<f64>,
    pub kv_ctx: Option<u64>,
    /// A streamed cache's RAM at `context` (GB).
    pub kv_ram_gb: Option<f64>,
    pub vram_gb: Option<f64>,
    pub load_s: Option<f64>,
}

/// Maya's largest size, worked out from its own numbers (Maya's cache grows
/// linearly with the context: `qwen_kv_gb`, `mm3_kv_gb`): VRAM left above
/// the reserve, and RAM above the floor for a streamed cache, at the cost
/// per token; capped by what Maya has tested and the model was trained for.
/// None when Maya didn't say what its cache costs.
pub fn maya_estimate(
    c: &MayaContext,
    vram_free_mib: u64,
    screens_short_mib: u64,
    ram_free_mib: u64,
) -> Option<(u64, Vec<String>)> {
    const GIB: f64 = 1024.0;
    let kv_ctx = c.kv_ctx.filter(|n| *n > 0)?;
    let vram_per = c.kv_gb? * GIB / kv_ctx as f64; // MiB a token
    let ram_per = c
        .kv_ram_gb
        .filter(|_| c.context > 0)
        .map(|g| g * GIB / c.context as f64);
    let mut notes = Vec::new();
    let room_vram = vram_free_mib.saturating_sub(screens_short_mib) as f64;
    let mut extra = if vram_per > 0.0 {
        room_vram / vram_per
    } else {
        f64::INFINITY
    };
    if let Some(rp) = ram_per.filter(|r| *r > 0.0) {
        extra = extra.min(ram_per_room(ram_free_mib) / rp);
    }
    let mut size = if extra.is_finite() {
        c.context.saturating_add(extra as u64)
    } else {
        c.max.max(c.context)
    };
    if let Some(t) = c.tested.filter(|t| *t > 0)
        && size > t
    {
        size = t;
        notes.push("Capped at the largest size Project Maya has tested with this engine.".into());
    }
    let trained = c.trained.filter(|t| *t > 0).unwrap_or(c.max);
    if trained > 0 && size > trained {
        size = trained;
    }
    Some((round_down(size), notes))
}

fn ram_per_room(ram_free_mib: u64) -> f64 {
    ram_free_mib.saturating_sub(RAM_FLOOR_MIB) as f64
}

// ---------------------------------------------------------------- Thorough's text

/// A small word generator: plain, varied sentences about nothing personal,
/// never anything from the person's files or chats.
pub struct Filler {
    state: u64,
}

const SUBJECTS: &[&str] = &[
    "The gardener",
    "A small boat",
    "The old library",
    "Every train",
    "The baker",
    "A quiet river",
    "The weather station",
    "Our neighbour",
    "The museum guide",
    "A red bicycle",
    "The mountain road",
    "The school choir",
    "A paper map",
    "The lighthouse keeper",
    "The market",
    "A tall pine",
];
const VERBS: &[&str] = &[
    "noticed",
    "carried",
    "painted",
    "counted",
    "followed",
    "repaired",
    "described",
    "visited",
    "measured",
    "watched",
    "collected",
    "remembered",
];
const OBJECTS: &[&str] = &[
    "the morning light",
    "three wooden crates",
    "a row of lanterns",
    "the long hallway",
    "a basket of apples",
    "the northern hills",
    "an empty bench",
    "the evening tide",
    "a stack of letters",
    "the copper kettle",
    "a field of barley",
    "the station clock",
];
const ENDS: &[&str] = &[
    "before the rain started.",
    "while the town slept.",
    "on a cold Tuesday.",
    "without saying a word.",
    "as the bells rang.",
    "after the long winter.",
    "near the old bridge.",
    "for the second time that week.",
    "under a grey sky.",
    "with great care.",
];

impl Filler {
    pub fn new(seed: u64) -> Filler {
        Filler {
            state: seed ^ 0x9e37_79b9_7f4a_7c15,
        }
    }

    fn next(&mut self) -> usize {
        // xorshift64*
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) as usize
    }

    pub fn sentence(&mut self) -> String {
        let s = SUBJECTS[self.next() % SUBJECTS.len()];
        let v = VERBS[self.next() % VERBS.len()];
        let o = OBJECTS[self.next() % OBJECTS.len()];
        let e = ENDS[self.next() % ENDS.len()];
        format!("{s} {v} {o} {e}")
    }

    /// About `chars` characters of sentences.
    pub fn text(&mut self, chars: usize) -> String {
        let mut out = String::with_capacity(chars + 80);
        while out.len() < chars {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&self.sentence());
        }
        out
    }
}

/// The number Thorough hides near the start, for a seed.
pub fn secret(seed: u64) -> u64 {
    10_000 + (seed.wrapping_mul(2_654_435_761) % 90_000)
}

/// The line that states the number, near the start.
pub fn secret_line(n: u64) -> String {
    format!("Remember this: the code for today is {n}.")
}

/// The question at the end.
pub const QUESTION: &str =
    "\n\nWhat was the code for today, stated near the beginning? Answer with the number only.";

/// A prompt of about `body_chars` characters: a few sentences, the number,
/// the filler, the question.
pub fn prompt(seed: u64, body_chars: usize) -> String {
    let mut f = Filler::new(seed);
    let lead = f.text(200);
    let rest = f.text(body_chars.saturating_sub(lead.len() + 60));
    format!("{lead} {} {rest}{QUESTION}", secret_line(secret(seed)))
}

/// Whether the answer has the number.
pub fn found(answer: &str, n: u64) -> bool {
    let digits: String = answer
        .chars()
        .map(|c| if c.is_ascii_digit() { c } else { ' ' })
        .collect();
    digits.split_whitespace().any(|w| w == n.to_string())
}

/// What an engine's answer to a fill said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FillAnswer {
    pub text: String,
    pub prompt_tokens: u64,
    pub prefill_tps: Option<f64>,
    pub generate_tps: Option<f64>,
}

/// An OpenAI chat answer with llama.cpp's `timings` (llama.cpp, Maya), or
/// its `usage` only.
pub fn parse_chat_answer(body: &str, seconds: f64) -> Option<FillAnswer> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let text = v
        .pointer("/choices/0/message/content")
        .or_else(|| v.pointer("/choices/0/text"))
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    let t = v.get("timings");
    let num = |p: &str| t.and_then(|t| t.get(p)).and_then(|x| x.as_f64());
    let usage = |p: &str| v.pointer(&format!("/usage/{p}")).and_then(|x| x.as_u64());
    let prompt_tokens = num("prompt_n")
        .map(|n| n as u64)
        .or_else(|| usage("prompt_tokens"))
        .unwrap_or(0);
    let generate_tps = num("predicted_per_second").or_else(|| {
        let n = usage("completion_tokens")? as f64;
        (seconds > 0.0 && t.is_none()).then_some(n / seconds)
    });
    v.get("choices")?;
    Some(FillAnswer {
        text,
        prompt_tokens,
        prefill_tps: num("prompt_per_second"),
        generate_tps,
    })
}

/// Ollama's `/api/generate` answer (non-streaming): its counts and
/// durations (nanoseconds).
pub fn parse_ollama_answer(body: &str) -> Option<FillAnswer> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let n = |k: &str| v.get(k).and_then(|x| x.as_f64());
    let rate = |count: &str, dur: &str| {
        let (c, d) = (n(count)?, n(dur)?);
        (d > 0.0).then(|| c / (d / 1e9))
    };
    Some(FillAnswer {
        text: v.get("response")?.as_str().unwrap_or("").to_string(),
        prompt_tokens: n("prompt_eval_count").unwrap_or(0.0) as u64,
        prefill_tps: rate("prompt_eval_count", "prompt_eval_duration"),
        generate_tps: rate("eval_count", "eval_duration"),
    })
}

// ---------------------------------------------------------------- the fill's request

/// Why a request didn't come back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// Calibration was told to stop (a real request came): the connection
    /// was closed, so the engine stops working on it.
    Stopped,
    /// The engine closed the connection or answered nothing (it crashed).
    Failed(String),
}

/// One `POST` to an engine on this computer that can be stopped: the
/// connection is closed as soon as `stop` is set (llama.cpp cancels the
/// task, Maya catches the disconnect). Only `http://127.0.0.1:PORT/…`.
pub fn post(
    url: &str,
    body: &str,
    key: Option<&str>,
    stop: &std::sync::atomic::AtomicBool,
    timeout: std::time::Duration,
) -> Result<(u16, String), Sent> {
    use std::io::{Read, Write};
    use std::sync::atomic::Ordering;
    let rest = url
        .strip_prefix("http://127.0.0.1:")
        .or_else(|| url.strip_prefix("http://localhost:"))
        .ok_or_else(|| Sent::Failed("Only this computer's engines are asked.".into()))?;
    let (port, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let port: u16 = port
        .parse()
        .map_err(|_| Sent::Failed("No port in the engine's address.".into()))?;
    let path = if path.is_empty() { "/" } else { path };
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port))
        .map_err(|e| Sent::Failed(format!("The engine didn't answer ({e}).")))?;
    let mut head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nUser-Agent: gimbal-ai\r\n",
        body.len()
    );
    if let Some(k) = key {
        head.push_str(&format!("Authorization: Bearer {k}\r\n"));
    }
    head.push_str("\r\n");
    s.set_write_timeout(Some(std::time::Duration::from_secs(30)))
        .ok();
    s.write_all(head.as_bytes())
        .and_then(|()| s.write_all(body.as_bytes()))
        .map_err(|e| Sent::Failed(format!("The engine closed the connection ({e}).")))?;
    s.set_read_timeout(Some(std::time::Duration::from_millis(200)))
        .ok();
    let start = std::time::Instant::now();
    let mut got = Vec::new();
    let mut buf = [0u8; 65_536];
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = s.shutdown(std::net::Shutdown::Both);
            return Err(Sent::Stopped);
        }
        if start.elapsed() > timeout {
            let _ = s.shutdown(std::net::Shutdown::Both);
            return Err(Sent::Failed("The engine took too long to answer.".into()));
        }
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => {
                return Err(Sent::Failed(format!(
                    "The engine closed the connection ({e})."
                )));
            }
        }
    }
    let split = got
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| {
            Sent::Failed("The engine closed the connection without an answer.".into())
        })?;
    let head = String::from_utf8_lossy(&got[..split]).to_lowercase();
    let body = &got[split + 4..];
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| Sent::Failed("The engine's answer made no sense.".into()))?;
    let body = if head.contains("transfer-encoding: chunked") {
        dechunk(body)
    } else {
        body.to_vec()
    };
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

fn dechunk(mut s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = s.windows(2).position(|w| w == b"\r\n") {
        let size = String::from_utf8_lossy(&s[..eol]);
        let Ok(n) = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16) else {
            break;
        };
        let rest = &s[eol + 2..];
        if n == 0 {
            break;
        }
        let take = n.min(rest.len());
        out.extend_from_slice(&rest[..take]);
        if take < n {
            break;
        }
        s = &rest[n..];
        if s.starts_with(b"\r\n") {
            s = &s[2..];
        }
    }
    out
}

// ---------------------------------------------------------------- times

/// Quick's time before it starts: the model's last load × the steps it will
/// likely take (the candidates, plus a halfway step or two).
pub fn quick_seconds(load_s: f64, trained: Option<u64>, estimated: bool, probe: bool) -> f64 {
    if estimated {
        // Maya: one load and its own numbers.
        return load_s.max(10.0) + 15.0;
    }
    // llama.cpp's probe starts near the answer: about four loads (Dec 13:
    // four for a 1M model, one for a 32K one).
    let steps = if probe {
        4.0
    } else {
        (candidates(trained).len() + 2).min(MAX_LOADS) as f64
    };
    // Each step also unloads and reads the cards: a few seconds more.
    steps * (load_s.max(2.0) + 3.0)
}

/// Thorough's time before it starts: a load, then a quarter, half and
/// nearly all of the context read at `prefill_tps`, which falls as the
/// context grows (a factor of 1.5 for that), and 128 tokens written each
/// time.
pub fn thorough_seconds(load_s: f64, context: u64, prefill_tps: f64, generate_tps: f64) -> f64 {
    let read = (context as f64) * (0.25 + 0.5 + 1.0);
    load_s.max(2.0) * 2.0
        + read / prefill_tps.max(1.0) * 1.5
        + 3.0 * GENERATE as f64 / generate_tps.max(1.0)
}

/// Thorough's lengths for a size: a quarter, a half, and the whole less
/// room for the answer.
pub fn lengths(context: u64) -> [u64; 3] {
    [
        context / 4,
        context / 2,
        context.saturating_sub(ANSWER_ROOM),
    ]
}

/// "About 5 minutes", "About an hour".
pub fn minutes_words(seconds: f64) -> String {
    let m = (seconds / 60.0).ceil().max(1.0) as u64;
    if m >= 90 {
        format!("about {} hours", (m as f64 / 60.0).round())
    } else if m >= 55 {
        "about an hour".into()
    } else if m == 1 {
        "about a minute".into()
    } else {
        format!("about {m} minutes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(context: u64, outcome: Outcome) -> Try {
        Try {
            context,
            outcome,
            seconds: 1.0,
            cards: Vec::new(),
            ram_used_mib: 0,
            engine: Vec::new(),
            screens_free_mib: None,
            note: None,
        }
    }

    /// Runs the planner against a pretend engine: on the cards up to
    /// `cards`, at all up to `all`.
    fn walk(trained: Option<u64>, guess: Option<u64>, cards: u64, all: u64) -> Vec<Try> {
        let mut tries = Vec::new();
        while let Some(c) = next_size(trained, guess, &tries, true) {
            assert!(!tries.iter().any(|x: &Try| x.context == c), "{c} twice");
            let o = if c <= cards {
                Outcome::OnCards
            } else if c <= all {
                Outcome::PartInRam
            } else {
                Outcome::TooBig
            };
            tries.push(t(c, o));
        }
        tries
    }

    #[test]
    fn doubling_then_one_halfway_step_for_each_answer() {
        let tries = walk(Some(1_048_576), None, 100_000, 400_000);
        let sizes: Vec<u64> = tries.iter().map(|t| t.context).collect();
        assert_eq!(
            &sizes[..7],
            &[8192, 16_384, 32_768, 65_536, 131_072, 262_144, 524_288]
        );
        // Halfway between 64K (on the cards) and 128K (part in RAM), and
        // between 256K (loaded) and 512K (didn't).
        assert_eq!(&sizes[7..], &[98_304, 393_216]);
        let mut c = Calibration::new(
            &Model::stub("k"),
            "m",
            EngineId::LlamaCpp,
            Mode::Quick,
            Against::default(),
        );
        c.tries = tries;
        c.settle(3584);
        assert_eq!(c.on_cards.unwrap().context, 98_304);
        assert_eq!(c.at_all.unwrap().context, 393_216);
    }

    #[test]
    fn everything_fits_up_to_the_trained_maximum() {
        let tries = walk(Some(32_768), None, u64::MAX, u64::MAX);
        let sizes: Vec<u64> = tries.iter().map(|t| t.context).collect();
        assert_eq!(sizes, [8192, 16_384, 32_768]);
        // A trained maximum that isn't a preset is tried itself.
        let tries = walk(Some(1_010_000), None, u64::MAX, u64::MAX);
        assert_eq!(tries.last().unwrap().context, 1_010_000);
        assert_eq!(tries.len(), 8);
    }

    #[test]
    fn llama_cpps_guess_first_then_up_and_halfway() {
        // --fit said 475,392 fits on the cards (Dec 13, the 7B 1M model).
        let tries = walk(Some(1_010_000), Some(475_392), 480_000, 1_010_000);
        let sizes: Vec<u64> = tries.iter().map(|t| t.context).collect();
        assert_eq!(sizes[0], 475_136, "rounded down to 1,024");
        assert_eq!(&sizes[1..3], &[524_288, 1_010_000]);
        assert_eq!(sizes[3], 499_712, "halfway between 475K and 512K");
        assert_eq!(sizes.len(), 4);
        // The guess was too hopeful: down to the presets below it.
        let tries = walk(Some(1_010_000), Some(475_392), 300_000, 1_010_000);
        let sizes: Vec<u64> = tries.iter().map(|t| t.context).collect();
        assert_eq!(&sizes[..2], &[475_136, 262_144]);
    }

    /// Dec 13, live: llama.cpp rounds the context up (1,010,000 →
    /// 1,010,176) and its probe chose 469,760; the halfway step is still
    /// taken, and a rounded size that didn't load isn't tried again.
    #[test]
    fn the_live_run_takes_its_halfway_step() {
        let mut tries = vec![
            t(469_760, Outcome::OnCards),
            t(524_288, Outcome::PartInRam),
            t(1_010_176, Outcome::PartInRam),
        ];
        assert_eq!(
            next_size(Some(1_010_000), Some(469_760), &tries, true),
            Some(496_640)
        );
        tries.push(t(496_640, Outcome::PartInRam));
        assert_eq!(
            next_size(Some(1_010_000), Some(469_760), &tries, true),
            None
        );
        let big = vec![
            t(469_760, Outcome::OnCards),
            t(524_288, Outcome::PartInRam),
            t(1_010_176, Outcome::TooBig),
        ];
        let next = next_size(Some(1_010_000), Some(469_760), &big, true).unwrap();
        assert!(next != 1_010_000, "not the same size again");
    }

    #[test]
    fn nothing_fits_goes_down_and_stops() {
        let tries = walk(Some(131_072), None, 0, 0);
        assert_eq!(tries.len(), 1, "8K didn't load: nothing smaller to try");
        let tries = walk(Some(131_072), Some(65_536), 0, 0);
        let sizes: Vec<u64> = tries.iter().map(|t| t.context).collect();
        assert_eq!(sizes, [65_536, 32_768, 16_384, 8192]);
    }

    #[test]
    fn never_more_than_twelve_loads() {
        let mut tries = Vec::new();
        // An engine whose answers make no sense still stops.
        let mut flip = false;
        while let Some(c) = next_size(Some(1_048_576), None, &tries, true) {
            flip = !flip;
            tries.push(t(
                c,
                if flip {
                    Outcome::OnCards
                } else {
                    Outcome::TooBig
                },
            ));
        }
        assert!(tries.len() <= MAX_LOADS);
        let mut many: Vec<Try> = (0..12)
            .map(|i| t(1024 * (i + 1), Outcome::OnCards))
            .collect();
        assert_eq!(next_size(Some(1_048_576), None, &many, true), None);
        many.pop();
        assert!(next_size(Some(1_048_576), None, &many, true).is_some());
    }

    #[test]
    fn without_placement_only_at_all_is_sought() {
        let mut tries = Vec::new();
        while let Some(c) = next_size(Some(262_144), None, &tries, false) {
            tries.push(t(
                c,
                if c <= 100_000 {
                    Outcome::Fits
                } else {
                    Outcome::TooBig
                },
            ));
        }
        let sizes: Vec<u64> = tries.iter().map(|t| t.context).collect();
        assert_eq!(sizes, [8192, 16_384, 32_768, 65_536, 131_072, 98_304]);
        let mut c = Calibration::new(
            &Model::stub("k"),
            "m",
            EngineId::LmStudio,
            Mode::Quick,
            Against::default(),
        );
        c.tries = tries;
        c.settle(3584);
        assert!(c.on_cards.is_none());
        assert_eq!(c.at_all.unwrap().context, 98_304);
    }

    /// The 7B 1M model's lines on Dec 13 (llama-cpp-rocm 1.0.0, b12359, -lv 4).
    const LOG: &str = "\
0.00.807.210 I llama_prepare_model_devices: using device ROCm0 (AMD Radeon RX 7900 XT) (0000:03:00.0) - 20378 MiB free
0.00.807.211 I llama_prepare_model_devices: using device ROCm1 (AMD Radeon RX 7900 XT) (0000:11:00.0) - 20424 MiB free
0.01.027.803 I common_params_fit_impl: context size reduced from 1010000 to 475392 -> need 33418 MiB less memory in total
0.01.743.843 I load_tensors: offloaded 14/29 layers to GPU
0.01.743.848 I load_tensors:   CPU_Mapped model buffer size =  2288.28 MiB
0.01.743.849 I load_tensors:        ROCm0 model buffer size =   642.45 MiB
0.01.743.849 I load_tensors:        ROCm1 model buffer size =  1529.72 MiB
0.02.353.072 I llama_context: n_ctx                 = 1010176
0.02.353.072 I llama_context: n_ctx_seq             = 1010176
0.08.960.439 I llama_kv_cache:        CPU KV buffer size = 29595.00 MiB
0.08.979.224 I llama_kv_cache:      ROCm0 KV buffer size =  9865.00 MiB
0.09.185.295 I llama_kv_cache:      ROCm1 KV buffer size = 15784.00 MiB
0.09.417.256 I sched_reserve:      ROCm0 compute buffer size =  3001.50 MiB
0.09.417.260 I sched_reserve:      ROCm1 compute buffer size =  1111.51 MiB
0.09.417.261 I sched_reserve:  ROCm_Host compute buffer size =  1014.52 MiB
";

    #[test]
    fn llama_cpps_lines_per_device() {
        let l = parse_llama_log(LOG);
        assert_eq!(l.reduced, Some((1_010_000, 475_392)));
        assert_eq!(l.offloaded, Some((14, 29)));
        assert_eq!(l.n_ctx, Some(1_010_176));
        assert_eq!(llama_outcome(&l), Outcome::PartInRam);
        let r0 = l.devices.iter().find(|d| d.device == "ROCm0").unwrap();
        assert_eq!((r0.model_mib, r0.kv_mib, r0.compute_mib), (642, 9865, 3002));
        assert_eq!(r0.pci.as_deref(), Some("0000:03:00.0"));
        let cpu = l.devices.iter().find(|d| d.device == "CPU").unwrap();
        assert_eq!(cpu.kv_mib, 29_595);
        let all = parse_llama_log(&LOG.replace("14/29", "29/29"));
        assert_eq!(llama_outcome(&all), Outcome::OnCards);
    }

    #[test]
    fn the_log_and_the_cards_disagreeing_is_said() {
        let engine = vec![DeviceUse {
            device: "ROCm0".into(),
            pci: None,
            model_mib: 1000,
            kv_mib: 1000,
            compute_mib: 0,
        }];
        let cards = |u| {
            vec![CardUse {
                pci: "0000:03:00.0".into(),
                used_mib: u,
                free_mib: 0,
                display: true,
            }]
        };
        assert_eq!(mismatch(&engine, &cards(2100)), None);
        let n = mismatch(&engine, &cards(2600)).unwrap();
        assert!(n.contains("differ by 23%"), "{n}");
    }

    #[test]
    fn ollama_on_the_cards_or_part_in_ram() {
        assert_eq!(ollama_outcome(6_000, 6_000), Outcome::OnCards);
        assert_eq!(ollama_outcome(6_000, 4_000), Outcome::PartInRam);
        assert_eq!(ollama_outcome(6_000, 0), Outcome::PartInRam);
    }

    /// Maya's recorded `/api/context` for the Qwen4 1M config: 2 GB of cache
    /// at 128K (16 KiB a token), 30 GB of VRAM free beyond the reserve.
    #[test]
    fn mayas_estimate_from_its_own_numbers() {
        let c: MayaContext = serde_json::from_str(
            r#"{"context": 131072, "min": 4096, "max": 1048576, "trained": 1048576, "tested": 262144,
                "kv_gb": 2.0, "kv_ctx": 131072, "kv_ram_gb": null, "vram_gb": 36.0}"#,
        )
        .unwrap();
        let (n, notes) = maya_estimate(&c, 30 * 1024, 0, 100 * 1024).unwrap();
        assert_eq!(n, 262_144, "capped by tested");
        assert!(notes[0].contains("tested"));
        let mut untested = c.clone();
        untested.tested = None;
        let (n, _) = maya_estimate(&untested, 30 * 1024, 0, 100 * 1024).unwrap();
        assert_eq!(n, 1_048_576, "capped by trained");
        let (n, _) = maya_estimate(&untested, 4 * 1024, 0, 100 * 1024).unwrap();
        // 131072 + 4 GiB / 16 KiB = 131072 + 262144.
        assert_eq!(n, 393_216);
        // A streamed cache: RAM limits it (1 GB at 128K = 8 KiB a token).
        let mut streamed = untested.clone();
        streamed.kv_ram_gb = Some(1.0);
        let (n, _) = maya_estimate(&streamed, 30 * 1024, 0, 2048 + 1024).unwrap();
        assert_eq!(n, 131_072 + 131_072);
        // No cost said: no estimate.
        let mut none = c.clone();
        none.kv_gb = None;
        assert!(maya_estimate(&none, 1, 0, 1).is_none());
    }

    #[test]
    fn the_filler_states_the_number_once_and_asks_for_it() {
        let p = prompt(7, 5000);
        let n = secret(7);
        assert_eq!(p.matches(&n.to_string()).count(), 1);
        assert!(p.find(&n.to_string()).unwrap() < 400, "near the start");
        assert!(p.ends_with(QUESTION));
        assert!((4800..5300).contains(&p.len()), "{}", p.len());
        assert_ne!(prompt(8, 5000), p, "another seed, other sentences");
        assert!(found(&format!("The code is {n}."), n));
        assert!(!found("I don't know.", n));
        assert!(!found(&format!("{}1", n), n));
    }

    #[test]
    fn answers_and_speeds() {
        let a = parse_chat_answer(
            r#"{"choices":[{"message":{"content":"48213"}}],"usage":{"prompt_tokens":8000,"completion_tokens":128},
                "timings":{"prompt_n":7990,"prompt_per_second":2500.5,"predicted_n":128,"predicted_per_second":61.2}}"#,
            9.0,
        )
        .unwrap();
        assert_eq!(a.prompt_tokens, 7990);
        assert_eq!(a.prefill_tps, Some(2500.5));
        assert_eq!(a.generate_tps, Some(61.2));
        let o = parse_ollama_answer(
            r#"{"response":"12345","prompt_eval_count":4000,"prompt_eval_duration":2000000000,"eval_count":128,"eval_duration":4000000000}"#,
        )
        .unwrap();
        assert_eq!(o.prefill_tps, Some(2000.0));
        assert_eq!(o.generate_tps, Some(32.0));
        assert_eq!(o.text, "12345");
    }

    #[test]
    fn the_file_and_old_results() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai4b-cal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("calibration.json");
        let against = Against {
            engine_version: Some("1.0.0".into()),
            cards: vec![("0000:03:00.0".into(), 20_464)],
            ram_total_mib: 126_189,
            reserve_mib: 3584,
            model_bytes: 4_683_074_144,
            model_mtime: 1_797_160_000,
        };
        let mut m = Model::stub("path:/m.gguf");
        m.key = "path:/m.gguf".into();
        let c = Calibration::new(&m, "m-q4", EngineId::LlamaCpp, Mode::Quick, against.clone());
        let mut s = Store::load(&path);
        s.put(c.clone());
        s.save(&path).unwrap();
        let back = Store::load(&path);
        assert_eq!(back.get("path:/m.gguf", EngineId::LlamaCpp), Some(&c));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("\"schema\": 1")
        );
        assert_eq!(old(&c, &against, "llama.cpp"), None);
        let mut now = against.clone();
        now.engine_version = Some("1.1.1".into());
        assert_eq!(
            old(&c, &now, "llama.cpp").unwrap(),
            "Measured before llama.cpp was updated; run it again."
        );
        let mut now = against.clone();
        now.cards.push(("0000:11:00.0".into(), 20_464));
        assert!(
            old(&c, &now, "llama.cpp")
                .unwrap()
                .contains("graphics cards")
        );
        let mut now = against.clone();
        now.ram_total_mib = 64_000;
        assert!(old(&c, &now, "llama.cpp").unwrap().contains("RAM"));
        let mut now = against.clone();
        now.reserve_mib = 4096;
        assert!(old(&c, &now, "llama.cpp").unwrap().contains("screens"));
        let mut now = against.clone();
        now.model_mtime += 1;
        assert!(old(&c, &now, "llama.cpp").unwrap().contains("model's file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn times_in_words() {
        assert_eq!(minutes_words(30.0), "about a minute");
        assert_eq!(minutes_words(400.0), "about 7 minutes");
        assert_eq!(minutes_words(3500.0), "about an hour");
        assert_eq!(minutes_words(4.0 * 3600.0), "about 4 hours");
        assert!(quick_seconds(1.5, Some(32_768), false, false) < 60.0);
        assert!(quick_seconds(4.0, Some(1_010_000), false, true) < 60.0);
        assert!(thorough_seconds(10.0, 1_048_576, 600.0, 30.0) > 3600.0);
        assert_eq!(lengths(32_768), [8192, 16_384, 31_744]);
    }
}
