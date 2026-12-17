// SPDX-License-Identifier: GPL-3.0-or-later
//! Strata (github.com/Niko1221/Strata), installed as an AppImage by Gimbal
//! Manager: found by its entry in Gimbal's `apps.json`. Its models are the
//! folders in its data folder's `Models` (`data_dir` in
//! `~/.local/share/strata/app-settings.json`), with its model configs in
//! `~/.local/share/strata/install/*.json`.
//!
//! Strata's docs (Dec 12, 0.2.30) list no route to list, unload or delete a
//! model, and `strata models remove` leaves the files. So removal is its
//! folder plus the configs that name it, and a model Strata has loaded
//! can't be removed until Strata lets it go. Its server answers on the port
//! in its launch file (`launch/<name>.json` in its state folder); Gimbal
//! asks no other port.

use std::path::{Path, PathBuf};

use super::{ASK, Adapter, EngineState, Registered};
use crate::model::{EngineId, Format, Model, Registration};
use crate::remove::{How, Item, Plan};
use crate::sys::Sys;

pub struct Strata;

/// What a client hears when Strata hasn't loaded the model it asks for.
pub const STRATA_FIRST: &str = "Load it in Strata first: Strata loads its own models.";

/// Strata's entry in `apps.json`: its version.
pub fn appimage_version(apps_json: &Path) -> Option<Option<String>> {
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(apps_json).ok()?).ok()?;
    let e = v.get("appimages")?.as_array()?.iter().find(|e| {
        e.get("id")
            .and_then(|i| i.as_str())
            .is_some_and(|i| i.eq_ignore_ascii_case("strata"))
    })?;
    Some(
        e.get("version")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    )
}

/// Strata's data folder: `data_dir` in its app settings, else
/// `~/Documents/Strata` when that holds models.
pub fn data_dir(sys: &Sys) -> Option<PathBuf> {
    let set = std::fs::read_to_string(sys.dirs.data_home.join("strata/app-settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("data_dir")?.as_str().map(PathBuf::from))
        .filter(|p| p.is_absolute());
    set.or_else(|| {
        let d = sys.dirs.home.join("Documents/Strata");
        (d.join("Models").is_dir() || d.join("models").is_dir()).then_some(d)
    })
}

/// Its models folder: `Models` (on Kyle's desktop `models` is a link to
/// it), else `models`.
pub fn models_dir(data: &Path) -> Option<PathBuf> {
    ["Models", "models"]
        .iter()
        .map(|n| data.join(n))
        .find(|p| p.is_dir())
}

/// The ports in Strata's launch files.
fn ports(sys: &Sys) -> Vec<u16> {
    let mut out = Vec::new();
    for dir in [
        sys.dirs.state_home.join("strata/launch"),
        sys.dirs.data_home.join("strata/launch"),
    ] {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if let Some(p) = std::fs::read_to_string(e.path())
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| v.get("port")?.as_u64())
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p != 0)
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
    }
    out
}

/// The model configs that name something in `folder`.
fn configs_for(sys: &Sys, folder: &Path) -> Vec<PathBuf> {
    let dir = sys.dirs.data_home.join("strata/install");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "json")
            && let Some(v) = std::fs::read_to_string(&p)
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            && names(&v, folder)
        {
            out.push(p);
        }
    }
    out.sort();
    out
}

fn names(v: &serde_json::Value, folder: &Path) -> bool {
    match v {
        serde_json::Value::String(s) => Path::new(s).starts_with(folder),
        serde_json::Value::Array(a) => a.iter().any(|x| names(x, folder)),
        serde_json::Value::Object(o) => o.values().any(|x| names(x, folder)),
        _ => false,
    }
}

impl Adapter for Strata {
    /// AI4b decision 5: Gimbal can't set its size, so it isn't calibrated.
    fn calibration(&self) -> super::Calib {
        super::Calib::NotOffered("Strata manages its own memory")
    }

    fn id(&self) -> EngineId {
        EngineId::Strata
    }

    fn find(&self, sys: &Sys) -> EngineState {
        let Some(version) = appimage_version(&sys.apps_json) else {
            return EngineState::missing(EngineId::Strata);
        };
        let mut st = EngineState::missing(EngineId::Strata);
        st.installed = true;
        st.version = version;
        st.place = data_dir(sys);
        for port in ports(sys) {
            let base = format!("http://127.0.0.1:{port}");
            if sys
                .http
                .request("GET", &format!("{base}/health"), None, ASK)
                .is_some_and(|(s, _)| s == 200)
            {
                st.running = true;
                st.address = Some(base);
                break;
            }
        }
        st
    }

    fn stores(&self, sys: &Sys, state: &EngineState) -> Vec<PathBuf> {
        if !state.installed {
            return Vec::new();
        }
        data_dir(sys)
            .and_then(|d| models_dir(&d))
            .into_iter()
            .collect()
    }

    fn models(&self, sys: &Sys, state: &EngineState) -> Vec<Registered> {
        if !state.installed {
            return Vec::new();
        }
        let Some(dir) = data_dir(sys).and_then(|d| models_dir(&d)) else {
            return Vec::new();
        };
        let served: Vec<String> = match &state.address {
            Some(a) if state.running => sys
                .get_json(&format!("{a}/v1/models"), ASK)
                .and_then(|v| {
                    Some(
                        v.get("data")?
                            .as_array()?
                            .iter()
                            .filter_map(|m| m.get("id")?.as_str().map(str::to_lowercase))
                            .collect(),
                    )
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut out = Vec::new();
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .collect();
        entries.sort();
        for folder in entries {
            let size = crate::scan::folder_size(&folder);
            // An empty folder (Strata makes one before a download) isn't a
            // model yet.
            if size == 0 {
                continue;
            }
            let name = folder
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let configs = configs_for(sys, &folder);
            let mut files = vec![folder.clone()];
            files.extend(configs.iter().cloned());
            let loaded = served.iter().any(|id| id.contains(&name.to_lowercase()));
            out.push(Registered {
                model: Model {
                    key: format!("strata:{}", folder.display()),
                    name: crate::quant::clean_name(&name),
                    format: Format::Strata,
                    folder: folder.clone(),
                    main: folder.clone(),
                    files: files.clone(),
                    size,
                    bits: crate::quant::tag_in(&name).map(|t| t.1),
                    quant: None,
                    context: None,
                    trained_context: None,
                    engines: vec![EngineId::Strata],
                    registered: vec![Registration {
                        engine: EngineId::Strata,
                        name: name.clone(),
                    }],
                    loaded,
                    problem: None,
                    drive: None,
                    found_in: dir.clone(),
                    hf_repo: None,
                    offline: false,
                    aliases: Vec::new(),
                },
                claims: files,
            });
        }
        out
    }

    /// Strata manages itself (AI4 decision 6): it has no way to load or
    /// unload from outside, so the director forwards to it only when it has
    /// the model loaded already.
    fn load(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        _context: u64,
        _place: &super::Place,
    ) -> Result<super::Loaded, String> {
        let name = model
            .registered_with(EngineId::Strata)
            .unwrap_or(&model.name)
            .to_lowercase();
        let address = state.address.clone().filter(|_| state.running);
        let served = self.loaded(sys, state);
        match (
            address,
            served
                .iter()
                .find(|l| l.name.to_lowercase().contains(&name)),
        ) {
            (Some(address), Some(l)) => Ok(super::Loaded {
                address,
                engine_name: l.name.clone(),
                unit: None,
                key: None,
            }),
            _ => Err(STRATA_FIRST.into()),
        }
    }

    fn unload_loaded(
        &self,
        _sys: &Sys,
        _state: &EngineState,
        _model: &Model,
        _loaded: &super::Loaded,
    ) -> Result<(), String> {
        Err("Strata manages its own models: stop it in Strata.".into())
    }

    /// `GET /v1/models` on its address.
    fn loaded(&self, sys: &Sys, state: &EngineState) -> Vec<super::Live> {
        let Some(a) = state.address.as_deref().filter(|_| state.running) else {
            return Vec::new();
        };
        sys.get_json(&format!("{a}/v1/models"), ASK)
            .and_then(|v| {
                Some(
                    v.get("data")?
                        .as_array()?
                        .iter()
                        .filter_map(|m| m.get("id")?.as_str())
                        .map(|id| super::Live {
                            name: id.to_string(),
                            address: a.to_string(),
                            unit: None,
                        })
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    fn estimate(&self, _model: &Model, _context: u64) -> Option<u64> {
        None
    }

    fn context_fixed(&self) -> Option<&'static str> {
        Some("Context set in Strata")
    }

    fn unload(&self, _sys: &Sys, _state: &EngineState, model: &Model) -> Result<(), String> {
        if model.loaded {
            Err("Strata is using it now and has no way for Gimbal to unload it. Stop it in Strata, then remove it.".into())
        } else {
            Ok(())
        }
    }

    /// Its folder and the configs that name it, as plain files.
    fn plan(&self, sys: &Sys, _state: &EngineState, model: &Model) -> Option<Result<Plan, String>> {
        let Some(dir) = data_dir(sys).and_then(|d| models_dir(&d)) else {
            return Some(Err("Strata's models folder isn't there.".into()));
        };
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let folder = real(&model.main);
        if folder == real(&dir) || !folder.starts_with(real(&dir)) {
            return Some(Err(
                "It isn't in Strata's models folder, so Gimbal won't delete it.".into(),
            ));
        }
        let mut items = vec![Item {
            path: model.main.clone(),
            bytes: crate::scan::folder_size(&model.main),
        }];
        for c in configs_for(sys, &model.main) {
            let bytes = std::fs::metadata(&c).map(|m| m.len()).unwrap_or(0);
            items.push(Item { path: c, bytes });
        }
        let total = items.iter().map(|i| i.bytes).sum();
        Some(Ok(Plan {
            name: model.name.clone(),
            items,
            total,
            keeps: Vec::new(),
            how: How::Files,
            later: false,
            parts: Vec::new(),
            item_words: Vec::new(),
            also: Vec::new(),
            whole: false,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use crate::sys::Recorded;

    #[test]
    fn strata_from_apps_json_its_data_folder_and_configs() {
        let root = std::env::temp_dir().join(format!("gimbal-ai-strata-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = Dirs::under(&root);
        let apps = root.join("apps.json");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            &apps,
            r#"{"appimages":[{"id":"Strata","name":"Strata","version":"0.2.30"}]}"#,
        )
        .unwrap();
        let data = root.join("Documents/Strata");
        std::fs::create_dir_all(data.join("Models/ling-3.2-air")).unwrap();
        std::fs::create_dir_all(data.join("Models/qwen3.6-q4")).unwrap();
        std::fs::write(data.join("Models/qwen3.6-q4/model.gguf"), b"weights").unwrap();
        std::os::unix::fs::symlink("Models", data.join("models")).unwrap();
        let settings = dirs.data_home.join("strata");
        std::fs::create_dir_all(settings.join("install")).unwrap();
        std::fs::write(
            settings.join("app-settings.json"),
            format!(r#"{{"data_dir": "{}"}}"#, data.display()),
        )
        .unwrap();
        std::fs::write(
            settings.join("install/qwen.json"),
            format!(
                r#"{{"model": {{"path": "{}/Models/qwen3.6-q4/model.gguf"}}}}"#,
                data.display()
            ),
        )
        .unwrap();
        std::fs::write(
            settings.join("install/other.json"),
            r#"{"model": "/elsewhere"}"#,
        )
        .unwrap();
        let r = Recorded::new(&root.join("rec"));
        std::fs::create_dir_all(root.join("rec")).unwrap();
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: apps,
        };
        let st = Strata.find(&sys);
        assert!(st.installed && !st.running);
        assert_eq!(st.version.as_deref(), Some("0.2.30"));
        assert!(r.calls().is_empty(), "no launch file: no port asked");
        let ms = Strata.models(&sys, &st);
        assert_eq!(ms.len(), 1, "the empty ling folder isn't a model");
        let m = &ms[0].model;
        assert_eq!(m.name, "qwen3.6");
        assert_eq!(m.bits, Some(4));
        let plan = Strata.plan(&sys, &st, m).unwrap().unwrap();
        let listed: Vec<PathBuf> = plan.items.iter().map(|i| i.path.clone()).collect();
        assert_eq!(
            listed,
            vec![
                data.join("Models/qwen3.6-q4"),
                settings.join("install/qwen.json")
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
