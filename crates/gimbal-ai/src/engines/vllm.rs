// SPDX-License-Identifier: GPL-3.0-or-later
//! vLLM: no models of its own; it opens a safetensors folder as it is.
//! Nothing starts it until the director (AI4); removing one of its models is
//! removing the folder.

use super::{Adapter, EngineState, program_version};
use crate::model::{EngineId, Format};
use crate::sys::Sys;

pub struct Vllm;

impl Adapter for Vllm {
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
        st.place = Some(program);
        st
    }

    fn opens(&self, format: Format) -> bool {
        format == Format::Safetensors
    }
}
