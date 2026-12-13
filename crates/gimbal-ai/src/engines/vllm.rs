// SPDX-License-Identifier: GPL-3.0-or-later
//! vLLM: no models of its own; it opens a safetensors folder as it is.
//! Removing one of its models is removing the folder.
//!
//! The director (AI4) starts it like llama.cpp, one per model, as a
//! transient user unit: `vllm serve PATH --host 127.0.0.1 --port PORT
//! --max-model-len CTX --served-model-name NAME`, ready on `GET /health`,
//! unloaded by stopping its unit. Fixture tests only: Gimbal's vLLM has no
//! graphics-card build (AI2's finding).

use super::{
    ASK, Adapter, EngineState, Live, Loaded, Place, own_units, program_version, start_unit,
    systemctl, wait_ready,
};
use crate::model::{EngineId, Format, Model};
use crate::sys::Sys;

pub struct Vllm;

pub fn args(m: &Model, context: u64, place: &Place) -> Vec<String> {
    vec![
        "serve".into(),
        m.main.display().to_string(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        place.port.to_string(),
        "--max-model-len".into(),
        context.to_string(),
        "--served-model-name".into(),
        place.name.clone(),
    ]
}

impl Adapter for Vllm {
    /// AI4b decision 5: Gimbal can't set its size, so it isn't calibrated.
    fn calibration(&self) -> super::Calib {
        super::Calib::NotOffered("vLLM sizes its own memory")
    }

    fn id(&self) -> EngineId {
        EngineId::Vllm
    }

    fn find(&self, sys: &Sys) -> EngineState {
        let Some(program) = sys.run.find("vllm") else {
            return EngineState::missing(EngineId::Vllm);
        };
        let mut st = EngineState::missing(EngineId::Vllm);
        st.installed = true;
        st.version = program_version(sys, &program, &["--version"]);
        st.running = !own_units(sys, EngineId::Vllm).is_empty();
        st.place = Some(program);
        st
    }

    fn opens(&self, format: Format) -> bool {
        format == Format::Safetensors
    }

    fn load(
        &self,
        sys: &Sys,
        state: &EngineState,
        model: &Model,
        context: u64,
        place: &Place,
    ) -> Result<Loaded, String> {
        let program = state.place.as_deref().ok_or("vLLM isn't installed.")?;
        start_unit(sys, place, program, &args(model, context, place))
            .map_err(|e| format!("vLLM {e}"))?;
        let address = format!("http://127.0.0.1:{}", place.port);
        let health = format!("{address}/health");
        wait_ready(sys, place, "vLLM", &|| {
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
            Some(o) => Err(format!("vLLM couldn't be stopped: {}", o.reason())),
            None => Err("systemctl couldn't run.".into()),
        }
    }

    fn loaded(&self, sys: &Sys, _state: &EngineState) -> Vec<Live> {
        own_units(sys, EngineId::Vllm)
            .into_iter()
            .map(|u| Live {
                name: u.clone(),
                address: String::new(),
                unit: Some(u),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use crate::sys::Recorded;
    use std::time::Duration;

    #[test]
    fn vllm_serve_arguments_and_unload() {
        let root = std::env::temp_dir().join(format!("gimbal-ai4-vllm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let r = Recorded::new(&root.join("rec"));
        std::fs::create_dir_all(&r.root).unwrap();
        for p in ["vllm", "systemd-run", "systemctl"] {
            r.install(p);
        }
        let mut m = Model::stub("path:/models/Qwen3-8B");
        m.main = "/models/Qwen3-8B".into();
        m.format = Format::Safetensors;
        let place = Place {
            name: "qwen3-8b".into(),
            port: 13312,
            unit: "gimbal-ai-vllm-qwen3-8b".into(),
            bind_to: None,
            slow: false,
            fit_target: String::new(),
            timeout: Duration::from_secs(5),
            poll: Duration::from_millis(1),
        };
        let cmd = format!(
            "systemd-run --user --collect --quiet --unit gimbal-ai-vllm-qwen3-8b {} serve /models/Qwen3-8B --host 127.0.0.1 --port 13312 --max-model-len 16384 --served-model-name qwen3-8b",
            root.join("rec/bin/vllm").display()
        );
        r.answer(&cmd, "");
        r.http_answer("GET /health", "");
        r.answer("systemctl --user stop gimbal-ai-vllm-qwen3-8b", "");
        let dirs = Dirs::under(&root);
        let sys = Sys {
            run: &r,
            http: &r,
            dirs: &dirs,
            apps_json: root.join("none"),
        };
        let st = Vllm.find(&sys);
        let l = Vllm.load(&sys, &st, &m, 16_384, &place).unwrap();
        assert_eq!(l.engine_name, "qwen3-8b");
        Vllm.unload_loaded(&sys, &st, &m, &l).unwrap();
        let calls = r.calls();
        assert!(calls.contains(&format!("run {cmd}")), "{calls:?}");
        assert!(calls.contains(&"run systemctl --user stop gimbal-ai-vllm-qwen3-8b".to_string()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
