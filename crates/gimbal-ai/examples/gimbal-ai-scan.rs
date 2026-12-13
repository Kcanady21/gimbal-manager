// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-ai-scan [FOLDER…]`: what Local AI would list on this computer,
//! read only. Nothing is saved (no settings, no catalog). The FOLDERs are
//! looked in as models folders, besides the saved ones.

use std::path::PathBuf;

use gimbal_ai::{Dirs, Settings, drives::Drives, sys};

fn main() {
    let dirs = Dirs::from_env();
    let mut settings = Settings::load(&dirs.settings());
    for f in std::env::args().skip(1) {
        settings.add_folder(&PathBuf::from(f), true);
    }
    let s = sys::Sys {
        run: &sys::System,
        http: &sys::System,
        dirs: &dirs,
        apps_json: PathBuf::from("/etc/nixos/apps.json"),
    };
    let drives = Drives::read();
    let found = gimbal_ai::find(&s, &settings, &drives, None, &mut |_| {});
    println!("took {} ms", found.took.as_millis());
    for e in &found.engines {
        println!(
            "engine {:<13} installed={} running={} version={} models={}",
            e.id.name(),
            e.installed,
            e.running,
            e.version.as_deref().unwrap_or("-"),
            e.models
        );
    }
    for p in &found.places {
        println!(
            "place {} (store={}, exists={})",
            p.path.display(),
            p.store,
            p.exists
        );
    }
    for m in &found.models {
        println!(
            "model {} | {} | {} | {} | {} | loaded={} | {}",
            m.name,
            m.size_line(),
            m.drive.as_ref().map(|d| d.name.as_str()).unwrap_or("-"),
            m.engines_line().unwrap_or_default(),
            m.context_line().unwrap_or_default(),
            m.loaded,
            m.folder.display()
        );
    }
}
