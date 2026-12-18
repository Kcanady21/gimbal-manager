// SPDX-License-Identifier: GPL-3.0-or-later
//! `~/.config/gimbal-ai/settings.json`: the models folders (chosen through
//! AI-D12's question, or added by hand), the drive used last, and the
//! models folder used on each drive (schema 1, AI2); the director's own
//! settings (schema 2, AI4): the default model, each model's context size
//! and switches, idle unload, the reserve for the screens and AI-D15.
//!
//! Schema-versioned, written whole. The director and Gimbal Manager both
//! change it, so every change goes through [`update`]: read, change and
//! write under an `flock` on `settings.json.lock`, so neither loses the
//! other's change. A schema-1 file loads as schema 2 with the defaults.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 2;

/// The reserve kept free on the card that drives the screens, out of the
/// box: 3.5 GB (AI-D13).
pub const RESERVE_MIB: u64 = 3584;

/// One model's settings, by its stable name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSettings {
    /// The context size the person set; None: the default (AI-D14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// **Always load this model**: no memory check for it (AI-D13).
    #[serde(default)]
    pub always_load: bool,
    /// **May stay loaded beside others** (AI-D4).
    #[serde(default)]
    pub beside_others: bool,
    /// Ollama's own `num_ctx` for this model before Gimbal first changed it
    /// (AI4b T6): missing = not recorded, `null` = it had none, a number =
    /// that size. **Use Ollama's own size** puts it back.
    #[serde(
        default,
        deserialize_with = "double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub ollama_own_ctx: Option<Option<u64>>,
}

/// `null` → `Some(None)`, a number → `Some(Some(n))`; a missing key stays
/// `None` through `#[serde(default)]`.
fn double_option<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<u64>>, D::Error> {
    Option::<u64>::deserialize(d).map(Some)
}

impl ModelSettings {
    fn is_default(&self) -> bool {
        *self == ModelSettings::default()
    }
}

fn default_reserve() -> u64 {
    RESERVE_MIB
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub path: PathBuf,
    /// Added with **Add a folder…** (it has **Stop looking here**); chosen
    /// folders were picked for an install.
    #[serde(default)]
    pub by_hand: bool,
}

fn enabled() -> bool {
    true
}

/// AI5: the tailnet door. Only the key's SHA-256 is kept here; the key
/// itself stays in the desktop keyring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tailnet {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub key_sha256: Option<String>,
    /// Share tools found on this computer or added by hand with the other
    /// devices too (missing in old settings reads as true).
    #[serde(default = "enabled")]
    pub found_tools: bool,
}

impl Default for Tailnet {
    fn default() -> Self {
        Tailnet {
            on: false,
            key_sha256: None,
            found_tools: true,
        }
    }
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
    /// The model a request with no model (or `"default"`) gets, by stable
    /// name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// Each model's own settings, by stable name.
    #[serde(default)]
    pub models: BTreeMap<String, ModelSettings>,
    /// Unload after this many idle minutes; None: this computer's default
    /// (off on desktops; on a laptop, 15 minutes while on battery). Some(0):
    /// never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_unload_min: Option<u32>,
    /// MiB kept free on the card that drives the screens.
    #[serde(default = "default_reserve")]
    pub reserve_mib: u64,
    /// AI-D15: engines run in `background.slice`.
    #[serde(default)]
    pub slow_when_busy: bool,
    /// AI5: the tailnet door and the optional key.
    #[serde(default)]
    pub tailnet: Tailnet,
    /// AI6: **Hide this suggestion** on Local AI's card.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_recommendation: bool,
    /// AI9: the two Speech switches (both off out of the box).
    #[serde(default, skip_serializing_if = "Speech::is_default")]
    pub speech: Speech,
}

/// One Speech switch (AI9): on or off, and the model it uses (a stable
/// name; None until one is downloaded or found).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSwitch {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub model: Option<String>,
    /// Reading aloud: the voice out of the box (Kokoro's `af_heart`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
}

/// AI9: **Speech to text** and **Read text aloud**.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Speech {
    #[serde(default)]
    pub to_text: SpeechSwitch,
    #[serde(default)]
    pub aloud: SpeechSwitch,
}

impl Speech {
    fn is_default(&self) -> bool {
        *self == Speech::default()
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            schema: SCHEMA,
            folders: Vec::new(),
            last_drive: None,
            per_drive: BTreeMap::new(),
            maya_folder_added: false,
            default_model: None,
            models: BTreeMap::new(),
            idle_unload_min: None,
            reserve_mib: RESERVE_MIB,
            slow_when_busy: false,
            tailnet: Tailnet::default(),
            hide_recommendation: false,
            speech: Speech::default(),
        }
    }
}

/// `settings.json.lock` beside the file.
fn lock_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".lock");
    PathBuf::from(s)
}

/// Reads, changes and writes the file under its lock; returns what was
/// written. The lock is released when the change is on disk.
pub fn update<R>(
    path: &Path,
    change: impl FnOnce(&mut Settings) -> R,
) -> std::io::Result<(Settings, R)> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path(path))?;
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive)?;
    let mut s = Settings::load(path);
    let r = change(&mut s);
    s.schema = SCHEMA;
    s.models.retain(|_, m| !m.is_default());
    let saved = s.save(path);
    let _ = rustix::fs::flock(&lock, rustix::fs::FlockOperation::Unlock);
    saved.map(|()| (s, r))
}

impl Settings {
    /// The file, or the defaults when it's missing or unreadable. A
    /// schema-1 file reads as schema 2 with the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
            .filter(|s| s.schema <= SCHEMA)
            .map(|mut s| {
                s.schema = SCHEMA;
                s
            })
            .unwrap_or_default()
    }

    /// Writes it whole. Callers that change it use [`update`].
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::dirs::write_whole(path, &(text + "\n"))
    }

    /// One model's settings (the defaults when it has none).
    pub fn model(&self, name: &str) -> ModelSettings {
        self.models.get(name).cloned().unwrap_or_default()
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
                .contains("\"schema\": 2")
        );
        // Unreadable: the defaults.
        std::fs::write(&path, "{nope").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        // A newer schema isn't guessed at.
        std::fs::write(&path, r#"{"schema": 9, "folders": []}"#).unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AI2's schema-1 file loads as schema 2 with the defaults, keeping its
    /// folders.
    #[test]
    fn schema_1_loads_as_schema_2() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai-settings1-{}", std::process::id()));
        let path = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            r#"{"schema": 1, "folders": [{"path": "/m", "by_hand": true}], "maya_folder_added": true}"#,
        )
        .unwrap();
        let s = Settings::load(&path);
        assert_eq!(s.schema, 2);
        assert_eq!(s.folders.len(), 1);
        assert!(s.maya_folder_added);
        assert_eq!(s.reserve_mib, RESERVE_MIB);
        assert_eq!(s.default_model, None);
        assert!(!s.slow_when_busy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AI5 r1 F4: tailnet's found_tools defaults to true, including in a
    /// settings file that was written before the field existed.
    #[test]
    fn tailnet_found_tools_defaults_to_true() {
        let dir =
            std::env::temp_dir().join(format!("gimbal-ai-settings-tailnet-{}", std::process::id()));
        let path = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            r#"{"schema": 2, "tailnet": {"on": true, "key_sha256": null}}"#,
        )
        .unwrap();
        let s = Settings::load(&path);
        assert!(s.tailnet.on);
        assert!(s.tailnet.found_tools);
        let mut off = Settings::default();
        off.tailnet.found_tools = false;
        off.save(&path).unwrap();
        assert!(!Settings::load(&path).tailnet.found_tools);
        std::fs::write(
            &path,
            r#"{"schema": 2, "tailnet": {"on": false, "key_sha256": null}}"#,
        )
        .unwrap();
        assert!(Settings::load(&path).tailnet.found_tools);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two writers at once, many times each: neither loses a change.
    #[test]
    fn two_writers_under_the_lock_lose_nothing() {
        let dir =
            std::env::temp_dir().join(format!("gimbal-ai-settings-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("gimbal-ai/settings.json");
        let a = {
            let path = path.clone();
            std::thread::spawn(move || {
                for i in 0..40 {
                    update(&path, |s| {
                        s.add_folder(Path::new(&format!("/folder-{i}")), true);
                    })
                    .unwrap();
                }
            })
        };
        let b = {
            let path = path.clone();
            std::thread::spawn(move || {
                for i in 0..40 {
                    update(&path, |s| {
                        s.models
                            .entry(format!("model-{i}"))
                            .or_default()
                            .always_load = true;
                    })
                    .unwrap();
                }
            })
        };
        a.join().unwrap();
        b.join().unwrap();
        let s = Settings::load(&path);
        assert_eq!(s.folders.len(), 40);
        assert_eq!(s.models.len(), 40);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
