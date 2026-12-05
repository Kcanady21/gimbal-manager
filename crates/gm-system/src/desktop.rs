// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding an installed app's desktop file for "Open" on its page
//! (gimbal-manager-prompts/P5c-one-page-per-app.md, G7): a file whose name
//! is one of the app's names (`krita.desktop`, `org.kde.krita.desktop`), or
//! whose `Exec` program is the package's main program. No match means no
//! Open button, never a guess.

use std::path::{Path, PathBuf};

/// Where NixOS puts the desktop files of installed packages.
pub const SYSTEM_APPLICATIONS: &str = "/run/current-system/sw/share/applications";

/// The desktop file in `dir` for an app: by name first, then by program.
pub fn find(dir: &Path, names: &[&str], program: &str) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
        .collect();
    files.sort();
    let names: Vec<String> = names
        .iter()
        .filter(|n| !n.is_empty())
        .map(|n| n.to_lowercase())
        .collect();
    let by_name = files.iter().find(|p| {
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let last = stem.rsplit('.').next().unwrap_or(&stem).to_string();
        names.iter().any(|n| *n == stem || *n == last)
    });
    if let Some(p) = by_name {
        return Some(p.clone());
    }
    if program.is_empty() {
        return None;
    }
    files
        .into_iter()
        .find(|p| exec_program(p).as_deref() == Some(program))
}

/// The program an `Exec=` line starts, by its file name.
fn exec_program(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if in_entry && let Some(exec) = line.strip_prefix("Exec=") {
            let first = exec.split_whitespace().next()?.trim_matches('"');
            return Path::new(first)
                .file_name()
                .map(|n| n.to_string_lossy().to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_name_then_by_program() {
        let d = std::env::temp_dir().join(format!("gm-desktop-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let entry = |name: &str, exec: &str| {
            std::fs::write(
                d.join(name),
                format!(
                    "[Desktop Entry]\nName=X\nExec={exec} %U\n[Desktop Action new]\nExec=other\n"
                ),
            )
            .unwrap();
        };
        entry("org.kde.krita.desktop", "krita");
        entry(
            "com.moonlight_stream.Moonlight.desktop",
            "/nix/store/abc/bin/moonlight",
        );
        entry("unrelated.desktop", "\"/nix/store/x/bin/thing\"");
        std::fs::write(d.join("krita.txt"), "").unwrap();
        assert_eq!(
            find(&d, &["krita"], "").unwrap().file_name().unwrap(),
            "org.kde.krita.desktop"
        );
        assert_eq!(
            find(&d, &["moonlight-qt"], "moonlight")
                .unwrap()
                .file_name()
                .unwrap(),
            "com.moonlight_stream.Moonlight.desktop"
        );
        assert_eq!(
            find(&d, &["x"], "thing").unwrap().file_name().unwrap(),
            "unrelated.desktop"
        );
        assert_eq!(
            find(&d, &["nothing"], "other"),
            None,
            "only the main entry's Exec"
        );
        assert_eq!(find(&d, &["nothing"], ""), None);
        assert_eq!(find(&d.join("missing"), &["krita"], ""), None);
    }
}
