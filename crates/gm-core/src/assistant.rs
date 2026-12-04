// SPDX-License-Identifier: GPL-3.0-or-later
//! The assistant for install commands (gimbal-manager-prompts/
//! SCOPE-APPS.md, P6c3): an opt-in AI model that suggests what to do with
//! the recorded lines the fixed translator couldn't settle. This module is
//! the part without I/O: the settings, the request (the lines, what Gimbal
//! looked up, the script), the answer's required shape, and reading the
//! answer back. gm-system sends it.
//!
//! The model never gets a tool and never writes code: Gimbal looks packages
//! up first and lists the candidates, the model fills in a fixed list
//! (recipe, package, library, not needed, unsupported), and every package it
//! names is checked against Gimbal's own nixpkgs before anything is shown
//! as installable. Only Debian paths are translated (A13).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Who answers. Each one fills in the same list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    /// Anthropic's Messages API (Claude).
    #[default]
    Anthropic,
    /// OpenAI's API (ChatGPT models).
    Openai,
    /// Any OpenAI-compatible server: Ollama, Lemonade, llama.cpp, LM Studio.
    Compatible,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Anthropic, Provider::Openai, Provider::Compatible];

    pub fn label(self) -> &'static str {
        match self {
            Provider::Anthropic => "Claude (Anthropic API)",
            Provider::Openai => "ChatGPT (OpenAI API)",
            Provider::Compatible => "A local or other server (OpenAI-compatible)",
        }
    }

    /// The keyring entry's name, and the settings file's value.
    pub fn id(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::Openai => "openai",
            Provider::Compatible => "compatible",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Provider::Anthropic => "claude-opus-5-5",
            Provider::Openai | Provider::Compatible => "",
        }
    }

    /// The thinking level a new choice of provider starts at. Local models
    /// think slowly (Hy4-Flash on Maya, Dec 3: 6 minutes at "low", 21
    /// seconds at "none", the same list but one line); the APIs are fast.
    pub fn default_thinking(self) -> Thinking {
        match self {
            Provider::Compatible => Thinking::Off,
            Provider::Anthropic | Provider::Openai => Thinking::Low,
        }
    }

    /// Whether it needs an API key (a local server usually doesn't).
    pub fn needs_key(self) -> bool {
        !matches!(self, Provider::Compatible)
    }
}

/// How much the model thinks before answering. Thinking makes local models
/// slow (Hy4-Flash on Maya: about 6 minutes for a short list at its default,
/// 8 seconds with none), and this job is mostly matching names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    /// Whatever the model does by default (nothing is sent).
    Auto,
    /// A little: `reasoning_effort` / `effort` "low".
    #[default]
    Low,
    /// None where the model allows it (`reasoning_effort` "none"); Claude
    /// can't turn it off, so it gets "low".
    Off,
}

impl Thinking {
    pub const ALL: [Thinking; 3] = [Thinking::Low, Thinking::Off, Thinking::Auto];

    pub fn label(self) -> &'static str {
        match self {
            Thinking::Low => "A little (faster)",
            Thinking::Off => "None (fastest)",
            Thinking::Auto => "As the model likes (slowest)",
        }
    }
}

/// `~/.config/gimbal-manager/assistant.json`. The API key isn't here: it's
/// in the desktop keyring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Settings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub provider: Provider,
    #[serde(default)]
    pub model: String,
    /// For `Compatible`: the server's base address, such as
    /// `http://127.0.0.1:11434/v1`.
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub thinking: Thinking,
}

impl Settings {
    pub fn parse(text: Option<&str>) -> Settings {
        text.and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("plain data");
        s.push('\n');
        s
    }

    pub fn model(&self) -> String {
        if self.model.trim().is_empty() {
            self.provider.default_model().to_string()
        } else {
            self.model.trim().to_string()
        }
    }

    /// The address requests go to.
    pub fn url(&self) -> String {
        match self.provider {
            Provider::Anthropic => "https://api.anthropic.com/v1/messages".into(),
            Provider::Openai => "https://api.openai.com/v1/chat/completions".into(),
            Provider::Compatible => {
                let base = self.endpoint.trim().trim_end_matches('/');
                if base.ends_with("/chat/completions") {
                    base.to_string()
                } else {
                    format!("{base}/chat/completions")
                }
            }
        }
    }

    /// The host part of `url()`.
    pub fn host(&self) -> String {
        let url = self.url();
        let rest = url.split_once("://").map_or(url.as_str(), |(_, r)| r);
        let hostport = rest.split('/').next().unwrap_or(rest);
        if let Some(inner) = hostport.strip_prefix('[') {
            return inner.split(']').next().unwrap_or(inner).to_string();
        }
        hostport.split(':').next().unwrap_or(hostport).to_string()
    }

    /// Whether the requests stay on this computer.
    pub fn is_local(&self) -> bool {
        matches!(self.host().as_str(), "127.0.0.1" | "localhost" | "::1")
    }

    /// What's missing before it can be asked, in plain words.
    pub fn problem(&self) -> Option<String> {
        if self.model().is_empty() {
            return Some("Choose a model on the Assistant page in Settings.".into());
        }
        if self.provider == Provider::Compatible {
            let e = self.endpoint.trim();
            if !(e.starts_with("http://") || e.starts_with("https://")) {
                return Some(
                    "Enter the server's address on the Assistant page in Settings, such as http://127.0.0.1:11434/v1."
                        .into(),
                );
            }
        }
        None
    }

    /// The privacy line shown beside the provider.
    pub fn privacy_line(&self) -> String {
        if self.is_local() {
            "This stays on this computer: the server runs here.".into()
        } else {
            format!(
                "The script and what the sandbox recorded are sent to {}. No personal files are sent.",
                self.host()
            )
        }
    }
}

/// A nixpkgs package Gimbal found for a search term.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub attr: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
}

/// What Gimbal looked up for one term (a Debian package or a missing
/// command), to show the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lookup {
    pub term: String,
    pub candidates: Vec<Candidate>,
    /// "library" when the Debian name looks like a runtime library
    /// (`libvips42`): a hint, since small models often call it a program.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub looks_like: String,
}

/// A Debian runtime library's name: `lib…` with a version or ABI tail
/// (`libvips42`, `libheif1`, `libssl3t64`, `libgtk-4-1`), and not a
/// `-dev`, `-bin`, `-tools`, `-utils`, `-common` or `-data` package.
pub fn looks_like_library(deb: &str) -> bool {
    let Some(rest) = deb.strip_prefix("lib") else {
        return false;
    };
    if [
        "-dev", "-bin", "-tools", "-utils", "-common", "-data", "-doc",
    ]
    .iter()
    .any(|s| deb.ends_with(s))
    {
        return false;
    }
    let tail = rest.trim_end_matches("t64");
    tail.chars().last().is_some_and(|c| c.is_ascii_digit())
}

/// Search words for a Debian package name: the name itself, then without
/// `lib`, `-dev`, `-bin`, `python3-` and a trailing version (`libgtk-4-dev`
/// -> `gtk-4`, `gtk4`).
pub fn search_terms(deb: &str) -> Vec<String> {
    let mut stem = deb.to_string();
    for suffix in [
        "-dev", "-bin", "-tools", "-utils", "-common", "-data", "t64",
    ] {
        if let Some(s) = stem.strip_suffix(suffix) {
            stem = s.to_string();
        }
    }
    if let Some(s) = stem.strip_prefix("python3-") {
        stem = s.to_string();
    }
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let trim = |s: &str| {
        s.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-' || c == '.')
            .to_string()
    };
    let mut words = vec![deb.to_string()];
    // A version: nixpkgs writes `postgresql-16` as `postgresql_16`,
    // `python3.12` as `python312`, and `postgresql-client-16`'s package is
    // `postgresql_16`.
    let head = stem.split('-').next().unwrap_or(&stem).to_string();
    if let Some((name, ver)) = stem.rsplit_once(['-', '.'])
        && digits(ver)
    {
        words.push(format!("{name}_{ver}"));
        words.push(format!("{name}{ver}"));
        if head != name && !digits(&head) {
            words.push(format!("{head}_{ver}"));
        }
    }
    // A runtime library keeps its `lib` with the ABI number dropped:
    // `libpq5` -> `libpq`, `libzmq5` -> `libzmq`.
    if stem.starts_with("lib") {
        words.push(trim(&stem));
    }
    let bare = match stem.strip_prefix("lib") {
        Some(s) if s.len() > 2 => s.to_string(),
        _ => stem.clone(),
    };
    words.extend([bare.clone(), bare.replace('-', ""), trim(&bare)]);
    // The first part: `redis-server` -> `redis`, `tesseract-ocr` -> `tesseract`.
    words.push(head);
    let mut out: Vec<String> = Vec::new();
    for t in words {
        if t.len() > 1 && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// The package names an `apt-get install` line asks for that the fixed
/// translator didn't know (crate::translate leaves the whole line).
pub fn apt_packages(line: &str) -> Vec<String> {
    let cleaned: String = line.chars().filter(|c| !matches!(c, '\'' | '"')).collect();
    let words: Vec<&str> = cleaned
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|'))
        .filter(|w| !w.is_empty())
        .collect();
    let Some(tool) = words
        .iter()
        .position(|w| matches!(w.rsplit('/').next(), Some("apt" | "apt-get" | "aptitude")))
    else {
        return Vec::new();
    };
    let rest = &words[tool + 1..];
    let Some(install) = rest.iter().position(|w| *w == "install") else {
        return Vec::new();
    };
    rest[install + 1..]
        .iter()
        .filter(|w| !w.starts_with('-') && !w.starts_with('>') && !w.contains('/'))
        .map(|w| w.split(['=', ':']).next().unwrap_or(w).to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// What the model may say about a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// A verified recipe (value: its id).
    Recipe,
    /// A nixpkgs package installed system-wide (value: its attribute).
    Package,
    /// A nixpkgs package whose libraries go to nix-ld (value: attribute).
    Library,
    /// Gimbal OS doesn't need the line.
    NotNeeded,
    /// Gimbal can't do it (yet).
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    /// The recorded line it's about, as given.
    pub line: String,
    pub action: Action,
    /// The recipe id or the nixpkgs attribute; empty otherwise.
    #[serde(default)]
    pub value: String,
    /// Why, in a short plain sentence.
    #[serde(default)]
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub entries: Vec<Suggestion>,
}

/// Gimbal's own tidying of an answer, for what small models get wrong
/// (Gemma 4 E4B and Qwen 3.5 9B, Dec 3): a line quoted differently goes
/// back to the line Gimbal sent (when exactly one sent line has all its
/// words), several attributes in one value become one entry each, and a
/// "package" for a line whose every apt package looks like a runtime library
/// becomes a "library".
pub fn settle(answer: Answer, sent: &[String]) -> Answer {
    let mut entries = Vec::new();
    for mut e in answer.entries {
        if !sent.contains(&e.line) {
            let words: Vec<&str> = e.line.split_whitespace().collect();
            let fits: Vec<&String> = sent
                .iter()
                .filter(|l| {
                    let theirs: Vec<&str> = l.split_whitespace().collect();
                    !words.is_empty() && words.iter().all(|w| theirs.contains(w))
                })
                .collect();
            if let [only] = fits.as_slice() {
                e.line = (*only).clone();
            } else if fits.is_empty() {
                // The script's spelling of a recorded line: `"$USER"` where
                // the sandbox recorded `kyle`. Same command, same length,
                // one word different, and only one such line.
                let close: Vec<&String> = sent
                    .iter()
                    .filter(|l| {
                        let theirs: Vec<&str> = l.split_whitespace().collect();
                        theirs.len() == words.len()
                            && theirs.first() == words.first()
                            && theirs.get(1) == words.get(1)
                            && theirs.iter().zip(&words).filter(|(a, b)| a != b).count() <= 1
                    })
                    .collect();
                if let [only] = close.as_slice() {
                    e.line = (*only).clone();
                }
            }
        }
        let parts: Vec<&str> = e
            .value
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|p| !p.is_empty())
            .collect();
        let several = matches!(e.action, Action::Package | Action::Library)
            && parts.len() > 1
            && parts.iter().all(|p| plain_attr(p));
        let values: Vec<String> = if several {
            parts.iter().map(|p| p.to_string()).collect()
        } else {
            vec![e.value.clone()]
        };
        let debs = apt_packages(&e.line);
        let all_libraries = !debs.is_empty() && debs.iter().all(|d| looks_like_library(d));
        for value in values {
            let action = if e.action == Action::Package && all_libraries {
                Action::Library
            } else {
                e.action
            };
            entries.push(Suggestion {
                line: e.line.clone(),
                action,
                value,
                why: e.why.clone(),
            });
        }
    }
    Answer { entries }
}

/// Whether a line the assistant gave a recipe for mentions that recipe: its
/// id, its name, or one of its packages. Gimbal's own matcher already took
/// every line a recipe covers, so the assistant's recipe picks are guesses;
/// one for a line that doesn't even mention the app (Qwen 3.5 9B gave
/// Docker for `mv demo /usr/local/bin/demo`) starts unticked.
pub fn recipe_mentioned(line: &str, id: &str, recipe: &crate::nixindex::Recipe) -> bool {
    let l = line.to_lowercase();
    l.contains(&id.to_lowercase())
        || l.contains(&recipe.name.to_lowercase())
        || recipe
            .packages
            .iter()
            .any(|p| l.contains(&p.to_lowercase()))
}

/// The answer's required shape (structured output / JSON schema).
pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "entries": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "line": { "type": "string" },
                        "action": {
                            "type": "string",
                            "enum": ["recipe", "package", "library", "not_needed", "unsupported"]
                        },
                        "value": { "type": "string" },
                        "why": { "type": "string" }
                    },
                    "required": ["line", "action", "value", "why"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["entries"],
        "additionalProperties": false
    })
}

pub const SYSTEM_PROMPT: &str = "You help Gimbal OS, a desktop Linux built on NixOS, install apps whose vendors only give a shell install script for Debian or Ubuntu. Gimbal ran the script once in a sandbox and recorded the lines that would change the system (they were not run). Some lines are already handled. For each line you are given, choose exactly one action:\n\
- recipe: one of Gimbal's verified recipes covers it (value: the recipe id from the list).\n\
- package: a nixpkgs package provides the program it installs (value: the nixpkgs attribute). It is installed system-wide.\n\
- library: a nixpkgs package provides the shared libraries it installs, for prebuilt programs (value: the nixpkgs attribute). They are made available through nix-ld.\n\
- not_needed: Gimbal OS doesn't need this line (for example apt repository or key setup, apt-get update, or tools every Gimbal OS has).\n\
- unsupported: none of the above fits, or you are not sure.\n\
Rules: a candidate that only shares a first word with the Debian name (acme-sh for acme-vendor-agent) is not the same software unless its description says so; installing a package never starts a service or changes groups, so systemctl, service, usermod and similar lines are unsupported unless a recipe covers them; pick package and library attributes from the candidates Gimbal looked up whenever one fits; when the Debian name carries a version (postgresql-16, python3.12), pick the nixpkgs package of that version (postgresql_16, python312) if one is listed, and say so in why; Gimbal checks every attribute against its own nixpkgs and drops any that doesn't exist, isn't free software, or is marked broken. Never invent recipe ids. Prefer unsupported over guessing. An apt-get install line may list several packages: give one entry per package, repeating the line. Keep each why to one short plain sentence. Answer only with the JSON object.";

/// The request's user message: the lines, the recipes, what Gimbal looked
/// up, what the script checked and the script itself (cut to 40 KB).
pub fn user_message(
    lines: &[String],
    recipes: &[(String, String)],
    lookups: &[Lookup],
    looked_for: &[String],
    missing: &[String],
    script: &str,
) -> String {
    let mut script = script.to_string();
    if script.len() > 40_000 {
        let cut = (0..=40_000)
            .rev()
            .find(|i| script.is_char_boundary(*i))
            .unwrap_or(0);
        script.truncate(cut);
        script.push_str("\n… (cut)");
    }
    let body = json!({
        "lines_to_translate": lines,
        "recipes": recipes.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
        "package_lookups": lookups,
        "commands_the_script_tried_that_gimbal_os_lacks": missing,
        "what_the_script_checked": looked_for,
    });
    format!(
        "{}\n\nThe script:\n```sh\n{}\n```",
        serde_json::to_string_pretty(&body).expect("plain data"),
        script
    )
}

/// The models that take Anthropic's server-side fallback (`"default"`).
fn takes_fallbacks(model: &str) -> bool {
    model.starts_with("claude-opus-5-5")
        || model.starts_with("claude-sonnet-5-5")
        || model.starts_with("claude-fable-5")
}

/// The HTTP request: extra headers (besides the key's) and the body.
pub fn request(settings: &Settings, user: &str) -> (Vec<(String, String)>, Value) {
    let model = settings.model();
    match settings.provider {
        Provider::Anthropic => {
            let mut headers = vec![("anthropic-version".to_string(), "2026-10-21".to_string())];
            let mut body = json!({
                "model": model,
                "max_tokens": 16000,
                "system": SYSTEM_PROMPT,
                "messages": [{ "role": "user", "content": user }],
                "output_config": { "format": { "type": "json_schema", "schema": schema() } }
            });
            // Claude's thinking can't be turned off; "low" is the least.
            if settings.thinking != Thinking::Auto {
                body["output_config"]["effort"] = json!("low");
            }
            if takes_fallbacks(&model) {
                headers.push((
                    "anthropic-beta".into(),
                    "server-side-fallback-2026-07-01".into(),
                ));
                body["fallbacks"] = json!("default");
            }
            (headers, body)
        }
        Provider::Openai | Provider::Compatible => {
            let mut body = json!({
                "model": model,
                "messages": [
                    { "role": "system", "content": SYSTEM_PROMPT },
                    { "role": "user", "content": user }
                ],
                "response_format": {
                    "type": "json_schema",
                    "json_schema": { "name": "gimbal_translation", "strict": true, "schema": schema() }
                }
            });
            match settings.thinking {
                Thinking::Auto => {}
                Thinking::Low => body["reasoning_effort"] = json!("low"),
                Thinking::Off => body["reasoning_effort"] = json!("none"),
            }
            (Vec::new(), body)
        }
    }
}

/// The header that carries the key, as `name: value`.
pub fn key_header(provider: Provider, key: &str) -> String {
    match provider {
        Provider::Anthropic => format!("x-api-key: {key}"),
        Provider::Openai | Provider::Compatible => format!("Authorization: Bearer {key}"),
    }
}

/// Reads the provider's reply into the list.
pub fn parse_reply(provider: Provider, body: &str) -> Result<Answer, String> {
    let v: Value = serde_json::from_str(body)
        .map_err(|_| "The assistant's reply wasn't readable.".to_string())?;
    if let Some(msg) = v.pointer("/error/message").and_then(Value::as_str) {
        return Err(format!("The assistant's service said: {msg}"));
    }
    let text = match provider {
        Provider::Anthropic => {
            if v.get("stop_reason").and_then(Value::as_str) == Some("refusal") {
                return Err("The assistant declined to answer.".into());
            }
            if v.get("stop_reason").and_then(Value::as_str) == Some("max_tokens") {
                return Err("The assistant's answer was too long and got cut off.".into());
            }
            v.get("content")
                .and_then(Value::as_array)
                .and_then(|blocks| {
                    blocks
                        .iter()
                        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                        .filter_map(|b| b.get("text").and_then(Value::as_str))
                        .next_back()
                })
                .map(str::to_string)
        }
        Provider::Openai | Provider::Compatible => v
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
    .ok_or("The assistant's reply had no answer in it.")?;
    parse_answer(&text)
}

/// The list itself, also from a model that wrapped it in a ``` block.
pub fn parse_answer(text: &str) -> Result<Answer, String> {
    let t = text.trim();
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .map(|r| r.trim_end().trim_end_matches("```"))
        .unwrap_or(t);
    serde_json::from_str(t.trim())
        .map_err(|_| "The assistant didn't answer in the required form.".to_string())
}

/// The Nix expression `nix eval --apply` runs on a package: its name, and
/// whether it's free software and not marked broken. Reading `meta` never
/// builds anything. gm-system's lookup and gimbald's check both use it.
pub const CHECK_EXPR: &str = "p: { name = p.name or \"\"; free = builtins.all (l: l.free or true) (if builtins.isList (p.meta.license or []) then p.meta.license or [] else [ (p.meta.license or {}) ]); broken = p.meta.broken or false; }";

/// A nixpkgs attribute Gimbal will look at: letters, digits and `-_.+`,
/// dotted paths allowed, nothing that could be Nix code.
pub fn plain_attr(attr: &str) -> bool {
    !attr.is_empty()
        && attr.len() <= 100
        && !attr.starts_with('.')
        && !attr.ends_with('.')
        && !attr.contains("..")
        && attr
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_say_where_things_go() {
        let s = Settings::parse(None);
        assert!(!s.enabled);
        assert_eq!(s.model(), "claude-opus-5-5");
        assert_eq!(s.host(), "api.anthropic.com");
        assert!(!s.is_local());
        assert!(s.privacy_line().contains("sent to api.anthropic.com"));
        let local = Settings {
            enabled: true,
            provider: Provider::Compatible,
            model: "qwen3".into(),
            endpoint: "http://127.0.0.1:11434/v1/".into(),
            thinking: Thinking::Off,
        };
        assert_eq!(local.url(), "http://127.0.0.1:11434/v1/chat/completions");
        assert!(local.is_local());
        assert!(local.privacy_line().contains("stays on this computer"));
        assert_eq!(Settings::parse(Some(&local.to_json())), local);
        let no_model = Settings {
            provider: Provider::Openai,
            ..Settings::default()
        };
        assert!(no_model.problem().unwrap().contains("model"));
        let bad = Settings {
            provider: Provider::Compatible,
            model: "m".into(),
            endpoint: "file:///etc".into(),
            ..Settings::default()
        };
        assert!(bad.problem().unwrap().contains("address"));
        assert_eq!(
            Settings {
                endpoint: "http://[::1]:8080/v1".into(),
                provider: Provider::Compatible,
                ..Settings::default()
            }
            .host(),
            "::1"
        );
    }

    #[test]
    fn debian_names_give_search_words() {
        assert_eq!(search_terms("nginx"), ["nginx"]);
        let t = search_terms("libgtk-4-dev");
        assert!(t.contains(&"gtk-4".to_string()) && t.contains(&"gtk4".to_string()));
        assert!(search_terms("python3-requests").contains(&"requests".to_string()));
        assert!(search_terms("libssl3t64").contains(&"ssl".to_string()));
        assert_eq!(search_terms("postgresql-16")[1], "postgresql_16");
        assert!(search_terms("python3.12").contains(&"python312".to_string()));
        assert!(search_terms("postgresql-client-16").contains(&"postgresql_16".to_string()));
        assert_eq!(search_terms("libpq5")[1], "libpq");
        assert!(search_terms("tesseract-ocr").contains(&"tesseract".to_string()));
        assert!(search_terms("redis-server").contains(&"redis".to_string()));
        assert_eq!(
            apt_packages(
                "sudo -E sh -c 'DEBIAN_FRONTEND=noninteractive apt-get install -y nginx libfoo1=2.0 >/dev/null'"
            ),
            ["nginx", "libfoo1"]
        );
        assert!(apt_packages("sudo mv a b").is_empty());
    }

    #[test]
    fn requests_carry_the_schema_and_keys_go_in_a_header() {
        let s = Settings::default();
        let (headers, body) = request(&s, "hi");
        assert_eq!(body["model"], "claude-opus-5-5");
        assert_eq!(body["output_config"]["format"]["type"], "json_schema");
        assert_eq!(body["fallbacks"], "default");
        assert_eq!(
            body["output_config"]["effort"], "low",
            "thinking a little by default"
        );
        assert!(headers.iter().any(|(k, _)| k == "anthropic-beta"));
        assert!(!body.to_string().contains("x-api-key"));
        assert_eq!(key_header(Provider::Anthropic, "k"), "x-api-key: k");
        let o = Settings {
            provider: Provider::Openai,
            model: "gpt-x".into(),
            ..Settings::default()
        };
        let (h, b) = request(&o, "hi");
        assert!(h.is_empty());
        assert_eq!(b["response_format"]["json_schema"]["strict"], true);
        assert_eq!(b["reasoning_effort"], "low");
        let off = Settings {
            thinking: Thinking::Off,
            ..o.clone()
        };
        assert_eq!(request(&off, "hi").1["reasoning_effort"], "none");
        let auto = Settings {
            thinking: Thinking::Auto,
            ..o
        };
        assert!(request(&auto, "hi").1.get("reasoning_effort").is_none());
        assert_eq!(key_header(Provider::Openai, "k"), "Authorization: Bearer k");
    }

    #[test]
    fn replies_are_read_from_each_provider() {
        let list = r#"{"entries":[{"line":"sudo apt-get install -y nginx","action":"package","value":"nginx","why":"nixpkgs has nginx."}]}"#;
        let anthropic = json!({
            "content": [
                {"type": "thinking", "thinking": ""},
                {"type": "text", "text": list}
            ],
            "stop_reason": "end_turn"
        })
        .to_string();
        let a = parse_reply(Provider::Anthropic, &anthropic).unwrap();
        assert_eq!(a.entries[0].action, Action::Package);
        assert_eq!(a.entries[0].value, "nginx");
        let openai =
            json!({"choices": [{"message": {"content": format!("```json\n{list}\n```")}}]})
                .to_string();
        assert_eq!(parse_reply(Provider::Compatible, &openai).unwrap(), a);
        let refusal = json!({"content": [], "stop_reason": "refusal"}).to_string();
        assert!(parse_reply(Provider::Anthropic, &refusal).is_err());
        let error = json!({"error": {"message": "invalid x-api-key"}}).to_string();
        assert!(
            parse_reply(Provider::Anthropic, &error)
                .unwrap_err()
                .contains("invalid x-api-key")
        );
        assert!(parse_answer("not json").is_err());
    }

    #[test]
    fn small_models_answers_are_tidied() {
        assert!(looks_like_library("libvips42"));
        assert!(looks_like_library("libssl3t64"));
        assert!(looks_like_library("libgtk-4-1"));
        assert!(!looks_like_library("libgtk-4-dev"));
        assert!(!looks_like_library("libnotify-bin"));
        assert!(!looks_like_library("nginx"));
        let s = |line: &str, action, value: &str| Suggestion {
            line: line.into(),
            action,
            value: value.into(),
            why: String::new(),
        };
        let sent: Vec<String> = [
            "sudo apt-get install -y nginx postgresql-16",
            "sudo apt-get install -y libvips42 libheif1",
        ]
        .map(String::from)
        .to_vec();
        let back = settle(
            Answer {
                entries: vec![s("sudo apt-get install -y nginx", Action::Package, "nginx")],
            },
            &sent,
        );
        assert_eq!(back.entries[0].line, sent[0], "a shortened line goes back");
        let sent2 = vec!["sudo usermod -aG docker kyle".to_string()];
        let back = settle(
            Answer {
                entries: vec![s(
                    "sudo usermod -aG docker \"$USER\"",
                    Action::Recipe,
                    "docker",
                )],
            },
            &sent2,
        );
        assert_eq!(
            back.entries[0].line, sent2[0],
            "the script's spelling goes back"
        );
        let settled = settle(
            Answer {
                entries: vec![
                    s(
                        "sudo apt-get install -y nginx postgresql-16",
                        Action::Package,
                        "nginx postgresql_16",
                    ),
                    s(
                        "sudo apt-get install -y libvips42 libheif1",
                        Action::Package,
                        "vips",
                    ),
                    s(
                        "sudo apt-get install -y nginx libfoo1",
                        Action::Package,
                        "libfoo",
                    ),
                    s("sudo mv a b", Action::Unsupported, "unsupported"),
                ],
            },
            &sent,
        );
        let got: Vec<(Action, &str)> = settled
            .entries
            .iter()
            .map(|e| (e.action, e.value.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (Action::Package, "nginx"),
                (Action::Package, "postgresql_16"),
                (Action::Library, "vips"),
                (Action::Package, "libfoo"),
                (Action::Unsupported, "unsupported"),
            ]
        );
    }

    #[test]
    fn a_recipe_pick_counts_only_when_the_line_mentions_it() {
        let docker = crate::nixindex::Recipe {
            name: "Docker".into(),
            packages: vec!["docker-ce".into()],
            ..Default::default()
        };
        assert!(recipe_mentioned(
            "sudo usermod -aG docker kyle",
            "docker",
            &docker
        ));
        assert!(recipe_mentioned(
            "sudo apt install docker-ce",
            "docker",
            &docker
        ));
        assert!(!recipe_mentioned(
            "sudo mv demo /usr/local/bin/demo",
            "docker",
            &docker
        ));
    }

    #[test]
    fn only_plain_attributes_are_looked_at() {
        assert!(plain_attr("nginx"));
        assert!(plain_attr("python3Packages.requests"));
        assert!(plain_attr("gtk4"));
        assert!(!plain_attr("a; rm -rf /"));
        assert!(!plain_attr("x.${y}"));
        assert!(!plain_attr("../x"));
        assert!(!plain_attr(""));
    }

    #[test]
    fn the_message_holds_the_lines_and_cuts_long_scripts() {
        let m = user_message(
            &["sudo apt-get install -y nginx".into()],
            &[("docker".into(), "Docker".into())],
            &[Lookup {
                term: "nginx".into(),
                candidates: vec![Candidate {
                    attr: "nginx".into(),
                    version: "1.29".into(),
                    description: "web server".into(),
                }],
                looks_like: String::new(),
            }],
            &[],
            &["apt-get".into()],
            &"x".repeat(50_000),
        );
        assert!(m.contains("lines_to_translate") && m.contains("\"nginx\""));
        assert!(m.contains("… (cut)"));
        assert!(m.len() < 45_000);
    }
}
