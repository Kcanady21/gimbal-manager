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
        Self::with(
            &home,
            env_dir("XDG_CONFIG_HOME"),
            env_dir("XDG_STATE_HOME"),
            env_dir("XDG_DATA_HOME"),
            env_dir("XDG_CACHE_HOME"),
            hf_hub.or_else(|| hf_home.map(|h| h.join("hub"))),
        )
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
        Dirs {
            home: home.to_path_buf(),
            config_home: config.unwrap_or_else(|| home.join(".config")),
            state_home: state.unwrap_or_else(|| home.join(".local/state")),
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
