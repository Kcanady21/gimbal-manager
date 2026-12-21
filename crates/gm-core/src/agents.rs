// SPDX-License-Identifier: GPL-3.0-or-later
//! Agent settings (gimbal-manager-prompts/D16-agent-settings.md): every
//! agentic function of Gimbal in one place, one main switch for all of
//! them, a switch per function, and how the web may be used.
//!
//! **The rule (D16, AG5):** every agentic button, question and line asks
//! [`AgentSettings::allowed`] before it's made, so with the main switch off
//! nothing agentic exists anywhere. A new agentic feature adds itself to
//! [`FUNCTIONS`]; the UI's "vanilla walk" test fails on any agentic widget
//! shown while the main switch is off.
//!
//! Saved Gimbal-wide in `~/.config/gimbal/agents.json` (AG6), so later
//! Gimbal apps follow the same switch. It reads Gimbal Manager's older
//! `assistant.json` as is: its `enabled` is the main switch and its `web`
//! (true or false) is "Always" or "Ask each time" (AG2).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::assistant::{Provider, Settings};

/// One agentic function (AG3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Function {
    pub id: &'static str,
    pub title: &'static str,
    /// What it does and what it sends, in plain words.
    pub line: &'static str,
    /// It may search the web, as Web says.
    pub uses_web: bool,
}

/// "Ask the assistant" in an install command's review (P6c3).
pub const INSTALL_SCRIPTS: &str = "install-scripts";
/// "Ask the assistant" where an imported `.deb` publishes updates (P5d).
pub const UPDATE_SOURCES: &str = "update-sources";
/// The Ask page (AI8d): questions about this computer.
pub const ASK: &str = "ask";
/// The screener's second look at an install's trial (M50 D1).
pub const SCREEN_INSTALLS: &str = "screen-installs";

/// Every agentic function, in the order the page lists them.
pub const FUNCTIONS: &[Function] = &[
    Function {
        id: INSTALL_SCRIPTS,
        title: "Help with install scripts",
        line: "Suggests what to do with install-script lines Gimbal can't translate, and why an installer failed. Sends those lines or the end of its log. Gimbal checks every suggestion, and you choose.",
        uses_web: false,
    },
    Function {
        id: UPDATE_SOURCES,
        title: "Find where apps publish updates",
        line: "For an imported .deb Gimbal doesn't know. Sends the app's name, package and version. Gimbal checks what it finds before you save it.",
        uses_web: true,
    },
    Function {
        id: SCREEN_INSTALLS,
        title: "Check what installers do",
        line: "Reads what an installer and the app did in their trial: commands, downloads, connections and files. Sends that record to the assistant you chose.",
        uses_web: false,
    },
    Function {
        id: ASK,
        title: "Ask the assistant",
        line: "Answers your questions about this computer. Sends your question, and with your yes the files and pages it reads, to the assistant you chose.",
        uses_web: true,
    },
];

/// How the assistant may use the web (AG4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Web {
    Never,
    #[default]
    Ask,
    Always,
}

impl Web {
    pub const ALL: [Web; 3] = [Web::Never, Web::Ask, Web::Always];

    pub fn label(self) -> &'static str {
        match self {
            Web::Never => "Never",
            Web::Ask => "Ask each time",
            Web::Always => "Always",
        }
    }
}

/// `"never" | "ask" | "always"`, or the older `assistant.json`'s `true`
/// (always) and `false` (ask each time).
fn web_or_bool<'de, D: Deserializer<'de>>(d: D) -> Result<Web, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Bool(bool),
        Word(String),
    }
    Ok(match Either::deserialize(d)? {
        Either::Bool(true) => Web::Always,
        Either::Bool(false) => Web::Ask,
        Either::Word(w) => match w.as_str() {
            "never" => Web::Never,
            "always" => Web::Always,
            _ => Web::Ask,
        },
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AgentSettings {
    /// "Use AI and agents": off on a new system (AG2).
    #[serde(default)]
    pub enabled: bool,
    /// A function's own switch; a function not listed is on (AG2: the main
    /// switch decides, and a later function starts on with it).
    #[serde(default)]
    pub functions: BTreeMap<String, bool>,
    #[serde(default, deserialize_with = "web_or_bool")]
    pub web: Web,
    /// The assistant: provider, model, server address, thinking.
    #[serde(flatten)]
    pub assistant: Settings,
    /// Each provider's own model, by provider id (AI8e F1): switching
    /// providers brings back the model chosen for that one, never another
    /// provider's. `assistant.model` stays the current provider's, so
    /// older readers (the director, 0.62.0) still work.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, String>,
}

impl AgentSettings {
    pub fn parse(text: Option<&str>) -> AgentSettings {
        text.and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("plain data");
        s.push('\n');
        s
    }

    /// The model saved for `provider`: its own entry, else the one in use
    /// when `provider` is the current one (a file from 0.62.0), else
    /// empty (the provider's own default).
    pub fn model_for(&self, provider: Provider) -> String {
        if let Some(m) = self.models.get(provider.id()) {
            return m.clone();
        }
        if self.assistant.provider == provider {
            return self.assistant.model.clone();
        }
        String::new()
    }

    /// Keeps the current provider's model as its own (AI8e F1).
    pub fn keep_model(&mut self) {
        let id = self.assistant.provider.id().to_string();
        if self.assistant.model.trim().is_empty() {
            self.models.remove(&id);
        } else {
            self.models.insert(id, self.assistant.model.clone());
        }
    }

    pub fn function_on(&self, id: &str) -> bool {
        self.functions.get(id).copied().unwrap_or(true)
    }

    /// The main switch, as the page turns it: on turns every function on
    /// (AG2), off keeps everything else as it is (AG8).
    pub fn set_enabled(&mut self, on: bool) {
        if on && !self.enabled {
            self.functions.clear();
        }
        self.enabled = on;
    }

    pub fn set_function(&mut self, id: &str, on: bool) {
        if on {
            self.functions.remove(id);
        } else {
            self.functions.insert(id.to_string(), false);
        }
    }

    /// Whether function `id` may show and run (AG5): the main switch on,
    /// the function on, and a provider set up. An agent program that isn't
    /// installed is the caller's check (it needs the system).
    pub fn allowed(&self, id: &str) -> bool {
        self.enabled && self.function_on(id) && provider_ready(&self.assistant)
    }

    /// Whether a question to the assistant may search the web now, or
    /// should ask first (`None`). Never and a provider that can't search
    /// give `Some(false)`. `gimbal_search`: Gimbal's own search tool is
    /// there for the assistant (AI8d).
    pub fn web_now(&self, gimbal_search: bool) -> Option<bool> {
        if !crate::assistant::can_search_web_with(self.assistant.provider, gimbal_search) {
            return Some(false);
        }
        match self.web {
            Web::Never => Some(false),
            Web::Always => Some(true),
            Web::Ask => None,
        }
    }
}

/// A provider that can be asked: an OpenAI-compatible server needs its
/// address. Keys are checked when asked (reading the keyring is the
/// system's job, and nothing is read while off, AG8).
pub fn provider_ready(s: &Settings) -> bool {
    match s.provider {
        Provider::Compatible => !s.endpoint.trim().is_empty(),
        Provider::LocalAi => !s.model.trim().is_empty(),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_older_assistant_file_carries_over() {
        let on = AgentSettings::parse(Some(
            r#"{"enabled":true,"provider":"claude-code","model":"","endpoint":"","thinking":"low","web":true}"#,
        ));
        assert!(on.enabled);
        assert_eq!(on.web, Web::Always);
        assert_eq!(on.assistant.provider, Provider::ClaudeCode);
        for f in FUNCTIONS {
            assert!(on.allowed(f.id), "{} on with the main switch", f.id);
        }
        let off = AgentSettings::parse(Some(
            r#"{"enabled":false,"provider":"openai","model":"gpt-6","web":false}"#,
        ));
        assert!(!off.enabled);
        assert_eq!(off.web, Web::Ask);
        assert_eq!(off.assistant.model, "gpt-6");
        assert!(!off.allowed(INSTALL_SCRIPTS));
        assert_eq!(AgentSettings::parse(None), AgentSettings::default());
        assert!(!AgentSettings::default().enabled, "a new system is vanilla");
        assert_eq!(
            AgentSettings::parse(Some("not json")),
            AgentSettings::default()
        );
    }

    #[test]
    fn it_saves_and_reads_back() {
        let mut s = AgentSettings::default();
        s.set_enabled(true);
        s.set_function(UPDATE_SOURCES, false);
        s.web = Web::Never;
        s.assistant.provider = Provider::Compatible;
        s.assistant.endpoint = "http://127.0.0.1:11434/v1".into();
        let text = s.to_json();
        assert!(text.contains(r#""web": "never""#), "{text}");
        assert!(text.contains(r#""update-sources": false"#), "{text}");
        assert!(text.contains(r#""provider": "compatible""#), "{text}");
        assert_eq!(AgentSettings::parse(Some(&text)), s);
    }

    #[test]
    fn each_provider_keeps_its_own_model() {
        // A file from 0.62.0: only the current provider's model.
        let old = AgentSettings::parse(Some(
            r#"{"enabled":true,"provider":"claude-code","model":"haiku"}"#,
        ));
        assert_eq!(old.model_for(Provider::ClaudeCode), "haiku");
        assert_eq!(old.model_for(Provider::LocalAi), "");
        let mut s = old.clone();
        s.keep_model();
        s.assistant.provider = Provider::LocalAi;
        s.assistant.model = "qwen4-35b-a3b-q4".into();
        s.keep_model();
        assert_eq!(s.model_for(Provider::ClaudeCode), "haiku");
        assert_eq!(s.model_for(Provider::LocalAi), "qwen4-35b-a3b-q4");
        let back = AgentSettings::parse(Some(&s.to_json()));
        assert_eq!(back, s);
        assert!(s.to_json().contains(r#""model": "qwen4-35b-a3b-q4""#));
        // A cleared model goes back to the provider's default.
        s.assistant.model.clear();
        s.keep_model();
        assert_eq!(s.model_for(Provider::LocalAi), "");
        // Nothing saved: the key isn't written.
        assert!(!AgentSettings::default().to_json().contains("models"));
    }

    #[test]
    fn allowed_needs_the_main_switch_the_function_and_a_provider() {
        let mut s = AgentSettings::default();
        assert!(!s.allowed(INSTALL_SCRIPTS));
        s.set_enabled(true);
        assert!(s.allowed(INSTALL_SCRIPTS) && s.allowed(UPDATE_SOURCES));
        s.set_function(UPDATE_SOURCES, false);
        assert!(s.allowed(INSTALL_SCRIPTS) && !s.allowed(UPDATE_SOURCES));
        // Off keeps the choices; on again turns every function on (AG2).
        s.set_enabled(false);
        assert!(!s.allowed(INSTALL_SCRIPTS));
        assert!(!s.function_on(UPDATE_SOURCES));
        s.set_enabled(true);
        assert!(s.allowed(UPDATE_SOURCES));
        // A local server without its address isn't set up.
        s.assistant.provider = Provider::Compatible;
        assert!(!s.allowed(INSTALL_SCRIPTS));
        s.assistant.endpoint = "http://127.0.0.1:8080/v1".into();
        assert!(s.allowed(INSTALL_SCRIPTS));
        // Unknown ids (a later function) start on with the main switch.
        assert!(s.allowed("later-function"));
    }

    #[test]
    fn web_search_never_ask_or_always() {
        let mut s = AgentSettings::default();
        s.assistant.provider = Provider::ClaudeCode;
        assert_eq!(s.web_now(false), None, "ask each time by default");
        s.web = Web::Always;
        assert_eq!(s.web_now(false), Some(true));
        s.web = Web::Never;
        assert_eq!(s.web_now(false), Some(false));
        s.web = Web::Always;
        s.assistant.provider = Provider::Anthropic;
        assert_eq!(s.web_now(false), Some(false), "no search tool for it");
        assert_eq!(s.web_now(true), Some(true), "Gimbal's search tool (AI8d)");
        s.web = Web::Ask;
        assert_eq!(s.web_now(true), None);
        s.assistant.provider = Provider::LocalAi;
        assert!(!provider_ready(&s.assistant), "needs a model");
        s.assistant.model = "qwen".into();
        assert!(provider_ready(&s.assistant));
    }

    #[test]
    fn every_function_has_words_and_a_unique_id() {
        let mut ids: Vec<&str> = FUNCTIONS.iter().map(|f| f.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), FUNCTIONS.len());
        for f in FUNCTIONS {
            assert!(!f.title.is_empty() && f.line.ends_with('.'));
        }
    }
}
