// SPDX-License-Identifier: GPL-3.0-or-later
//! The engines out of the box (AI-D6, AI3): one adapter each, behind one
//! trait. An adapter finds its engine, says whether it runs, lists its
//! models and which is loaded, unloads one (before Remove) and removes one
//! (AI2 + AI3). For the director (AI4) it also loads a model at a context
//! size, unloads what it loaded, says what the engine has loaded now (read
//! from the engine, not remembered), whether it's idle, and how much memory
//! a model needs when the engine knows. Every default says "this engine
//! can't".
//!
//! An engine that isn't installed costs nothing: its adapter asks no port
//! and runs no command beyond looking for its program.

use std::path::{Path, PathBuf};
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

/// Where and how the director has an engine load a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The model's stable name: llama.cpp's alias, vLLM's served name, LM
    /// Studio's identifier.
    pub name: String,
    /// A free port from 13310–13399, for engines the director starts.
    pub port: u16,
    /// The transient unit's name (`gimbal-ai-llama-cpp-<name>`).
    pub unit: String,
    /// `gimbal-ai.service` when the director runs as it: the engine's unit
    /// is bound to it, so stopping the director stops it.
    pub bind_to: Option<String>,
    /// AI-D15: run it in `background.slice`.
    pub slow: bool,
    /// llama.cpp's `--fit-target`: MiB kept free per device, in its device
    /// order (the reserve on the display card, 1024 elsewhere).
    pub fit_target: String,
    /// The longest a load may take (20 minutes), and how often to look.
    pub timeout: Duration,
    pub poll: Duration,
}

/// A model an engine has loaded for the director.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    /// The engine's address (`http://127.0.0.1:13311`), requests go to
    /// `{address}/v1/...`.
    pub address: String,
    /// The engine's own name to put in requests.
    pub engine_name: String,
    /// The engine's own unit, when the director started it.
    pub unit: Option<String>,
    /// A bearer key the engine wants (Maya's config `api_key`), never
    /// logged.
    pub key: Option<String>,
}

/// What an engine has loaded now, as it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    /// The engine's own name for it (Ollama's `name:tag`, Maya's config,
    /// LM Studio's identifier) or the director's unit for engines it starts.
    pub name: String,
    pub address: String,
    pub unit: Option<String>,
}

/// The journal's last lines for a unit (never a request's text: engines
/// the director starts don't log requests at this level).
pub fn journal_tail(sys: &Sys, unit: &str) -> String {
    let Some(j) = sys.run.find("journalctl") else {
        return String::new();
    };
    sys.run
        .run(
            &j,
            &["--user", "-u", unit, "-n", "20", "--no-pager", "-o", "cat"],
            QUICK,
        )
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default()
}

/// `systemctl --user ARGS`.
pub fn systemctl(sys: &Sys, args: &[&str]) -> Option<crate::sys::Output> {
    let p = sys.run.find("systemctl")?;
    let mut all = vec!["--user"];
    all.extend_from_slice(args);
    sys.run.run(&p, &all, QUICK * 6)
}

/// Starts `program ARGS` as a transient user unit (`systemd-run --user`),
/// bound to the director's unit, in `background.slice` when asked.
pub fn start_unit(sys: &Sys, place: &Place, program: &Path, args: &[String]) -> Result<(), String> {
    let run = sys
        .run
        .find("systemd-run")
        .ok_or("systemd-run isn't installed.")?;
    let mut all: Vec<String> = vec![
        "--user".into(),
        "--collect".into(),
        "--quiet".into(),
        "--unit".into(),
        place.unit.clone(),
    ];
    if let Some(b) = &place.bind_to {
        all.extend([
            "-p".into(),
            format!("BindsTo={b}"),
            "-p".into(),
            format!("After={b}"),
        ]);
    }
    if place.slow {
        all.extend(["--slice".into(), "background.slice".into()]);
    }
    all.push(program.display().to_string());
    all.extend(args.iter().cloned());
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    let o = sys
        .run
        .run(&run, &refs, QUICK * 6)
        .ok_or("systemd-run couldn't run.")?;
    if o.ok {
        Ok(())
    } else {
        Err(format!("couldn't be started: {}", o.reason()))
    }
}

/// Waits for `ready` while the unit lives: Ok when ready, Err with the
/// journal's last lines when the unit ended, or when the time ran out.
pub fn wait_ready(
    sys: &Sys,
    place: &Place,
    engine: &str,
    ready: &dyn Fn() -> bool,
) -> Result<(), String> {
    let start = std::time::Instant::now();
    loop {
        if ready() {
            return Ok(());
        }
        let active = systemctl(sys, &["is-active", &place.unit])
            .map(|o| o.stdout.trim().to_string())
            .unwrap_or_default();
        if !matches!(active.as_str(), "active" | "activating" | "reloading") {
            let tail = journal_tail(sys, &place.unit);
            return Err(if tail.is_empty() {
                format!("{engine} stopped while loading.")
            } else {
                format!("{engine} stopped while loading. Its last lines:\n{tail}")
            });
        }
        if start.elapsed() > place.timeout {
            let _ = systemctl(sys, &["stop", &place.unit]);
            return Err(format!(
                "{engine} didn't finish loading in {} minutes, so it was stopped.",
                place.timeout.as_secs() / 60
            ));
        }
        std::thread::sleep(place.poll);
    }
}

/// The director's own engine units that run now (`gimbal-ai-<engine>-*`).
pub fn own_units(sys: &Sys, engine: EngineId) -> Vec<String> {
    let pattern = format!("gimbal-ai-{}-*", engine.id());
    systemctl(
        sys,
        &[
            "list-units",
            "--plain",
            "--no-legend",
            "--state=active,activating",
            &pattern,
        ],
    )
    .map(|o| {
        o.stdout
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .map(|u| u.trim_end_matches(".service").to_string())
            .collect()
    })
    .unwrap_or_default()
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

    // ---- The director's (AI4) ----

    /// Loads `model` at `context` tokens; waits until it answers.
    fn load(
        &self,
        _sys: &Sys,
        _state: &EngineState,
        _model: &Model,
        _context: u64,
        _place: &Place,
    ) -> Result<Loaded, String> {
        Err(format!("{} can't be loaded by Gimbal.", self.id().name()))
    }
    /// Unloads what `load` loaded (or what the engine has loaded of
    /// `model`, when it was loaded outside the director).
    fn unload_loaded(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        _loaded: &Loaded,
    ) -> Result<(), String> {
        let mut m = model.clone();
        m.loaded = true;
        self.unload(sys, state, &m)
    }
    /// What the engine has loaded now, read from the engine.
    fn loaded(&self, _sys: &Sys, _state: &EngineState) -> Vec<Live> {
        Vec::new()
    }
    /// No answer in progress (beyond the director's own count).
    fn idle(&self, _sys: &Sys, _state: &EngineState, _loaded: &Loaded) -> bool {
        true
    }
    /// What it needs at `context` (MiB), from the files, when the engine
    /// has no number of its own.
    fn estimate(&self, model: &Model, context: u64) -> Option<u64> {
        crate::memory::estimate(model, context)
    }
    /// The engine's own count of what a loaded model uses (MiB), kept for
    /// its next load.
    fn footprint(&self, _sys: &Sys, _state: &EngineState, _loaded: &Loaded) -> Option<u64> {
        None
    }
    /// Why its context size can't be set from Gimbal (None: it can).
    fn context_fixed(&self) -> Option<&'static str> {
        None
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
