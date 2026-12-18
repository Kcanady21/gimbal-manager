// SPDX-License-Identifier: GPL-3.0-or-later
//! What Local AI lists: models and the engines that have them.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The engines out of the box (AI-D6), in the order the Engines group
/// shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EngineId {
    Maya,
    Strata,
    Ollama,
    LlamaCpp,
    LmStudio,
    Vllm,
}

impl EngineId {
    pub const ALL: [EngineId; 6] = [
        EngineId::Maya,
        EngineId::Strata,
        EngineId::Ollama,
        EngineId::LlamaCpp,
        EngineId::LmStudio,
        EngineId::Vllm,
    ];

    pub fn name(self) -> &'static str {
        match self {
            EngineId::Maya => "Project Maya",
            EngineId::Strata => "Strata",
            EngineId::Ollama => "Ollama",
            EngineId::LlamaCpp => "llama.cpp",
            EngineId::LmStudio => "LM Studio",
            EngineId::Vllm => "vLLM",
        }
    }

    /// A short id for widget names and the log.
    pub fn id(self) -> &'static str {
        match self {
            EngineId::Maya => "maya",
            EngineId::Strata => "strata",
            EngineId::Ollama => "ollama",
            EngineId::LlamaCpp => "llama-cpp",
            EngineId::LmStudio => "lm-studio",
            EngineId::Vllm => "vllm",
        }
    }
}

/// How a model is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    Gguf,
    Safetensors,
    /// One of Ollama's models (a manifest and its blobs).
    Ollama,
    /// One of Project Maya's installed models (a config and its files).
    Maya,
    /// One of Strata's models (a folder in its data folder).
    Strata,
    /// AI9: a whisper.cpp model (`ggml-*.bin`), for speech to text.
    Whisper,
    /// AI9: a sherpa-onnx Kokoro folder (`voices.bin`, `tokens.txt`, a
    /// `.onnx` model), for reading aloud.
    Kokoro,
    /// AI9: a sherpa-onnx Piper folder (`X.onnx`, `X.onnx.json`,
    /// `tokens.txt`), for reading aloud.
    Piper,
}

/// What a model is for (AI9): chat, or one of the two speech switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Chat,
    SpeechToText,
    ReadAloud,
}

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Kind::Chat => "chat",
            Kind::SpeechToText => "speech-to-text",
            Kind::ReadAloud => "read-aloud",
        }
    }
}

impl Format {
    /// For the opened row only (T7: never in a row's main line).
    pub fn words(self) -> &'static str {
        match self {
            Format::Gguf => "GGUF file",
            Format::Safetensors => "Safetensors folder",
            Format::Ollama => "Ollama model",
            Format::Maya => "Project Maya model",
            Format::Strata => "Strata model",
            Format::Whisper => "Whisper model",
            Format::Kokoro => "Kokoro voices",
            Format::Piper => "Piper voice",
        }
    }

    /// What a model of this format is for.
    pub fn kind(self) -> Kind {
        match self {
            Format::Whisper => Kind::SpeechToText,
            Format::Kokoro | Format::Piper => Kind::ReadAloud,
            _ => Kind::Chat,
        }
    }

    /// A speech model (AI9): no engine, no context, no calibration.
    pub fn speech(self) -> bool {
        self.kind() != Kind::Chat
    }
}

/// Why a model can't be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Problem {
    /// A split set with a part missing.
    PartMissing,
    /// The GGUF header can't be read.
    Unreadable,
    /// The engine says so (Maya: "its model files are not on this PC").
    Engine(String),
}

impl Problem {
    pub fn words(&self) -> String {
        match self {
            Problem::PartMissing => "A part is missing".into(),
            Problem::Unreadable => "Can't read this file".into(),
            Problem::Engine(why) => why.clone(),
        }
    }
}

/// The drive a model is on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DriveRef {
    /// The filesystem's UUID, when it has one.
    #[serde(default)]
    pub uuid: Option<String>,
    /// Where it's mounted.
    pub mount: PathBuf,
    /// The block device (`/dev/nvme0n1p2`).
    #[serde(default)]
    pub source: String,
    /// Its name as Settings → Drives says it (from Gimbal Manager).
    #[serde(default)]
    pub name: String,
}

/// One registration of a model with an engine: the engine's own name for
/// it (Ollama's `name:tag`, Maya's config name).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    pub engine: EngineId,
    pub name: String,
}

/// One row of Models.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    /// Stable across scans: the main file's real path, or the engine's
    /// name for it.
    pub key: String,
    pub name: String,
    pub format: Format,
    /// The folder its files are in (Show in Files).
    pub folder: PathBuf,
    /// The main file or folder.
    pub main: PathBuf,
    /// Every file and folder that is the model (parts, projectors).
    pub files: Vec<PathBuf>,
    pub size: u64,
    pub bits: Option<u8>,
    /// The quantization's own name (`Q4_K_M`), for the opened row.
    #[serde(default)]
    pub quant: Option<String>,
    /// The engine's set context size (Maya's config, Ollama's `num_ctx`).
    #[serde(default)]
    pub context: Option<u64>,
    /// The model's trained maximum (the GGUF's `<arch>.context_length`).
    #[serde(default)]
    pub trained_context: Option<u64>,
    /// Installed engines that can run it.
    pub engines: Vec<EngineId>,
    /// Engines it's registered with, by their own names.
    #[serde(default)]
    pub registered: Vec<Registration>,
    #[serde(default)]
    pub loaded: bool,
    #[serde(default)]
    pub problem: Option<Problem>,
    #[serde(default)]
    pub drive: Option<DriveRef>,
    /// The folder it was found under (a models folder or a store): removal
    /// never goes above it.
    pub found_in: PathBuf,
    /// A Hugging Face cache repo (`models--owner--repo`) it's in.
    #[serde(default)]
    pub hf_repo: Option<PathBuf>,
    /// On a drive that isn't connected (from the catalog).
    #[serde(default)]
    pub offline: bool,
    /// Other names clients may use for it, besides the engines' own (Maya's
    /// `model_name`).
    #[serde(default)]
    pub aliases: Vec<String>,
}

impl Model {
    /// "4-bit, 19 GB" (unknown bits say nothing).
    pub fn size_line(&self) -> String {
        match crate::quant::bits_words(self.bits) {
            Some(b) => format!("{b}, {}", crate::quant::size_words(self.size)),
            None => crate::quant::size_words(self.size),
        }
    }

    /// The context size in words: the set size, else "up to" the trained
    /// maximum.
    pub fn context_line(&self) -> Option<String> {
        if let Some(c) = self.context {
            return Some(format!("{} context", crate::quant::context_words(c)));
        }
        self.trained_context
            .map(|c| format!("up to {} context", crate::quant::context_words(c)))
    }

    /// The engines in words: "Project Maya", "Ollama and llama.cpp".
    pub fn engines_line(&self) -> Option<String> {
        let names: Vec<&str> = self.engines.iter().map(|e| e.name()).collect();
        match names.as_slice() {
            [] => None,
            [one] => Some((*one).to_string()),
            [rest @ .., last] => Some(format!("{} and {last}", rest.join(", "))),
        }
    }

    /// An empty model, for tests.
    pub fn stub(key: &str) -> Model {
        Model {
            key: key.to_string(),
            name: key.to_string(),
            format: Format::Gguf,
            folder: PathBuf::new(),
            main: PathBuf::new(),
            files: Vec::new(),
            size: 0,
            bits: None,
            quant: None,
            context: None,
            trained_context: None,
            engines: Vec::new(),
            registered: Vec::new(),
            loaded: false,
            problem: None,
            drive: None,
            found_in: PathBuf::new(),
            hf_repo: None,
            offline: false,
            aliases: Vec::new(),
        }
    }

    pub fn registered_with(&self, e: EngineId) -> Option<&str> {
        self.registered
            .iter()
            .find(|r| r.engine == e)
            .map(|r| r.name.as_str())
    }
}

/// Models in the Models group's order: loaded first, then by name.
pub fn sort(models: &mut [Model]) {
    models.sort_by(|a, b| {
        b.loaded
            .cmp(&a.loaded)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.key.cmp(&b.key))
    });
}
