// SPDX-License-Identifier: GPL-3.0-or-later
//! Where things are: `gimbal-ai`'s own files and the stores it reads. Every
//! path honours `XDG_*` (and `HF_HOME`), so tests use scratch folders.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub home: PathBuf,
    pub config_home: PathBuf,
    pub state_home: PathBuf,
    pub data_home: PathBuf,
    pub cache_home: PathBuf,
    /// The Hugging Face cache's `hub` folder.
    pub hf_hub: PathBuf,
    /// `$XDG_RUNTIME_DIR` (the control socket's folder is in it).
    pub runtime: PathBuf,
}

fn env_dir(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

impl Dirs {
    /// The person's folders, from the environment.
    pub fn from_env() -> Self {
        let home = env_dir("HOME").unwrap_or_else(|| PathBuf::from("/"));
        let hf_home = env_dir("HF_HOME");
        let hf_hub = env_dir("HF_HUB_CACHE");
        let mut d = Self::with(
            &home,
            env_dir("XDG_CONFIG_HOME"),
            env_dir("XDG_STATE_HOME"),
            env_dir("XDG_DATA_HOME"),
            env_dir("XDG_CACHE_HOME"),
            hf_hub.or_else(|| hf_home.map(|h| h.join("hub"))),
        );
        if let Some(r) = env_dir("XDG_RUNTIME_DIR") {
            d.runtime = r;
        }
        d
    }

    /// The defaults under `home`, with any of the XDG folders given.
    pub fn with(
        home: &Path,
        config: Option<PathBuf>,
        state: Option<PathBuf>,
        data: Option<PathBuf>,
        cache: Option<PathBuf>,
        hf_hub: Option<PathBuf>,
    ) -> Self {
        let cache_home = cache.unwrap_or_else(|| home.join(".cache"));
        let state_home = state.unwrap_or_else(|| home.join(".local/state"));
        Dirs {
            // Without XDG_RUNTIME_DIR (tests, or no login session): a
            // folder of its own in the state folder.
            runtime: state_home.join("gimbal-ai/runtime"),
            home: home.to_path_buf(),
            config_home: config.unwrap_or_else(|| home.join(".config")),
            state_home,
            data_home: data.unwrap_or_else(|| home.join(".local/share")),
            hf_hub: hf_hub.unwrap_or_else(|| cache_home.join("huggingface/hub")),
            cache_home,
        }
    }

    /// Everything under one scratch folder (tests).
    pub fn under(root: &Path) -> Self {
        Self::with(root, None, None, None, None, None)
    }

    /// `~/.config/gimbal-ai/settings.json`.
    pub fn settings(&self) -> PathBuf {
        self.config_home.join("gimbal-ai/settings.json")
    }

    /// `~/.local/state/gimbal-ai/catalog.json`.
    pub fn catalog(&self) -> PathBuf {
        self.state_home.join("gimbal-ai/catalog.json")
    }

    /// `~/.local/state/gimbal-ai/log`.
    pub fn log(&self) -> PathBuf {
        self.state_home.join("gimbal-ai/log")
    }

    /// `~/.local/state/gimbal-ai/names.json`: each model's stable name.
    pub fn names(&self) -> PathBuf {
        self.state_home.join("gimbal-ai/names.json")
    }

    /// `~/.local/state/gimbal-ai/measured.json`: what each load used.
    pub fn measured(&self) -> PathBuf {
        self.state_home.join("gimbal-ai/measured.json")
    }

    /// `~/.local/state/gimbal-ai/calibration.json`: calibration's results
    /// (AI4b).
    pub fn calibration(&self) -> PathBuf {
        self.state_home.join("gimbal-ai/calibration.json")
    }

    /// `~/.config/gimbal-ai/run`: the user unit runs only while it exists.
    pub fn marker(&self) -> PathBuf {
        self.config_home.join("gimbal-ai/run")
    }

    /// `~/.config/gimbal-ai/tools.json`: AI8's tool setup (no keys).
    pub fn tools(&self) -> PathBuf {
        self.config_home.join("gimbal-ai/tools.json")
    }

    /// `~/.local/share/gimbal-ai/tools`: added tools' own folders (AI8b).
    pub fn added_tools_root(&self) -> PathBuf {
        self.data_home.join("gimbal-ai/tools")
    }

    /// An added tool's folder: `~/.local/share/gimbal-ai/tools/<id>`.
    pub fn added_tool(&self, id: &str) -> PathBuf {
        self.added_tools_root().join(id)
    }

    /// `~/.config/gimbal-ai/tools`: local tools' markers and settings.
    pub fn tools_dir(&self) -> PathBuf {
        self.config_home.join("gimbal-ai/tools")
    }

    /// `~/.config/gimbal-ai/tools/searxng.on`.
    pub fn searxng_marker(&self) -> PathBuf {
        self.tools_dir().join("searxng.on")
    }

    /// `~/.config/gimbal-ai/tools/camofox.on`.
    pub fn camofox_marker(&self) -> PathBuf {
        self.tools_dir().join("camofox.on")
    }

    /// `~/.config/gimbal-ai/tools/firecrawl.on` (AI8c): gates
    /// `gimbal-firecrawl.service`.
    pub fn firecrawl_marker(&self) -> PathBuf {
        self.tools_dir().join("firecrawl.on")
    }

    /// `~/.config/gimbal-ai/tools/firecrawl/`: the stack's 0600 env file
    /// (its database password), made by the unit's first start.
    pub fn firecrawl_dir(&self) -> PathBuf {
        self.tools_dir().join("firecrawl")
    }

    /// `$XDG_RUNTIME_DIR/gimbal-firecrawl/api.sock`: the gate's 0600 socket,
    /// the only way to Gimbal's Firecrawl (AI8c decision 5).
    pub fn firecrawl_socket(&self) -> PathBuf {
        self.runtime.join("gimbal-firecrawl/api.sock")
    }

    /// `~/.config/gimbal-ai/tools/camofox/access-key`: Camofox's own key,
    /// made on its first start (F8).
    pub fn camofox_access_key(&self) -> PathBuf {
        self.tools_dir().join("camofox/access-key")
    }

    /// `~/.local/state/gimbal-ai/tool-lists.json`: shared servers' tools,
    /// keyed by command and its file's modification time.
    pub fn tool_lists(&self) -> PathBuf {
        self.state_home.join("gimbal-ai/tool-lists.json")
    }

    /// `~/.config/gimbal/agents.json`: the AI switch (D16).
    pub fn agents(&self) -> PathBuf {
        self.config_home.join("gimbal/agents.json")
    }

    /// `~/.config/gimbal-ai/assistant.json`: what the assistant may read
    /// and change (AI8d).
    pub fn assistant_files(&self) -> PathBuf {
        self.config_home.join("gimbal-ai/assistant.json")
    }

    /// `~/.local/state/gimbal-ai/assistant/undo`: the old files kept before
    /// each change the assistant made (AI8d).
    pub fn assistant_undo(&self) -> PathBuf {
        self.state_home.join("gimbal-ai/assistant/undo")
    }

    /// `$XDG_RUNTIME_DIR/gimbal-ai/assistant`: each running question's
    /// scratch folder (an agent program's empty working folder and its
    /// config files, 0700).
    pub fn assistant_runs(&self) -> PathBuf {
        self.runtime.join("gimbal-ai/assistant")
    }

    /// `$XDG_RUNTIME_DIR/gimbal-ai/control.sock`.
    pub fn socket(&self) -> PathBuf {
        self.runtime.join("gimbal-ai/control.sock")
    }

    /// `$XDG_RUNTIME_DIR/gimbal-ai/tailnet.sock`: AI5's tailnet door, only
    /// tailscaled reaches it.
    pub fn tailnet_socket(&self) -> PathBuf {
        self.runtime.join("gimbal-ai/tailnet.sock")
    }

    /// Whether AI is on in `agents.json` (D16): missing or unreadable is
    /// off.
    pub fn ai_on(&self) -> bool {
        std::fs::read_to_string(self.agents())
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get("enabled")?.as_bool())
            .unwrap_or(false)
    }
}

/// Writes `text` whole: a temporary file beside `path`, then a rename.
pub fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_follow_xdg_and_hf_home() {
        let d = Dirs::with(
            Path::new("/home/k"),
            Some("/tmp/gimbal-x/config".into()),
            Some("/tmp/gimbal-x/state".into()),
            None,
            None,
            None,
        );
        assert_eq!(
            d.settings(),
            Path::new("/tmp/gimbal-x/config/gimbal-ai/settings.json")
        );
        assert_eq!(
            d.catalog(),
            Path::new("/tmp/gimbal-x/state/gimbal-ai/catalog.json")
        );
        assert_eq!(d.hf_hub, Path::new("/home/k/.cache/huggingface/hub"));
        let u = Dirs::under(Path::new("/tmp/gimbal-y"));
        assert_eq!(u.data_home, Path::new("/tmp/gimbal-y/.local/share"));
    }
}
