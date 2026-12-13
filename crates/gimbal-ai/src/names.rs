// SPDX-License-Identifier: GPL-3.0-or-later
//! Stable model names (AI4, decision 3): every model gets a short id that
//! never changes between scans, e.g. `qwen4-35b-a3b-q4`: its name in
//! lowercase with dashes, the quantization's bits (`-q4`), and `-2` and so
//! on when two clash. They're kept in `~/.local/state/gimbal-ai/names.json`
//! by the model's `key` (AI2), so a rename of a file's model name, or a new
//! model that would clash, never changes a name a client already uses.
//!
//! The engines' own names are aliases: Ollama's `llama3:8b`, Maya's config
//! name and `model_name`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::Model;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Names {
    #[serde(default)]
    pub schema: u32,
    /// Model key → stable name.
    #[serde(default)]
    pub names: BTreeMap<String, String>,
}

/// `text` in lowercase, with anything but letters, digits and dots as one
/// dash, no dash at either end.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() || c == '.' {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    out.trim_matches('.').to_string()
}

/// The name a model would get, before clashes: its name, plus `-qN` for
/// its bits unless the name already ends so.
pub fn base_name(m: &Model) -> String {
    let mut s = slug(&m.name);
    if s.is_empty() {
        s = "model".into();
    }
    if let Some(b) = m.bits {
        let tag = format!("q{b}");
        if !s.ends_with(&format!("-{tag}")) && !s.contains(&format!("-{tag}-")) {
            s.push('-');
            s.push_str(&tag);
        }
    }
    s
}

impl Names {
    pub fn load(path: &Path) -> Names {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::dirs::write_whole(path, &(text + "\n"))
    }

    /// Gives every model in `models` its name, keeping those it has and
    /// naming new ones in order; true when a name was added.
    pub fn assign(&mut self, models: &[Model]) -> bool {
        self.schema = 1;
        let mut added = false;
        for m in models {
            if self.names.contains_key(&m.key) {
                continue;
            }
            let base = base_name(m);
            let taken = |n: &str, names: &BTreeMap<String, String>| names.values().any(|v| v == n);
            let mut name = base.clone();
            let mut i = 2;
            while taken(&name, &self.names) {
                name = format!("{base}-{i}");
                i += 1;
            }
            self.names.insert(m.key.clone(), name);
            added = true;
        }
        added
    }

    pub fn of(&self, m: &Model) -> Option<&str> {
        self.names.get(&m.key).map(String::as_str)
    }
}

/// What a request's `model` means: a stable name, else an engine's own
/// name or an alias (case ignored, `:latest` optional).
pub fn resolve<'a>(names: &Names, models: &'a [Model], wanted: &str) -> Option<&'a Model> {
    let w = wanted.trim();
    if let Some(m) = models.iter().find(|m| names.of(m) == Some(w)) {
        return Some(m);
    }
    let lower = w.to_lowercase();
    let bare = lower.strip_suffix(":latest").unwrap_or(&lower);
    let same = |n: &str| {
        let n = n.to_lowercase();
        let nb = n.strip_suffix(":latest").unwrap_or(&n).to_string();
        nb == bare || nb.strip_prefix("maya-") == Some(bare)
    };
    models
        .iter()
        .find(|m| names.of(m).is_some_and(same))
        .or_else(|| {
            models
                .iter()
                .find(|m| m.registered.iter().any(|r| same(&r.name)))
        })
        .or_else(|| models.iter().find(|m| m.aliases.iter().any(|a| same(a))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EngineId, Registration};

    fn m(key: &str, name: &str, bits: Option<u8>) -> Model {
        let mut m = Model::stub(key);
        m.name = name.into();
        m.bits = bits;
        m
    }

    #[test]
    fn names_are_lowercase_with_dashes_and_the_bits() {
        assert_eq!(slug("Qwen4-35B-A3B"), "qwen4-35b-a3b");
        assert_eq!(slug("Gemma 4 E4B (it)"), "gemma-4-e4b-it");
        assert_eq!(slug("Qwen2.5 0.5B Instruct"), "qwen2.5-0.5b-instruct");
        assert_eq!(
            base_name(&m("a", "Qwen4-35B-A3B", Some(4))),
            "qwen4-35b-a3b-q4"
        );
        assert_eq!(base_name(&m("a", "Phi Q4", Some(4))), "phi-q4");
        assert_eq!(base_name(&m("a", "No Bits", None)), "no-bits");
        assert_eq!(base_name(&m("a", "★", None)), "model");
    }

    /// The same models in another order, or a new one that would clash,
    /// never change a name already given.
    #[test]
    fn names_stay_across_scans_and_clashes_get_numbers() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai-names-{}", std::process::id()));
        let path = dir.join("names.json");
        let a = m("path:/a/q.gguf", "Qwen3 8B", Some(4));
        let b = m("path:/b/q.gguf", "Qwen3 8B", Some(4));
        let mut n = Names::default();
        assert!(n.assign(&[a.clone(), b.clone()]));
        assert_eq!(n.of(&a), Some("qwen3-8b-q4"));
        assert_eq!(n.of(&b), Some("qwen3-8b-q4-2"));
        n.save(&path).unwrap();
        // The next scan finds them the other way round, plus a third.
        let c = m("path:/c/q.gguf", "Qwen3 8B", Some(4));
        let mut again = Names::load(&path);
        assert!(again.assign(&[c.clone(), b.clone(), a.clone()]));
        assert_eq!(again.of(&a), Some("qwen3-8b-q4"));
        assert_eq!(again.of(&b), Some("qwen3-8b-q4-2"));
        assert_eq!(again.of(&c), Some("qwen3-8b-q4-3"));
        assert!(!again.assign(&[a, b, c]), "nothing new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_names_and_aliases_find_the_model() {
        let mut ollama = m("ollama:llama3:8b", "llama3:8b", Some(4));
        ollama.registered.push(Registration {
            engine: EngineId::Ollama,
            name: "llama3:8b".into(),
        });
        let mut maya = m("maya:maya-qwen4-fitq-4.0bpw", "Qwen4-35B-A3B", Some(4));
        maya.registered.push(Registration {
            engine: EngineId::Maya,
            name: "maya-qwen4-fitq-4.0bpw".into(),
        });
        maya.aliases.push("qwen4-35b-a3b".into());
        let models = vec![ollama, maya];
        let mut n = Names::default();
        n.assign(&models);
        let key = |w: &str| resolve(&n, &models, w).map(|m| m.key.clone());
        assert_eq!(key("llama3-8b-q4").as_deref(), Some("ollama:llama3:8b"));
        assert_eq!(key("llama3:8b").as_deref(), Some("ollama:llama3:8b"));
        assert_eq!(key("LLAMA3:8B:latest").as_deref(), Some("ollama:llama3:8b"));
        assert_eq!(
            key("qwen4-35b-a3b-q4").as_deref(),
            Some("maya:maya-qwen4-fitq-4.0bpw")
        );
        assert_eq!(
            key("maya-qwen4-fitq-4.0bpw").as_deref(),
            Some("maya:maya-qwen4-fitq-4.0bpw")
        );
        assert_eq!(
            key("qwen4-fitq-4.0bpw").as_deref(),
            Some("maya:maya-qwen4-fitq-4.0bpw")
        );
        assert_eq!(
            key("qwen4-35b-a3b").as_deref(),
            Some("maya:maya-qwen4-fitq-4.0bpw")
        );
        assert_eq!(key("gpt-5"), None);
    }
}
