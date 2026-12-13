// SPDX-License-Identifier: GPL-3.0-or-later
//! LM Studio (nixpkgs `lmstudio`, which puts `lms` on the PATH): its models
//! are plain files under its models folder (`~/.lmstudio/models`, or the
//! folder its settings name), found by the folder scan. What's loaded comes
//! from `lms ps --json` while its server answers (127.0.0.1:1234);
//! `lms unload` unloads. Removing is removing the files: LM Studio lists its
//! folder again when it's next opened.

use std::path::{Path, PathBuf};

use super::{ASK, Adapter, EngineState, QUICK, program_version};
use crate::model::{EngineId, Model};
use crate::sys::Sys;

pub struct LmStudio;

pub const ADDRESS: &str = "http://127.0.0.1:1234";

/// LM Studio's models folder: its settings' `downloadsFolder`, else
/// `~/.lmstudio/models`.
pub fn models_folder(home: &Path) -> PathBuf {
    std::fs::read_to_string(home.join(".lmstudio/settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("downloadsFolder")?.as_str().map(PathBuf::from))
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".lmstudio/models"))
}

/// `lms ps --json`: (identifier, file) for each loaded model.
fn loaded(sys: &Sys, state: &EngineState) -> Vec<(String, PathBuf)> {
    if !state.running {
        return Vec::new();
    }
    let Some(program) = state.place.as_deref() else {
        return Vec::new();
    };
    let folder = models_folder(&sys.dirs.home);
    let Some(o) = sys.run.run(program, &["ps", "--json"], QUICK) else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&o.stdout) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|i| {
            let id = i.get("identifier")?.as_str()?.to_string();
            let p = PathBuf::from(i.get("path")?.as_str()?);
            Some((id, if p.is_absolute() { p } else { folder.join(p) }))
        })
        .collect()
}

fn loaded_ids(sys: &Sys, state: &EngineState) -> Vec<String> {
    loaded(sys, state).into_iter().map(|(id, _)| id).collect()
}

impl Adapter for LmStudio {
    /// LM Studio's docs don't say whether `lms ps --json` tells where a
    /// model's layers went, so Quick gives only the size that loads at all
    /// (AI4b step 0, from its documentation).
    fn calibration(&self) -> super::Calib {
        super::Calib::Loads {
            placement: false,
            probe: false,
        }
    }

    fn id(&self) -> EngineId {
        EngineId::LmStudio
    }

    fn find(&self, sys: &Sys) -> EngineState {
        let Some(program) = sys.run.find("lms") else {
            return EngineState::missing(EngineId::LmStudio);
        };
        let mut st = EngineState::missing(EngineId::LmStudio);
        st.installed = true;
        st.version = program_version(sys, &program, &["version"]);
        st.place = Some(program);
        st.address = Some(ADDRESS.into());
        st.running = sys
            .http
            .request("GET", &format!("{ADDRESS}/api/v0/models"), None, ASK)
            .is_some_and(|(s, _)| s == 200);
        st
    }

    fn stores(&self, sys: &Sys, state: &EngineState) -> Vec<PathBuf> {
        if state.installed {
            vec![models_folder(&sys.dirs.home)]
        } else {
            Vec::new()
        }
    }

    fn loaded_files(&self, sys: &Sys, state: &EngineState) -> Vec<PathBuf> {
        loaded(sys, state).into_iter().map(|(_, p)| p).collect()
    }

    fn load(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        context: u64,
        place: &super::Place,
    ) -> Result<super::Loaded, String> {
        director_load(sys, state, model, context, place)
    }

    fn unload_loaded(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        loaded: &super::Loaded,
    ) -> Result<(), String> {
        let program = state.place.as_deref().ok_or("LM Studio isn't installed.")?;
        if !loaded.engine_name.is_empty() && loaded_ids(sys, state).contains(&loaded.engine_name) {
            let o = sys
                .run
                .run(program, &["unload", &loaded.engine_name], QUICK * 6)
                .ok_or("lms couldn't run.")?;
            return if o.ok {
                Ok(())
            } else {
                Err(format!("LM Studio couldn't unload it: {}", o.reason()))
            };
        }
        self.unload(sys, state, model)
    }

    fn loaded(&self, sys: &Sys, state: &EngineState) -> Vec<super::Live> {
        loaded(sys, state)
            .into_iter()
            .map(|(id, _)| super::Live {
                name: id,
                address: ADDRESS.into(),
                unit: None,
            })
            .collect()
    }

    fn unload(&self, sys: &Sys, state: &EngineState, model: &Model) -> Result<(), String> {
        let Some((id, _)) = loaded(sys, state)
            .into_iter()
            .find(|(_, p)| model.files.contains(p) || p.starts_with(&model.main))
        else {
            return Ok(());
        };
        let program = state.place.as_deref().ok_or("LM Studio isn't installed.")?;
        let o = sys
            .run
            .run(program, &["unload", &id], QUICK * 6)
            .ok_or("lms couldn't run.")?;
        if o.ok {
            Ok(())
        } else {
            Err(format!("LM Studio couldn't unload it: {}", o.reason()))
        }
    }
}

/// The model's key for `lms load`: its folder under LM Studio's models
/// folder (`publisher/repo`), else its file's path.
pub fn load_key(home: &Path, m: &Model) -> String {
    let folder = models_folder(home);
    m.main
        .parent()
        .and_then(|p| p.strip_prefix(&folder).ok())
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| m.main.display().to_string())
}

/// The director's (AI4), from LM Studio's documentation (it isn't installed
/// on Kyle's desktop; fixture tests only): `lms server start` when its
/// server doesn't answer, then `lms load KEY --context-length CTX
/// --identifier NAME -y`; `lms unload NAME`; `lms ps --json` for what's
/// loaded.
pub fn director_load(
    sys: &Sys,
    state: &EngineState,
    model: &Model,
    context: u64,
    place: &super::Place,
) -> Result<super::Loaded, String> {
    let program = state.place.as_deref().ok_or("LM Studio isn't installed.")?;
    if !state.running {
        let o = sys
            .run
            .run(program, &["server", "start"], QUICK * 6)
            .ok_or("lms couldn't run.")?;
        if !o.ok {
            return Err(format!("LM Studio's server didn't start: {}", o.reason()));
        }
    }
    let key = load_key(&sys.dirs.home, model);
    let ctx = context.to_string();
    let o = sys
        .run
        .run(
            program,
            &[
                "load",
                &key,
                "--context-length",
                &ctx,
                "--identifier",
                &place.name,
                "-y",
            ],
            place.timeout,
        )
        .ok_or("lms couldn't run.")?;
    if !o.ok {
        return Err(format!("LM Studio couldn't load it: {}", o.reason()));
    }
    Ok(super::Loaded {
        address: ADDRESS.into(),
        engine_name: place.name.clone(),
        unit: None,
        key: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use crate::sys::Recorded;

    #[test]
    fn director_load_starts_the_server_and_loads_with_the_context() {
        let root = std::env::temp_dir().join(format!("gimbal-ai4-lms-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let r = Recorded::new(&root.join("rec"));
        std::fs::create_dir_all(&r.root).unwrap();
        r.install("lms");
        r.answer("lms version", "lms - LM Studio CLI v0.4.28\n");
        r.answer(
            "lms server start",
            "Success! Server is now running on port 1234\n",
        );
        r.answer(
            "lms load qwen/Qwen3-8B-GGUF --context-length 32768 --identifier qwen3-8b-q4 -y",
            "Model loaded successfully\n",
        );
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: root.join("none"),
        };
        let st = LmStudio.find(&sys);
        assert!(!st.running);
        let mut m = Model::stub("path:x");
        m.main = root.join(".lmstudio/models/qwen/Qwen3-8B-GGUF/Qwen3-8B-Q4_K_M.gguf");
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
        let l = LmStudio.load(&sys, &st, &m, 32_768, &place).unwrap();
        assert_eq!(l.engine_name, "qwen3-8b-q4");
        let calls = r.calls();
        assert!(
            calls.contains(&"run lms server start".to_string()),
            "{calls:?}"
        );
        assert!(calls.contains(
            &"run lms load qwen/Qwen3-8B-GGUF --context-length 32768 --identifier qwen3-8b-q4 -y"
                .to_string()
        ));
        // AI4b: a calibration load is a load at that size; LM Studio doesn't
        // say where the layers went, so it only "fits"; one that fails is
        // too big.
        let t = LmStudio
            .test_load(&sys, &st, &m, Some(32_768), &place)
            .unwrap();
        assert_eq!(t.outcome, crate::calibration::Outcome::Fits);
        let e = LmStudio
            .test_load(&sys, &st, &m, Some(1_048_576), &place)
            .unwrap_err();
        assert!(e.too_big, "{e:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_store_what_is_loaded_and_unload() {
        let root = std::env::temp_dir().join(format!("gimbal-ai-lms-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let r = Recorded::new(&root);
        r.install("lms");
        r.answer("lms version", "lms - LM Studio CLI v0.4.28\n");
        r.http_answer("GET /api/v0/models", r#"{"data":[]}"#);
        r.answer(
            "lms ps --json",
            r#"[{"identifier":"qwen3-8b","path":"lmstudio-community/Qwen3-8B-GGUF/Qwen3-8B-Q4_K_M.gguf"}]"#,
        );
        r.answer("lms unload qwen3-8b", "Model unloaded.\n");
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: PathBuf::new(),
        };
        let st = LmStudio.find(&sys);
        assert!(st.running);
        assert_eq!(st.version.as_deref(), Some("0.4.28"));
        let store = root.join(".lmstudio/models");
        assert_eq!(LmStudio.stores(&sys, &st), vec![store.clone()]);
        let f = store.join("lmstudio-community/Qwen3-8B-GGUF/Qwen3-8B-Q4_K_M.gguf");
        assert_eq!(LmStudio.loaded_files(&sys, &st), vec![f.clone()]);
        let mut m = Model::stub("k");
        m.files = vec![f];
        LmStudio.unload(&sys, &st, &m).unwrap();
        assert!(r.calls().contains(&"run lms unload qwen3-8b".to_string()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
