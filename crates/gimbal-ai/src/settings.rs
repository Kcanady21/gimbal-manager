// SPDX-License-Identifier: GPL-3.0-or-later
//! `~/.config/gimbal-ai/settings.json`: the models folders (chosen through
//! AI-D12's question, or added by hand), the drive used last, and the
//! models folder used on each drive. Schema-versioned, written whole.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub path: PathBuf,
    /// Added with **Add a folder…** (it has **Stop looking here**); chosen
    /// folders were picked for an install.
    #[serde(default)]
    pub by_hand: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub schema: u32,
    #[serde(default)]
    pub folders: Vec<Folder>,
    /// The drive used last time (its filesystem UUID).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_drive: Option<String>,
    /// The models folder used on each drive, by filesystem UUID.
    #[serde(default)]
    pub per_drive: BTreeMap<String, PathBuf>,
    /// Maya's existing folder was added once (AI2, T6): taken out by
    /// hand later, it stays out.
    #[serde(default)]
    pub maya_folder_added: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            schema: SCHEMA,
            folders: Vec::new(),
            last_drive: None,
            per_drive: BTreeMap::new(),
            maya_folder_added: false,
        }
    }
}

impl Settings {
    /// The file, or the defaults when it's missing or unreadable.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
            .filter(|s| s.schema <= SCHEMA)
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::dirs::write_whole(path, &(text + "\n"))
    }

    pub fn has(&self, path: &Path) -> bool {
        self.folders.iter().any(|f| f.path == path)
    }

    /// Adds a folder to look in; false when it was there already.
    pub fn add_folder(&mut self, path: &Path, by_hand: bool) -> bool {
        if self.has(path) {
            return false;
        }
        self.folders.push(Folder {
            path: path.to_path_buf(),
            by_hand,
        });
        true
    }

    /// **Stop looking here**: only for a folder added by hand. The files
    /// stay.
    pub fn stop_looking(&mut self, path: &Path) -> bool {
        let before = self.folders.len();
        self.folders.retain(|f| !(f.path == path && f.by_hand));
        before != self.folders.len()
    }

    /// AI-D12's answer: the folder joins the folders, and is remembered as
    /// this drive's models folder and the drive as the last used.
    pub fn chose(&mut self, folder: &Path, drive: Option<&str>) {
        self.add_folder(folder, false);
        if let Some(d) = drive {
            self.last_drive = Some(d.to_string());
            self.per_drive.insert(d.to_string(), folder.to_path_buf());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_join_once_and_only_hand_added_ones_can_go() {
        let mut s = Settings::default();
        assert!(s.add_folder(Path::new("/a"), true));
        assert!(!s.add_folder(Path::new("/a"), false));
        s.chose(Path::new("/b/Models"), Some("uuid-b"));
        assert_eq!(s.last_drive.as_deref(), Some("uuid-b"));
        assert_eq!(s.per_drive["uuid-b"], Path::new("/b/Models"));
        assert!(
            !s.stop_looking(Path::new("/b/Models")),
            "chosen, not by hand"
        );
        assert!(s.stop_looking(Path::new("/a")));
        assert_eq!(s.folders.len(), 1);
    }

    #[test]
    fn saved_whole_and_read_back() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai-settings-{}", std::process::id()));
        let path = dir.join("gimbal-ai/settings.json");
        let mut s = Settings::default();
        s.chose(Path::new("/m/Models"), Some("u"));
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("\"schema\": 1")
        );
        // Unreadable: the defaults.
        std::fs::write(&path, "{nope").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        // A newer schema isn't guessed at.
        std::fs::write(&path, r#"{"schema": 9, "folders": []}"#).unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
