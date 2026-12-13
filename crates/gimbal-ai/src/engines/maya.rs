// SPDX-License-Identifier: GPL-3.0-or-later
//! Project Maya, through `gimbal-maya` (gimbal-nix): its models with
//! `gimbal-maya models`, removal with `gimbal-maya delete-plan` and
//! `gimbal-maya delete`, which run Maya's own `serve/models.py` (its
//! `delete_plan()` keeps files another model or a drafter uses). Gimbal
//! never reimplements that logic.
//!
//! Until the system has the `gimbal-maya` with those subcommands, Maya's
//! configs are read directly so its models still show, and Remove says it
//! needs a Gimbal OS update.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::{Adapter, EngineState, QUICK, Registered, Removed};
use crate::model::{EngineId, Format, Model, Problem, Registration};
use crate::remove::{How, Item, Plan};
use crate::sys::Sys;

pub struct Maya;

pub const PROGRAM: &str = "gimbal-maya";

/// What Remove says while the system's `gimbal-maya` is older than AI2.
pub const NEEDS_UPDATE: &str =
    "Needs a Gimbal OS update: this version of Gimbal OS can't remove Project Maya's models yet.";

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Listing {
    pub version: Option<String>,
    pub running: bool,
    pub models: Vec<Entry>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Entry {
    /// Maya's API name for it (`maya-qwen4-fitq-4.0bpw`).
    pub name: String,
    /// The config's `model_name` (`qwen4-35b-a3b`).
    pub model: String,
    pub quant: String,
    pub folder: Option<PathBuf>,
    pub pack: Option<PathBuf>,
    pub context: Option<u64>,
    pub trained_context: Option<u64>,
    pub bytes: Option<u64>,
    /// The files it runs from.
    pub files: Vec<PathBuf>,
    pub running: bool,
    pub ok: Option<bool>,
    pub missing: Option<String>,
}

/// Bits from Maya's quant names: "FITQ-4.0bpw" → 4, "UD-Q4_K_XL" → 4.
pub fn bits_of(quant: &str) -> Option<u8> {
    if let Some((num, _)) = quant.to_ascii_lowercase().split_once("bpw") {
        let digits: String = num
            .trim_end()
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if let Ok(f) = digits.parse::<f64>() {
            return u8::try_from(f.round() as i64).ok();
        }
    }
    crate::quant::tag_in(quant).map(|t| t.1)
}

fn to_model(e: &Entry) -> Registered {
    let folder = e
        .folder
        .clone()
        .or_else(|| {
            e.pack
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf))
        })
        .unwrap_or_default();
    let shown = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            if e.model.is_empty() {
                e.name.clone()
            } else {
                e.model.clone()
            }
        });
    let mut files: Vec<PathBuf> = vec![folder.clone()];
    files.extend(e.files.iter().filter(|f| !f.starts_with(&folder)).cloned());
    let problem = match (e.ok, &e.missing) {
        (Some(false), Some(why)) => Some(Problem::Engine(why.clone())),
        _ => None,
    };
    let model = Model {
        key: format!("maya:{}", e.name),
        name: shown,
        format: Format::Maya,
        folder: folder.clone(),
        main: folder.clone(),
        files: files.clone(),
        size: e.bytes.unwrap_or_else(|| crate::scan::folder_size(&folder)),
        bits: bits_of(&e.quant),
        quant: (!e.quant.is_empty()).then(|| e.quant.clone()),
        context: e.context,
        trained_context: e.trained_context,
        engines: vec![EngineId::Maya],
        registered: vec![Registration {
            engine: EngineId::Maya,
            name: e.name.clone(),
        }],
        loaded: e.running,
        problem,
        drive: None,
        found_in: folder.parent().map(Path::to_path_buf).unwrap_or_default(),
        hf_repo: None,
        offline: false,
    };
    Registered {
        model,
        claims: files,
    }
}

/// Maya's clone, where its model configs are.
fn clone_dir(sys: &Sys) -> PathBuf {
    sys.dirs.data_home.join("gimbal-maya/project-maya")
}

/// Before AI2's `gimbal-maya models`: the configs as they are, read only
/// for showing (no deletion logic here).
pub fn from_configs(clone: &Path) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(clone) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("maya-")
            && name.ends_with(".json")
            && !name.ends_with(".shared-settings.json"))
        {
            continue;
        }
        let Some(v) = std::fs::read_to_string(e.path())
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            continue;
        };
        let args: Vec<String> = v
            .get("args")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let flag = |f: &str| {
            args.iter()
                .position(|a| a == f)
                .and_then(|i| args.get(i + 1).cloned())
        };
        let inst = v.get("installer");
        let folder = inst
            .and_then(|i| i.get("model_dir"))
            .and_then(|d| d.as_str())
            .map(PathBuf::from);
        let files: Vec<PathBuf> = args
            .iter()
            .filter(|a| a.starts_with('/'))
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .collect();
        out.push(Entry {
            name: name.trim_end_matches(".json").to_string(),
            model: v
                .get("model_name")
                .and_then(|m| m.as_str())
                .unwrap_or_default()
                .to_string(),
            quant: inst
                .and_then(|i| i.get("quant"))
                .and_then(|q| q.as_str())
                .unwrap_or_default()
                .to_string(),
            folder,
            pack: flag("--model").map(PathBuf::from),
            context: flag("--max-context").and_then(|c| c.parse().ok()),
            trained_context: None,
            bytes: None,
            files,
            running: false,
            ok: None,
            missing: None,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Before AI2's `gimbal-maya models`: the release gimbal-maya recorded, and
/// whether Maya's own server answers on its config's port. (`gimbal-maya
/// status` would ask GitHub for the latest release every time.)
fn without_listing(sys: &Sys) -> (Option<String>, bool, Option<String>) {
    let version = std::fs::read_to_string(sys.dirs.config_home.join("gimbal-maya/settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("version")?.as_str().map(str::to_string));
    let port = std::fs::read_dir(clone_dir(sys))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("maya-") && n.ends_with(".json") && !n.ends_with(".shared-settings.json")
        })
        .find_map(|e| {
            std::fs::read_to_string(e.path())
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| v.get("port")?.as_u64())
        });
    let Some(port) = port else {
        return (version, false, None);
    };
    let base = format!("http://127.0.0.1:{port}");
    let up = sys
        .http
        .request("GET", &format!("{base}/status"), None, super::ASK)
        .is_some_and(|(s, _)| s == 200);
    (version, up, Some(base))
}

fn listing(state: &EngineState) -> Option<Listing> {
    state
        .raw
        .as_deref()
        .and_then(|r| serde_json::from_str(r).ok())
}

impl Adapter for Maya {
    fn id(&self) -> EngineId {
        EngineId::Maya
    }

    fn find(&self, sys: &Sys) -> EngineState {
        let Some(program) = sys.run.find(PROGRAM) else {
            return EngineState::missing(EngineId::Maya);
        };
        let mut st = EngineState::missing(EngineId::Maya);
        st.installed = true;
        st.place = Some(program.clone());
        // One local call: no network (`status` asks GitHub).
        if let Some(o) = sys.run.run(&program, &["models"], Duration::from_secs(30))
            && o.ok
            && let Ok(l) = serde_json::from_str::<Listing>(&o.stdout)
        {
            st.version = l.version.clone();
            st.running = l.running;
            st.raw = Some(o.stdout);
            return st;
        }
        // An older gimbal-maya.
        let (v, up, address) = without_listing(sys);
        st.version = v;
        st.running = up;
        st.address = address;
        st
    }

    fn models(&self, sys: &Sys, state: &EngineState) -> Vec<Registered> {
        if !state.installed {
            return Vec::new();
        }
        let entries = match listing(state) {
            Some(l) => l.models,
            None => from_configs(&clone_dir(sys)),
        };
        entries.iter().map(to_model).collect()
    }

    /// Maya runs one model: unloading it is stopping Maya.
    fn unload(&self, sys: &Sys, state: &EngineState, model: &Model) -> Result<(), String> {
        if !model.loaded {
            return Ok(());
        }
        let program = state
            .place
            .as_deref()
            .ok_or("Project Maya isn't installed.")?;
        let o = sys
            .run
            .run(program, &["stop"], Duration::from_secs(120))
            .ok_or("gimbal-maya couldn't run.")?;
        if o.ok {
            Ok(())
        } else {
            Err(format!("Maya couldn't be stopped: {}", o.reason()))
        }
    }

    fn plan(&self, sys: &Sys, state: &EngineState, model: &Model) -> Option<Result<Plan, String>> {
        Some((|| {
            let name = model
                .registered_with(EngineId::Maya)
                .ok_or("It isn't one of Maya's models.")?;
            if listing(state).is_none() {
                return Err(NEEDS_UPDATE.to_string());
            }
            let program = state
                .place
                .as_deref()
                .ok_or("Project Maya isn't installed.")?;
            let o = sys
                .run
                .run(program, &["delete-plan", name], QUICK * 6)
                .ok_or("gimbal-maya couldn't run.")?;
            if !o.ok {
                if o.stderr.contains("unknown command") {
                    return Err(NEEDS_UPDATE.to_string());
                }
                return Err(o.reason());
            }
            plan_from(&model.name, &o.stdout)
        })())
    }

    fn remove(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        plan: &Plan,
    ) -> Result<Removed, String> {
        let name = model
            .registered_with(EngineId::Maya)
            .ok_or("It isn't one of Maya's models.")?;
        let program = state
            .place
            .as_deref()
            .ok_or("Project Maya isn't installed.")?;
        let o = sys
            .run
            .run(program, &["delete", name], Duration::from_secs(600))
            .ok_or("gimbal-maya couldn't run.")?;
        if !o.ok {
            return Err(o.reason());
        }
        let freed = serde_json::from_str::<serde_json::Value>(&o.stdout)
            .ok()
            .and_then(|v| v.get("freed").and_then(serde_json::Value::as_u64))
            .unwrap_or(plan.total);
        Ok(Removed {
            gone: plan
                .items
                .iter()
                .map(|i| (i.path.clone(), i.bytes))
                .collect(),
            freed,
        })
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct DeletePlan {
    ok: bool,
    why: Option<String>,
    items: Vec<PlanItem>,
    bytes: u64,
    shared: Vec<Shared>,
    kept: Vec<String>,
    linked: u64,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct PlanItem {
    path: PathBuf,
    bytes: u64,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct Shared {
    path: PathBuf,
    users: Vec<String>,
}

/// Maya's own `delete_plan()` answer as the dialog's plan.
pub fn plan_from(name: &str, json: &str) -> Result<Plan, String> {
    let p: DeletePlan =
        serde_json::from_str(json).map_err(|_| "Maya's answer couldn't be read.".to_string())?;
    if !p.ok {
        return Err(p
            .why
            .map(|w| format!("Maya won't delete it: {w}."))
            .unwrap_or_else(|| "Maya won't delete it.".into()));
    }
    let mut keeps: Vec<String> = p
        .shared
        .iter()
        .map(|s| {
            let users: Vec<String> = s
                .users
                .iter()
                .map(|u| u.trim_end_matches(".json").to_string())
                .collect();
            format!(
                "{} stays: Maya's {} uses it too.",
                s.path.display(),
                users.join(" and ")
            )
        })
        .collect();
    keeps.extend(p.kept);
    if p.linked > 0 {
        keeps.push("Some of these files have other links, so their space comes back only when those go too.".into());
    }
    Ok(Plan {
        name: name.to_string(),
        items: p
            .items
            .into_iter()
            .map(|i| Item {
                path: i.path,
                bytes: i.bytes,
            })
            .collect(),
        total: p.bytes,
        keeps,
        how: How::Engine(EngineId::Maya),
        later: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use crate::sys::Recorded;

    /// `gimbal-maya models` on Kyle's desktop, Dec 12 (Part B's answer).
    pub const MODELS: &str = r#"{"version": "v1.2.11", "running": false, "models": [
      {"name": "maya-qwen4-fitq-4.0bpw", "model": "qwen4-35b-a3b", "quant": "FITQ-4.0bpw",
       "folder": "/home/kyle/Maya-models/Qwen4-35B-A3B",
       "pack": "/home/kyle/Maya-models/Qwen4-35B-A3B/Qwen4-35B-A3B-FITQ-4.0bpw",
       "context": 1048576, "trained_context": 1048576, "bytes": 31097182226,
       "files": ["/home/kyle/Maya-models/Qwen4-35B-A3B/Qwen4-35B-A3B-FITQ-4.0bpw/model.fitq",
                 "/home/kyle/Maya-models/refusal-directions/Qwen4-35B-A3B-refusal-direction.gguf"],
       "running": false, "ok": true, "missing": null}]}"#;

    /// Maya's `delete_plan()` for it (Dec 12, read-only).
    pub const PLAN: &str = r#"{"ok": true, "why": null, "items": [{"path": "/home/kyle/Maya-models/Qwen4-35B-A3B",
      "what": "folder", "bytes": 31097182226, "linked": 0}], "bytes": 31097182226,
      "folder": "/home/kyle/Maya-models/Qwen4-35B-A3B", "gguf": 1, "pack": true, "vision": true,
      "drafter": null, "drafter_users": [], "shared": [], "linked": 0, "kept": []}"#;

    fn sys<'a>(r: &'a Recorded, dirs: &'a Dirs) -> Sys<'a> {
        Sys {
            run: r,
            http: r,
            dirs,
            apps_json: PathBuf::from("/nonexistent"),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gimbal-ai-maya-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn mayas_models_from_its_own_listing() {
        let root = scratch("list");
        let r = Recorded::new(&root);
        r.install("gimbal-maya");
        r.answer("gimbal-maya models", MODELS);
        let dirs = Dirs::under(&root);
        let sys = sys(&r, &dirs);
        let st = Maya.find(&sys);
        assert!(st.installed && !st.running);
        assert_eq!(st.version.as_deref(), Some("v1.2.11"));
        let ms = Maya.models(&sys, &st);
        assert_eq!(ms.len(), 1);
        let m = &ms[0].model;
        assert_eq!(m.name, "Qwen4-35B-A3B");
        assert_eq!(m.size_line(), "4-bit, 31 GB");
        assert_eq!(m.context_line().as_deref(), Some("1M context"));
        assert_eq!(
            m.registered_with(EngineId::Maya),
            Some("maya-qwen4-fitq-4.0bpw")
        );
        assert!(
            ms[0]
                .claims
                .iter()
                .any(|c| c.ends_with("refusal-directions/Qwen4-35B-A3B-refusal-direction.gguf"))
        );
        assert!(
            !r.calls().iter().any(|c| c.contains("status")),
            "no network question"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_uses_mayas_own_plan_and_delete() {
        let root = scratch("rm");
        let r = Recorded::new(&root);
        r.install("gimbal-maya");
        r.answer("gimbal-maya models", MODELS);
        r.answer("gimbal-maya delete-plan maya-qwen4-fitq-4.0bpw", PLAN);
        r.answer(
            "gimbal-maya delete maya-qwen4-fitq-4.0bpw",
            r#"{"deleted": "maya-qwen4-fitq-4.0bpw.json", "freed": 31097182226, "files": true}"#,
        );
        let dirs = Dirs::under(&root);
        let sys = sys(&r, &dirs);
        let st = Maya.find(&sys);
        let m = Maya.models(&sys, &st).remove(0).model;
        let plan = Maya.plan(&sys, &st, &m).unwrap().unwrap();
        assert_eq!(plan.how, How::Engine(EngineId::Maya));
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.total, 31_097_182_226);
        let done = Maya.remove(&sys, &st, &m, &plan).unwrap();
        assert_eq!(done.freed, 31_097_182_226);
        assert!(
            r.calls()
                .contains(&"run gimbal-maya delete maya-qwen4-fitq-4.0bpw".to_string())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_maya_keeps_is_said() {
        let plan = plan_from(
            "Ling",
            r#"{"ok": true, "items": [{"path": "/m/Ling/pack", "bytes": 10}], "bytes": 10,
                "shared": [{"path": "/m/dflash2/d.pack", "what": "drafter", "users": ["maya-qwen.json"]}],
                "kept": ["Your own model files in /m/x stay."], "linked": 0}"#,
        )
        .unwrap();
        assert_eq!(
            plan.keeps[0],
            "/m/dflash2/d.pack stays: Maya's maya-qwen uses it too."
        );
        assert_eq!(plan.keeps[1], "Your own model files in /m/x stay.");
        let no = plan_from(
            "x",
            r#"{"ok": false, "why": "Maya's setup did not download this model's files"}"#,
        );
        assert!(no.unwrap_err().contains("did not download"));
    }

    /// The system's gimbal-maya is older than AI2: rows still show (from
    /// the configs), Remove says Gimbal OS needs updating.
    #[test]
    fn an_older_gimbal_maya_shows_rows_and_needs_an_update_to_remove() {
        let root = scratch("old");
        let dirs = Dirs::under(&root);
        let clone = dirs.data_home.join("gimbal-maya/project-maya");
        std::fs::create_dir_all(&clone).unwrap();
        std::fs::write(
            clone.join("maya-qwen4-fitq-4.0bpw.json"),
            r#"{"model_name": "qwen4-35b-a3b", "port": 8080, "args": ["--serve", "--max-context", "1048576"],
                "installer": {"quant": "FITQ-4.0bpw", "model_dir": "/home/kyle/Maya-models/Qwen4-35B-A3B"}}"#,
        )
        .unwrap();
        let cfg = dirs.config_home.join("gimbal-maya");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(
            cfg.join("settings.json"),
            r#"{"models": "/home/kyle/Maya-models", "version": "v1.2.11"}"#,
        )
        .unwrap();
        let r = Recorded::new(&root);
        r.install("gimbal-maya");
        let sys = sys(&r, &dirs);
        let st = Maya.find(&sys);
        assert_eq!(st.version.as_deref(), Some("v1.2.11"));
        assert!(!st.running);
        assert!(
            !r.calls().iter().any(|c| c == "run gimbal-maya status"),
            "no GitHub question"
        );
        assert!(
            r.calls()
                .iter()
                .any(|c| c == "http GET http://127.0.0.1:8080/status ")
        );
        let ms = Maya.models(&sys, &st);
        assert_eq!(ms[0].model.name, "Qwen4-35B-A3B");
        assert_eq!(ms[0].model.context, Some(1_048_576));
        assert_eq!(
            Maya.plan(&sys, &st, &ms[0].model).unwrap().unwrap_err(),
            NEEDS_UPDATE
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bits_from_mayas_names() {
        assert_eq!(bits_of("FITQ-4.0bpw"), Some(4));
        assert_eq!(bits_of("EXL3 3.5 bpw"), Some(4));
        assert_eq!(bits_of("UD-Q6_K_XL"), Some(6));
        assert_eq!(bits_of("Maya-XS"), None);
    }
}
