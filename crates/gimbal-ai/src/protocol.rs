// SPDX-License-Identifier: GPL-3.0-or-later
//! The control socket's protocol (AI4 T6, AI-D11), version 1, written up in
//! `docs/director.md`. Line-delimited JSON on
//! `$XDG_RUNTIME_DIR/gimbal-ai/control.sock`:
//!
//! - a request: `{"v": 1, "id": N, "method": "...", "params": {...}}`;
//! - its answer: `{"id": N, "ok": true, "result": ...}` or
//!   `{"id": N, "ok": false, "error": "plain words", "code": "..."}`;
//! - after `events`, the connection receives `{"event": ..., ...}` lines
//!   until it closes.
//!
//! These types are plain data, shared by the director, its `gimbal-ai`
//! command and Gimbal Manager.

use serde::{Deserialize, Serialize};

use crate::memory::Card;
use crate::settings::ModelSettings;

/// The protocol versions this director speaks.
pub const VERSIONS: &[u32] = &[1];
/// The chat endpoint's address (AI-D3).
pub const ADDRESS: &str = "http://127.0.0.1:13300/v1";
pub const PORT: u16 = 13300;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub v: u32,
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What kind of failure: `memory` (the check says it doesn't fit; the
    /// answer's `result` has the numbers), `unknown`, `offline`, `busy`,
    /// `engine`, `strata`, `version`, `bad`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub versions: Vec<u32>,
    pub program: String,
    pub version: String,
    pub address: String,
}

/// One loaded model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedModel {
    pub name: String,
    /// The engine's short id (`llama-cpp`, `maya`, …).
    pub engine: String,
    pub context: u64,
    /// Seconds since the epoch.
    pub since: u64,
    /// What it used when it loaded (MiB), when measured.
    #[serde(default)]
    pub uses_mib: Option<u64>,
    /// Loaded outside Gimbal (Maya from its launcher, Ollama's own loads).
    #[serde(default)]
    pub outside: bool,
    /// Answers in progress through the director.
    #[serde(default)]
    pub answering: usize,
    #[serde(default)]
    pub beside_others: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub model: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Swap {
    #[serde(default)]
    pub from: Option<String>,
    pub to: String,
    pub seconds: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineLine {
    pub engine: String,
    pub name: String,
    pub installed: bool,
    pub running: bool,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    pub ram_free_mib: u64,
    #[serde(default)]
    pub cards: Vec<Card>,
    pub reserve_mib: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub address: String,
    pub loaded: Vec<LoadedModel>,
    /// The model loading now, and its engine's progress when it says.
    #[serde(default)]
    pub loading: Option<String>,
    /// What a load is doing now (AI8e F3), also sent as `loading` events'
    /// `step` and `other`.
    #[serde(default)]
    pub load_step: Option<LoadStep>,
    #[serde(default)]
    pub queue: Vec<Waiting>,
    #[serde(default)]
    pub last_swap: Option<Swap>,
    #[serde(default)]
    pub engines: Vec<EngineLine>,
    pub memory: Memory,
    pub settings: crate::settings::Settings,
    /// The calibration in progress, paused or running (AI4b).
    #[serde(default)]
    pub calibration: Option<CalibProgress>,
    /// Models waiting to be calibrated, in order.
    #[serde(default)]
    pub calibration_waiting: Vec<String>,
    /// AI5: the tailnet door.
    #[serde(default)]
    pub tailnet: TailnetStatus,
    /// AI9: the two Speech switches.
    #[serde(default)]
    pub speech: SpeechStatus,
}

/// AI9: one Speech switch as the director sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechLine {
    pub on: bool,
    /// On, with its program and model in place.
    pub ready: bool,
    /// The model's stable name.
    #[serde(default)]
    pub model: Option<String>,
    /// Speech to text: whisper-server runs now.
    #[serde(default)]
    pub running: bool,
    /// Where it runs: a card's PCI address, or "processor".
    #[serde(default)]
    pub device: Option<String>,
    /// Reading aloud: the voice.
    #[serde(default)]
    pub voice: Option<String>,
    /// Why it isn't ready, in words.
    #[serde(default)]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechStatus {
    #[serde(default)]
    pub to_text: SpeechLine,
    #[serde(default)]
    pub aloud: SpeechLine,
}

/// A load's step (AI8e F3): `queued` (waiting for `other`, the model in
/// use, to finish its answer), `memory` (the memory check), `unloading`
/// (`other` goes first), `starting` (the engine starts the model).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadStep {
    pub model: String,
    pub step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
}

/// A calibration in progress (AI4b): the `calibrating` event's fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibProgress {
    pub name: String,
    /// What was asked: `quick` or `thorough`.
    pub mode: String,
    /// What runs now: `quick` (a Thorough with no Quick result runs Quick
    /// first) or `thorough`.
    pub phase: String,
    pub step: usize,
    pub of: usize,
    /// The size this step tries or fills.
    pub size: u64,
    pub paused: bool,
    /// "a request came in", "waiting for a quiet minute", "waiting for
    /// mains power".
    #[serde(default)]
    pub why: Option<String>,
    /// The largest on the cards and at all so far.
    #[serde(default)]
    pub on_cards: Option<u64>,
    #[serde(default)]
    pub at_all: Option<u64>,
    /// About how many seconds are left, once a step has been measured.
    #[serde(default)]
    pub left_s: Option<f64>,
}

/// `calibration {name}`: the stored result and what Gimbal Manager's dialog
/// needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibInfo {
    pub name: String,
    #[serde(default)]
    pub result: Option<crate::calibration::Calibration>,
    /// Why the result is old ("Measured before llama.cpp was updated; run
    /// it again."), when it is.
    #[serde(default)]
    pub old: Option<String>,
    /// Why this model's engine isn't calibrated ("vLLM sizes its own
    /// memory").
    #[serde(default)]
    pub not_offered: Option<String>,
    /// Estimated from the engine's own numbers (Maya).
    #[serde(default)]
    pub estimated: bool,
    /// About how long each takes, in seconds.
    pub quick_s: f64,
    pub thorough_s: f64,
    #[serde(default)]
    pub running: Option<CalibProgress>,
    /// Waiting for another model's calibration.
    #[serde(default)]
    pub waiting: bool,
    /// A laptop on its battery: calibration waits for mains power.
    #[serde(default)]
    pub on_battery: bool,
}

/// One row of `models`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// The stable name.
    pub name: String,
    /// The model's `key` (AI2).
    pub key: String,
    pub title: String,
    pub engine: Option<String>,
    /// The context it loads at.
    pub context: u64,
    /// Its trained maximum, when known.
    #[serde(default)]
    pub trained_context: Option<u64>,
    /// The largest context the estimate says fits now.
    #[serde(default)]
    pub fits_context: Option<u64>,
    /// MiB at `context`, by the estimate.
    #[serde(default)]
    pub need_mib: Option<u64>,
    /// Why the context can't be set from Gimbal ("Context set in Ollama").
    #[serde(default)]
    pub context_fixed: Option<String>,
    pub loaded: bool,
    pub offline: bool,
    pub default: bool,
    pub settings: ModelSettings,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Why calibration isn't offered for it (AI4b decision 5): "Strata
    /// manages its own memory", "vLLM sizes its own memory".
    #[serde(default)]
    pub calibration_off: Option<String>,
    /// AI5: has a picture reader (a projector) beside it.
    #[serde(default)]
    pub projector: bool,
    /// AI9: chat, speech-to-text or read-aloud.
    #[serde(default = "chat_kind")]
    pub kind: crate::model::Kind,
}

fn chat_kind() -> crate::model::Kind {
    crate::model::Kind::Chat
}

fn tailnet_found_tools_default() -> bool {
    true
}

/// AI5's `tailnet.get` and `tailnet.set`: the tailnet door's state. `key` is
/// whether a key is set, never the key itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailnetStatus {
    pub on: bool,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub key: bool,
    #[serde(default)]
    pub problem: Option<String>,
    /// Share tools found on this computer or added by hand with the other
    /// devices too.
    #[serde(default = "tailnet_found_tools_default")]
    pub found_tools: bool,
}

impl Default for TailnetStatus {
    fn default() -> Self {
        TailnetStatus {
            on: false,
            address: None,
            key: false,
            problem: None,
            found_tools: true,
        }
    }
}

/// The `memory` failure's numbers (a load through `load` that doesn't
/// look like it fits).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryCheck {
    pub need_mib: Option<u64>,
    pub usable_mib: u64,
    pub sentence: String,
}
