// SPDX-License-Identifier: GPL-3.0-or-later
//! What an installer's lines for a shell start-up file do, in plain words
//! (gimbal-manager-prompts/M44-shell-lines-in-words.md, Part A), and which
//! file is for what (Part B).
//!
//! Installers add these lines mostly so their commands can be typed in a
//! terminal: a folder added to the command search path (PATH), a file of
//! their own loaded, or their program started in each terminal. Gimbal OS
//! already has `~/.local/bin` on that path (gimbal-nix `localBinInPath`), so
//! Hermes's line for it changes nothing; the review says so and adds
//! nothing.
//!
//! The words never say PATH, source or export on their own (A2): the lines
//! themselves stay visible in the review.

use std::collections::BTreeMap;

/// What one part of an installer's lines does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Adds a folder to where a terminal looks for commands.
    AddsFolder { dir: String, commands: Vec<String> },
    /// A folder every Gimbal OS terminal already looks in.
    AlreadyDone { dir: String },
    /// Loads a file of the app's own when a terminal opens.
    LoadsFile { file: String },
    /// Starts a program's set-up in each terminal (`eval "$(x init bash)"`).
    SetsUp { program: String },
    /// Sets a setting (`export NAME=VALUE`, not PATH).
    Setting { name: String, value: Option<String> },
    /// A shortcut (`alias a=...`).
    Shortcut { name: String, command: String },
    /// Tab completion.
    Completion { program: Option<String> },
    /// A line Gimbal can't read.
    Unknown { line: String },
}

impl Kind {
    /// A short name for the test set's JSON (Part C).
    pub fn id(&self) -> &'static str {
        match self {
            Kind::AddsFolder { .. } => "adds-folder",
            Kind::AlreadyDone { .. } => "already-done",
            Kind::LoadsFile { .. } => "loads-file",
            Kind::SetsUp { .. } => "sets-up",
            Kind::Setting { .. } => "setting",
            Kind::Shortcut { .. } => "shortcut",
            Kind::Completion { .. } => "completion",
            Kind::Unknown { .. } => "unknown",
        }
    }
}

/// One part, with its words and what leaving it out means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub kind: Kind,
    pub words: String,
    /// "Without it, …"; `None` when nothing is lost.
    pub without: Option<String>,
}

/// What the run left that helps the words: the commands it installed
/// (paths under the home, `.deno/bin/deno`) and the folders a terminal
/// already looks in (`~/.local/bin`, written with `~`).
#[derive(Debug, Clone, Default)]
pub struct Context<'a> {
    /// The home folder the lines were written in, written as `~`.
    pub home: &'a str,
    pub commands: &'a [String],
    pub on_path: &'a [String],
}

/// Folders every Gimbal OS terminal looks in already (gimbal-nix
/// `environment.localBinInPath`).
pub const ALWAYS_ON_PATH: &[&str] = &["~/.local/bin"];

/// Settings worth saying what they do, by program, after "Starts X in each
/// terminal". Only programs Gimbal knows; others get no guess.
const FEATURES: &[(&str, &str)] = &[
    ("zoxide", "(z to jump to folders you use)"),
    ("starship", "(its prompt)"),
    ("mise", "(the tool versions it manages)"),
    ("atuin", "(its search of your command history)"),
    ("fnm", "(the Node.js versions it manages)"),
    ("direnv", "(each folder's .envrc settings)"),
    ("pyenv", "(the Python versions it manages)"),
    ("rbenv", "(the Ruby versions it manages)"),
    ("nodenv", "(the Node.js versions it manages)"),
    ("thefuck", "(fixing the last command)"),
];

/// Files whose loading Gimbal can name.
const LOADS: &[(&str, &str)] = &[
    (".cargo/env", "rustup's and cargo's commands"),
    (".deno/env", "deno's command"),
    (".atuin/bin/env", "atuin's command"),
    ("nvm.sh", "nvm and the Node.js versions it manages"),
    (".railway/env", "railway's command"),
    (".elan/env", "elan's and Lean's commands"),
    ("sdkman-init.sh", "SDKMAN! and the tools it manages"),
];

fn unquote(s: &str) -> &str {
    let s = s.trim();
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return inner;
        }
    }
    s
}

/// A value with the lines' own variables, `$HOME` and the home folder
/// written out, home as `~`.
fn expand(value: &str, vars: &BTreeMap<String, String>, home: &str) -> String {
    let mut out = unquote(value).to_string();
    // Longest names first, so $PNPM_HOME isn't read as $PNPM.
    let mut names: Vec<&String> = vars.keys().collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    for _ in 0..3 {
        for n in &names {
            out = out
                .replace(&format!("${{{n}}}"), &vars[*n])
                .replace(&format!("${n}"), &vars[*n]);
        }
    }
    out = out
        .replace("${HOME}", "~")
        .replace("$HOME", "~")
        .replace("${XDG_DATA_HOME:-~/.local/share}", "~/.local/share")
        .replace("${XDG_CONFIG_HOME:-~/.config}", "~/.config");
    let home = home.trim_end_matches('/');
    if !home.is_empty() {
        if out == home {
            out = "~".into();
        }
        out = out.replace(&format!("{home}/"), "~/");
    }
    if out.len() > 1 {
        out = out.trim_end_matches('/').to_string();
    }
    out
}

/// The value after `NAME=` at `at` (just past the `=`): a quoted string or
/// up to whitespace or `;`.
fn value_at(line: &str, at: usize) -> &str {
    let rest = &line[at..];
    match rest.chars().next() {
        Some(q @ ('"' | '\'')) => match rest[1..].find(q) {
            Some(end) => &rest[..end + 2],
            None => rest,
        },
        _ => {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == ';')
                .unwrap_or(rest.len());
            &rest[..end]
        }
    }
}

/// Every `NAME=value` in a line that isn't a comparison: the name starts
/// a word (start, space, `;`, `export `, `&&`).
fn assignments(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while let Some(eq) = line[i..].find('=') {
        let eq = i + eq;
        let mut start = eq;
        while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
            start -= 1;
        }
        let name = &line[start..eq];
        let before_ok = start == 0 || matches!(bytes[start - 1], b' ' | b';' | b'\t' | b'(');
        let not_test = !line[eq + 1..].starts_with('=') && (eq == 0 || bytes[eq - 1] != b'!');
        if !name.is_empty()
            && !name.chars().next().is_some_and(|c| c.is_ascii_digit())
            && before_ok
            && not_test
        {
            out.push((name.to_string(), value_at(line, eq + 1).to_string()));
        }
        i = eq + 1;
    }
    out
}

/// The folders a PATH value adds (its parts other than PATH itself).
fn path_dirs(value: &str, vars: &BTreeMap<String, String>, home: &str) -> Vec<String> {
    unquote(value)
        .split(':')
        .map(str::trim)
        .filter(|p| !p.is_empty() && *p != "$PATH" && *p != "${PATH}")
        .map(|p| expand(p, vars, home))
        .collect()
}

fn known_feature(program: &str) -> Option<&'static str> {
    FEATURES
        .iter()
        .find(|(p, _)| *p == program)
        .map(|(_, f)| *f)
}

/// A setting's value shown, unless its name or value looks secret.
fn shown_value(name: &str, value: &str) -> Option<String> {
    let lower = format!("{name} {value}").to_lowercase();
    let secret = [
        "password", "passwd", "token", "secret", "api_key", "apikey", "private", "_key", "auth",
    ]
    .iter()
    .any(|w| lower.contains(w));
    (!secret && !value.is_empty() && value.len() <= 120).then(|| value.to_string())
}

/// The program a `$(...)` or pipe starts: its first word, without a path.
fn program_of(cmd: &str) -> String {
    let cmd = cmd.trim().trim_start_matches("command ");
    let first = cmd.split_whitespace().next().unwrap_or("");
    unquote(first)
        .rsplit('/')
        .next()
        .unwrap_or(first)
        .to_string()
}

/// Reads one shell edit's lines (bash, zsh or fish) into parts.
pub fn parts(lines: &[String], ctx: &Context) -> Vec<Part> {
    let mut vars: BTreeMap<String, String> = BTreeMap::new();
    let mut kinds: Vec<Kind> = Vec::new();
    for raw in lines {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Block keywords and a case's pattern lines carry no action.
        if matches!(
            line,
            "fi" | "esac" | "then" | "else" | "done" | "end" | ";;" | "}"
        ) || line.starts_with("case ")
            || (line.starts_with("if ") && line.ends_with("then"))
            || (line.ends_with(") ;;") && !line.contains("PATH="))
        {
            // One-line case (Hermes's): look inside it below.
            if !(line.starts_with("case ") && line.contains("PATH=")) {
                continue;
            }
        }
        // `*) export PATH=... ;;` inside a case.
        if let Some(rest) = line.strip_prefix("*)") {
            line = rest.trim().trim_end_matches(";;").trim();
        }
        let kind = read_line(line, &mut vars, ctx);
        for k in kind {
            if !kinds.contains(&k) {
                kinds.push(k);
            }
        }
    }
    kinds.into_iter().map(|k| words(k, ctx)).collect()
}

fn read_line(line: &str, vars: &mut BTreeMap<String, String>, ctx: &Context) -> Vec<Kind> {
    let home = ctx.home;
    let words_of: Vec<&str> = line.split_whitespace().collect();
    let first = words_of.first().copied().unwrap_or("");

    // fish: fish_add_path DIR..., set -gx PATH DIR $PATH, set -U fish_user_paths
    if first == "fish_add_path" {
        return words_of[1..]
            .iter()
            .filter(|w| !w.starts_with('-'))
            .map(|w| folder(expand(w, vars, home), ctx))
            .collect();
    }
    if first == "set"
        && words_of
            .iter()
            .any(|w| *w == "PATH" || *w == "fish_user_paths")
    {
        let after = words_of
            .iter()
            .skip_while(|w| **w != "PATH" && **w != "fish_user_paths")
            .skip(1)
            .filter(|w| **w != "$PATH" && **w != "$fish_user_paths");
        return after.map(|w| folder(expand(w, vars, home), ctx)).collect();
    }
    if first == "set" && words_of.len() >= 3 {
        let mut it = words_of[1..].iter().filter(|w| !w.starts_with('-'));
        if let Some(name) = it.next() {
            let value: Vec<&str> = it.copied().collect();
            let value = expand(&value.join(" "), vars, home);
            vars.insert(name.to_string(), value.clone());
            return vec![Kind::Setting {
                name: name.to_string(),
                value: shown_value(name, &value),
            }];
        }
    }

    // A shortcut.
    if first == "alias" {
        let rest = line["alias".len()..].trim();
        if let Some((name, cmd)) = rest.split_once('=') {
            return vec![Kind::Shortcut {
                name: name.trim().to_string(),
                command: unquote(cmd).to_string(),
            }];
        }
    }

    // Tab completion.
    if first == "complete"
        || first == "compinit"
        || first.starts_with("fpath")
        || line.contains("autoload -U compinit")
        || line.contains("bashcompinit")
        || ((line.contains("source <(") || line.contains(". <(")) && line.contains("completion"))
        || (line.contains("completion") && line.contains("| source"))
    {
        let program = line
            .find("<(")
            .map(|i| program_of(&line[i + 2..]))
            .or_else(|| {
                if first == "complete" {
                    words_of.last().map(|w| w.to_string())
                } else {
                    None
                }
            })
            .filter(|p| !p.is_empty());
        return vec![Kind::Completion { program }];
    }

    // `eval "$(prog ...)"` and `prog init fish | source`.
    if first == "eval"
        && let Some(i) = line.find("$(")
    {
        let program = program_of(&line[i + 2..]);
        let inner = &line[i + 2..];
        if inner.contains("completion") {
            return vec![Kind::Completion {
                program: Some(program),
            }];
        }
        return vec![Kind::SetsUp { program }];
    }
    if line.ends_with("| source") || line.ends_with("|source") {
        let program = program_of(line);
        return vec![Kind::SetsUp { program }];
    }

    // Loading a file: `. FILE`, `source FILE`, `[ -s F ] && \. F`.
    let load = |cmd: &str| -> Option<String> {
        let mut w = cmd.split_whitespace();
        let head = w.next()?;
        if matches!(head, "." | "\\." | "source") {
            w.next().map(|f| expand(f, vars, home))
        } else {
            None
        }
    };
    let pieces: Vec<&str> = line.split("&&").map(str::trim).collect();
    if let Some(file) = pieces.iter().find_map(|p| load(p)) {
        return vec![Kind::LoadsFile { file }];
    }

    // Assignments: PATH adds folders, the rest are settings or helpers.
    let assigns = assignments(line);
    if !assigns.is_empty() {
        let exported =
            first == "export" || line.contains("; export ") || line.contains("&& export ");
        let mut out = Vec::new();
        for (name, value) in assigns {
            if name == "PATH" {
                out.extend(
                    path_dirs(&value, vars, home)
                        .into_iter()
                        .map(|d| folder(d, ctx)),
                );
            } else {
                let v = expand(&value, vars, home);
                vars.insert(name.clone(), v.clone());
                // A name only used to build PATH (fnm's FNM_PATH) isn't a
                // setting of its own; an exported one is (pnpm's PNPM_HOME).
                if exported {
                    out.push(Kind::Setting {
                        name: name.clone(),
                        value: shown_value(&name, &v),
                    });
                }
            }
        }
        // `export PATH` after `PATH=...;` is the same addition.
        if !out.is_empty() || line.starts_with(|c: char| c.is_ascii_uppercase()) {
            return out;
        }
    }
    if first == "export" && words_of.len() == 2 && !words_of[1].contains('=') {
        // `export NAME` of a name set earlier: nothing new.
        return Vec::new();
    }
    vec![Kind::Unknown {
        line: line.to_string(),
    }]
}

fn folder(dir: String, ctx: &Context) -> Kind {
    let already = ALWAYS_ON_PATH.contains(&dir.as_str()) || ctx.on_path.contains(&dir);
    if already {
        return Kind::AlreadyDone { dir };
    }
    let inside = dir.trim_start_matches("~/").to_string();
    let commands: Vec<String> = ctx
        .commands
        .iter()
        .filter(|c| {
            std::path::Path::new(c.as_str())
                .parent()
                .is_some_and(|p| p.to_string_lossy() == inside)
        })
        .filter_map(|c| c.rsplit('/').next().map(str::to_string))
        .take(4)
        .collect();
    Kind::AddsFolder { dir, commands }
}

fn words(kind: Kind, _ctx: &Context) -> Part {
    let (words, without) = match &kind {
        Kind::AddsFolder { dir, commands } => match commands.as_slice() {
            [] => (
                format!(
                    "Lets you type its commands in a terminal: adds {dir} to the folders a terminal looks in for commands."
                ),
                Some(format!(
                    "Without it, type its commands by their full path ({dir}/…)."
                )),
            ),
            [one] => (
                format!(
                    "Lets you type {one} in a terminal: adds {dir} to the folders a terminal looks in for commands."
                ),
                Some(format!(
                    "Without it, type {one} by its full path ({dir}/{one})."
                )),
            ),
            many => (
                format!(
                    "Lets you type {} in a terminal: adds {dir} to the folders a terminal looks in for commands.",
                    list(many)
                ),
                Some(format!(
                    "Without it, type them by their full path ({dir}/{}).",
                    many[0]
                )),
            ),
        },
        Kind::AlreadyDone { dir } => (
            format!(
                "Not needed: Gimbal OS already does this ({dir} is already where your terminal looks for commands)."
            ),
            None,
        ),
        Kind::LoadsFile { file } => {
            let what = LOADS
                .iter()
                .find(|(end, _)| file.ends_with(end))
                .map(|(_, w)| *w);
            match what {
                Some(w) => (
                    format!("Loads {file} when a terminal opens, which sets up {w}."),
                    Some(format!("Without it, new terminals don't have {w}.")),
                ),
                None => (
                    format!(
                        "Loads {file} when a terminal opens: the app's own set-up, usually its commands."
                    ),
                    Some(format!(
                        "Without it, new terminals don't get what {file} sets up."
                    )),
                ),
            }
        }
        Kind::SetsUp { program } => match known_feature(program) {
            Some(f) => (
                format!("Starts {program}'s features in each terminal {f}."),
                Some(format!(
                    "Without it, {program}'s features won't work in new terminals."
                )),
            ),
            None => (
                format!("Starts {program}'s set-up in each terminal."),
                Some(format!(
                    "Without it, {program} isn't set up in new terminals."
                )),
            ),
        },
        Kind::Setting { name, value } => (
            match value {
                Some(v) => format!("Sets {name} ({v}) for programs started from a terminal."),
                None => format!(
                    "Sets {name} (a value the installer chose) for programs started from a terminal."
                ),
            },
            Some(format!(
                "Without it, programs started from a terminal don't get {name}."
            )),
        ),
        Kind::Shortcut { name, command } => (
            format!("Adds the shortcut {name} for {command} in terminals."),
            Some(format!("Without it, {name} isn't a shortcut.")),
        ),
        Kind::Completion { program } => (
            match program {
                Some(p) => format!("Lets Tab finish {p}'s commands and names in terminals."),
                None => "Lets Tab finish its commands and names in terminals.".to_string(),
            },
            Some("Without it, Tab won't finish them.".to_string()),
        ),
        Kind::Unknown { line } => (
            format!("Gimbal can't tell what this line does: {line}"),
            None,
        ),
    };
    Part {
        kind,
        words,
        without,
    }
}

fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Whether nothing in these parts is needed on Gimbal OS (every part a
/// folder Gimbal OS already has, or no parts at all).
pub fn not_needed(parts: &[Part]) -> bool {
    parts
        .iter()
        .all(|p| matches!(p.kind, Kind::AlreadyDone { .. }))
}

/// The "without it" sentences of these parts, at most two, without
/// repeats.
pub fn without(parts: &[Part]) -> Option<String> {
    // What matters most first: typing its commands, then its set-up, then
    // the rest.
    let rank = |k: &Kind| match k {
        Kind::AddsFolder { .. } => 0,
        Kind::LoadsFile { .. } => 1,
        Kind::SetsUp { .. } => 2,
        Kind::Completion { .. } => 3,
        Kind::Shortcut { .. } => 4,
        _ => 5,
    };
    let mut sorted: Vec<&Part> = parts.iter().collect();
    sorted.sort_by_key(|p| rank(&p.kind));
    let mut seen: Vec<&str> = Vec::new();
    for p in sorted {
        if let Some(w) = p.without.as_deref()
            && !seen.contains(&w)
        {
            seen.push(w);
        }
    }
    (!seen.is_empty()).then(|| seen.into_iter().take(2).collect::<Vec<_>>().join(" "))
}

/// The shell a start-up file belongs to: `bash`, `sh` (any Bourne shell
/// at login), `zsh` or `fish`.
pub fn shell_of(file: &str) -> &'static str {
    match file {
        ".bashrc" | ".bash_profile" | ".bash_login" => "bash",
        ".profile" => "sh",
        ".zshrc" | ".zshenv" | ".zprofile" => "zsh",
        f if f.starts_with(".config/fish/") => "fish",
        _ => "sh",
    }
}

/// Whether someone whose login shell is `login` (`$SHELL`'s name) uses
/// this file. `.profile` is read at login by bash and other Bourne
/// shells; zsh doesn't read it.
pub fn used_by(file: &str, login: &str) -> bool {
    match shell_of(file) {
        "sh" => login != "zsh" && login != "fish",
        s => s == login,
    }
}

/// Whether making this file would hide another: a login bash reads only
/// the first of ~/.bash_profile, ~/.bash_login and ~/.profile.
pub fn hides_profile(file: &str) -> bool {
    matches!(file, ".bash_profile" | ".bash_login")
}

/// What a start-up file is for, as a row's title (B1). On Gimbal OS the
/// login (greetd) runs through a login shell, so `.profile` is read when
/// you log in and apps opened from the menu see it too (checked Dec 13).
pub fn file_title(file: &str) -> String {
    let what = match file {
        ".bashrc" => "Each terminal window you open",
        ".profile" | ".bash_profile" | ".bash_login" => "When you log in",
        ".zshrc" => "Each zsh terminal you open",
        ".zshenv" => "Every zsh shell",
        ".zprofile" => "When you log in with zsh",
        f if f.starts_with(".config/fish/") => "Each fish terminal you open",
        _ => "Your shell",
    };
    format!("{what} (~/{file})")
}

/// The line under a file's title: what reading it means.
pub fn file_line(file: &str, login: &str) -> &'static str {
    if !used_by(file, login) {
        return "You don't use this shell, so it makes no difference.";
    }
    match file {
        ".profile" | ".bash_profile" | ".bash_login" | ".zprofile" => {
            "Read when you log in; apps you open from the menu see it too, after your next login."
        }
        _ => "Read each time a terminal opens.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ls(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    fn kinds(lines: &[&str], ctx: &Context) -> Vec<Kind> {
        parts(&ls(lines), ctx).into_iter().map(|p| p.kind).collect()
    }

    const HOME: &str = "/home/kyle/p6c4-runs/x/home";

    fn ctx<'a>(commands: &'a [String], on_path: &'a [String]) -> Context<'a> {
        Context {
            home: HOME,
            commands,
            on_path,
        }
    }

    #[test]
    fn hermes_adds_a_folder_gimbal_os_already_has() {
        let c = ctx(&[], &[]);
        let p = parts(
            &ls(&[
                "# Hermes Agent command",
                r#"case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) export PATH="$HOME/.local/bin:$PATH" ;; esac"#,
            ]),
            &c,
        );
        assert_eq!(
            p.iter().map(|p| p.kind.clone()).collect::<Vec<_>>(),
            [Kind::AlreadyDone {
                dir: "~/.local/bin".into()
            }]
        );
        assert!(not_needed(&p));
        assert_eq!(without(&p), None);
        assert!(
            p[0].words
                .starts_with("Not needed: Gimbal OS already does this")
        );
    }

    #[test]
    fn path_folders_in_every_spelling() {
        let cmds = vec![".pixi/bin/pixi".to_string(), ".deno/bin/deno".to_string()];
        let c = ctx(&cmds, &[]);
        let want = |d: &str, cs: &[&str]| Kind::AddsFolder {
            dir: d.into(),
            commands: cs.iter().map(|s| s.to_string()).collect(),
        };
        assert_eq!(
            kinds(&[&format!("export PATH=\"{HOME}/.pixi/bin:$PATH\"")], &c),
            [want("~/.pixi/bin", &["pixi"])]
        );
        assert_eq!(
            kinds(&["PATH=$HOME/.deno/bin:$PATH; export PATH"], &c),
            [want("~/.deno/bin", &["deno"])]
        );
        assert_eq!(
            kinds(&["export PATH=\"$PATH:$HOME/go/bin\""], &c),
            [want("~/go/bin", &[])]
        );
        assert_eq!(
            kinds(
                &[r#"[[ ":$PATH:" != *":$HOME/.x/bin:"* ]] && export PATH="$HOME/.x/bin:$PATH""#],
                &c
            ),
            [want("~/.x/bin", &[])]
        );
        assert_eq!(
            kinds(&["fish_add_path $HOME/.x/bin"], &c),
            [want("~/.x/bin", &[])]
        );
        assert_eq!(
            kinds(&["set -gx PATH $HOME/.x/bin $PATH"], &c),
            [want("~/.x/bin", &[])]
        );
        // A folder already on Gimbal Manager's own PATH.
        let on = vec!["~/.nix-profile/bin".to_string()];
        assert_eq!(
            kinds(
                &["export PATH=$HOME/.nix-profile/bin:$PATH"],
                &ctx(&[], &on)
            ),
            [Kind::AlreadyDone {
                dir: "~/.nix-profile/bin".into()
            }]
        );
    }

    /// The test set's real lines (results 2026-12-05).
    #[test]
    fn the_test_sets_scripts() {
        let c = ctx(&[], &[]);
        // pnpm: a setting and its folder, in a multi-line case.
        assert_eq!(
            kinds(
                &[
                    "# pnpm",
                    &format!("export PNPM_HOME='{HOME}/.local/share/pnpm'"),
                    "case \":$PATH:\" in",
                    "  \":$PNPM_HOME/bin:\"*) ;;",
                    "  *) export PATH=\"$PNPM_HOME/bin:$PATH\" ;;",
                    "esac",
                    "# pnpm end"
                ],
                &c
            ),
            [
                Kind::Setting {
                    name: "PNPM_HOME".into(),
                    value: Some("~/.local/share/pnpm".into())
                },
                Kind::AddsFolder {
                    dir: "~/.local/share/pnpm/bin".into(),
                    commands: vec![]
                }
            ]
        );
        // fnm: a helper name, its folder, its set-up, in an if block.
        assert_eq!(
            kinds(
                &[
                    "# fnm",
                    &format!("FNM_PATH=\"{HOME}/.local/share/fnm\""),
                    "if [ -d \"$FNM_PATH\" ]; then",
                    "  export PATH=\"$FNM_PATH:$PATH\"",
                    "  eval \"$(fnm env --shell bash)\"",
                    "fi"
                ],
                &c
            ),
            [
                Kind::AddsFolder {
                    dir: "~/.local/share/fnm".into(),
                    commands: vec![]
                },
                Kind::SetsUp {
                    program: "fnm".into()
                }
            ]
        );
        // volta: a setting and its folder.
        assert_eq!(
            kinds(
                &[
                    "export VOLTA_HOME=\"$HOME/.volta\"",
                    "export PATH=\"$VOLTA_HOME/bin:$PATH\""
                ],
                &c
            ),
            [
                Kind::Setting {
                    name: "VOLTA_HOME".into(),
                    value: Some("~/.volta".into())
                },
                Kind::AddsFolder {
                    dir: "~/.volta/bin".into(),
                    commands: vec![]
                }
            ]
        );
        // Loads: rustup, deno, atuin, railway (with its markers), fish.
        for (line, file) in [
            (". \"$HOME/.cargo/env\"".to_string(), "~/.cargo/env"),
            (format!(". \"{HOME}/.deno/env\""), "~/.deno/env"),
            (". \"$HOME/.atuin/bin/env\"".to_string(), "~/.atuin/bin/env"),
            (
                "source \"$HOME/.railway/env\"".to_string(),
                "~/.railway/env",
            ),
            (
                "source \"$HOME/.atuin/bin/env.fish\"".to_string(),
                "~/.atuin/bin/env.fish",
            ),
            (
                "[ -s \"$NVM_DIR/nvm.sh\" ] && \\. \"$NVM_DIR/nvm.sh\"".to_string(),
                "$NVM_DIR/nvm.sh",
            ),
        ] {
            assert_eq!(
                kinds(
                    &[
                        "# >>> railway initialize >>>",
                        &line,
                        "# <<< railway initialize <<<"
                    ],
                    &c
                ),
                [Kind::LoadsFile { file: file.into() }],
                "{line}"
            );
        }
        let p = parts(&ls(&[". \"$HOME/.cargo/env\""]), &c);
        assert_eq!(
            p[0].words,
            "Loads ~/.cargo/env when a terminal opens, which sets up rustup's and cargo's commands."
        );
        assert!(!not_needed(&p));
    }

    #[test]
    fn nvm_names_its_folder_first() {
        let c = ctx(&[], &[]);
        assert_eq!(
            kinds(
                &[
                    "export NVM_DIR=\"$HOME/.nvm\"",
                    "[ -s \"$NVM_DIR/nvm.sh\" ] && \\. \"$NVM_DIR/nvm.sh\"  # This loads nvm",
                    "[ -s \"$NVM_DIR/bash_completion\" ] && \\. \"$NVM_DIR/bash_completion\""
                ],
                &c
            ),
            [
                Kind::Setting {
                    name: "NVM_DIR".into(),
                    value: Some("~/.nvm".into())
                },
                Kind::LoadsFile {
                    file: "~/.nvm/nvm.sh".into()
                },
                Kind::LoadsFile {
                    file: "~/.nvm/bash_completion".into()
                }
            ]
        );
    }

    #[test]
    fn set_ups_completions_shortcuts_and_settings() {
        let c = ctx(&[], &[]);
        assert_eq!(
            kinds(&["eval \"$(zoxide init bash)\""], &c),
            [Kind::SetsUp {
                program: "zoxide".into()
            }]
        );
        assert_eq!(
            kinds(&["starship init fish | source"], &c),
            [Kind::SetsUp {
                program: "starship".into()
            }]
        );
        assert_eq!(
            kinds(&["eval \"$(~/.local/bin/mise activate zsh)\""], &c),
            [Kind::SetsUp {
                program: "mise".into()
            }]
        );
        let p = parts(&ls(&["eval \"$(zoxide init bash)\""]), &c);
        assert_eq!(
            p[0].words,
            "Starts zoxide's features in each terminal (z to jump to folders you use)."
        );
        assert_eq!(
            kinds(&["source <(rclone completion bash)"], &c),
            [Kind::Completion {
                program: Some("rclone".into())
            }]
        );
        assert_eq!(
            kinds(&["complete -C /home/x/bin/aws_completer aws"], &c),
            [Kind::Completion {
                program: Some("aws".into())
            }]
        );
        assert_eq!(
            kinds(&["alias ll='ls -l'"], &c),
            [Kind::Shortcut {
                name: "ll".into(),
                command: "ls -l".into()
            }]
        );
        // A secret-looking setting's value isn't shown.
        let p = parts(&ls(&["export DEMO_API_TOKEN=abc123"]), &c);
        assert_eq!(
            p[0].kind,
            Kind::Setting {
                name: "DEMO_API_TOKEN".into(),
                value: None
            }
        );
        assert!(!p[0].words.contains("abc123"));
        assert_eq!(
            kinds(&["some_function_call --flag"], &c),
            [Kind::Unknown {
                line: "some_function_call --flag".into()
            }]
        );
        // The words never say PATH, source or export (A2).
        for p in parts(
            &ls(&[
                "export PATH=$HOME/.x/bin:$PATH",
                ". ~/.x/env",
                "export X=1",
                "eval \"$(x init bash)\"",
            ]),
            &c,
        ) {
            for w in ["PATH", "source", "export"] {
                assert!(!p.words.contains(w), "{}", p.words);
            }
        }
    }

    #[test]
    fn files_by_what_they_are_for() {
        assert_eq!(
            file_title(".bashrc"),
            "Each terminal window you open (~/.bashrc)"
        );
        assert_eq!(file_title(".profile"), "When you log in (~/.profile)");
        assert!(used_by(".profile", "bash") && used_by(".bashrc", "bash"));
        assert!(!used_by(".zshrc", "bash") && !used_by(".profile", "zsh"));
        assert!(used_by(".config/fish/conf.d/x.fish", "fish"));
        assert_eq!(
            file_line(".zshrc", "bash"),
            "You don't use this shell, so it makes no difference."
        );
        assert!(file_line(".profile", "bash").contains("apps you open from the menu"));
    }

    #[test]
    fn without_says_what_is_lost() {
        let cmds = vec![".deno/bin/deno".to_string()];
        let p = parts(
            &ls(&[
                "export PATH=$HOME/.deno/bin:$PATH",
                "export PATH=$HOME/.local/bin:$PATH",
            ]),
            &ctx(&cmds, &[]),
        );
        assert_eq!(
            without(&p).as_deref(),
            Some("Without it, type deno by its full path (~/.deno/bin/deno).")
        );
        assert!(!not_needed(&p));
        // Typing its commands comes before a setting.
        let p = parts(
            &ls(&[
                "export DEMO_HOME=$HOME/.demo",
                "export PATH=$HOME/.deno/bin:$PATH",
            ]),
            &ctx(&cmds, &[]),
        );
        assert!(without(&p).unwrap().starts_with("Without it, type deno"));
    }
}
