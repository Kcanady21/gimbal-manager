// SPDX-License-Identifier: GPL-3.0-or-later
//! The engines out of the box (AI-D6, AI3): one adapter each, behind one
//! trait. In this brief an adapter finds its engine, says whether it runs,
//! lists its models and which is loaded, unloads one (before Remove) and
//! removes one. Starting engines, loading models and context sizes are the
//! director's (AI4).
//!
//! An engine that isn't installed costs nothing: its adapter asks no port
//! and runs no command beyond looking for its program.

use std::path::PathBuf;
use std::time::Duration;

use crate::model::{EngineId, Format, Model};
use crate::remove::Plan;
use crate::sys::Sys;

pub mod llama_cpp;
pub mod lm_studio;
pub mod maya;
pub mod ollama;
pub mod strata;
pub mod vllm;

/// How long a command that only reports may take.
pub const QUICK: Duration = Duration::from_secs(5);
/// How long a request to an engine's own address may take (connect: 1 s).
pub const ASK: Duration = Duration::from_secs(3);

/// What the Engines group shows for one engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineState {
    pub id: EngineId,
    pub installed: bool,
    pub version: Option<String>,
    /// The program or app it was found as.
    pub place: Option<PathBuf>,
    pub running: bool,
    /// The address it answers on, when it has one Gimbal knows.
    pub address: Option<String>,
    /// How many models it has (set after the scan).
    pub models: usize,
    /// What the adapter read while finding it, for its own later use
    /// (Maya's `gimbal-maya models` answer).
    pub raw: Option<String>,
}

impl EngineState {
    pub fn missing(id: EngineId) -> Self {
        EngineState {
            id,
            installed: false,
            version: None,
            place: None,
            running: false,
            address: None,
            models: 0,
            raw: None,
        }
    }
}

/// A model an engine has registered, and the paths it owns: files a
/// folder scan finds inside them are this model, not rows of their own.
#[derive(Debug, Clone, PartialEq)]
pub struct Registered {
    pub model: Model,
    pub claims: Vec<PathBuf>,
}

/// What removing went.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Removed {
    /// What went, with its size.
    pub gone: Vec<(PathBuf, u64)>,
    pub freed: u64,
}

pub trait Adapter: Send + Sync {
    fn id(&self) -> EngineId;
    /// Whether it's installed, its version, where, and whether it answers.
    fn find(&self, sys: &Sys) -> EngineState;
    /// Folders to scan as this engine's store (its models are plain files).
    fn stores(&self, _sys: &Sys, _state: &EngineState) -> Vec<PathBuf> {
        Vec::new()
    }
    /// The models it has registered (Ollama's, Maya's, Strata's).
    fn models(&self, _sys: &Sys, _state: &EngineState) -> Vec<Registered> {
        Vec::new()
    }
    /// Plain files it has loaded now (LM Studio).
    fn loaded_files(&self, _sys: &Sys, _state: &EngineState) -> Vec<PathBuf> {
        Vec::new()
    }
    /// A file it can open as it is (llama.cpp: any GGUF; vLLM: a
    /// safetensors folder).
    fn opens(&self, _format: Format) -> bool {
        false
    }
    /// Unloads `model` (before Remove). Ok when it isn't loaded.
    fn unload(&self, _sys: &Sys, _state: &EngineState, _model: &Model) -> Result<(), String> {
        Ok(())
    }
    /// The engine's own removal plan, or None to remove plain files.
    fn plan(
        &self,
        _sys: &Sys,
        _state: &EngineState,
        _model: &Model,
    ) -> Option<Result<Plan, String>> {
        None
    }
    /// The engine's own removal (with its registration), for a plan from
    /// `plan`.
    fn remove(
        &self,
        _sys: &Sys,
        _state: &EngineState,
        _model: &Model,
        _plan: &Plan,
    ) -> Result<Removed, String> {
        Err("This engine has no removal of its own.".into())
    }
}

/// Every built-in adapter, in the Engines group's order.
pub fn all() -> Vec<Box<dyn Adapter>> {
    vec![
        Box::new(maya::Maya),
        Box::new(strata::Strata),
        Box::new(ollama::Ollama),
        Box::new(llama_cpp::LlamaCpp),
        Box::new(lm_studio::LmStudio),
        Box::new(vllm::Vllm),
    ]
}

pub fn adapter(id: EngineId) -> Box<dyn Adapter> {
    all()
        .into_iter()
        .find(|a| a.id() == id)
        .expect("every engine has an adapter")
}

/// The first thing that looks like a version in `text` ("ollama version is
/// 0.40.17" → "0.40.17", "version: 6123 (abc)" → "6123").
pub fn version_in(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
        .map(|w| w.trim_start_matches('v'))
        .find(|w| {
            !w.is_empty()
                && w.chars().next().is_some_and(|c| c.is_ascii_digit())
                && w.chars()
                    .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
        })
        .map(|w| w.trim_end_matches('.').to_string())
}

/// `program ARGS` → the version it prints, or None.
pub fn program_version(sys: &Sys, program: &std::path::Path, args: &[&str]) -> Option<String> {
    let o = sys.run.run(program, args, QUICK)?;
    version_in(&o.stdout).or_else(|| version_in(&o.stderr))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_found_in_what_programs_print() {
        assert_eq!(
            version_in("ollama version is 0.40.17").as_deref(),
            Some("0.40.17")
        );
        assert_eq!(
            version_in("version: 6123 (abc1234)").as_deref(),
            Some("6123")
        );
        assert_eq!(
            version_in("lms - LM Studio CLI v0.4.28").as_deref(),
            Some("0.4.28")
        );
        assert_eq!(version_in("0.34.0\n").as_deref(), Some("0.34.0"));
        assert_eq!(version_in("no numbers"), None);
    }
}
