// SPDX-License-Identifier: GPL-3.0-or-later
//! Apps installed into the home folder by an install command
//! (gimbal-manager-prompts/SCOPE-APPS.md, P6b): the record of exactly which
//! files each one got, so Remove deletes those and nothing else, and the
//! marked blocks of lines Gimbal adds to shell files.
//!
//! The record is `~/.local/share/gimbal-manager/commands.json`, the user's
//! own (no root is involved). Schema 1:
//! `{ "schema": 1, "apps": [ { "id", "name", "command", "installed",
//! "files": [...], "dirs": [...], "shell": [ { "file", "lines" } ] } ] }`,
//! paths relative to the home folder.

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "commands.json";
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellLines {
    pub file: String,
    pub lines: Vec<String>,
    /// Gimbal made the file; Remove deletes it again once it's empty.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeApp {
    pub id: String,
    pub name: String,
    /// The command as pasted.
    pub command: String,
    /// The day it was installed, `YYYY-MM-DD`.
    pub installed: String,
    /// Files and links Gimbal copied in.
    pub files: Vec<String>,
    /// Folders Gimbal created (removed again when empty).
    pub dirs: Vec<String>,
    #[serde(default)]
    pub shell: Vec<ShellLines>,
    /// It lives in a folder of its own (M51 E): `files` are its launchers
    /// and menu entries, and Remove deletes the folder too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locker: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeApps {
    pub schema: u32,
    pub apps: Vec<HomeApp>,
}

impl Default for HomeApps {
    fn default() -> Self {
        HomeApps {
            schema: SCHEMA,
            apps: Vec::new(),
        }
    }
}

impl HomeApps {
    /// A missing file is an empty list.
    pub fn parse(text: Option<&str>) -> Result<HomeApps, String> {
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
            return Ok(HomeApps::default());
        };
        let apps: HomeApps = serde_json::from_str(text)
            .map_err(|e| format!("Gimbal's list of installed commands can't be read: {e}"))?;
        if apps.schema != SCHEMA {
            return Err(format!(
                "Gimbal's list of installed commands is from a newer Gimbal Manager (schema {}).",
                apps.schema
            ));
        }
        Ok(apps)
    }

    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("plain data");
        s.push('\n');
        s
    }

    pub fn get(&self, id: &str) -> Option<&HomeApp> {
        self.apps.iter().find(|a| a.id == id)
    }

    pub fn upsert(&mut self, app: HomeApp) {
        match self.apps.iter_mut().find(|a| a.id == app.id) {
            Some(old) => *old = app,
            None => self.apps.push(app),
        }
    }

    pub fn remove(&mut self, id: &str) -> Option<HomeApp> {
        let i = self.apps.iter().position(|a| a.id == id)?;
        Some(self.apps.remove(i))
    }

    /// Whether any app recorded this file.
    pub fn owns(&self, path: &str) -> bool {
        self.apps.iter().any(|a| a.files.iter().any(|f| f == path))
    }
}

/// `"Claude Code!"` -> `claude-code`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "app".into() } else { out }
}

fn begin(id: &str) -> String {
    format!("# Added by Gimbal Manager for {id}")
}
fn end(id: &str) -> String {
    format!("# End of Gimbal Manager's lines for {id}")
}

/// A shell file with the app's lines added at the end, in a marked block.
/// A block already there for the same app is replaced.
pub fn add_block(existing: &str, id: &str, lines: &[String]) -> String {
    let mut out = remove_block(existing, id);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push('\n');
    }
    out.push_str(&begin(id));
    out.push('\n');
    for l in lines {
        out.push_str(l);
        out.push('\n');
    }
    out.push_str(&end(id));
    out.push('\n');
    out
}

/// A shell file without the app's block (and the blank line before it).
pub fn remove_block(existing: &str, id: &str) -> String {
    let (b, e) = (begin(id), end(id));
    let lines: Vec<&str> = existing.split_inclusive('\n').collect();
    let Some(start) = lines.iter().position(|l| l.trim_end() == b) else {
        return existing.to_string();
    };
    let Some(stop) = lines[start..].iter().position(|l| l.trim_end() == e) else {
        return existing.to_string();
    };
    let stop = start + stop;
    let mut start = start;
    if start > 0 && lines[start - 1].trim().is_empty() {
        start -= 1;
    }
    let mut out: String = lines[..start].concat();
    out.push_str(&lines[stop + 1..].concat());
    out
}

/// A menu entry's name, unless it's hidden (`NoDisplay`, `Hidden`).
pub fn desktop_name(text: &str) -> Option<String> {
    let mut in_entry = false;
    let mut name = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        match line.split_once('=') {
            Some(("Name", v)) => name = Some(v.trim().to_string()),
            Some(("NoDisplay" | "Hidden", v)) if v.trim() == "true" => return None,
            _ => {}
        }
    }
    name.filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_round_trips() {
        let mut apps = HomeApps::parse(None).unwrap();
        apps.upsert(HomeApp {
            id: "opencode".into(),
            name: "opencode".into(),
            command: "curl -fsSL https://opencode.ai/install | bash".into(),
            installed: "2026-12-03".into(),
            files: vec![".opencode/bin/opencode".into()],
            dirs: vec![".opencode".into(), ".opencode/bin".into()],
            shell: vec![ShellLines {
                file: ".bashrc".into(),
                lines: vec!["export PATH=$HOME/.opencode/bin:$PATH".into()],
                created: false,
            }],
            locker: false,
        });
        let again = HomeApps::parse(Some(&apps.to_json())).unwrap();
        assert_eq!(again, apps);
        assert!(again.owns(".opencode/bin/opencode"));
        assert!(HomeApps::parse(Some(r#"{"schema":2,"apps":[]}"#)).is_err());
        let mut again = again;
        assert!(again.remove("opencode").is_some());
        assert!(again.apps.is_empty());
    }

    #[test]
    fn shell_blocks_go_in_and_come_out_exactly() {
        let lines = vec!["export PATH=$HOME/.x/bin:$PATH".to_string()];
        let original = "alias ll='ls -l'\n";
        let added = add_block(original, "x", &lines);
        assert_eq!(
            added,
            "alias ll='ls -l'\n\n# Added by Gimbal Manager for x\nexport PATH=$HOME/.x/bin:$PATH\n# End of Gimbal Manager's lines for x\n"
        );
        // Adding again replaces, never doubles.
        assert_eq!(add_block(&added, "x", &lines), added);
        assert_eq!(remove_block(&added, "x"), original);
        // Another app's block and lines after it stay.
        let two = add_block(&added, "y", &lines) + "echo after\n";
        let without_x = remove_block(&two, "x");
        assert!(!without_x.contains("for x\n"));
        assert!(without_x.contains("for y\n") && without_x.ends_with("echo after\n"));
        // A new file gets just the block.
        assert!(add_block("", "x", &lines).starts_with("# Added"));
        // No block: unchanged.
        assert_eq!(remove_block(original, "x"), original);
    }

    #[test]
    fn names_and_menu_entries() {
        assert_eq!(slug("Claude Code!"), "claude-code");
        assert_eq!(slug("--"), "app");
        assert_eq!(
            desktop_name("[Desktop Entry]\nName=Zed\nExec=zed\n[Desktop Action new]\nName=New\n"),
            Some("Zed".into())
        );
        assert_eq!(
            desktop_name("[Desktop Entry]\nName=X\nNoDisplay=true\n"),
            None
        );
    }
}
