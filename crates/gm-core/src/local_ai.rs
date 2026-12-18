// SPDX-License-Identifier: GPL-3.0-or-later
//! Local AI's engines in Gimbal Manager (SCOPE-AI.md, AI3): how each one is
//! installed when it isn't (D13's order: a Gimbal recipe or NixOS package
//! first, the developer's own build next), what its row says about updates,
//! and llama.cpp's package for this computer's graphics card. No I/O.
//!
//! Checked against gimbal-nix's pinned nixpkgs on Dec 12, 2026: `ollama`
//! 0.40.17, `llama-cpp`, `llama-cpp-rocm` and `llama-cpp-vulkan` 1.0.0,
//! `vllm` 0.34.0, `lmstudio` 0.4.28 (unfree; it puts `lms` in its `bin`).
//! ROCm (`rocmPackages.clr.gpuTargets`) is built for the targets in
//! `ROCM_TARGETS`. Gimbal's nixpkgs sets neither `cudaSupport` nor
//! `rocmSupport`, so its `vllm` runs on the processor only.

/// The engines' ids, as `gimbal-ai` names them.
pub const MAYA: &str = "maya";
pub const STRATA: &str = "strata";
pub const OLLAMA: &str = "ollama";
pub const LLAMA_CPP: &str = "llama-cpp";
pub const LM_STUDIO: &str = "lm-studio";
pub const VLLM: &str = "vllm";

/// The AMD targets nixpkgs' ROCm is built for (pinned nixpkgs, Dec 12).
pub const ROCM_TARGETS: &[&str] = &[
    "gfx900", "gfx906", "gfx908", "gfx90a", "gfx942", "gfx950", "gfx1010", "gfx1030", "gfx1100",
    "gfx1101", "gfx1102", "gfx1103", "gfx1150", "gfx1151", "gfx1200", "gfx1201",
];

/// Whether Gimbal's `vllm` package is built for NVIDIA (CUDA) or AMD (ROCm)
/// cards. Neither, in the pinned nixpkgs: it runs on the processor only.
pub const VLLM_CUDA: bool = false;
pub const VLLM_ROCM: bool = false;

/// Strata's releases: the developer's AppImage (P5a's install).
pub const STRATA_REPO: &str = "Niko1221/Strata";
pub const STRATA_ASSET: &str = "Strata-*-linux-x86_64.AppImage";

pub const AMD: u16 = 0x1002;
pub const NVIDIA: u16 = 0x10de;

/// A graphics card, as far as engines care.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub vendor: u16,
    /// AMD's ROCm target ("gfx1100"), from the kernel's `gfx_target_version`.
    pub gfx: Option<String>,
}

/// AMD's `gfx_target_version` (110000, 90010) as a target ("gfx1100",
/// "gfx90a").
pub fn gfx_target(version: u32) -> Option<String> {
    if version == 0 {
        return None;
    }
    let major = version / 10_000;
    let minor = (version / 100) % 100;
    let step = version % 100;
    Some(format!("gfx{major}{minor:x}{step:x}"))
}

pub fn rocm_supports(gpu: &Gpu) -> bool {
    gpu.vendor == AMD
        && gpu
            .gfx
            .as_deref()
            .is_some_and(|g| ROCM_TARGETS.contains(&g))
}

/// llama.cpp's NixOS package for this computer: ROCm on an AMD card ROCm
/// supports, Vulkan on any other card, the plain build with none.
pub fn llama_cpp_package(gpus: &[Gpu]) -> &'static str {
    if gpus.iter().any(rocm_supports) {
        "llama-cpp-rocm"
    } else if !gpus.is_empty() {
        "llama-cpp-vulkan"
    } else {
        "llama-cpp"
    }
}

/// How an engine that isn't installed gets installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// A Gimbal recipe, through the Store's recipe page and its dialog.
    Recipe(&'static str),
    /// A NixOS package, through the Store's page for it.
    Nix(&'static str),
    /// The developer's AppImage from their latest GitHub release.
    AppImage {
        repo: &'static str,
        asset: &'static str,
    },
    /// Not on this computer, and why, in plain words.
    No(String),
}

/// How `engine` is installed here (D13).
pub fn install(engine: &str, gpus: &[Gpu]) -> Install {
    match engine {
        MAYA => Install::Recipe("maya"),
        OLLAMA => Install::Recipe("ollama"),
        LLAMA_CPP => Install::Nix(llama_cpp_package(gpus)),
        LM_STUDIO => Install::Nix("lmstudio"),
        STRATA => Install::AppImage {
            repo: STRATA_REPO,
            asset: STRATA_ASSET,
        },
        VLLM => vllm_install(gpus),
        _ => Install::No("Gimbal doesn't know this engine.".into()),
    }
}

fn vllm_install(gpus: &[Gpu]) -> Install {
    let fits = gpus
        .iter()
        .any(|g| (VLLM_CUDA && g.vendor == NVIDIA) || (VLLM_ROCM && rocm_supports(g)));
    if fits {
        Install::Nix("vllm")
    } else {
        Install::No(
            "vLLM needs an NVIDIA graphics card, or an AMD card ROCm supports. Gimbal OS's vLLM package isn't built for either card yet."
                .into(),
        )
    }
}

/// The Library's entry Gimbal installed `engine` as (AI8e F6): its id in
/// `apps.json`, which the Library's Remove takes. `None`: Gimbal didn't
/// install it (removed the way it was installed).
pub fn library_entry(engine: &str, apps: &crate::apps::Apps) -> Option<String> {
    let recipe = |id: &str| {
        apps.recipes
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.id.clone())
    };
    let nix = |attrs: &[&str]| {
        apps.nixpkgs
            .iter()
            .find(|n| attrs.contains(&n.attr.as_str()))
            .map(|n| n.attr.clone())
    };
    match engine {
        MAYA => recipe("maya"),
        OLLAMA => recipe("ollama"),
        LLAMA_CPP => nix(&["llama-cpp", "llama-cpp-rocm", "llama-cpp-vulkan"]),
        LM_STUDIO => nix(&["lmstudio"]),
        VLLM => nix(&["vllm"]),
        STRATA => apps
            .appimages
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case("strata") || a.name.eq_ignore_ascii_case("strata"))
            .map(|a| a.id.clone()),
        _ => None,
    }
}

/// AI9: the NixOS package for a Speech switch (decision 6): whisper.cpp
/// with Vulkan when the computer has a graphics card of its own, else the
/// plain build; sherpa-onnx for reading aloud. Checked Dec 18 in
/// nixos-26.11: whisper-cpp and whisper-cpp-vulkan 1.9.5, sherpa-onnx
/// 1.13.8.
pub fn speech_package(to_text: bool, gpus: &[Gpu]) -> &'static str {
    match (to_text, gpus.is_empty()) {
        (true, false) => "whisper-cpp-vulkan",
        (true, true) => "whisper-cpp",
        (false, _) => "sherpa-onnx",
    }
}

/// The program's name in words.
pub fn speech_program(to_text: bool) -> &'static str {
    if to_text {
        "whisper.cpp"
    } else {
        "sherpa-onnx"
    }
}

/// The Library's entry Gimbal installed a Speech switch's program as.
pub fn speech_library_entry(to_text: bool, apps: &crate::apps::Apps) -> Option<String> {
    let attrs: &[&str] = if to_text {
        &["whisper-cpp", "whisper-cpp-vulkan"]
    } else {
        &["sherpa-onnx"]
    };
    apps.nixpkgs
        .iter()
        .find(|n| attrs.contains(&n.attr.as_str()))
        .map(|n| n.attr.clone())
}

/// What an installed engine's row says about updates.
pub fn updates_line(engine: &str) -> &'static str {
    match engine {
        STRATA => "Updates through the Library",
        _ => "Updates with Gimbal OS",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_gimbal_installed_have_a_library_entry() {
        let apps = crate::apps::Apps::parse(Some(
            r#"{"version": 1, "nixpkgs": [{"attr": "llama-cpp-rocm", "name": "llama.cpp"}],
                "recipes": [{"id": "maya", "name": "Project Maya", "users": ["kyle"]},
                            {"id": "ollama", "name": "Ollama", "users": ["kyle"]}],
                "appimages": [{"id": "Strata", "name": "Strata", "version": "1", "publisher": "",
                               "file": "s", "sha256": "", "size": 1}]}"#,
        ))
        .unwrap();
        assert_eq!(library_entry(MAYA, &apps).as_deref(), Some("maya"));
        assert_eq!(library_entry(OLLAMA, &apps).as_deref(), Some("ollama"));
        assert_eq!(
            library_entry(LLAMA_CPP, &apps).as_deref(),
            Some("llama-cpp-rocm")
        );
        assert_eq!(library_entry(STRATA, &apps).as_deref(), Some("Strata"));
        assert_eq!(library_entry(LM_STUDIO, &apps), None);
        assert_eq!(library_entry(VLLM, &apps), None);
        assert_eq!(library_entry(MAYA, &crate::apps::Apps::default()), None);
    }

    fn amd(v: u32) -> Gpu {
        Gpu {
            vendor: AMD,
            gfx: gfx_target(v),
        }
    }

    #[test]
    fn amd_targets_from_the_kernels_numbers() {
        assert_eq!(gfx_target(110000).as_deref(), Some("gfx1100"));
        assert_eq!(gfx_target(90010).as_deref(), Some("gfx90a"));
        assert_eq!(gfx_target(100306).as_deref(), Some("gfx1036"));
        assert_eq!(gfx_target(0), None);
    }

    /// Kyle's desktop: two RX 7900s (gfx1100) and the processor's graphics
    /// (gfx1036, which ROCm isn't built for).
    #[test]
    fn llama_cpp_follows_the_card() {
        assert_eq!(
            llama_cpp_package(&[amd(110000), amd(110000), amd(100306)]),
            "llama-cpp-rocm"
        );
        assert_eq!(llama_cpp_package(&[amd(100306)]), "llama-cpp-vulkan");
        let nvidia = Gpu {
            vendor: NVIDIA,
            gfx: None,
        };
        assert_eq!(
            llama_cpp_package(std::slice::from_ref(&nvidia)),
            "llama-cpp-vulkan"
        );
        let intel = Gpu {
            vendor: 0x8086,
            gfx: None,
        };
        assert_eq!(llama_cpp_package(&[intel]), "llama-cpp-vulkan");
        assert_eq!(llama_cpp_package(&[]), "llama-cpp");
        assert_eq!(
            install(LLAMA_CPP, &[nvidia]),
            Install::Nix("llama-cpp-vulkan")
        );
    }

    #[test]
    fn engines_install_by_d13() {
        assert_eq!(install(MAYA, &[]), Install::Recipe("maya"));
        assert_eq!(install(OLLAMA, &[]), Install::Recipe("ollama"));
        assert_eq!(install(LM_STUDIO, &[]), Install::Nix("lmstudio"));
        assert!(matches!(
            install(STRATA, &[]),
            Install::AppImage {
                repo: "Niko1221/Strata",
                ..
            }
        ));
        assert_eq!(updates_line(STRATA), "Updates through the Library");
        assert_eq!(updates_line(OLLAMA), "Updates with Gimbal OS");
    }

    /// Gimbal's vLLM is built for no card today: no Install anywhere, and
    /// the row says which cards it needs.
    #[test]
    fn vllm_only_where_its_build_has_the_card() {
        for gpus in [
            vec![amd(110000)],
            vec![Gpu {
                vendor: NVIDIA,
                gfx: None,
            }],
            vec![],
        ] {
            match install(VLLM, &gpus) {
                Install::No(why) => assert!(why.contains("NVIDIA") && why.contains("AMD"), "{why}"),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn speech_packages_follow_the_card() {
        assert_eq!(speech_package(true, &[amd(110000)]), "whisper-cpp-vulkan");
        assert_eq!(speech_package(true, &[]), "whisper-cpp");
        assert_eq!(speech_package(false, &[amd(110000)]), "sherpa-onnx");
        let apps = crate::apps::Apps::parse(Some(
            r#"{"version": 1, "nixpkgs": [{"attr": "whisper-cpp-vulkan", "name": "whisper.cpp"}]}"#,
        ))
        .unwrap();
        assert_eq!(
            speech_library_entry(true, &apps).as_deref(),
            Some("whisper-cpp-vulkan")
        );
        assert_eq!(speech_library_entry(false, &apps), None);
    }
}
