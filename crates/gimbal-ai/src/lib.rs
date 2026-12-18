// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-ai`: Gimbal's local AI (gimbal-manager-prompts/SCOPE-AI.md). This
//! is the start of the director (AI-D11), the standalone program that will
//! give every local model on the computer one address. It has no GTK and no
//! glib, so it builds and runs on its own; Gimbal Manager is one of its
//! clients. As a library it finds models on every drive and in every
//! engine's store, knows the engines out of the box (AI-D6) and removes
//! models (AI-D9), AI2 + AI3. AI4 adds the running director (`director`,
//! behind the `director` feature: tokio and hyper), its control protocol
//! (`protocol`) and a blocking client (`client`) for Gimbal Manager and the
//! `gimbal-ai` command.
//!
//! Its own files: `~/.config/gimbal-ai/settings.json` (the models folders,
//! the drive used last, the folder per drive) and
//! `~/.local/state/gimbal-ai/catalog.json` (what the last scan found, so a
//! disconnected drive still shows its models), and the removal log
//! `~/.local/state/gimbal-ai/log`.

#![forbid(unsafe_code)]

pub mod assistant;
pub mod calibration;
pub mod catalog;
pub mod client;
#[cfg(feature = "director")]
pub mod director;
pub mod dirs;
pub mod drives;
pub mod engines;
pub mod finder;
pub mod gguf;
pub mod hf;
pub mod log;
pub mod memory;
pub mod model;
pub mod names;
pub mod protocol;
pub mod quant;
pub mod recommend;
pub mod remove;
pub mod rewrite;
pub mod scan;
pub mod secrets;
pub mod settings;
pub mod speech;
pub mod sys;
pub mod tailnet;
pub mod tools;

pub use dirs::Dirs;
pub use finder::{Found, Place, find};
pub use model::{EngineId, Format, Model};
pub use settings::Settings;
