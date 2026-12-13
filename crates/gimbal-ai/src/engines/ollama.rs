// SPDX-License-Identifier: GPL-3.0-or-later
//! Ollama: Gimbal's recipe runs it as a system service on 127.0.0.1:11434
//! with its models in `/var/lib/ollama/models`, owned by the `ollama` user.
//! Its API lists the models (`/api/tags`, `/api/show`), what's loaded
//! (`/api/ps`), unloads (`keep_alive: 0`) and removes (`DELETE /api/delete`:
//! the service deletes its own blobs, no root). With the service stopped,
//! the manifests folder is read when the person can read it.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{ASK, Adapter, EngineState, QUICK, Registered, Removed, program_version};
use crate::model::{EngineId, Format, Model, Registration};
use crate::remove::{How, Item, Plan};
use crate::sys::Sys;

pub struct Ollama;

pub const ADDRESS: &str = "http://127.0.0.1:11434";

/// Where Ollama keeps models: `$OLLAMA_MODELS`, the NixOS service's
/// folder, then a person's own.
pub fn stores(home: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("OLLAMA_MODELS") {
        v.push(PathBuf::from(p));
    }
    v.push(PathBuf::from("/var/lib/ollama/models"));
    v.push(home.join(".ollama/models"));
    v
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct Tags {
    models: Vec<Tag>,
}

#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default)]
struct Tag {
    name: String,
    size: u64,
    details: Details,
}

#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default)]
struct Details {
    quantization_level: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct Manifest {
    layers: Vec<Layer>,
    config: Option<Layer>,
}

#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default)]
struct Layer {
    #[serde(rename = "mediaType")]
    media_type: String,
    digest: String,
    size: u64,
}

/// A model's manifest path for `name:tag` (library models have no
/// namespace in their name).
fn manifest_path(store: &Path, name: &str) -> PathBuf {
    let (repo, tag) = name.rsplit_once(':').unwrap_or((name, "latest"));
    let parts: Vec<&str> = repo.split('/').collect();
    let (host, ns, model) = match parts.as_slice() {
        [m] => ("registry.ollama.ai", "library", *m),
        [ns, m] => ("registry.ollama.ai", *ns, *m),
        [host, ns, m, ..] => (*host, *ns, *m),
        [] => ("registry.ollama.ai", "library", repo),
    };
    store
        .join("manifests")
        .join(host)
        .join(ns)
        .join(model)
        .join(tag)
}

fn blob_path(store: &Path, digest: &str) -> PathBuf {
    store.join("blobs").join(digest.replace(':', "-"))
}

fn read_manifest(p: &Path) -> Option<Manifest> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// Every manifest in a store: (name:tag, manifest).
fn manifests(store: &Path) -> Vec<(String, Manifest)> {
    let mut out = Vec::new();
    let root = store.join("manifests");
    let Ok(hosts) = std::fs::read_dir(&root) else {
        return out;
    };
    for h in hosts.flatten() {
        let host = h.file_name().to_string_lossy().into_owned();
        for ns in std::fs::read_dir(h.path()).into_iter().flatten().flatten() {
            let nsn = ns.file_name().to_string_lossy().into_owned();
            for m in std::fs::read_dir(ns.path()).into_iter().flatten().flatten() {
                let mn = m.file_name().to_string_lossy().into_owned();
                for t in std::fs::read_dir(m.path()).into_iter().flatten().flatten() {
                    let tn = t.file_name().to_string_lossy().into_owned();
                    if let Some(man) = read_manifest(&t.path()) {
                        let name = if host == "registry.ollama.ai" && nsn == "library" {
                            format!("{mn}:{tn}")
                        } else if host == "registry.ollama.ai" {
                            format!("{nsn}/{mn}:{tn}")
                        } else {
                            format!("{host}/{nsn}/{mn}:{tn}")
                        };
                        out.push((name, man));
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The store whose manifests the person can read, if any.
fn readable_store(home: &Path) -> Option<PathBuf> {
    stores(home)
        .into_iter()
        .find(|s| std::fs::read_dir(s.join("manifests")).is_ok())
}

fn layers(m: &Manifest) -> Vec<Layer> {
    m.layers.iter().cloned().chain(m.config.clone()).collect()
}

fn model_of(
    name: &str,
    size: u64,
    quant: &str,
    store: Option<&Path>,
    files: Vec<PathBuf>,
) -> Model {
    let folder = store.map(Path::to_path_buf).unwrap_or_default();
    Model {
        key: format!("ollama:{name}"),
        name: name.to_string(),
        format: Format::Ollama,
        folder: folder.clone(),
        main: files.first().cloned().unwrap_or_else(|| folder.clone()),
        files,
        size,
        bits: crate::quant::tag_in(quant).map(|t| t.1),
        quant: (!quant.is_empty()).then(|| quant.to_string()),
        context: None,
        trained_context: None,
        engines: vec![EngineId::Ollama],
        registered: vec![Registration {
            engine: EngineId::Ollama,
            name: name.to_string(),
        }],
        loaded: false,
        problem: None,
        drive: None,
        found_in: folder,
        hf_repo: None,
        offline: false,
        aliases: Vec::new(),
    }
}

/// `/api/show`'s context: the model's `num_ctx` when set, and its trained
/// maximum.
fn context_from_show(v: &serde_json::Value) -> (Option<u64>, Option<u64>) {
    let set = v.get("parameters").and_then(|p| p.as_str()).and_then(|p| {
        p.lines().find_map(|l| {
            let mut w = l.split_whitespace();
            (w.next() == Some("num_ctx"))
                .then(|| w.next().and_then(|n| n.parse().ok()))
                .flatten()
        })
    });
    let trained = v.get("model_info").and_then(|mi| {
        mi.as_object()?
            .iter()
            .find(|(k, _)| k.ends_with(".context_length"))
            .and_then(|(_, n)| n.as_u64())
    });
    (set, trained)
}

impl Adapter for Ollama {
    fn id(&self) -> EngineId {
        EngineId::Ollama
    }

    fn find(&self, sys: &Sys) -> EngineState {
        let Some(program) = sys.run.find("ollama") else {
            return EngineState::missing(EngineId::Ollama);
        };
        let mut st = EngineState::missing(EngineId::Ollama);
        st.installed = true;
        st.version = program_version(sys, &program, &["--version"]);
        st.place = Some(program);
        st.address = Some(ADDRESS.into());
        st.running = sys
            .http
            .request("GET", &format!("{ADDRESS}/api/version"), None, ASK)
            .is_some_and(|(s, _)| s == 200);
        st
    }

    fn models(&self, sys: &Sys, state: &EngineState) -> Vec<Registered> {
        if !state.installed {
            return Vec::new();
        }
        let store = readable_store(&sys.dirs.home);
        let mans: BTreeMap<String, Manifest> = store
            .as_deref()
            .map(manifests)
            .unwrap_or_default()
            .into_iter()
            .collect();
        let files_of = |name: &str| -> Vec<PathBuf> {
            match (&store, mans.get(name)) {
                (Some(s), Some(m)) => layers(m).iter().map(|l| blob_path(s, &l.digest)).collect(),
                _ => Vec::new(),
            }
        };
        let mut out = Vec::new();
        if state.running {
            let tags: Tags = sys
                .get_json(&format!("{ADDRESS}/api/tags"), ASK)
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let loaded: HashSet<String> = sys
                .get_json(&format!("{ADDRESS}/api/ps"), ASK)
                .and_then(|v| {
                    v.get("models")?.as_array().map(|a| {
                        a.iter()
                            .filter_map(|m| m.get("name")?.as_str().map(str::to_string))
                            .collect()
                    })
                })
                .unwrap_or_default();
            for t in tags.models {
                let files = files_of(&t.name);
                let mut m = model_of(
                    &t.name,
                    t.size,
                    &t.details.quantization_level,
                    store.as_deref(),
                    files.clone(),
                );
                m.loaded = loaded.contains(&t.name);
                let body = serde_json::json!({ "model": t.name }).to_string();
                if let Some((200, text)) =
                    sys.http
                        .request("POST", &format!("{ADDRESS}/api/show"), Some(&body), ASK)
                    && let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
                {
                    let (set, trained) = context_from_show(&v);
                    m.context = set;
                    m.trained_context = trained;
                }
                out.push(Registered {
                    model: m,
                    claims: files,
                });
            }
        } else if let Some(s) = &store {
            for (name, man) in &mans {
                let ls = layers(man);
                let size = ls.iter().map(|l| l.size).sum();
                let files: Vec<PathBuf> = ls.iter().map(|l| blob_path(s, &l.digest)).collect();
                let quant = ls
                    .iter()
                    .find(|l| l.media_type.ends_with(".model"))
                    .and_then(|l| crate::gguf::read(&blob_path(s, &l.digest)).ok())
                    .and_then(|h| h.file_type)
                    .and_then(crate::quant::bits_of_file_type);
                let mut m = model_of(name, size, "", Some(s), files.clone());
                m.bits = quant;
                out.push(Registered {
                    model: m,
                    claims: files,
                });
            }
        }
        out
    }

    fn unload(&self, sys: &Sys, state: &EngineState, model: &Model) -> Result<(), String> {
        if !model.loaded {
            return Ok(());
        }
        let name = model
            .registered_with(EngineId::Ollama)
            .unwrap_or(&model.name);
        if !state.running {
            return Ok(());
        }
        let body = serde_json::json!({ "model": name, "keep_alive": 0 }).to_string();
        match sys.http.request(
            "POST",
            &format!("{ADDRESS}/api/generate"),
            Some(&body),
            QUICK * 6,
        ) {
            Some((200, _)) => Ok(()),
            Some((s, b)) => Err(format!(
                "Ollama couldn't unload it (HTTP {s}: {})",
                b.trim()
            )),
            None => Err("Ollama didn't answer.".into()),
        }
    }

    /// `POST /api/generate {"model", "keep_alive": -1}` with no prompt.
    /// No `num_ctx`: Ollama's `/v1` reloads a model at its own context size
    /// (step 0, Dec 13), so the context is Ollama's.
    fn load(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        _context: u64,
        place: &super::Place,
    ) -> Result<super::Loaded, String> {
        if !state.running {
            return Err("Ollama isn't running.".into());
        }
        let name = model
            .registered_with(EngineId::Ollama)
            .unwrap_or(&model.name)
            .to_string();
        let body = serde_json::json!({ "model": name, "keep_alive": -1 }).to_string();
        match sys.http.request(
            "POST",
            &format!("{ADDRESS}/api/generate"),
            Some(&body),
            place.timeout,
        ) {
            Some((200, _)) => Ok(super::Loaded {
                address: ADDRESS.into(),
                engine_name: name,
                unit: None,
                key: None,
            }),
            Some((s, b)) => Err(format!(
                "Ollama couldn't load it (HTTP {s}: {})",
                serde_json::from_str::<serde_json::Value>(&b)
                    .ok()
                    .and_then(|v| v.get("error")?.as_str().map(str::to_string))
                    .unwrap_or_else(|| b.trim().to_string())
            )),
            None => Err("Ollama didn't answer.".into()),
        }
    }

    /// `GET /api/ps`.
    fn loaded(&self, sys: &Sys, state: &EngineState) -> Vec<super::Live> {
        if !state.running {
            return Vec::new();
        }
        sys.get_json(&format!("{ADDRESS}/api/ps"), ASK)
            .and_then(|v| {
                v.get("models")?.as_array().map(|a| {
                    a.iter()
                        .filter_map(|m| m.get("name")?.as_str())
                        .map(|n| super::Live {
                            name: n.to_string(),
                            address: ADDRESS.into(),
                            unit: None,
                        })
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    /// What `/api/ps` says the loaded model uses.
    fn footprint(&self, sys: &Sys, _state: &EngineState, loaded: &super::Loaded) -> Option<u64> {
        let v = sys.get_json(&format!("{ADDRESS}/api/ps"), ASK)?;
        v.get("models")?
            .as_array()?
            .iter()
            .find(|m| {
                let n = m.get("name").and_then(|n| n.as_str()).unwrap_or("");
                n == loaded.engine_name || n == format!("{}:latest", loaded.engine_name)
            })?
            .get("size")?
            .as_u64()
            .map(|b| b >> 20)
    }

    fn context_fixed(&self) -> Option<&'static str> {
        Some("Context set in Ollama")
    }

    fn plan(&self, sys: &Sys, state: &EngineState, model: &Model) -> Option<Result<Plan, String>> {
        Some((|| {
            if !state.running {
                return Err(
                    "Ollama isn't running. It removes its own models, so start it first.".into(),
                );
            }
            let name = model
                .registered_with(EngineId::Ollama)
                .unwrap_or(&model.name);
            let mut keeps = Vec::new();
            let items = match readable_store(&sys.dirs.home) {
                Some(store) => {
                    let all = manifests(&store);
                    let mine: Vec<Layer> = all
                        .iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, m)| layers(m))
                        .unwrap_or_default();
                    let others: HashSet<String> = all
                        .iter()
                        .filter(|(n, _)| n != name)
                        .flat_map(|(_, m)| layers(m).into_iter().map(|l| l.digest))
                        .collect();
                    let mut items = vec![Item {
                        path: manifest_path(&store, name),
                        bytes: 0,
                    }];
                    for l in mine {
                        if others.contains(&l.digest) {
                            keeps.push(format!(
                                "{} stays: another Ollama model uses it.",
                                blob_path(&store, &l.digest).display()
                            ));
                        } else {
                            items.push(Item {
                                path: blob_path(&store, &l.digest),
                                bytes: l.size,
                            });
                        }
                    }
                    items
                }
                // The person can't read the service's folder: Ollama's own
                // files for it, as one line.
                None => vec![Item {
                    path: PathBuf::from(format!("Ollama's files for {name}")),
                    bytes: model.size,
                }],
            };
            let total = items.iter().map(|i| i.bytes).sum();
            Ok(Plan {
                name: model.name.clone(),
                items,
                total,
                keeps,
                how: How::Engine(EngineId::Ollama),
                later: false,
            })
        })())
    }

    fn remove(
        &self,
        sys: &Sys,
        _state: &EngineState,
        model: &Model,
        plan: &Plan,
    ) -> Result<Removed, String> {
        let name = model
            .registered_with(EngineId::Ollama)
            .unwrap_or(&model.name);
        let body = serde_json::json!({ "model": name }).to_string();
        match sys.http.request(
            "DELETE",
            &format!("{ADDRESS}/api/delete"),
            Some(&body),
            QUICK * 12,
        ) {
            Some((200, _)) => Ok(Removed {
                gone: plan
                    .items
                    .iter()
                    .map(|i| (i.path.clone(), i.bytes))
                    .collect(),
                freed: plan.total,
            }),
            Some((404, _)) => Err("Ollama doesn't have that model any more.".into()),
            Some((s, b)) => Err(format!(
                "Ollama answered with an error (HTTP {s}: {})",
                b.trim()
            )),
            None => Err("Ollama didn't answer.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use crate::sys::Recorded;

    /// Ollama 0.40's answers, shortened.
    const TAGS: &str = r#"{"models":[
      {"name":"qwen3:8b","model":"qwen3:8b","size":5225388164,"digest":"500a1f","details":{"format":"gguf","family":"qwen3","quantization_level":"Q4_K_M"}},
      {"name":"gemma4:e4b","model":"gemma4:e4b","size":3100000000,"digest":"77aa","details":{"quantization_level":"Q4_0"}}]}"#;
    const PS: &str = r#"{"models":[{"name":"qwen3:8b","model":"qwen3:8b","size":6000000000,"size_vram":6000000000,"expires_at":"2026-12-12T22:00:00Z"}]}"#;
    const SHOW: &str = r#"{"parameters":"num_ctx 32768\nstop \"<|im_end|>\"","model_info":{"general.architecture":"qwen3","qwen3.context_length":40960}}"#;

    fn scratch(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("gimbal-ai-ollama-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn models_loaded_and_context_from_the_api() {
        let root = scratch("api");
        let r = Recorded::new(&root);
        r.install("ollama");
        r.answer("ollama --version", "ollama version is 0.40.17\n");
        r.http_answer("GET /api/version", r#"{"version":"0.40.17"}"#);
        r.http_answer("GET /api/tags", TAGS);
        r.http_answer("GET /api/ps", PS);
        r.http_answer("POST /api/show", SHOW);
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: PathBuf::new(),
        };
        let st = Ollama.find(&sys);
        assert!(st.installed && st.running);
        assert_eq!(st.version.as_deref(), Some("0.40.17"));
        let ms = Ollama.models(&sys, &st);
        assert_eq!(ms.len(), 2);
        let q = &ms[0].model;
        assert_eq!(q.name, "qwen3:8b");
        assert!(q.loaded);
        assert_eq!(q.size_line(), "4-bit, 5.2 GB");
        assert_eq!(q.context, Some(32768));
        assert_eq!(q.trained_context, Some(40960));
        assert!(!ms[1].model.loaded);
        // Unload, then remove through the API.
        r.http_answer("POST /api/generate", "{}");
        Ollama.unload(&sys, &st, q).unwrap();
        r.http_answer("DELETE /api/delete", "");
        let plan = Ollama.plan(&sys, &st, q).unwrap().unwrap();
        assert_eq!(
            plan.items[0].path,
            PathBuf::from("Ollama's files for qwen3:8b")
        );
        Ollama.remove(&sys, &st, q, &plan).unwrap();
        let calls = r.calls();
        assert!(
            calls
                .iter()
                .any(|c| c.contains("POST http://127.0.0.1:11434/api/generate")
                    && c.contains("\"keep_alive\":0"))
        );
        assert!(calls.iter().any(
            |c| c.starts_with("http DELETE http://127.0.0.1:11434/api/delete")
                && c.contains("qwen3:8b")
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// AI4: the load is a keep-alive request with no prompt and no
    /// num_ctx; loaded is /api/ps; the footprint is its size.
    #[test]
    fn director_load_loaded_and_footprint() {
        let root = scratch("director");
        let r = Recorded::new(&root.join("rec"));
        std::fs::create_dir_all(&r.root).unwrap();
        r.install("ollama");
        r.answer("ollama --version", "ollama version is 0.40.17\n");
        r.http_answer("GET /api/version", r#"{"version":"0.40.17"}"#);
        r.http_answer(
            "POST /api/generate",
            r#"{"done":true,"done_reason":"load"}"#,
        );
        r.http_answer("GET /api/ps", PS);
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: root.join("none"),
        };
        let st = Ollama.find(&sys);
        let mut m = Model::stub("ollama:qwen3:8b");
        m.registered.push(crate::model::Registration {
            engine: EngineId::Ollama,
            name: "qwen3:8b".into(),
        });
        let place = crate::engines::Place {
            name: "qwen3-8b-q4".into(),
            port: 0,
            unit: String::new(),
            bind_to: None,
            slow: false,
            fit_target: String::new(),
            timeout: std::time::Duration::from_secs(5),
            poll: std::time::Duration::from_millis(1),
        };
        let l = Ollama.load(&sys, &st, &m, 32_768, &place).unwrap();
        assert_eq!(l.engine_name, "qwen3:8b");
        assert!(
            r.calls()
                .contains(&r#"http POST http://127.0.0.1:11434/api/generate {"keep_alive":-1,"model":"qwen3:8b"}"#.to_string()),
            "{:?}",
            r.calls()
        );
        let live: Vec<String> = Ollama
            .loaded(&sys, &st)
            .into_iter()
            .map(|l| l.name)
            .collect();
        assert_eq!(live, ["qwen3:8b"]);
        assert_eq!(Ollama.footprint(&sys, &st, &l), Some(6_000_000_000 >> 20));
        assert_eq!(Ollama.context_fixed(), Some("Context set in Ollama"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn not_installed_costs_nothing() {
        let root = scratch("none");
        let r = Recorded::new(&root);
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: PathBuf::new(),
        };
        let st = Ollama.find(&sys);
        assert!(!st.installed);
        assert!(Ollama.models(&sys, &st).is_empty());
        assert!(r.calls().is_empty(), "no port asked, no command run");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_readable_store_without_the_service() {
        let root = scratch("store");
        let store = root.join(".ollama/models");
        let blob = blob_path(&store, "sha256:aa11");
        std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
        std::fs::write(
            &blob,
            crate::gguf::test_file::model("q", "qwen3", 15, 40960, 10),
        )
        .unwrap();
        let mp = manifest_path(&store, "qwen3:8b");
        std::fs::create_dir_all(mp.parent().unwrap()).unwrap();
        std::fs::write(
            &mp,
            r#"{"layers":[{"mediaType":"application/vnd.ollama.image.model","digest":"sha256:aa11","size":5000}]}"#,
        )
        .unwrap();
        let r = Recorded::new(&root);
        r.install("ollama");
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: PathBuf::new(),
        };
        let st = Ollama.find(&sys);
        assert!(st.installed && !st.running);
        let ms = Ollama.models(&sys, &st);
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].model.name, "qwen3:8b");
        assert_eq!(ms[0].model.bits, Some(4));
        assert_eq!(ms[0].claims, vec![blob]);
        assert!(
            Ollama.plan(&sys, &st, &ms[0].model).unwrap().is_err(),
            "needs the service"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
