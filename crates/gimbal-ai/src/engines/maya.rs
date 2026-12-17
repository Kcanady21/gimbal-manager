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
        // Maya's own model name (`qwen4-35b-a3b`) is a name clients use.
        aliases: if e.model.is_empty() {
            Vec::new()
        } else {
            vec![e.model.clone()]
        },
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

/// Maya's config file for `name` in its clone.
fn config(sys: &Sys, name: &str) -> Option<serde_json::Value> {
    let p = clone_dir(sys).join(format!("{}.json", name.trim_end_matches(".json")));
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

/// Where Maya answers for a config: 127.0.0.1 and its port (8080 out of the
/// box).
fn address_of(cfg: Option<&serde_json::Value>) -> String {
    let port = cfg
        .and_then(|c| c.get("port")?.as_u64())
        .filter(|p| *p > 0 && *p < 65536)
        .unwrap_or(8080);
    format!("http://127.0.0.1:{port}")
}

/// Every address Maya's configs name.
fn addresses(sys: &Sys) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in std::fs::read_dir(clone_dir(sys))
        .into_iter()
        .flatten()
        .flatten()
    {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("maya-") && n.ends_with(".json") && !n.ends_with(".shared-settings.json") {
            let a = address_of(config(sys, &n).as_ref());
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    if out.is_empty() {
        out.push(address_of(None));
    }
    out
}

/// Maya's `GET /api/models`: the running config's file name, and whether
/// its engine is loaded.
fn running_config(sys: &Sys, base: &str) -> Option<(String, bool)> {
    let v = sys.get_json(&format!("{base}/api/models"), super::ASK)?;
    let running = v.get("running")?.as_str()?.to_string();
    let loaded = v.get("loaded").and_then(|l| l.as_bool()).unwrap_or(true);
    Some((running, loaded))
}

fn answers(sys: &Sys, base: &str) -> bool {
    sys.http
        .request("GET", &format!("{base}/status"), None, super::ASK)
        .is_some_and(|(s, _)| s == 200)
}

/// Maya's own unit's state (`gimbal-maya.service`).
fn unit_state(sys: &Sys) -> String {
    super::systemctl(sys, &["is-active", UNIT])
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default()
}

pub const UNIT: &str = "gimbal-maya.service";

/// Whether the system's gimbal-maya has `word` in its help (`start NAME`
/// and `--when-idle` came with AI4; an older one ignores what it doesn't
/// know).
fn supports(sys: &Sys, program: &Path, word: &str) -> bool {
    sys.run
        .run(program, &["help"], QUICK)
        .is_some_and(|o| o.stdout.contains(word))
}

/// What `load` says when the system's gimbal-maya has no `start NAME` yet.
pub const NEEDS_START: &str = "Needs a Gimbal OS update: this version of Gimbal OS can't start a chosen Project Maya model yet.";

impl Maya {
    /// `gimbal-maya stop --when-idle`: never SIGTERM Maya while it answers
    /// (the Nov 19 freeze). Exit 4: still answering after its wait. An
    /// older gimbal-maya ignores `--when-idle` (its `stop` stops at once),
    /// so with one of those the director waits for Maya's own idle first,
    /// then stops it.
    fn stop_when_idle(&self, sys: &Sys, program: &Path) -> Result<(), String> {
        if !supports(sys, program, "--when-idle") {
            let base = addresses(sys).into_iter().find(|b| answers(sys, b));
            if let Some(base) = base {
                let start = std::time::Instant::now();
                loop {
                    let idle = sys
                        .get_json(&format!("{base}/status"), super::ASK)
                        .is_some_and(|v| {
                            !v.get("busy").and_then(|b| b.as_bool()).unwrap_or(false)
                                && v.get("queued").and_then(|q| q.as_u64()).unwrap_or(0) == 0
                        });
                    if idle {
                        break;
                    }
                    if start.elapsed() > Duration::from_secs(120) {
                        return Err("The model in use didn't finish; try again. (Project Maya is still answering.)".into());
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
            let o = sys
                .run
                .run(program, &["stop"], Duration::from_secs(150))
                .ok_or("gimbal-maya couldn't run.")?;
            return if o.ok {
                Ok(())
            } else {
                Err(format!("Project Maya couldn't be stopped: {}", o.reason()))
            };
        }
        let o = sys
            .run
            .run(program, &["stop", "--when-idle"], Duration::from_secs(150))
            .ok_or("gimbal-maya couldn't run.")?;
        if o.ok {
            Ok(())
        } else {
            Err(format!(
                "The model in use didn't finish; try again. (Project Maya: {})",
                o.reason()
            ))
        }
    }

    /// Waits until Maya runs `file` with its engine loaded; Err when its
    /// unit failed (with the journal's last lines) or the time ran out.
    fn wait_running(
        &self,
        sys: &Sys,
        base: &str,
        file: &str,
        place: &super::Place,
        ours: bool,
    ) -> Result<(), String> {
        let start = std::time::Instant::now();
        loop {
            if let Some((running, true)) = running_config(sys, base)
                && running == file
                && sys
                    .get_json(&format!("{base}/health"), super::ASK)
                    .and_then(|h| h.get("status")?.as_str().map(str::to_string))
                    .is_some_and(|s| s == "ok")
            {
                return Ok(());
            }
            let unit = unit_state(sys);
            if unit == "failed" || (ours && unit == "inactive") {
                let tail = super::journal_tail(sys, UNIT);
                return Err(if tail.is_empty() {
                    "Project Maya stopped while loading.".into()
                } else {
                    format!("Project Maya stopped while loading. Its last lines:\n{tail}")
                });
            }
            if start.elapsed() > place.timeout {
                return Err(format!(
                    "Project Maya didn't finish loading in {} minutes.",
                    place.timeout.as_secs() / 60
                ));
            }
            std::thread::sleep(place.poll);
        }
    }

    /// Maya's context to `context`, through its own `POST /api/context`
    /// (it reloads after the answer in flight), when it differs.
    fn set_context(
        &self,
        sys: &Sys,
        base: &str,
        context: u64,
        place: &super::Place,
    ) -> Result<(), String> {
        let current = sys
            .get_json(&format!("{base}/api/context"), super::ASK)
            .and_then(|v| v.get("context")?.as_u64());
        if current.is_none() || current == Some(context) {
            return Ok(());
        }
        let body = serde_json::json!({ "max_context": context }).to_string();
        match sys.http.request(
            "POST",
            &format!("{base}/api/context"),
            Some(&body),
            super::ASK * 4,
        ) {
            Some((200..=299, _)) => {}
            Some((_, b)) => {
                let why = serde_json::from_str::<serde_json::Value>(&b)
                    .ok()
                    .and_then(|v| v.pointer("/error/message")?.as_str().map(str::to_string))
                    .unwrap_or_else(|| b.trim().to_string());
                return Err(format!("Project Maya didn't take the context size: {why}"));
            }
            None => return Err("Project Maya didn't answer.".into()),
        }
        let start = std::time::Instant::now();
        loop {
            if let Some(v) = sys.get_json(&format!("{base}/api/context"), super::ASK) {
                let state = v
                    .pointer("/reload/state")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                if !matches!(state, "waiting" | "running") {
                    if let Some(e) = v.pointer("/reload/error").and_then(|e| e.as_str()) {
                        return Err(format!("Project Maya couldn't use that context size: {e}"));
                    }
                    return Ok(());
                }
            }
            if start.elapsed() > place.timeout {
                return Err("Project Maya didn't finish reloading in time.".into());
            }
            std::thread::sleep(place.poll);
        }
    }
}

impl Adapter for Maya {
    /// Maya isn't reloaded a dozen times (a load takes minutes): one load
    /// and its own `/api/context` give an estimate (AI4b).
    fn calibration(&self) -> super::Calib {
        super::Calib::Estimate
    }

    fn numbers(&self, sys: &Sys, loaded: &super::Loaded) -> Option<serde_json::Value> {
        sys.get_json(&format!("{}/api/context", loaded.address), super::ASK)
    }

    /// Maya answers llama.cpp's `POST /tokenize`.
    fn tokenize_url(&self, loaded: &super::Loaded) -> Option<String> {
        Some(format!("{}/tokenize", loaded.address))
    }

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

    /// Not running: `gimbal-maya start NAME`. Running another config:
    /// Maya's own switch (`POST /api/models/switch {"file": "NAME.json"}`),
    /// after which `maya.py` starts it again on the new config (the server
    /// `gimbal-maya serve` starts has `MAYA_RESTART_ON_UPDATE`). Then the
    /// context size, when it differs, through Maya's `POST /api/context`.
    fn load(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        context: u64,
        place: &super::Place,
    ) -> Result<super::Loaded, String> {
        let name = model
            .registered_with(EngineId::Maya)
            .ok_or("It isn't one of Maya's models.")?
            .to_string();
        let program = state
            .place
            .as_deref()
            .ok_or("Project Maya isn't installed.")?;
        let cfg = config(sys, &name);
        if cfg
            .as_ref()
            .and_then(|c| c.get("api_key"))
            .is_some_and(|k| !k.is_null())
        {
            return Err(
                "This Project Maya model has an API key set, which Gimbal can't use yet.".into(),
            );
        }
        let base = address_of(cfg.as_ref());
        let file = format!("{name}.json");
        // AI-D15: Maya keeps its own unit; "slow down when busy" sets its
        // weights at runtime (background.slice's 30), else the default 100.
        let w = if place.slow { 30 } else { 100 };
        let _ = super::systemctl(
            sys,
            &[
                "set-property",
                "--runtime",
                UNIT,
                &format!("CPUWeight={w}"),
                &format!("IOWeight={w}"),
            ],
        );
        let start_it = || -> Result<(), String> {
            if !supports(sys, program, "start [NAME]") {
                return Err(NEEDS_START.into());
            }
            let o = sys
                .run
                .run(program, &["start", &name], QUICK * 6)
                .ok_or("gimbal-maya couldn't run.")?;
            if o.ok {
                Ok(())
            } else {
                Err(format!("Project Maya couldn't start: {}", o.reason()))
            }
        };
        let mut ours = false;
        if !answers(sys, &base) {
            start_it()?;
            ours = true;
        } else if running_config(sys, &base).is_none_or(|(r, _)| r != file) {
            let body = serde_json::json!({ "file": file }).to_string();
            let restarts = match sys.http.request(
                "POST",
                &format!("{base}/api/models/switch"),
                Some(&body),
                super::ASK * 4,
            ) {
                Some((200..=299, b)) => serde_json::from_str::<serde_json::Value>(&b)
                    .ok()
                    .and_then(|v| v.get("restarts")?.as_bool())
                    .unwrap_or(false),
                Some((_, b)) => {
                    let why = serde_json::from_str::<serde_json::Value>(&b)
                        .ok()
                        .and_then(|v| v.pointer("/error/message")?.as_str().map(str::to_string))
                        .unwrap_or_else(|| b.trim().to_string());
                    return Err(format!("Project Maya couldn't switch: {why}"));
                }
                None => return Err("Project Maya didn't answer.".into()),
            };
            if !restarts {
                // A Maya started by hand can't start again by itself: stop
                // it once it's idle, then start the chosen config.
                self.stop_when_idle(sys, program)?;
                start_it()?;
                ours = true;
            }
        }
        self.wait_running(sys, &base, &file, place, ours)?;
        self.set_context(sys, &base, context, place)?;
        Ok(super::Loaded {
            address: base,
            engine_name: name,
            unit: Some(UNIT.into()),
            key: None,
        })
    }

    fn unload_loaded(
        &self,
        sys: &Sys,
        state: &EngineState,
        _model: &Model,
        _loaded: &super::Loaded,
    ) -> Result<(), String> {
        let program = state
            .place
            .as_deref()
            .ok_or("Project Maya isn't installed.")?;
        self.stop_when_idle(sys, program)
    }

    /// Maya's own `GET /api/models` on its config's address.
    fn loaded(&self, sys: &Sys, _state: &EngineState) -> Vec<super::Live> {
        for base in addresses(sys) {
            if !answers(sys, &base) {
                continue;
            }
            if let Some((running, true)) = running_config(sys, &base) {
                return vec![super::Live {
                    name: running.trim_end_matches(".json").to_string(),
                    address: base,
                    unit: None,
                }];
            }
        }
        Vec::new()
    }

    /// `GET /status`: `busy == false && queued == 0`, as gimbal-maya's
    /// `wait_idle`.
    fn idle(&self, sys: &Sys, _state: &EngineState, loaded: &super::Loaded) -> bool {
        sys.get_json(&format!("{}/status", loaded.address), super::ASK)
            .is_none_or(|v| {
                !v.get("busy").and_then(|b| b.as_bool()).unwrap_or(false)
                    && v.get("queued").and_then(|q| q.as_u64()).unwrap_or(0) == 0
            })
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
    /// `folder`, `drafter`, … and gimbal-maya's own `log` and
    /// `refusal-direction` (AI8e F5).
    what: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct Shared {
    path: PathBuf,
    users: Vec<String>,
}

/// A download no Maya model runs from (AI8e F5): Maya's own
/// `leftovers()`, through `gimbal-maya leftovers`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Leftover {
    pub path: PathBuf,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub folder: bool,
    /// A pack Maya built is in it.
    #[serde(default)]
    pub pack: bool,
    /// Downloaded from the Hugging Face Hub.
    #[serde(default)]
    pub hub: bool,
}

impl Leftover {
    /// What it is, in words.
    pub fn words(&self) -> String {
        let mut w = vec![if self.folder { "A folder" } else { "A file" }.to_string()];
        if self.pack {
            w.push("with a copy Maya prepared".into());
        }
        if self.hub {
            w.push("downloaded from Hugging Face".into());
        }
        w.join(", ")
    }
}

/// `gimbal-maya leftovers`: what no model runs from, largest first.
/// `None`: this gimbal-maya (or Maya) has no such list.
pub fn leftovers(sys: &Sys, state: &EngineState) -> Option<Result<Vec<Leftover>, String>> {
    let program = state.place.as_deref()?;
    let o = sys.run.run(program, &["leftovers"], QUICK * 6)?;
    if !o.ok {
        if o.stderr.contains("unknown command") {
            return None;
        }
        return Some(Err(o.reason()));
    }
    #[derive(Deserialize)]
    struct All {
        #[serde(default)]
        items: Vec<Leftover>,
    }
    Some(
        serde_json::from_str::<All>(&o.stdout)
            .map(|a| a.items)
            .map_err(|_| "Maya's answer couldn't be read.".to_string()),
    )
}

/// `gimbal-maya delete-leftover PATH` (Maya checks it again first): the
/// bytes freed.
pub fn delete_leftover(sys: &Sys, state: &EngineState, path: &Path) -> Result<u64, String> {
    let program = state
        .place
        .as_deref()
        .ok_or("Project Maya isn't installed.")?;
    let p = path.to_string_lossy();
    let o = sys
        .run
        .run(program, &["delete-leftover", &p], Duration::from_secs(600))
        .ok_or("gimbal-maya couldn't run.")?;
    if !o.ok {
        return Err(o.reason());
    }
    Ok(serde_json::from_str::<serde_json::Value>(&o.stdout)
        .ok()
        .and_then(|v| v.get("freed").and_then(serde_json::Value::as_u64))
        .unwrap_or(0))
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
    // What each item is, in words, and what the model's folder holds
    // (AI8e F5): Maya's delete takes the whole folder, so the dialog says
    // what's in it.
    let mut item_words = Vec::new();
    let mut parts = Vec::new();
    for i in &p.items {
        let words = match i.what.as_str() {
            "log" => Some("its log"),
            "refusal-direction" => Some("its refusal-direction file"),
            "drafter" => Some("its drafter"),
            _ => None,
        };
        if let Some(w) = words {
            item_words.push((i.path.clone(), w.to_string()));
        }
        if i.what == "folder" && i.path.is_dir() {
            parts.extend(crate::remove::folder_parts(&i.path));
        }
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
        parts,
        item_words,
        also: vec!["Maya's settings for it and its start script".into()],
        whole: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use crate::sys::Recorded;

    /// A stand-in for Maya's server and gimbal-maya: what runs changes
    /// with `start NAME` and the switch.
    #[derive(Default)]
    struct FakeMaya {
        running: std::sync::Mutex<Option<String>>,
        busy: std::sync::Mutex<bool>,
        context: std::sync::Mutex<u64>,
        calls: std::sync::Mutex<Vec<String>>,
        stop_exit: std::sync::Mutex<i32>,
    }

    impl crate::sys::Runner for FakeMaya {
        fn find(&self, program: &str) -> Option<PathBuf> {
            (program == "gimbal-maya").then(|| PathBuf::from("/bin/gimbal-maya"))
        }
        fn run(&self, _p: &Path, args: &[&str], _t: Duration) -> Option<crate::sys::Output> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("run gimbal-maya {}", args.join(" ")));
            match args {
                ["help"] => {
                    return Some(crate::sys::Output {
                        ok: true,
                        stdout: "gimbal-maya start [NAME] | stop [--when-idle [--wait S]]\n".into(),
                        stderr: String::new(),
                    });
                }
                ["start", name] => {
                    *self.running.lock().unwrap() = Some(format!("{name}.json"));
                }
                ["stop", "--when-idle"] => {
                    let code = *self.stop_exit.lock().unwrap();
                    if code != 0 {
                        return Some(crate::sys::Output {
                            ok: false,
                            stdout: String::new(),
                            stderr: "gimbal-maya: Maya is still answering after 120 s, so it wasn't stopped.".into(),
                        });
                    }
                    *self.running.lock().unwrap() = None;
                }
                _ => {}
            }
            Some(crate::sys::Output {
                ok: true,
                ..Default::default()
            })
        }
    }

    impl crate::sys::Fetch for FakeMaya {
        fn request(
            &self,
            method: &str,
            url: &str,
            body: Option<&str>,
            _t: Duration,
        ) -> Option<(u16, String)> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("http {method} {url} {}", body.unwrap_or("")));
            let running = self.running.lock().unwrap().clone()?;
            let path = url.trim_start_matches("http://127.0.0.1:8080");
            let v = |x: serde_json::Value| Some((200, x.to_string()));
            match (method, path) {
                ("GET", "/status") => {
                    v(serde_json::json!({ "busy": *self.busy.lock().unwrap(), "queued": 0 }))
                }
                ("GET", "/api/models") => {
                    v(serde_json::json!({ "running": running, "loaded": true }))
                }
                ("GET", "/health") => v(serde_json::json!({ "status": "ok" })),
                ("GET", "/api/context") => v(serde_json::json!({
                    "context": *self.context.lock().unwrap(), "reload": { "state": "done", "error": null } })),
                ("POST", "/api/context") => {
                    let b: serde_json::Value = serde_json::from_str(body?).ok()?;
                    *self.context.lock().unwrap() = b["max_context"].as_u64()?;
                    Some((202, "{}".into()))
                }
                ("POST", "/api/models/switch") => {
                    let b: serde_json::Value = serde_json::from_str(body?).ok()?;
                    *self.running.lock().unwrap() = Some(b["file"].as_str()?.to_string());
                    Some((202, r#"{"restarts": true}"#.into()))
                }
                _ => None,
            }
        }
    }

    fn maya_model(name: &str) -> Model {
        let mut m = Model::stub(&format!("maya:{name}"));
        m.format = Format::Maya;
        m.registered.push(Registration {
            engine: EngineId::Maya,
            name: name.into(),
        });
        m
    }

    fn director_place() -> crate::engines::Place {
        crate::engines::Place {
            name: "x".into(),
            port: 0,
            unit: String::new(),
            bind_to: None,
            slow: false,
            fit_target: String::new(),
            timeout: Duration::from_secs(5),
            poll: Duration::from_millis(1),
        }
    }

    /// AI4: not running → `gimbal-maya start NAME`; running another config
    /// → Maya's own switch (`{"file": "NAME.json"}`); a context that
    /// differs → `POST /api/context {"max_context": N}`; unload is `stop
    /// --when-idle`, and exit 4 is "didn't finish"; idle is /status.
    #[test]
    fn director_start_switch_context_and_stop_when_idle() {
        let root = std::env::temp_dir().join(format!("gimbal-ai4-maya-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = Dirs::under(&root);
        let clone = dirs.data_home.join("gimbal-maya/project-maya");
        std::fs::create_dir_all(&clone).unwrap();
        for n in ["maya-a", "maya-b"] {
            std::fs::write(
                clone.join(format!("{n}.json")),
                r#"{"port": 8080, "model_name": "m"}"#,
            )
            .unwrap();
        }
        let f = FakeMaya::default();
        *f.context.lock().unwrap() = 262_144;
        let sys = Sys {
            run: &f,
            http: &f,
            dirs: &dirs,
            apps_json: root.join("none"),
        };
        let mut st = EngineState::missing(EngineId::Maya);
        st.installed = true;
        st.place = Some("/bin/gimbal-maya".into());
        let p = director_place();
        // Not running: start it with the chosen config.
        let l = Maya
            .load(&sys, &st, &maya_model("maya-a"), 262_144, &p)
            .unwrap();
        assert_eq!(l.address, "http://127.0.0.1:8080");
        assert!(
            f.calls
                .lock()
                .unwrap()
                .contains(&"run gimbal-maya start maya-a".to_string())
        );
        assert_eq!(
            Maya.loaded(&sys, &st)
                .iter()
                .map(|l| l.name.as_str())
                .collect::<Vec<_>>(),
            ["maya-a"]
        );
        // Running another config: Maya's switch, then the context.
        f.calls.lock().unwrap().clear();
        Maya.load(&sys, &st, &maya_model("maya-b"), 131_072, &p)
            .unwrap();
        let calls = f.calls.lock().unwrap().clone();
        assert!(
            calls.contains(
                &r#"http POST http://127.0.0.1:8080/api/models/switch {"file":"maya-b.json"}"#
                    .to_string()
            ),
            "{calls:?}"
        );
        assert!(calls.contains(
            &r#"http POST http://127.0.0.1:8080/api/context {"max_context":131072}"#.to_string()
        ));
        assert!(
            !calls.iter().any(|c| c.contains("start")),
            "no restart by hand"
        );
        // Idle, and the unload only once idle.
        *f.busy.lock().unwrap() = true;
        assert!(!Maya.idle(&sys, &st, &l));
        *f.busy.lock().unwrap() = false;
        assert!(Maya.idle(&sys, &st, &l));
        *f.stop_exit.lock().unwrap() = 4;
        let e = Maya
            .unload_loaded(&sys, &st, &maya_model("maya-b"), &l)
            .unwrap_err();
        assert!(
            e.starts_with("The model in use didn't finish; try again."),
            "{e}"
        );
        *f.stop_exit.lock().unwrap() = 0;
        Maya.unload_loaded(&sys, &st, &maya_model("maya-b"), &l)
            .unwrap();
        assert!(
            f.calls
                .lock()
                .unwrap()
                .contains(&"run gimbal-maya stop --when-idle".to_string())
        );
        assert!(Maya.loaded(&sys, &st).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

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

    /// AI8e F5: Kyle's own plan (read Dec 17 with gimbal-maya delete-plan,
    /// nothing deleted): the folder, and gimbal-maya's log and direction
    /// file, each named.
    #[test]
    fn the_log_and_the_direction_file_are_named() {
        let plan = plan_from("Qwen4-35B-A3B", REAL_PLAN).unwrap();
        assert_eq!(plan.items.len(), 3);
        assert_eq!(plan.total, 31_101_528_490);
        assert!(plan.whole);
        assert_eq!(plan.also, ["Maya's settings for it and its start script"]);
        assert_eq!(
            plan.item_words,
            [
                (
                    PathBuf::from(
                        "/home/kyle/.local/share/gimbal-maya/project-maya/maya-qwen4-fitq-4.0bpw.log"
                    ),
                    "its log".to_string()
                ),
                (
                    PathBuf::from(
                        "/home/kyle/Maya-models/refusal-directions/Qwen4-35B-A3B-refusal-direction.gguf"
                    ),
                    "its refusal-direction file".to_string()
                ),
            ]
        );
    }

    /// Kyle's real `gimbal-maya delete-plan maya-qwen4-fitq-4.0bpw` (Dec 17).
    pub const REAL_PLAN: &str = r#"{"ok": true, "why": null, "items": [{"path": "/home/kyle/Maya-models/Qwen4-35B-A3B", "what": "folder", "bytes": 31097163746, "linked": 0}, {"path": "/home/kyle/.local/share/gimbal-maya/project-maya/maya-qwen4-fitq-4.0bpw.log", "what": "log", "bytes": 4356104, "linked": 0}, {"path": "/home/kyle/Maya-models/refusal-directions/Qwen4-35B-A3B-refusal-direction.gguf", "what": "refusal-direction", "bytes": 8640, "linked": 0}], "bytes": 31101528490, "folder": "/home/kyle/Maya-models/Qwen4-35B-A3B", "gguf": 1, "pack": true, "vision": true, "drafter": null, "drafter_users": [], "shared": [], "linked": 0, "kept": []}"#;

    #[test]
    fn leftovers_through_gimbal_maya() {
        let root = scratch("left");
        let r = Recorded::new(&root);
        r.install("gimbal-maya");
        r.answer("gimbal-maya models", MODELS);
        r.answer(
            "gimbal-maya leftovers",
            r#"{"folders": ["/m"], "items": [{"path": "/m/GLM-5.3", "name": "GLM-5.3", "bytes": 264000000000,
                "folder": true, "pack": true, "hub": true, "modified": 1}], "bytes": 264000000000}"#,
        );
        r.answer(
            "gimbal-maya delete-leftover /m/GLM-5.3",
            r#"{"deleted": "/m/GLM-5.3", "freed": 264000000000}"#,
        );
        let dirs = Dirs::under(&root);
        let sys = sys(&r, &dirs);
        let st = Maya.find(&sys);
        let l = leftovers(&sys, &st).unwrap().unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(
            l[0].words(),
            "A folder, with a copy Maya prepared, downloaded from Hugging Face"
        );
        assert_eq!(
            delete_leftover(&sys, &st, Path::new("/m/GLM-5.3")).unwrap(),
            264_000_000_000
        );
        // An older gimbal-maya: no list, no button.
        std::fs::remove_file(root.join("run/gimbal-maya leftovers")).unwrap();
        assert!(leftovers(&sys, &st).is_none());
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
