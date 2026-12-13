// SPDX-License-Identifier: GPL-3.0-or-later
//! The person's "When you install an app" default (gimbal-manager-
//! prompts/M41-most-up-to-date-or-stable.md, B1): `~/.config/gimbal-
//! manager/settings.json`, written whole. The rules are gm-core's
//! `versions`; gimbald keeps each app's own track in `apps.json`.

use std::path::{Path, PathBuf};

use gm_core::apps::Channel;
use gm_core::versions::{self as v, Held, Settings};

/// `~/.config/gimbal-manager/settings.json` (XDG_CONFIG_HOME's).
pub fn path() -> PathBuf {
    glib::user_config_dir()
        .join("gimbal-manager")
        .join(v::FILE_NAME)
}

/// The settings; a file that can't be used means the defaults ("I want
/// the most up to date"), with a line in the log.
pub fn read(path: &Path) -> Settings {
    let text = std::fs::read_to_string(path).ok();
    let (s, log) = Settings::parse(text.as_deref());
    if let Some(line) = log {
        eprintln!("gimbal-manager: {line}");
    }
    s
}

/// The default for new installs.
pub fn default(path: &Path) -> Channel {
    read(path).install_versions
}

pub fn write(path: &Path, s: &Settings) -> Result<(), String> {
    crate::auto_update::write_whole(path, &s.to_json())
}

/// gimbald's held apps (decision 5); nothing when there's no file.
pub fn held(path: &Path) -> Held {
    v::parse_held(std::fs::read_to_string(path).ok().as_deref())
}
