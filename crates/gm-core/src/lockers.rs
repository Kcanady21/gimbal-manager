// SPDX-License-Identifier: GPL-3.0-or-later
//! Lockers (gimbal-manager-prompts/M51-rooms.md, Part E): an app installed
//! by a command gets a home of its own, the one its installer ran in, so
//! what was reviewed is what's installed and Remove deletes one folder.
//!
//! Rules only: which installs belong in the person's own home instead
//! (tools they use themselves), and what of the installer's shell lines its
//! launchers need.

use crate::sandbox::Report;
use crate::shell_lines::{Context, Kind, parts};

/// Tools a person uses from their own terminal and editor, by command:
/// (command, NixOS package).
const TOOLS: &[(&str, &str)] = &[
    ("rustup", "rustup"),
    ("cargo", "rustup"),
    ("rustc", "rustup"),
    ("node", "nodejs"),
    ("npm", "nodejs"),
    ("fnm", "fnm"),
    ("pnpm", "pnpm"),
    ("yarn", "yarn"),
    ("bun", "bun"),
    ("deno", "deno"),
    ("volta", "volta"),
    ("uv", "uv"),
    ("pyenv", "pyenv"),
    ("pixi", "pixi"),
    ("poetry", "poetry"),
    ("conda", "conda"),
    ("micromamba", "micromamba"),
    ("go", "go"),
    ("mise", "mise"),
    ("zig", "zig"),
    ("juliaup", "julia"),
    ("ghcup", "ghc"),
    ("starship", "starship"),
    ("zoxide", "zoxide"),
    ("atuin", "atuin"),
    ("direnv", "direnv"),
    ("fzf", "fzf"),
];

/// Tools with no command of their own on the first day: (folder, name,
/// package).
const TOOL_FOLDERS: &[(&str, &str, &str)] = &[
    (".nvm", "nvm", "nodejs"),
    (".sdkman", "sdkman", "jdk"),
    (".oh-my-zsh", "oh-my-zsh", "oh-my-zsh"),
    (".pyenv", "pyenv", "pyenv"),
];

fn tools_in(report: &Report) -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    for (c, attr) in TOOLS {
        if report.commands.iter().any(|x| x.name == *c) && !out.iter().any(|(_, a)| a == attr) {
            out.push((c, attr));
        }
    }
    for (dir, name, attr) in TOOL_FOLDERS {
        if report.copy.iter().any(|e| e.path == *dir) && !out.iter().any(|(_, a)| a == attr) {
            out.push((name, attr));
        }
    }
    out
}

/// Why this install should go in the person's own home, if it should: it
/// *is* one of their tools, or it works by being loaded into their shell.
pub fn home_reason(report: &Report, name: &str) -> Option<String> {
    let same = |a: &str, b: &str| {
        let f = |s: &str| {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase()
        };
        f(a) == f(b)
    };
    let tools = tools_in(report);
    let shown = report.shown_commands().0;
    let is_tool = tools.iter().any(|(t, _)| same(t, name))
        || (!shown.is_empty()
            && shown.iter().all(|c| {
                TOOLS.iter().any(|(t, _)| {
                    *t == c.name || c.name == "uvx" || c.name == "npx" || c.name == "bunx"
                })
            }));
    if is_tool {
        return Some(format!(
            "{name} is a tool you use yourself, from your own terminal and editor."
        ));
    }
    let needs_shell = report.shell.iter().any(|e| {
        parts(&e.lines, &Context::default()).iter().any(|p| {
            matches!(
                p.kind,
                Kind::SetsUp { .. } | Kind::Shortcut { .. } | Kind::Completion { .. }
            )
        })
    });
    needs_shell.then(|| format!("{name} works by being loaded into your terminal."))
}

/// Tools an installer brought along for itself (E5), which the person may
/// want for themselves too: (name, NixOS package).
pub fn brought_along(report: &Report, name: &str) -> Vec<(&'static str, &'static str)> {
    if home_reason(report, name).is_some() {
        return Vec::new();
    }
    tools_in(report)
}

/// The folders and variables the installer wanted in every terminal, for
/// the app's own launchers (E4). Folders are under the home.
pub fn launch_settings(report: &Report, home: &str) -> (Vec<String>, Vec<(String, String)>) {
    let (mut path, mut env) = (Vec::new(), Vec::new());
    for e in &report.shell {
        let ctx = Context {
            home,
            ..Context::default()
        };
        for p in parts(&e.lines, &ctx) {
            match p.kind {
                Kind::AddsFolder { dir, .. } | Kind::AlreadyDone { dir } => {
                    if let Some(rel) = dir.strip_prefix("~/")
                        && !rel.split('/').any(|c| c == "..")
                        && !path.iter().any(|x| x == rel)
                    {
                        path.push(rel.to_string());
                    }
                }
                Kind::Setting {
                    name,
                    value: Some(v),
                } if !name.starts_with("LD_") && name != "PATH" && name != "HOME" => {
                    let v = v
                        .strip_prefix("~/")
                        .map_or(v.clone(), |r| format!("{home}/{r}"));
                    if !env.iter().any(|(n, _): &(String, String)| *n == name) {
                        env.push((name, v));
                    }
                }
                _ => {}
            }
        }
    }
    (path, env)
}

/// The small program in `~/.local/bin` that starts a locker's command.
pub fn launcher(app: &str, room: &str, command: &str) -> String {
    format!(
        "#!/bin/sh\n# Made by Gimbal Manager: starts {} in its own folder.\nexec /run/current-system/sw/bin/gimbal-room run {room} -- {} \"$@\"\n",
        app.replace(['\n', '\r'], " "),
        crate::sandbox::shell_words(&[command.to_string()])
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::{Distro, Ending, Entry, EntryKind, Found, report};

    fn run(files: &[&str], bashrc: &str) -> Report {
        let mut entries: Vec<Entry> = Vec::new();
        for f in files {
            let mut at = String::new();
            let n = f.split('/').count();
            for (i, part) in f.split('/').enumerate() {
                at = if at.is_empty() {
                    part.into()
                } else {
                    format!("{at}/{part}")
                };
                if !entries.iter().any(|e| e.path == at) {
                    entries.push(Entry {
                        path: at.clone(),
                        kind: if i + 1 == n {
                            EntryKind::File {
                                size: 1,
                                executable: true,
                            }
                        } else {
                            EntryKind::Dir
                        },
                    });
                }
            }
        }
        entries.push(Entry {
            path: ".bashrc".into(),
            kind: EntryKind::File {
                size: 1,
                executable: false,
            },
        });
        report(Found {
            ending: Ending::Finished,
            distro: Distro::ThisSystem,
            entries,
            shell_text: vec![(".bashrc".into(), bashrc.into())],
            events: "",
            trace: "",
            captures: vec![],
            output: "",
        })
    }

    #[test]
    fn your_own_tools_go_in_your_home_and_apps_get_a_locker() {
        let rustup = run(&[".cargo/bin/rustup", ".cargo/bin/cargo"], "");
        assert!(
            home_reason(&rustup, "rustup")
                .unwrap()
                .contains("a tool you use yourself")
        );
        let star = run(&[".local/bin/thing"], "eval \"$(thing init bash)\"\n");
        assert!(
            home_reason(&star, "thing")
                .unwrap()
                .contains("loaded into your terminal")
        );
        let bun = run(
            &[".bun/bin/bun", ".bun/bin/bunx"],
            "export PATH=\"$HOME/.bun/bin:$PATH\"\n",
        );
        assert!(home_reason(&bun, "Bun").is_some());
        // An app that brings rustup along stays an app.
        let app = run(
            &[
                ".local/bin/pengvin",
                ".cargo/bin/rustup",
                ".cargo/bin/cargo",
            ],
            "export PATH=\"$HOME/.cargo/bin:$PATH\"\nexport PENGVIN_HOME=\"$HOME/.pengvin\"\n",
        );
        assert_eq!(home_reason(&app, "PengVIn"), None);
        assert_eq!(brought_along(&app, "PengVIn"), [("rustup", "rustup")]);
        assert!(brought_along(&rustup, "rustup").is_empty());
        let (path, env) = launch_settings(&app, "/home/me");
        assert_eq!(path, [".cargo/bin"]);
        assert_eq!(env[0].0, "PENGVIN_HOME");
    }

    #[test]
    fn a_launcher_goes_through_the_room() {
        let l = launcher(
            "Peng\nVIn",
            "command-pengvin",
            "/home/me/.local/bin/peng vin",
        );
        assert!(l.starts_with("#!/bin/sh\n# Made by Gimbal Manager: starts Peng VIn in"));
        assert!(
            l.ends_with(
                "gimbal-room run command-pengvin -- '/home/me/.local/bin/peng vin' \"$@\"\n"
            ),
            "{l}"
        );
    }
}
