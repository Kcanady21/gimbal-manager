// SPDX-License-Identifier: GPL-3.0-or-later
//! A run that didn't finish, made readable (gimbal-manager-prompts/
//! M42-failed-install-help.md, Part B): which of the installer's own log
//! files to keep before the sandbox is deleted, how much of each, where
//! they're saved, and the first line that says what went wrong.
//!
//! Hermes's installer, for one, prints only the last 20 lines of a failed
//! step; the real error (`gyp ERR!` from a Node module it compiles) is in
//! `~/.hermes/logs/install.log` inside the sandbox's home.

/// The most log files kept from one run.
pub const MOST_FILES: usize = 5;
/// The most bytes kept from one run's log files together.
pub const MOST_BYTES: u64 = 2 * 1024 * 1024;
/// The longest error line shown.
const LINE_MAX: usize = 240;

/// A `*.log` file in the sandbox's home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFile {
    /// Its path under the home, `.hermes/logs/install.log`.
    pub path: String,
    pub size: u64,
    /// When it was last written, in seconds since 1970.
    pub modified: u64,
}

/// One file to keep and how many bytes of it, from its end (the end of a
/// log is where a failure is).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keep {
    pub path: String,
    pub bytes: u64,
}

/// Whether a path under the home is a log file worth keeping.
pub fn is_log(path: &str) -> bool {
    path.ends_with(".log") && !path.split('/').any(|p| p == "node_modules")
}

/// Which log files to keep: those written since the run started
/// (`started`, seconds since 1970), the newest `MOST_FILES`, sharing
/// `MOST_BYTES` so a big file can't crowd out a small one (each smaller
/// file whole, the rest split evenly). Newest first.
pub fn pick(mut files: Vec<LogFile>, started: u64) -> Vec<Keep> {
    files.retain(|f| is_log(&f.path) && f.modified >= started && f.size > 0);
    files.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
    files.truncate(MOST_FILES);
    let mut by_size: Vec<usize> = (0..files.len()).collect();
    by_size.sort_by_key(|i| files[*i].size);
    let mut left = MOST_BYTES;
    let mut bytes = vec![0; files.len()];
    for (n, i) in by_size.iter().enumerate() {
        let share = left / (files.len() - n) as u64;
        bytes[*i] = files[*i].size.min(share);
        left -= bytes[*i];
    }
    files
        .into_iter()
        .zip(bytes)
        .map(|(f, bytes)| Keep {
            path: f.path,
            bytes,
        })
        .collect()
}

/// The saved copy's file name: the path's parts without their leading
/// dots, joined with `-` (`.hermes/logs/install.log` →
/// `hermes-logs-install.log`).
pub fn saved_name(path: &str) -> String {
    let name: Vec<String> = path
        .split('/')
        .filter(|p| !p.is_empty())
        .map(|p| {
            p.trim_start_matches('.')
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .collect()
        })
        .filter(|p: &String| !p.is_empty())
        .collect();
    if name.is_empty() {
        "log.log".into()
    } else {
        name.join("-")
    }
}

/// A kept file's text: the home folder written as `~`, and the first line
/// dropped when the cut started in the middle of it.
pub fn tidy(text: &str, home: &str, cut: bool) -> String {
    let text = if cut {
        text.split_once('\n').map_or("", |(_, rest)| rest)
    } else {
        text
    };
    let home = home.trim_end_matches('/');
    if home.is_empty() {
        return text.to_string();
    }
    text.replace(&format!("{home}/"), "~/")
        .replace(&format!("{home} "), "~ ")
        .replace(&format!("{home}\n"), "~\n")
}

/// Terminal colours and other escape sequences out of a line.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\r' {
            out.clear();
            continue;
        }
        out.push(c);
    }
    out.trim().to_string()
}

/// How sure a line is to be the error, best first; `None` for a line that
/// isn't one.
fn strength(line: &str) -> Option<u8> {
    let l = line.trim_start_matches(|c: char| !c.is_alphanumeric());
    // node-gyp says "gyp ERR!" on every line of its report; the line that
    // names the cause is the stack's first.
    if line.contains("gyp ERR! stack Error:") || line.contains("gyp ERR! find ") {
        return Some(0);
    }
    if l.starts_with("fatal:")
        || l.starts_with("error:")
        || l.starts_with("Error:")
        || l.starts_with("ERROR:")
        || l.starts_with("ERR_")
        || l.starts_with("error[")
        || line.contains(" ERR_PNPM_")
        || line.contains("npm error ")
        || line.contains("gyp ERR!")
    {
        return Some(1);
    }
    if line.contains(" failed") && !line.contains("0 failed") {
        return Some(2);
    }
    None
}

/// The line that says what went wrong: in the first text with any (the
/// installer's own logs, then what it printed), the first line of the
/// strongest kind found, without colours, cut to 240 characters.
pub fn error_line<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<String> {
    for text in texts {
        let mut best: Option<(u8, String)> = None;
        for line in text.lines() {
            let line = plain(line);
            if let Some(s) = strength(&line)
                && best.as_ref().is_none_or(|(b, _)| s < *b)
            {
                best = Some((s, line));
            }
        }
        if let Some((_, line)) = best {
            return Some(match line.char_indices().nth(LINE_MAX) {
                Some((i, _)) => format!("{}…", &line[..i]),
                None => line,
            });
        }
    }
    None
}

/// Up to `most` lines around `line` in the first text that has it (three
/// quarters before, the rest after), or the last `most` lines of the
/// first text that isn't empty.
pub fn context<'a>(
    texts: impl IntoIterator<Item = &'a str> + Clone,
    line: Option<&str>,
    most: usize,
) -> String {
    if let Some(wanted) = line {
        let wanted = wanted.trim_end_matches('…');
        for text in texts.clone() {
            let lines: Vec<&str> = text.lines().collect();
            if let Some(at) = lines.iter().position(|l| plain(l).starts_with(wanted)) {
                let before = most * 3 / 4;
                let from = at.saturating_sub(before);
                let to = (from + most).min(lines.len());
                return lines[from..to].join("\n");
            }
        }
    }
    texts
        .into_iter()
        .find(|t| !t.trim().is_empty())
        .map(|t| {
            let lines: Vec<&str> = t.lines().collect();
            lines[lines.len().saturating_sub(most)..].join("\n")
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(path: &str, size: u64, modified: u64) -> LogFile {
        LogFile {
            path: path.into(),
            size,
            modified,
        }
    }

    #[test]
    fn only_logs_written_during_the_run_newest_five() {
        let files = vec![
            f(".hermes/logs/install.log", 900_000, 200),
            f(".hermes/logs/old.log", 10, 50),
            f("a.txt", 10, 300),
            f("x/node_modules/y/build.log", 10, 300),
            f("1.log", 1, 101),
            f("2.log", 1, 102),
            f("3.log", 1, 103),
            f("4.log", 1, 104),
            f("5.log", 1, 105),
        ];
        let kept: Vec<String> = pick(files, 100).into_iter().map(|k| k.path).collect();
        assert_eq!(
            kept,
            [
                ".hermes/logs/install.log",
                "5.log",
                "4.log",
                "3.log",
                "2.log"
            ]
        );
    }

    #[test]
    fn big_files_share_what_is_left() {
        let kept = pick(
            vec![
                f("a.log", 10 * MOST_BYTES, 10),
                f("b.log", 100, 11),
                f("c.log", 10 * MOST_BYTES, 12),
            ],
            0,
        );
        let bytes: Vec<(String, u64)> = kept.into_iter().map(|k| (k.path, k.bytes)).collect();
        let half = (MOST_BYTES - 100) / 2;
        assert_eq!(
            bytes,
            [
                ("c.log".into(), half),
                ("b.log".into(), 100),
                ("a.log".into(), half)
            ]
        );
        assert!(half * 2 + 100 <= MOST_BYTES);
    }

    #[test]
    fn saved_names_are_flat_and_plain() {
        assert_eq!(
            saved_name(".hermes/logs/install.log"),
            "hermes-logs-install.log"
        );
        assert_eq!(saved_name("a b/c.log"), "a_b-c.log");
        assert_eq!(saved_name("/"), "log.log");
    }

    #[test]
    fn the_home_folder_becomes_a_tilde() {
        let t = tidy(
            "half a line\nfull log: /home/kyle/.hermes/logs/install.log\ncd /home/kyle\n",
            "/home/kyle",
            true,
        );
        assert_eq!(t, "full log: ~/.hermes/logs/install.log\ncd ~\n");
        assert_eq!(tidy("/home/kyle2/x", "/home/kyle", false), "/home/kyle2/x");
    }

    /// The end of Hermes's install.log from the M42 reproduction: Node 26
    /// has no prebuilt node-pty, and the sandbox had no `make`.
    const HERMES: &str = "\
==> Building the hermes command and apps (2026-12-13T14:02:11Z)
  · fetch failed for mirror 1, using the next one
.../node_modules/node-pty install$ node scripts/prebuild.js || node-gyp rebuild
.../node_modules/node-pty install: gyp info it worked if it ends with ok
.../node_modules/node-pty install: gyp info using node-gyp@12.3.0
.../node_modules/node-pty install: gyp info using node@26.12.1 | linux | x64
.../node_modules/node-pty install: gyp ERR! build error
.../node_modules/node-pty install: gyp ERR! stack Error: not found: make
.../node_modules/node-pty install: gyp ERR! not ok
.../node_modules/node-pty install: Failed
 ERR_PNPM_EXECUTOR_LIFECYCLE_SCRIPT_FAILED  node-pty@1.1.0 install: `node scripts/prebuild.js || node-gyp rebuild`
  ⚠ Retrying Node dependencies without the desktop app
  ✗ Desktop app build owed: desktop dependencies failed
";

    #[test]
    fn the_gyp_stack_line_names_the_cause() {
        assert_eq!(
            error_line([HERMES, "→ Preparing pinned cua-driver (Computer Use)..."]).as_deref(),
            Some(".../node_modules/node-pty install: gyp ERR! stack Error: not found: make")
        );
    }

    #[test]
    fn other_installers_errors() {
        assert_eq!(
            error_line(["Cloning into 'x'...\nfatal: unable to access 'https://x/': Could not resolve host\n"]).as_deref(),
            Some("fatal: unable to access 'https://x/': Could not resolve host")
        );
        assert_eq!(
            error_line(["\u{1b}[31merror:\u{1b}[0m linker `cc` not found\n"]).as_deref(),
            Some("error: linker `cc` not found")
        );
        assert_eq!(
            error_line(["step one\nstep two failed (exit 1)\nError: no space left\n"]).as_deref(),
            Some("Error: no space left"),
            "a clear error beats a \"failed\" line"
        );
        assert_eq!(error_line(["all good\n12 passed, 0 failed\n"]), None);
        // The logs have nothing: what it printed is read next.
        assert_eq!(
            error_line(["", "✗ app products or command publication failed\n"]).as_deref(),
            Some("✗ app products or command publication failed")
        );
        let long = format!("error: {}", "x".repeat(400));
        assert_eq!(error_line([long.as_str()]).unwrap().chars().count(), 241);
    }

    #[test]
    fn the_context_is_around_the_error() {
        let text: String = (0..1000).map(|i| format!("line {i}\n")).collect::<String>()
            + "error: here\n"
            + &(0..100).map(|i| format!("after {i}\n")).collect::<String>();
        let c = context([text.as_str()], Some("error: here"), 200);
        let lines: Vec<&str> = c.lines().collect();
        assert_eq!(lines.len(), 200);
        assert_eq!(lines[150], "error: here");
        assert_eq!(lines[0], "line 850");
        // No error line: the end of the first text that has any.
        let c = context(["", "a\nb\nc"], None, 2);
        assert_eq!(c, "b\nc");
    }
}
