// SPDX-License-Identifier: GPL-3.0-or-later
//! Everything Local AI lists, found in one pass (AI2, T2): the engines, the
//! models each engine has registered, then the engines' stores, the
//! Hugging Face cache and the models folders, folder by folder. `progress`
//! gets the list so far after each step, so rows show as they're found.
//!
//! One row per model: a file an engine owns (Maya's folder, Ollama's blobs,
//! Strata's folder) is that engine's model, and the same file reached two
//! ways (a hard link, a symlink, two folders) is one row.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::catalog::{self, Catalog};
use crate::drives::Drives;
use crate::engines::{self, EngineState, Registered};
use crate::model::{self, EngineId, Format, Model};
use crate::scan;
use crate::settings::Settings;
use crate::sys::Sys;

/// A folder Gimbal looks in, as the page lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    /// Added with Add a folder… (it can be taken out).
    pub by_hand: bool,
    /// An engine's own store or the Hugging Face cache, not a models folder.
    pub store: bool,
    pub exists: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Found {
    pub engines: Vec<EngineState>,
    pub models: Vec<Model>,
    pub places: Vec<Place>,
    pub done: bool,
    pub took: Duration,
}

impl Found {
    pub fn engine(&self, id: EngineId) -> Option<&EngineState> {
        self.engines.iter().find(|e| e.id == id)
    }

    /// The folders Gimbal never deletes itself: the models folders and the
    /// engines' stores.
    pub fn chosen(&self) -> Vec<PathBuf> {
        self.places.iter().map(|p| p.path.clone()).collect()
    }
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The rows from what's found so far.
fn assemble(
    states: &[EngineState],
    registered: &[Registered],
    generic: &[Model],
    lm_store: Option<&Path>,
    lm_loaded: &[PathBuf],
    drives: &Drives,
) -> Vec<Model> {
    let installed = |id: EngineId| states.iter().any(|s| s.id == id && s.installed);
    let mut owned: Vec<Model> = registered.iter().map(|r| r.model.clone()).collect();
    let claims: Vec<(PathBuf, usize)> = registered
        .iter()
        .enumerate()
        .flat_map(|(i, r)| r.claims.iter().map(move |c| (real(c), i)))
        .collect();
    let mut free: Vec<Model> = Vec::new();
    for m in scan::dedupe(generic.to_vec()) {
        let main = real(&m.main);
        if let Some((_, i)) = claims.iter().find(|(c, _)| main.starts_with(c)) {
            // Part of an engine's model: what the file says fills in what
            // the engine didn't.
            let o = &mut owned[*i];
            o.bits = o.bits.or(m.bits);
            o.trained_context = o.trained_context.or(m.trained_context);
            o.quant = o.quant.clone().or(m.quant.clone());
            continue;
        }
        free.push(m);
    }
    let lm_store = lm_store.map(real);
    for m in &mut free {
        m.engines.clear();
        if lm_store
            .as_ref()
            .is_some_and(|s| real(&m.main).starts_with(s))
            && installed(EngineId::LmStudio)
        {
            m.engines.push(EngineId::LmStudio);
            m.loaded = m.files.iter().any(|f| lm_loaded.contains(f));
        }
        if m.format == Format::Gguf && installed(EngineId::LlamaCpp) {
            m.engines.push(EngineId::LlamaCpp);
        }
        if m.format == Format::Safetensors && installed(EngineId::Vllm) {
            m.engines.push(EngineId::Vllm);
        }
    }
    let mut out: Vec<Model> = owned.into_iter().chain(free).collect();
    for m in &mut out {
        let at = if m.main.as_os_str().is_empty() {
            &m.folder
        } else {
            &m.main
        };
        if m.drive.is_none() {
            m.drive = drives.drive_of(at);
        }
    }
    model::sort(&mut out);
    out
}

fn count(states: &mut [EngineState], models: &[Model]) {
    for s in states.iter_mut() {
        s.models = models.iter().filter(|m| m.engines.contains(&s.id)).count();
    }
}

/// Finds everything. `catalog` is where the last scan is kept (None:
/// nothing kept, as in a read-only check).
pub fn find(
    sys: &Sys,
    settings: &Settings,
    drives: &Drives,
    catalog_path: Option<&Path>,
    progress: &mut dyn FnMut(&Found),
) -> Found {
    let start = Instant::now();
    let adapters = engines::all();
    let mut found = Found {
        engines: adapters.iter().map(|a| a.find(sys)).collect(),
        ..Found::default()
    };
    progress(&found);

    let mut registered: Vec<Registered> = Vec::new();
    let mut stores: Vec<(PathBuf, EngineId)> = Vec::new();
    let mut lm_loaded = Vec::new();
    for (a, st) in adapters.iter().zip(&found.engines) {
        if !st.installed {
            continue;
        }
        registered.extend(a.models(sys, st));
        stores.extend(a.stores(sys, st).into_iter().map(|s| (s, a.id())));
        lm_loaded.extend(a.loaded_files(sys, st));
    }
    let lm_store = stores
        .iter()
        .find(|(_, e)| *e == EngineId::LmStudio)
        .map(|(s, _)| s.clone());

    // Where to look: the stores, the Hugging Face cache, the folders.
    for (s, _) in &stores {
        found.places.push(Place {
            path: s.clone(),
            by_hand: false,
            store: true,
            exists: s.is_dir(),
        });
    }
    let hub = sys.dirs.hf_hub.clone();
    if hub.is_dir() {
        found.places.push(Place {
            path: hub.clone(),
            by_hand: false,
            store: true,
            exists: true,
        });
    }
    for f in &settings.folders {
        if !found.places.iter().any(|p| p.path == f.path) {
            found.places.push(Place {
                path: f.path.clone(),
                by_hand: f.by_hand,
                store: false,
                exists: f.path.is_dir(),
            });
        }
    }
    found.models = assemble(
        &found.engines,
        &registered,
        &[],
        lm_store.as_deref(),
        &lm_loaded,
        drives,
    );
    count(&mut found.engines, &found.models);
    progress(&found);

    let mut generic: Vec<Model> = Vec::new();
    let mut by_folder: Vec<catalog::Folder> = Vec::new();
    let mut missing: Vec<PathBuf> = Vec::new();
    let places = found.places.clone();
    for place in &places {
        if !place.exists {
            if !place.store {
                missing.push(place.path.clone());
            }
            continue;
        }
        let ms = if place.path == hub {
            scan::hf_cache(&hub)
        } else {
            scan::folder(&place.path)
        };
        generic.extend(ms.iter().cloned());
        found.models = assemble(
            &found.engines,
            &registered,
            &generic,
            lm_store.as_deref(),
            &lm_loaded,
            drives,
        );
        count(&mut found.engines, &found.models);
        if !place.store {
            let root = real(&place.path);
            by_folder.push(catalog::Folder {
                path: place.path.clone(),
                drive: drives.drive_of(&place.path),
                models: found
                    .models
                    .iter()
                    .filter(|m| real(&m.main).starts_with(&root))
                    .cloned()
                    .collect(),
            });
        }
        progress(&found);
    }

    // Models on drives that aren't connected, from the last scan.
    let old = catalog_path.map(Catalog::load).unwrap_or_default();
    let (next, offline) = old.next(&by_folder, &missing, drives);
    if let Some(p) = catalog_path {
        let _ = next.save(p);
    }
    found.models.extend(offline);
    model::sort(&mut found.models);
    found.done = true;
    found.took = start.elapsed();
    progress(&found);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use crate::gguf::test_file;
    use crate::sys::Recorded;

    fn put(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// Maya's folder is also a models folder: its files are Maya's one row,
    /// not GGUF rows of their own; a GGUF elsewhere gets llama.cpp.
    #[test]
    fn engine_files_are_their_engines_rows_and_the_rest_are_plain() {
        let root = std::env::temp_dir().join(format!("gimbal-ai-finder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let maya_dir = root.join("Maya-models/Qwen4-35B-A3B");
        put(
            &maya_dir.join("mmproj-F16.gguf"),
            &test_file::model("p", "clip", 1, 0, 10),
        );
        put(
            &maya_dir.join("Qwen4-35B-A3B-FITQ-4.0bpw/model.fitq"),
            &[0; 100],
        );
        put(
            &root.join("Maya-models/refusal-directions/Qwen4-35B-A3B-refusal-direction.gguf"),
            &test_file::model("r", "qwen4moe", 0, 0, 10),
        );
        put(
            &root.join("Models/Gemma-4-E4B-Q4_K_M.gguf"),
            &test_file::model("Gemma 4 E4B", "gemma4", 15, 131_072, 10),
        );
        let r = Recorded::new(&root.join("rec"));
        std::fs::create_dir_all(root.join("rec")).unwrap();
        r.install("gimbal-maya");
        r.install("llama-server");
        r.answer("llama-server --version", "version: 7001 (abcdef0)\n");
        r.answer(
            "gimbal-maya models",
            &format!(
                r#"{{"version":"v1.2.11","running":false,"models":[{{"name":"maya-qwen4-fitq-4.0bpw","model":"qwen4-35b-a3b","quant":"FITQ-4.0bpw","folder":"{0}","context":1048576,"bytes":100,"files":["{1}"],"running":false,"ok":true}}]}}"#,
                maya_dir.display(),
                root.join("Maya-models/refusal-directions/Qwen4-35B-A3B-refusal-direction.gguf").display()
            ),
        );
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: root.join("none.json"),
        };
        let mut settings = Settings::default();
        settings.add_folder(&root.join("Maya-models"), false);
        settings.add_folder(&root.join("Models"), true);
        let mut steps = 0;
        let f = find(
            &sys,
            &settings,
            &Drives::default(),
            Some(&dirs.catalog()),
            &mut |_| steps += 1,
        );
        assert!(f.done && steps >= 4, "rows show as they're found");
        let names: Vec<&str> = f.models.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Gemma 4 E4B", "Qwen4-35B-A3B"]);
        let gemma = &f.models[0];
        assert_eq!(gemma.engines, vec![EngineId::LlamaCpp]);
        assert_eq!(gemma.context_line().as_deref(), Some("up to 128K context"));
        let maya = &f.models[1];
        assert_eq!(maya.engines, vec![EngineId::Maya]);
        assert_eq!(f.engine(EngineId::Maya).unwrap().models, 1);
        assert_eq!(f.engine(EngineId::LlamaCpp).unwrap().models, 1);
        assert_eq!(
            f.engine(EngineId::LlamaCpp).unwrap().version.as_deref(),
            Some("7001")
        );
        assert!(!f.engine(EngineId::Ollama).unwrap().installed);
        assert!(dirs.catalog().is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
