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
    #[serde(default)]
    pub queue: Vec<Waiting>,
    #[serde(default)]
    pub last_swap: Option<Swap>,
    #[serde(default)]
    pub engines: Vec<EngineLine>,
    pub memory: Memory,
    pub settings: crate::settings::Settings,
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
}

/// The `memory` failure's numbers (a load through `load` that doesn't
/// look like it fits).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryCheck {
    pub need_mib: Option<u64>,
    pub usable_mib: u64,
    pub sentence: String,
}
