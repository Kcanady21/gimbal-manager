// SPDX-License-Identifier: GPL-3.0-or-later
//! llama.cpp (`llama-server`): no models of its own; it opens any GGUF file
//! as it is. Nothing starts it until the director (AI4), so it's never
//! "loaded" here, and removing one of its models is removing the files.

use super::{Adapter, EngineState, program_version};
use crate::model::{EngineId, Format};
use crate::sys::Sys;

pub struct LlamaCpp;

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
        st.place = Some(program);
        st
    }

    fn opens(&self, format: Format) -> bool {
        format == Format::Gguf
    }
}
