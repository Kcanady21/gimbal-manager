// SPDX-License-Identifier: GPL-3.0-or-later
//! llama.cpp (`llama-server`): no models of its own; it opens any GGUF file
//! as it is. Removing one of its models is removing the files.
//!
//! The director (AI4) runs one `llama-server` per loaded model, as a
//! transient user unit (`gimbal-ai-llama-cpp-<name>`):
//!
//! ```text
//! systemd-run --user --collect --unit gimbal-ai-llama-cpp-NAME
//!   [-p BindsTo=gimbal-ai.service -p After=gimbal-ai.service] [--slice background.slice]
//!   llama-server -m MAIN [--mmproj P] -c CTX --host 127.0.0.1 --port PORT
//!   --alias NAME --no-webui --fit on --fit-target MiB0,MiB1,…
//! ```
//!
//! It's ready when `GET /health` answers 200 (503 while loading); idle when
//! `GET /slots` shows no slot processing; unloaded by stopping its unit.
//! `--fit on` with `--fit-target` is the guard inside the engine: if the
//! estimate was wrong, llama.cpp moves layers to RAM rather than running
//! out. Its router mode is never used: the director is the router.

use super::{
    ASK, Adapter, Calib, EngineState, Live, Loaded, Place, TestFail, TestLoad, journal_lines,
    own_units, program_version, start_unit, systemctl, wait_ready,
};
use crate::model::{EngineId, Format, Model};
use crate::sys::Sys;

pub struct LlamaCpp;

/// The projector among a model's files (`general.type` mmproj, or a CLIP
/// architecture), never another part of a split set.
pub fn projector(m: &Model) -> Option<std::path::PathBuf> {
    m.files
        .iter()
        .filter(|f| **f != m.main)
        .find(|f| {
            crate::gguf::read(f).is_ok_and(|h| {
                h.kind.as_deref() == Some("mmproj")
                    || h.arch.as_deref() == Some("clip")
                    || f.file_name()
                        .is_some_and(|n| n.to_string_lossy().to_lowercase().contains("mmproj"))
            })
        })
        .cloned()
}

/// `llama-server`'s arguments for a load.
pub fn args(m: &Model, context: u64, place: &Place) -> Vec<String> {
    let mut a = vec!["-m".to_string(), m.main.display().to_string()];
    if let Some(p) = projector(m) {
        a.extend(["--mmproj".into(), p.display().to_string()]);
    }
    a.extend([
        "-c".into(),
        context.to_string(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        place.port.to_string(),
        "--alias".into(),
        place.name.clone(),
        "--no-webui".into(),
        "--fit".into(),
        "on".into(),
        "--fit-target".into(),
        place.fit_target.clone(),
    ]);
    a
}

/// A calibration load's arguments (AI4b): a load's, with `-lv 4` (the
/// per-device buffer lines) and, for the probe, no `-c` at all: `--fit on`
/// then lowers the context to what fits and says so ("context size reduced
/// from 1010000 to 475392"; step 0, Dec 13). With `-c` given, `--fit`
/// moves layers to RAM instead, so a load either has every layer on the
/// cards or some in RAM ("offloaded 27/29 layers to GPU").
pub fn test_args(m: &Model, context: Option<u64>, place: &Place) -> Vec<String> {
    let mut a = args(m, context.unwrap_or(0), place);
    if context.is_none()
        && let Some(i) = a.iter().position(|x| x == "-c")
    {
        a.drain(i..i + 2);
    }
    a.extend(["-lv".into(), "4".into()]);
    a
}

/// The lines of the newest start in a unit's journal (the unit's name is
/// the same for every load of a model).
pub fn last_start(journal: &str) -> &str {
    match journal.rfind("llama_server: initializing") {
        Some(i) => &journal[journal[..i].rfind('\n').map_or(0, |n| n + 1)..],
        None => journal,
    }
}

/// Out of memory, as llama.cpp says it.
fn out_of_memory(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("out of memory")
        || t.contains("failed to allocate")
        || t.contains("unable to allocate")
        || t.contains("failed to create context")
}

impl Adapter for LlamaCpp {
    fn id(&self) -> EngineId {
        EngineId::LlamaCpp
    }

    fn find(&self, sys: &Sys) -> EngineState {
        let Some(program) = sys.run.find("llama-server") else {
            return EngineState::missing(EngineId::LlamaCpp);
        };
        let mut st = EngineState::missing(EngineId::LlamaCpp);
        st.installed = true;
        st.version = program_version(sys, &program, &["--version"]);
        st.running = !own_units(sys, EngineId::LlamaCpp).is_empty();
        st.place = Some(program);
        st
    }

    fn opens(&self, format: Format) -> bool {
        format == Format::Gguf
    }

    fn load(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        context: u64,
        place: &Place,
    ) -> Result<Loaded, String> {
        let program = state.place.as_deref().ok_or("llama.cpp isn't installed.")?;
        start_unit(sys, place, program, &args(model, context, place))
            .map_err(|e| format!("llama.cpp {e}"))?;
        let address = format!("http://127.0.0.1:{}", place.port);
        let health = format!("{address}/health");
        wait_ready(sys, place, "llama.cpp", &|| {
            sys.http
                .request("GET", &health, None, ASK)
                .is_some_and(|(s, _)| s == 200)
        })?;
        Ok(Loaded {
            address,
            engine_name: place.name.clone(),
            unit: Some(place.unit.clone()),
            key: None,
        })
    }

    fn unload_loaded(
        &self,
        sys: &Sys,
        _state: &EngineState,
        _model: &Model,
        loaded: &Loaded,
    ) -> Result<(), String> {
        let Some(unit) = &loaded.unit else {
            return Ok(());
        };
        match systemctl(sys, &["stop", unit]) {
            Some(o) if o.ok => Ok(()),
            Some(o) => Err(format!("llama.cpp couldn't be stopped: {}", o.reason())),
            None => Err("systemctl couldn't run.".into()),
        }
    }

    fn loaded(&self, sys: &Sys, _state: &EngineState) -> Vec<Live> {
        own_units(sys, EngineId::LlamaCpp)
            .into_iter()
            .map(|u| Live {
                name: u.clone(),
                address: String::new(),
                unit: Some(u),
            })
            .collect()
    }

    fn calibration(&self) -> Calib {
        Calib::Loads {
            placement: true,
            probe: true,
        }
    }

    fn test_load(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        context: Option<u64>,
        place: &Place,
    ) -> Result<TestLoad, TestFail> {
        let other = |why: String| TestFail {
            too_big: false,
            why,
        };
        let program = state
            .place
            .as_deref()
            .ok_or_else(|| other("llama.cpp isn't installed.".into()))?;
        start_unit(sys, place, program, &test_args(model, context, place))
            .map_err(|e| other(format!("llama.cpp {e}")))?;
        let address = format!("http://127.0.0.1:{}", place.port);
        let health = format!("{address}/health");
        let ready = wait_ready(sys, place, "llama.cpp", &|| {
            sys.http
                .request("GET", &health, None, ASK)
                .is_some_and(|(s, _)| s == 200)
        });
        let journal = journal_lines(sys, &place.unit, 4000);
        let log = crate::calibration::parse_llama_log(last_start(&journal));
        if let Err(why) = ready {
            let _ = systemctl(sys, &["stop", &place.unit]);
            // A unit that stopped while loading at a size is that size not
            // fitting (cudaMalloc failed, the KV cache didn't allocate).
            return Err(TestFail {
                too_big: out_of_memory(&why)
                    || out_of_memory(last_start(&journal))
                    || why.contains("stopped while loading"),
                why,
            });
        }
        Ok(TestLoad {
            loaded: Loaded {
                address,
                engine_name: place.name.clone(),
                unit: Some(place.unit.clone()),
                key: None,
            },
            outcome: crate::calibration::llama_outcome(&log),
            context: log.n_ctx.or(context).unwrap_or(0),
            guess: log.reduced.map(|(_, to)| to),
            engine: log.devices,
        })
    }

    fn abort_load(&self, sys: &Sys, place: &Place) {
        let _ = systemctl(sys, &["stop", &place.unit]);
    }

    fn tokenize_url(&self, loaded: &Loaded) -> Option<String> {
        Some(format!("{}/tokenize", loaded.address))
    }

    /// `GET /slots`: idle when no slot is processing (or it can't say).
    fn idle(&self, sys: &Sys, _state: &EngineState, loaded: &Loaded) -> bool {
        match sys.get_json(&format!("{}/slots", loaded.address), ASK) {
            Some(serde_json::Value::Array(slots)) => !slots.iter().any(|s| {
                s.get("is_processing")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
            }),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use crate::gguf::test_file;
    use crate::sys::Recorded;
    use std::time::Duration;

    fn place() -> Place {
        Place {
            name: "gemma-4-e4b-q4".into(),
            port: 13311,
            unit: "gimbal-ai-llama-cpp-gemma-4-e4b-q4".into(),
            bind_to: Some("gimbal-ai.service".into()),
            slow: true,
            fit_target: "3584,1024,1024".into(),
            timeout: Duration::from_secs(5),
            poll: Duration::from_millis(1),
        }
    }

    /// The exact systemd-run and llama-server arguments, ready on /health,
    /// idle by /slots, unload by stopping the unit.
    #[test]
    fn load_idle_and_unload_against_recorded_answers() {
        let root = std::env::temp_dir().join(format!("gimbal-ai4-llama-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let models = root.join("Models");
        std::fs::create_dir_all(&models).unwrap();
        let main = models.join("Gemma-4-E4B-Q4_K_M.gguf");
        let proj = models.join("mmproj-Gemma-4-E4B-F16.gguf");
        std::fs::write(&main, test_file::model("Gemma", "gemma4", 15, 131_072, 10)).unwrap();
        std::fs::write(&proj, test_file::model("p", "clip", 1, 0, 10)).unwrap();
        let mut m = Model::stub(&format!("path:{}", main.display()));
        m.main = main.clone();
        m.files = vec![main.clone(), proj.clone()];
        let r = Recorded::new(&root.join("rec"));
        std::fs::create_dir_all(&r.root).unwrap();
        for p in ["llama-server", "systemd-run", "systemctl", "journalctl"] {
            r.install(p);
        }
        let p = place();
        let want = format!(
            "systemd-run --user --collect --quiet --unit gimbal-ai-llama-cpp-gemma-4-e4b-q4 \
             -p BindsTo=gimbal-ai.service -p After=gimbal-ai.service --slice background.slice \
             {} -m {} --mmproj {} -c 32768 --host 127.0.0.1 --port 13311 --alias gemma-4-e4b-q4 \
             --no-webui --fit on --fit-target 3584,1024,1024",
            root.join("rec/bin/llama-server").display(),
            main.display(),
            proj.display()
        );
        r.answer(&want, "");
        r.http_answer("GET /health", r#"{"status":"ok"}"#);
        r.http_answer("GET /slots", r#"[{"id":0,"is_processing":true}]"#);
        r.answer(
            "systemctl --user stop gimbal-ai-llama-cpp-gemma-4-e4b-q4",
            "",
        );
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: root.join("none"),
        };
        let st = LlamaCpp.find(&sys);
        let loaded = LlamaCpp.load(&sys, &st, &m, 32_768, &p).unwrap();
        assert_eq!(loaded.address, "http://127.0.0.1:13311");
        assert_eq!(loaded.engine_name, "gemma-4-e4b-q4");
        assert!(
            r.calls().iter().any(|c| c == &format!("run {want}")),
            "{:?}",
            r.calls()
        );
        assert!(!LlamaCpp.idle(&sys, &st, &loaded), "a slot is processing");
        r.http_answer("GET /slots", r#"[{"id":0,"is_processing":false}]"#);
        assert!(LlamaCpp.idle(&sys, &st, &loaded));
        LlamaCpp.unload_loaded(&sys, &st, &m, &loaded).unwrap();
        assert!(
            r.calls()
                .iter()
                .any(|c| c == "run systemctl --user stop gimbal-ai-llama-cpp-gemma-4-e4b-q4")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A load whose unit dies ends the wait at once with the journal's last
    /// lines.
    #[test]
    fn a_load_that_dies_says_why() {
        let root =
            std::env::temp_dir().join(format!("gimbal-ai4-llama-dies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let r = Recorded::new(&root.join("rec"));
        std::fs::create_dir_all(&r.root).unwrap();
        for p in ["llama-server", "systemd-run", "systemctl", "journalctl"] {
            r.install(p);
        }
        let mut m = Model::stub("path:/m.gguf");
        m.main = "/m.gguf".into();
        let mut p = place();
        p.bind_to = None;
        p.slow = false;
        let cmd = format!(
            "systemd-run --user --collect --quiet --unit gimbal-ai-llama-cpp-gemma-4-e4b-q4 {} -m /m.gguf -c 8192 --host 127.0.0.1 --port 13311 --alias gemma-4-e4b-q4 --no-webui --fit on --fit-target 3584,1024,1024",
            root.join("rec/bin/llama-server").display()
        );
        r.answer(&cmd, "");
        r.answer(
            "systemctl --user is-active gimbal-ai-llama-cpp-gemma-4-e4b-q4",
            "failed\n",
        );
        r.answer(
            "journalctl --user -u gimbal-ai-llama-cpp-gemma-4-e4b-q4 -n 20 --no-pager -o cat",
            "llama_model_load: error loading model: out of memory\n",
        );
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: root.join("none"),
        };
        let st = LlamaCpp.find(&sys);
        let e = LlamaCpp.load(&sys, &st, &m, 8192, &p).unwrap_err();
        assert!(e.starts_with("llama.cpp stopped while loading."), "{e}");
        assert!(e.contains("out of memory"), "{e}");
        let _ = std::fs::remove_dir_all(&root);
    }
    /// AI4b: the probe has no `-c` and `-lv 4`; its journal says what
    /// `--fit` chose (only the newest start is read); a too-big load is
    /// the KV cache failing to allocate.
    #[test]
    fn calibration_test_loads_read_the_journal() {
        let root = std::env::temp_dir().join(format!("gimbal-ai4b-llama-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let r = Recorded::new(&root.join("rec"));
        std::fs::create_dir_all(&r.root).unwrap();
        for p in ["llama-server", "systemd-run", "systemctl", "journalctl"] {
            r.install(p);
        }
        let mut m = Model::stub("path:/m.gguf");
        m.main = "/m.gguf".into();
        let mut p = place();
        p.bind_to = None;
        p.slow = false;
        let bin = root.join("rec/bin/llama-server").display().to_string();
        let probe = format!(
            "systemd-run --user --collect --quiet --unit gimbal-ai-llama-cpp-gemma-4-e4b-q4 {bin} -m /m.gguf --host 127.0.0.1 --port 13311 --alias gemma-4-e4b-q4 --no-webui --fit on --fit-target 3584,1024,1024 -lv 4"
        );
        r.answer(&probe, "");
        r.http_answer("GET /health", r#"{"status":"ok"}"#);
        let journal =
            "journalctl --user -u gimbal-ai-llama-cpp-gemma-4-e4b-q4 -n 4000 --no-pager -o cat";
        r.answer(
            journal,
            &format!(
                "0.0 I srv  llama_server: initializing ...\n0.1 I load_tensors: offloaded 3/29 layers to GPU\n\
                 0.0 I srv  llama_server: initializing ...\n{}",
                "0.01.027.803 I common_params_fit_impl: context size reduced from 1010000 to 475392 -> need 33418 MiB less memory in total\n\
                 0.01.679.224 I load_tensors: offloaded 29/29 layers to GPU\n\
                 0.01.679.300 I load_tensors:        ROCm0 model buffer size =   642.45 MiB\n\
                 0.02.788.926 I llama_context: n_ctx                 = 475392\n"
            ),
        );
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: root.join("none"),
        };
        let st = LlamaCpp.find(&sys);
        let t = LlamaCpp.test_load(&sys, &st, &m, None, &p).unwrap();
        assert!(
            r.calls().contains(&format!("run {probe}")),
            "{:?}",
            r.calls()
        );
        assert_eq!(
            t.outcome,
            crate::calibration::Outcome::OnCards,
            "the newest start"
        );
        assert_eq!(t.guess, Some(475_392));
        assert_eq!(t.context, 475_392);
        assert_eq!(t.engine[0].model_mib, 642);
        assert_eq!(
            LlamaCpp.tokenize_url(&t.loaded).unwrap(),
            "http://127.0.0.1:13311/tokenize"
        );
        // Too big: the unit stopped with the KV cache's allocation failing.
        let at = format!(
            "systemd-run --user --collect --quiet --unit gimbal-ai-llama-cpp-gemma-4-e4b-q4 {bin} -m /m.gguf -c 2097152 --host 127.0.0.1 --port 13311 --alias gemma-4-e4b-q4 --no-webui --fit on --fit-target 3584,1024,1024 -lv 4"
        );
        r.answer(&at, "");
        r.http_answer("GET /health", "");
        std::fs::write(r.root.join("http/GET |health.status"), "503").unwrap();
        r.answer(
            "systemctl --user is-active gimbal-ai-llama-cpp-gemma-4-e4b-q4",
            "failed\n",
        );
        r.answer(
            journal,
            "0.0 I srv  llama_server: initializing ...\n0.01.746.595 E llama_init_from_model: failed to initialize the context: failed to allocate buffer for kv cache\n",
        );
        r.answer(
            "journalctl --user -u gimbal-ai-llama-cpp-gemma-4-e4b-q4 -n 20 --no-pager -o cat",
            "failed to allocate buffer for kv cache\n",
        );
        let e = LlamaCpp
            .test_load(&sys, &st, &m, Some(2_097_152), &p)
            .unwrap_err();
        assert!(e.too_big, "{e:?}");
        assert_eq!(
            LlamaCpp.calibration(),
            Calib::Loads {
                placement: true,
                probe: true
            }
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
