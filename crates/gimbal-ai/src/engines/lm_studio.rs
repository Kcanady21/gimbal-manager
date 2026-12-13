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

impl Adapter for LmStudio {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use crate::sys::Recorded;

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
