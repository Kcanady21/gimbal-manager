// SPDX-License-Identifier: GPL-3.0-or-later
//! The sandbox run of an install command (gimbal-manager-prompts/
//! SCOPE-APPS.md, P6b): the Linux the script is shown, what the run
//! recorded, and the plain-words report built from it. gm-system runs the
//! sandbox (bubblewrap) and hands this module what it found; nothing here
//! touches the system.
//!
//! What the sandbox records, in its `record` folder:
//! - `events`: one line per call of a fake command (`sudo`, `apt-get`,
//!   `systemctl`, ...), a missing command, or a download. Fields are
//!   separated by `\x1f`; the first is the kind.
//! - `trace`: bash's `set -x` output for every shell the command starts,
//!   which shows what the script checked (`/etc/os-release`, `command -v
//!   apt`, `uname -m`).
//! - `download-*`: what a download printed instead of saving (the script
//!   piped into `bash`).

/// The Linux the script is shown. Gimbal OS is the real system, which to
/// an installer is NixOS: `/etc/os-release` has `ID=nixos`,
/// `VENDOR_NAME=NixOS` and a NixOS `CPE_NAME`, `/etc/lsb-release` has
/// `DISTRIB_ID=nixos`; only the display names (`NAME`, `PRETTY_NAME`,
/// `DISTRIB_DESCRIPTION`) say Gimbal OS. The person still sees "Gimbal OS"
/// (Kyle, M44 D1). Ubuntu adds a matching `/etc/os-release`, `lsb_release`
/// and fake apt tools, so a script that only supports Debian-based Linux
/// takes its usual path and the sandbox records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Distro {
    #[default]
    ThisSystem,
    Ubuntu,
}

impl Distro {
    /// Scripts are translated from their Debian path only (SCOPE-APPS.md,
    /// A13), so Ubuntu is the one other Linux offered.
    pub const ALL: [Distro; 2] = [Distro::ThisSystem, Distro::Ubuntu];

    pub fn label(self) -> &'static str {
        match self {
            Distro::ThisSystem => "Gimbal OS",
            Distro::Ubuntu => "Ubuntu 24.04",
        }
    }

    /// `/etc/os-release` to show; `None` keeps the real one.
    pub fn os_release(self) -> Option<&'static str> {
        match self {
            Distro::ThisSystem => None,
            Distro::Ubuntu => Some(
                "PRETTY_NAME=\"Ubuntu 24.04.3 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nVERSION=\"24.04.3 LTS (Noble Numbat)\"\nVERSION_CODENAME=noble\nID=ubuntu\nID_LIKE=debian\nUBUNTU_CODENAME=noble\n",
            ),
        }
    }

    /// Other files in `/etc` that scripts read to tell the Linux apart.
    pub fn etc_files(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Distro::ThisSystem => &[],
            Distro::Ubuntu => &[
                ("debian_version", "trixie/sid\n"),
                (
                    "lsb-release",
                    "DISTRIB_ID=Ubuntu\nDISTRIB_RELEASE=24.04\nDISTRIB_CODENAME=noble\nDISTRIB_DESCRIPTION=\"Ubuntu 24.04.3 LTS\"\n",
                ),
            ],
        }
    }

    /// `lsb_release`'s answers: id, release, codename, description.
    pub fn lsb(self) -> Option<[&'static str; 4]> {
        match self {
            Distro::ThisSystem => None,
            Distro::Ubuntu => Some(["Ubuntu", "24.04", "noble", "Ubuntu 24.04.3 LTS"]),
        }
    }

    /// The fake package tools this Linux has. Gimbal OS has none, so
    /// `command -v apt` fails there as it would for real.
    pub fn package_tools(self) -> &'static [&'static str] {
        match self {
            Distro::ThisSystem => &[],
            Distro::Ubuntu => &[
                "apt",
                "apt-get",
                "apt-cache",
                "apt-key",
                "dpkg",
                "dpkg-query",
                "add-apt-repository",
                "lsb_release",
            ],
        }
    }
}

/// Fake commands every run has: they record what they're asked and act as
/// if it worked.
pub const FAKE_TOOLS: &[&str] = &[
    "sudo",
    "doas",
    "pkexec",
    "systemctl",
    "service",
    "update-rc.d",
    "chkconfig",
    "usermod",
    "useradd",
    "groupadd",
    "gpasswd",
    "adduser",
    "addgroup",
    "update-alternatives",
    "setcap",
];

/// Real tools wrapped so their links are recorded.
pub const DOWNLOAD_TOOLS: &[&str] = &["curl", "wget"];

/// Real tools wrapped for scripts run by the fake sudo (`curl … | sudo
/// bash`, P6d B): there, `id` and `whoami` answer root, and these file
/// commands aimed outside the home folder are recorded as root lines and
/// act as if they worked. Everywhere else they're the real thing.
pub const ROOT_AWARE_TOOLS: &[&str] = &[
    "id", "whoami", "install", "cp", "mv", "ln", "mkdir", "rm", "tee", "chmod", "chown", "tar",
];

/// `gpg`, for apt scripts' `curl … | gpg --dearmor -o /usr/share/keyrings/…`
/// run for root (NodeSource's): its `-o` outside the home folder is
/// recorded like the file commands. In the sandbox even where the system
/// has no gpg (Gimbal OS doesn't); elsewhere it's the real one, or missing.
pub const KEY_TOOLS: &[&str] = &["gpg"];

/// One line of the `events` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub kind: String,
    pub args: Vec<String>,
}

pub fn parse_events(text: &str) -> Vec<Event> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            let mut fields = line.split('\x1f').map(str::to_string);
            let kind = fields.next().unwrap_or_default();
            Event {
                kind,
                args: fields.collect(),
            }
        })
        .collect()
}

/// A command line for showing: words with spaces or quotes are quoted.
pub fn shell_words(words: &[String]) -> String {
    words
        .iter()
        .map(|w| {
            if !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./:=+,@%~".contains(c))
            {
                w.clone()
            } else {
                format!("'{}'", w.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A download a fake `curl`/`wget` passed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub url: String,
    /// "passed on" when it was printed (to a shell or the next command),
    /// else where it was saved, as given.
    pub to: String,
    /// What was printed, for the record (the script itself, usually).
    pub capture: String,
}

/// Where a `curl`/`wget` command line saves: `None` when it prints.
pub fn download_target(tool: &str, args: &[String]) -> Option<String> {
    let mut it = args.iter().peekable();
    let mut target = if tool == "wget" {
        Some("a file named like the link".to_string())
    } else {
        None
    };
    while let Some(a) = it.next() {
        if let Some(v) = a
            .strip_prefix("--output=")
            .or_else(|| a.strip_prefix("--output-document="))
        {
            target = (v != "-").then(|| v.to_string());
        } else if a == "--output" || a == "--output-document" {
            let v = it.next().cloned().unwrap_or_default();
            target = (v != "-").then_some(v);
        } else if a == "--remote-name" || a == "--remote-name-all" {
            target = Some("a file named like the link".into());
        } else if a.len() > 1 && a.starts_with('-') && !a.starts_with("--") {
            // A cluster of short options: `-fsSLo FILE`, `-qO-`, `-O`.
            let flags = &a[1..];
            let (out_flag, remote) = if tool == "wget" {
                ('O', None)
            } else {
                ('o', Some('O'))
            };
            if let Some(i) = flags.find(out_flag) {
                let rest = &flags[i + 1..];
                let v = if rest.is_empty() {
                    it.next().cloned().unwrap_or_default()
                } else {
                    rest.to_string()
                };
                target = (v != "-").then_some(v);
            } else if remote.is_some_and(|r| flags.contains(r)) {
                target = Some("a file named like the link".into());
            } else if tool == "wget" && flags.contains('P') {
                // -P DIR: the directory.
                let v = it.next().cloned().unwrap_or_default();
                target = Some(format!("{v}/"));
            }
        }
    }
    target
}

/// Tools every Linux has; a script checking for them says nothing about
/// which path it takes.
const BASIC_TOOLS: &[&str] = &[
    "awk",
    "basename",
    "cat",
    "chmod",
    "chown",
    "cp",
    "cut",
    "date",
    "dirname",
    "echo",
    "env",
    "find",
    "grep",
    "gzip",
    "head",
    "id",
    "install",
    "ln",
    "ls",
    "mkdir",
    "mktemp",
    "mv",
    "printf",
    "readlink",
    "realpath",
    "rm",
    "rmdir",
    "sed",
    "sh",
    "bash",
    "sleep",
    "sort",
    "tail",
    "tar",
    "tee",
    "test",
    "touch",
    "tr",
    "true",
    "uname",
    "uniq",
    "wc",
    "xargs",
    "sha256sum",
    "shasum",
    "gunzip",
    "unzip",
    "xz",
];

/// What a shell trace says the script checked, in plain words, in order
/// and without repeats.
pub fn looked_for(trace: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut add = |s: String| {
        let basic = s
            .strip_prefix("Whether ")
            .and_then(|r| r.strip_suffix(" is installed"))
            .is_some_and(|t| BASIC_TOOLS.contains(&t));
        let temp = s.contains("XXXX");
        if !basic && !temp && !found.contains(&s) && found.len() < 40 {
            found.push(s);
        }
    };
    for line in trace.lines() {
        let Some(cmd) = line.trim_start_matches('+').strip_prefix(' ') else {
            continue;
        };
        let words: Vec<&str> = cmd.split_whitespace().collect();
        for name in [
            "/etc/os-release",
            "/usr/lib/os-release",
            "/etc/lsb-release",
            "/etc/debian_version",
            "/etc/redhat-release",
            "/etc/fedora-release",
            "/etc/arch-release",
            "/etc/alpine-release",
            "/etc/system-release",
        ] {
            if cmd.contains(name) {
                add(format!("Which Linux this is ({name})"));
            }
        }
        match words.first().map(|w| w.rsplit('/').next().unwrap_or(w)) {
            Some("lsb_release") => add("Which Linux this is (lsb_release)".into()),
            Some("uname") => add("The processor and kernel (uname)".into()),
            Some("ldd") => add("The C library version (ldd)".into()),
            Some("id") if words.contains(&"-u") => add("Whether it runs as root (id -u)".into()),
            _ => {}
        }
        if cmd.contains("/proc/cpuinfo") {
            add("The processor (/proc/cpuinfo)".into());
        }
        for (i, w) in words.iter().enumerate() {
            let next = words.get(i + 1).map(|n| n.trim_matches(['\'', '"']));
            match *w {
                "command" if words.get(i + 1).is_some_and(|f| f.starts_with('-')) => {
                    if let Some(tool) = words.get(i + 2) {
                        add(format!(
                            "Whether {} is installed",
                            tool.trim_matches(['\'', '"'])
                        ));
                    }
                }
                "which" | "hash" => {
                    if let Some(tool) = next.filter(|t| !t.starts_with('-')) {
                        add(format!("Whether {tool} is installed"));
                    }
                }
                "type" => {
                    let tool = words[i + 1..]
                        .iter()
                        .find(|t| !t.starts_with('-'))
                        .map(|t| t.trim_matches(['\'', '"']));
                    if let Some(tool) = tool {
                        add(format!("Whether {tool} is installed"));
                    }
                }
                "-f" | "-d" | "-e" | "-x" | "-s" | "-L" | "-r" => {
                    if let Some(path) = next
                        && (path.starts_with('/') || path.starts_with('~'))
                        && !path.starts_with("/run/gimbal-sandbox")
                        && !path.starts_with("/dev/")
                        && !path.starts_with("/proc/")
                        && !path.starts_with("/tmp")
                        && path != "/"
                        && !path.contains("release")
                        && !path.contains("debian_version")
                    {
                        add(format!("Whether {path} exists"));
                    }
                }
                _ => {}
            }
        }
    }
    found
}

/// A file or folder the run left in the fake home, relative to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    Dir,
    File { size: u64, executable: bool },
    Symlink(String),
}

/// Package tools another Linux has and Gimbal OS doesn't.
pub const OTHER_LINUX_TOOLS: &[&str] = &[
    "apt", "apt-get", "dpkg", "dnf", "yum", "rpm", "zypper", "pacman",
];

/// Why the installer may want another Linux (M44 D3), in words: it
/// checked which Linux this is, and which package tools it tried that
/// Gimbal OS doesn't have. `None` when it did neither.
pub fn other_linux_reason(looked_for: &[String], missing: &[String]) -> Option<String> {
    let checked = looked_for.iter().any(|l| l.starts_with("Which Linux"));
    let tools: Vec<&str> = missing
        .iter()
        .map(String::as_str)
        .filter(|m| OTHER_LINUX_TOOLS.contains(m))
        .collect();
    let tried = match tools.as_slice() {
        [] => None,
        [one] => Some(format!("tried {one}, which Gimbal OS doesn't have")),
        [rest @ .., last] => Some(format!(
            "tried {} and {last}, which Gimbal OS doesn't have",
            rest.join(", ")
        )),
    };
    match (checked, tried) {
        (true, Some(t)) => Some(format!("It checked which Linux this is and {t}.")),
        (false, Some(t)) => Some(format!("It {t}.")),
        (true, None) => Some("It checked which Linux this is.".into()),
        (false, None) => None,
    }
}

/// A line where the installer itself talks about NixOS (M44 D6): it
/// refuses NixOS or points at a Nix package. The first such line, without
/// colours, at most 240 characters.
pub fn nixos_said(output: &str) -> Option<String> {
    output
        .lines()
        .map(|l| clean_terminal(l).trim().to_string())
        .find(|l| {
            let lower = l.to_lowercase();
            (lower.contains("nixos")
                && (lower.contains("not supported")
                    || lower.contains("unsupported")
                    || lower.contains("isn't supported")
                    || lower.contains("is not supported")
                    || lower.contains("nixpkgs")
                    || lower.contains("use nix")))
                || lower.contains("nix-env -i")
                || lower.contains("nix profile install")
                || lower.contains("nixpkgs#")
                || lower.contains("nix-shell -p")
        })
        .map(|l| match l.char_indices().nth(240) {
            Some((i, _)) => format!("{}…", &l[..i]),
            None => l,
        })
}

/// Shell start-up files: their changes are shown and applied as lines,
/// never copied as files.
pub const SHELL_FILES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".config/fish/config.fish",
];

pub fn is_shell_file(path: &str) -> bool {
    SHELL_FILES.contains(&path)
        || (path.starts_with(".config/fish/conf.d/") && path.ends_with(".fish"))
}

/// Paths under these aren't copied: download caches and the like.
pub fn is_temporary(path: &str) -> bool {
    path == ".cache" || path.starts_with(".cache/")
}

/// A command the run added: a program in a `bin` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCommand {
    pub name: String,
    pub path: String,
}

/// Other files, by the folder they're in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub folder: String,
    pub files: usize,
    pub bytes: u64,
}

/// A shell file the run wrote to, and the lines it added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellEdit {
    pub file: String,
    pub lines: Vec<String>,
}

/// How the run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Finished,
    Failed(i32),
    TimedOut,
    Stopped,
}

/// Everything the review screen shows, and what Install copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub ending: Ending,
    pub distro: Distro,
    pub downloads: Vec<Download>,
    pub commands: Vec<NewCommand>,
    pub menu_entries: Vec<String>,
    pub groups: Vec<Group>,
    pub shell: Vec<ShellEdit>,
    /// Files the run put in `.cache` (not copied).
    pub temporary: usize,
    /// What Install copies, folders first.
    pub copy: Vec<Entry>,
    /// Files in the real home that Install would replace (set by gm-system).
    pub replaces: Vec<String>,
    pub looked_for: Vec<String>,
    /// Lines that need the system changed, as typed: `sudo apt-get install
    /// docker-ce`, `systemctl enable docker`.
    pub system_lines: Vec<String>,
    /// Commands it tried that this system doesn't have.
    pub missing: Vec<String>,
    /// Writes outside the home folder that failed.
    pub outside: Vec<String>,
    /// The installer's questions and what was answered (P6d A3), set by
    /// the caller after the run; a secret's answer is never kept.
    pub answers: Vec<Answer>,
}

/// One question the installer asked during the run, and its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub question: String,
    /// What was sent, `""` for the default (Enter alone); empty and
    /// `secret` for a secret.
    pub answer: String,
    pub secret: bool,
}

impl Answer {
    /// "y", "the default", or "an answer was typed" (a secret).
    pub fn shown(&self) -> String {
        if self.secret {
            "an answer was typed (not shown)".to_string()
        } else if self.answer.is_empty() {
            "the default".to_string()
        } else {
            self.answer.clone()
        }
    }
}

/// A question an installer is waiting on (P6d A2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// The question as printed, cleaned.
    pub text: String,
    /// For `[y/N]`-style questions: `Some(default)`, where the default is
    /// `None` when there isn't one (`(y/n)`).
    pub yes_no: Option<Option<bool>>,
    /// It asks for a password, passphrase, token or key (A4).
    pub secret: bool,
}

/// Terminal output made plain (P6d A6): colour and cursor codes taken out,
/// and of text rewritten with carriage returns only what's left on screen
/// (after the last `\r`).
pub fn clean_terminal(text: &str) -> String {
    let after_cr = text.rsplit('\r').next().unwrap_or(text);
    let mut out = String::with_capacity(after_cr.len());
    let mut chars = after_cr.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            match chars.peek() {
                // CSI: ESC [ … final byte in @..~
                Some('[') => {
                    chars.next();
                    for d in chars.by_ref() {
                        if ('@'..='~').contains(&d) {
                            break;
                        }
                    }
                }
                // OSC: ESC ] … BEL or ESC \
                Some(']') => {
                    chars.next();
                    while let Some(d) = chars.next() {
                        if d == '\u{7}' || (d == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {
                    chars.next();
                }
            }
        } else if c != '\u{7}' && (c == '\t' || !c.is_control()) {
            out.push(c);
        }
    }
    out
}

/// The fewest spaces in a row that read as a curses screen being cleared
/// on the sandbox's dumb terminal (24 × 80 = 1920 when it's empty).
const DRAWN_SPACES: usize = 400;

/// Whether a chunk of output is a screen drawn by curses on a terminal
/// that can't clear one (`TERM=dumb`): it writes the screen's blanks out as
/// spaces. Hermes's "Help improve Hermes?" menu does this and then waits
/// for a key, with no full-screen switch to notice (M36).
pub fn drawn_screen(chunk: &str) -> bool {
    let mut run = 0;
    for c in chunk.chars() {
        if c == ' ' {
            run += 1;
            if run >= DRAWN_SPACES {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Whether an unfinished line of output, after a second of silence, is a
/// question (P6d A2): it ends like one (`?`, `:`, `]`, `)`, `>`) or offers
/// a yes/no choice. Progress text (`45%`, `Downloading...`) isn't.
pub fn question(partial: &str) -> Option<Question> {
    // A cursor some prompts draw themselves (Deno's `(Y/n) █`).
    let text = clean_terminal(partial)
        .trim()
        .trim_end_matches(['█', '▌', '▏', '_'])
        .trim()
        .to_string();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    let yes_no = if lower.contains("[y/n]")
        || lower.contains("(y/n)")
        || lower.contains("[yes/no]")
        || lower.contains("(yes/no)")
    {
        if text.contains("[Y/n]") || text.contains("(Y/n)") {
            Some(Some(true))
        } else if text.contains("[y/N]") || text.contains("(y/N)") {
            Some(Some(false))
        } else {
            Some(None)
        }
    } else {
        None
    };
    let ends_like_one = text.ends_with(['?', ':', ']', ')', '>']);
    if yes_no.is_none() && (!ends_like_one || reads_as_progress(&text)) {
        return None;
    }
    let secret = [
        "password",
        "passphrase",
        "token",
        "api key",
        "secret",
        "private key",
    ]
    .iter()
    .any(|w| lower.contains(w));
    Some(Question {
        text,
        yes_no,
        secret,
    })
}

/// Progress that only ends like a question: a line that starts with a
/// word in -ing and asks nothing (Hermes's "Checking out v1.0.1 (attempt
/// 1 of 2)", M36), or one ending in "(N of M)".
fn reads_as_progress(text: &str) -> bool {
    if text.contains('?') {
        return false;
    }
    let first = text
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .split_whitespace()
        .next()
        .unwrap_or("");
    let ing = first.len() > 4 && first.to_lowercase().ends_with("ing");
    let n_of_m = text
        .rsplit_once('(')
        .map(|(_, inside)| {
            let words: Vec<&str> = inside.trim_end_matches(')').split_whitespace().collect();
            words.len() >= 3
                && words[words.len() - 2] == "of"
                && words[words.len() - 1].parse::<u32>().is_ok()
                && words[words.len() - 3].parse::<u32>().is_ok()
        })
        .unwrap_or(false);
    ing || n_of_m
}

/// A question whose prompt ended its line (flyctl's `(Y/n)`, Homebrew's
/// "Press RETURN/ENTER to continue …:", a menu drawn below its question,
/// goose's): `lines` are the finished lines since the last question,
/// oldest first. Only the last eight that aren't blank are read (a menu's
/// choices are drawn below its question, goose's), and a
/// finished line counts only when it reads clearly as one: a yes/no
/// choice, a `?` at its end, or a `:` after words that ask for a key or
/// an answer (found by the install-script test set, P6d).
pub fn question_in_lines(lines: &[String]) -> Option<Question> {
    lines
        .iter()
        .rev()
        .map(|l| clean_terminal(l))
        .filter(|l| !l.trim().is_empty())
        .take(8)
        .find_map(|l| {
            let q = question(&l)?;
            let lower = q.text.to_lowercase();
            let asks = q.yes_no.is_some()
                || q.text.ends_with('?')
                || (q.text.ends_with(':')
                    && [
                        "press", "enter", "type", "choose", "select", "input", "answer",
                    ]
                    .iter()
                    .any(|w| lower.contains(w)));
            asks.then_some(q)
        })
}

impl Report {
    pub fn installs_anything(&self) -> bool {
        self.copy.iter().any(|e| !matches!(e.kind, EntryKind::Dir)) || !self.shell.is_empty()
    }
}

/// Builds the report. `entries` is the fake home after the run (placeholder
/// shell files the run left empty are not in it), `shell_text` the content
/// of each shell file in it, `captures` each download's printed output by
/// its capture name, `output` what the command printed.
pub struct Found<'a> {
    pub ending: Ending,
    pub distro: Distro,
    pub entries: Vec<Entry>,
    pub shell_text: Vec<(String, String)>,
    pub events: &'a str,
    pub trace: &'a str,
    pub captures: Vec<(String, String)>,
    pub output: &'a str,
}

pub fn report(found: Found) -> Report {
    let mut r = Report {
        ending: found.ending,
        distro: found.distro,
        downloads: Vec::new(),
        commands: Vec::new(),
        menu_entries: Vec::new(),
        groups: Vec::new(),
        shell: Vec::new(),
        temporary: 0,
        copy: Vec::new(),
        replaces: Vec::new(),
        looked_for: looked_for(found.trace),
        system_lines: Vec::new(),
        missing: Vec::new(),
        outside: Vec::new(),
        answers: Vec::new(),
    };
    let mut entries = found.entries;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    for e in entries {
        if is_temporary(&e.path) {
            if !matches!(e.kind, EntryKind::Dir) {
                r.temporary += 1;
            }
            continue;
        }
        if is_shell_file(&e.path) {
            continue;
        }
        let is_bin = e
            .path
            .rsplit_once('/')
            .is_some_and(|(dir, _)| dir == "bin" || dir.ends_with("/bin"));
        let runnable = match &e.kind {
            EntryKind::File { executable, .. } => *executable,
            EntryKind::Symlink(_) => true,
            EntryKind::Dir => false,
        };
        let name = e.path.rsplit('/').next().unwrap_or(&e.path).to_string();
        if is_bin && runnable {
            r.commands.push(NewCommand {
                name,
                path: e.path.clone(),
            });
        } else if e.path.starts_with(".local/share/applications/") && name.ends_with(".desktop") {
            r.menu_entries.push(e.path.clone());
        } else if !matches!(e.kind, EntryKind::Dir) {
            let folder = group_folder(&e.path);
            let size = match e.kind {
                EntryKind::File { size, .. } => size,
                _ => 0,
            };
            match r.groups.iter_mut().find(|g| g.folder == folder) {
                Some(g) => {
                    g.files += 1;
                    g.bytes += size;
                }
                None => r.groups.push(Group {
                    folder,
                    files: 1,
                    bytes: size,
                }),
            }
        }
        r.copy.push(e);
    }
    // Folders that only held shell files or temporary files aren't copied.
    let copy_files: Vec<String> = r
        .copy
        .iter()
        .filter(|e| !matches!(e.kind, EntryKind::Dir))
        .map(|e| e.path.clone())
        .collect();
    r.copy.retain(|e| {
        !matches!(e.kind, EntryKind::Dir)
            || copy_files
                .iter()
                .any(|f| f.starts_with(&format!("{}/", e.path)))
    });

    for (file, text) in found.shell_text {
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        while lines.first().is_some_and(|l| l.trim().is_empty()) {
            lines.remove(0);
        }
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        if !lines.is_empty() {
            r.shell.push(ShellEdit { file, lines });
        }
    }
    r.shell.sort_by(|a, b| a.file.cmp(&b.file));

    for ev in parse_events(found.events) {
        match ev.kind.as_str() {
            "download" => {
                // capture name, tool, then the tool's arguments.
                let mut args = ev.args.into_iter();
                let capture_name = args.next().unwrap_or_default();
                let tool = args.next().unwrap_or_default();
                let args: Vec<String> = args.collect();
                let mut capture = found
                    .captures
                    .iter()
                    .find(|(n, _)| *n == capture_name)
                    .map(|(_, t)| t.clone())
                    .unwrap_or_default();
                // A program or an archive passed on (`curl ... | tar x`).
                let binary = capture.contains('\0') || capture.contains('\u{fffd}');
                if binary {
                    capture.clear();
                }
                for url in args.iter().filter(|a| {
                    a.starts_with("http://") || a.starts_with("https://") || a.starts_with("ftp://")
                }) {
                    let to = match download_target(&tool, &args) {
                        Some(t) => t,
                        None if binary => "into the next command".into(),
                        None if capture.is_empty() => "nowhere (nothing came back)".into(),
                        None => "passed on".into(),
                    };
                    r.downloads.push(Download {
                        url: url.clone(),
                        to,
                        capture: capture.clone(),
                    });
                }
            }
            "missing" => {
                if let Some(name) = ev.args.first()
                    && !r.missing.contains(name)
                {
                    r.missing.push(name.clone());
                }
            }
            "root" => {
                // sudo (or doas, pkexec), then what it was asked to run.
                let line = shell_words(&ev.args);
                if !r.system_lines.contains(&line) {
                    r.system_lines.push(line);
                }
            }
            "tool" => {
                // Under sudo, the `root` line already shows it.
                if ev.args.first().map(String::as_str) == Some("1") {
                    continue;
                }
                let line = shell_words(&ev.args[1.min(ev.args.len())..]);
                if !line.is_empty() && !r.system_lines.contains(&line) {
                    r.system_lines.push(line);
                }
            }
            _ => {}
        }
    }
    for line in found.output.lines() {
        if line.contains("Read-only file system") && r.outside.len() < 8 {
            let line = line.trim().to_string();
            if !r.outside.contains(&line) {
                r.outside.push(line);
            }
        }
    }
    r
}

/// `.opencode/bin/x` -> `.opencode`; `.local/share/foo/x` ->
/// `.local/share/foo`; `.config/foo/x` -> `.config/foo`.
fn group_folder(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let keep = match parts.as_slice() {
        [".local", "share" | "state" | "lib", _, _, ..] => 3,
        [".local", _, _, ..] => 2,
        [".config", _, _, ..] => 2,
        [_, _, ..] => 1,
        _ => return "your home folder".into(),
    };
    parts[..keep].join("/")
}

/// The most commands the review lists when none are on the PATH.
const LISTED_COMMANDS: usize = 8;

impl Report {
    /// The commands the review lists, and how many more there are (M36:
    /// Hermes's desktop build left 178, nearly all its own helper programs
    /// deep in its folders). The ones in `~/.local/bin` or `~/bin` when
    /// there are any (what the person types), otherwise the first few.
    pub fn shown_commands(&self) -> (Vec<&NewCommand>, usize) {
        let on_path: Vec<&NewCommand> = self
            .commands
            .iter()
            .filter(|c| c.path.starts_with(".local/bin/") || c.path.starts_with("bin/"))
            .collect();
        let shown = if on_path.is_empty() {
            self.commands.iter().take(LISTED_COMMANDS).collect()
        } else {
            on_path
        };
        let more = self.commands.len() - shown.len();
        (shown, more)
    }
}

/// A name for the app: its first command (on the PATH when one is), else
/// the link's host.
pub fn app_name(report: &Report, link: &str) -> String {
    if let Some(c) = report.shown_commands().0.first() {
        return c.name.clone();
    }
    let host = crate::command::normalize(link);
    host.split('/').next().unwrap_or(&host).to_string()
}

pub fn human_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else if mb >= 1.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{} KB", bytes.div_ceil(1000))
    }
}

/// The file a sandbox run's output is saved under: the app's name made
/// safe for a file name ("hermes-agent"), or "installer", and the time.
pub fn log_name(app: Option<&str>, time: &str) -> String {
    let slug: String = app
        .unwrap_or("installer")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug = if slug.is_empty() {
        "installer".to_string()
    } else {
        slug
    };
    match time.is_empty() {
        true => format!("{slug}.log"),
        false => format!("{slug}-{time}.log"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_logs_are_named_for_the_app() {
        assert_eq!(
            log_name(Some("Hermes Agent"), "20261209-1530"),
            "hermes-agent-20261209-1530.log"
        );
        assert_eq!(log_name(None, "x"), "installer-x.log");
        assert_eq!(log_name(Some("../..//"), ""), "installer.log");
    }

    #[test]
    fn questions_are_told_from_progress() {
        let q = question("Install Starship latest to /usr/local/bin? [y/N] ").unwrap();
        assert_eq!(q.yes_no, Some(Some(false)));
        assert!(!q.secret);
        assert_eq!(
            question("Continue? [Y/n]").unwrap().yes_no,
            Some(Some(true))
        );
        assert_eq!(question("Proceed (y/n)?").unwrap().yes_no, Some(None));
        // Deno draws its own cursor.
        let q = question("Edit shell configs to add deno to the PATH? (Y/n) █").unwrap();
        assert_eq!(q.text, "Edit shell configs to add deno to the PATH? (Y/n)");
        // rustup's menu ends with its prompt.
        let q = question("1) Proceed with standard installation\r\n>").unwrap();
        assert_eq!((q.text.as_str(), q.yes_no), (">", None));
        let q = question("\u{1b}[1mEnter your API token:\u{1b}[0m ").unwrap();
        assert_eq!(q.text, "Enter your API token:");
        assert!(q.secret);
        assert!(question("Password: ").unwrap().secret);
        // Progress and plain unfinished lines aren't questions.
        assert!(question("Downloading... 45%").is_none());
        // Hermes's checkout, quiet for a second (M36): it was sent the
        // answer meant for its menu.
        assert!(question("Checking out v1.0.1 (attempt 1 of 2)").is_none());
        assert!(question("Step (2 of 5)").is_none());
        assert!(question("Installing packages:").is_none());
        // Still questions.
        assert!(question("Choose a version (1-3)").is_some());
        assert!(question("  Choice [default 1]: ").is_some());
        assert!(question("Proceeding is risky. Continue (y/n)").is_some());
        assert!(question("#######        \r##########     ").is_none());
        assert!(question("   ").is_none());
    }

    #[test]
    fn a_curses_screen_on_the_dumb_terminal_is_seen() {
        // What Hermes's menu sent (M36): the screen's blanks, then the menu.
        let screen = format!("{}Help improve Hermes?  -> No thanks", " ".repeat(1920));
        assert!(drawn_screen(&screen));
        assert!(!drawn_screen("  | ✓ uv ready      done"));
        assert!(!drawn_screen(&format!("a{}b", " ".repeat(399))));
    }

    #[test]
    fn a_question_can_end_its_line() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let q = question_in_lines(&l(&[
            "flyctl was installed successfully",
            "flyctl is not in your PATH. Would you like to add it automatically? (Y/n)",
        ]))
        .unwrap();
        assert_eq!(q.yes_no, Some(Some(true)));
        // A menu drawn below its question.
        let q = question_in_lines(&l(&[
            "◆  Share anonymous usage data to help improve goose?",
            "│  ● Yes  / ○ No",
            "└",
        ]))
        .unwrap();
        assert!(q.text.ends_with("goose?"));
        assert!(
            question_in_lines(&l(&[
                "Press RETURN/ENTER to continue or any other key to abort:"
            ]))
            .is_some()
        );
        // Lines that only end like a question don't count once finished.
        assert!(question_in_lines(&l(&["Downloading release:"])).is_none());
        assert!(question_in_lines(&l(&["Installed tools (3)"])).is_none());
        assert!(question_in_lines(&l(&["✓ Installed Atuin 18.26.0", ""])).is_none());
        // A menu below its question, goose's provider choice.
        let q = question_in_lines(&l(&[
            "◆  How would you like to set up your provider?",
            "│  ● OpenRouter Login (Recommended) (Sign in with OpenRouter)",
            "│  ○ Tetrate Agent Router Service Login",
            "│  ○ Manual Configuration",
            "└",
        ]))
        .unwrap();
        assert!(q.text.ends_with("provider?"));
        // Only the last eight lines that aren't blank.
        let mut old = l(&["Continue? [y/N]"]);
        old.extend(l(&["a", "b", "c", "d", "e", "f", "g", "h"]));
        assert!(question_in_lines(&old).is_none());
    }

    #[test]
    fn terminal_output_is_made_plain() {
        assert_eq!(clean_terminal("\u{1b}[32mok\u{1b}[0m done"), "ok done");
        assert_eq!(clean_terminal("10%\r50%\r100% done"), "100% done");
        assert_eq!(clean_terminal("\u{1b}]0;title\u{7}text\u{7}"), "text");
        assert_eq!(clean_terminal("a\tb"), "a\tb");
    }

    #[test]
    fn answers_read_plainly() {
        let a = |answer: &str, secret| Answer {
            question: "q".into(),
            answer: answer.into(),
            secret,
        };
        assert_eq!(a("y", false).shown(), "y");
        assert_eq!(a("", false).shown(), "the default");
        assert_eq!(a("", true).shown(), "an answer was typed (not shown)");
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn events_parse_and_lines_quote() {
        let ev =
            parse_events("root\x1fsudo\x1fapt-get\x1finstall\x1f-y\x1fdocker ce\nmissing\x1fapt\n");
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].kind, "root");
        assert_eq!(
            shell_words(&ev[0].args),
            "sudo apt-get install -y 'docker ce'"
        );
        assert_eq!(ev[1].args, ["apt"]);
    }

    #[test]
    fn download_targets() {
        assert_eq!(download_target("curl", &s(&["-fsSL", "https://a/x"])), None);
        assert_eq!(
            download_target("curl", &s(&["-fsSLo", "out.tgz", "https://a/x"])),
            Some("out.tgz".into())
        );
        assert_eq!(
            download_target("curl", &s(&["-L", "--output", "-", "https://a/x"])),
            None
        );
        assert_eq!(
            download_target("curl", &s(&["-fsSLO", "https://a/x.tgz"])),
            Some("a file named like the link".into())
        );
        assert_eq!(download_target("wget", &s(&["-qO-", "https://a/x"])), None);
        assert_eq!(
            download_target("wget", &s(&["-q", "-O", "/tmp/f", "https://a/x"])),
            Some("/tmp/f".into())
        );
        assert_eq!(
            download_target("wget", &s(&["https://a/x"])),
            Some("a file named like the link".into())
        );
    }

    #[test]
    fn the_trace_says_what_it_checked() {
        let trace = "+ '[' -f /etc/os-release ']'\n+ . /etc/os-release\n++ ID=ubuntu\n+ uname -m\n+ command -v apt-get\n+ command -v mkdir\n+ which curl\n+ '[' -f /tmp/tmp.XXXXXXXX ']'\n++ id -u\n+ '[' -d /home/kyle/.local/bin ']'\n+ '[' -f /etc/os-release ']'\n+ type -P zsh\n";
        assert_eq!(
            looked_for(trace),
            [
                "Which Linux this is (/etc/os-release)",
                "The processor and kernel (uname)",
                "Whether apt-get is installed",
                "Whether curl is installed",
                "Whether it runs as root (id -u)",
                "Whether /home/kyle/.local/bin exists",
                "Whether zsh is installed",
            ]
        );
    }

    fn file(path: &str, size: u64, exe: bool) -> Entry {
        Entry {
            path: path.into(),
            kind: EntryKind::File {
                size,
                executable: exe,
            },
        }
    }
    fn dir(path: &str) -> Entry {
        Entry {
            path: path.into(),
            kind: EntryKind::Dir,
        }
    }

    #[test]
    fn the_report_sorts_out_the_results() {
        let r = report(Found {
            ending: Ending::Finished,
            distro: Distro::ThisSystem,
            entries: vec![
                dir(".opencode"),
                dir(".opencode/bin"),
                file(".opencode/bin/opencode", 40_000_000, true),
                file(".opencode/README", 2_000, false),
                dir(".local"),
                dir(".local/bin"),
                Entry {
                    path: ".local/bin/oc".into(),
                    kind: EntryKind::Symlink("/home/u/.opencode/bin/opencode".into()),
                },
                dir(".local/share"),
                dir(".local/share/applications"),
                file(".local/share/applications/oc.desktop", 300, false),
                dir(".cache"),
                file(".cache/dl.tmp", 9, false),
                dir(".config"),
                dir(".config/fish"),
                file(".config/fish/config.fish", 30, false),
                file(".bashrc", 40, false),
            ],
            shell_text: vec![
                (
                    ".bashrc".into(),
                    "\n# opencode\nexport PATH=$HOME/.opencode/bin:$PATH\n".into(),
                ),
                (
                    ".config/fish/config.fish".into(),
                    "fish_add_path ~/.opencode/bin\n".into(),
                ),
            ],
            events: "download\x1fdownload-1\x1fcurl\x1f-fsSL\x1fhttps://opencode.ai/install\nroot\x1fsudo\x1fapt-get\x1finstall\x1f-y\x1ffzf\ntool\x1f1\x1fapt-get\x1finstall\x1f-y\x1ffzf\ntool\x1f0\x1fsystemctl\x1f--user\x1fenable\x1foc\nmissing\x1fapt\nmissing\x1fapt\n",
            trace: "+ uname -s\n",
            captures: vec![("download-1".into(), "#!/bin/bash\necho hi\n".into())],
            output: "mkdir: cannot create directory '/usr/local/bin': Read-only file system\n",
        });
        assert_eq!(r.commands.len(), 2);
        assert_eq!(r.commands[0].name, "oc");
        assert_eq!(r.commands[1].name, "opencode");
        assert_eq!(app_name(&r, "https://opencode.ai/install"), "oc");
        // The review lists the one on the PATH; the other is counted (M36).
        let (shown, more) = r.shown_commands();
        assert_eq!(
            (
                shown.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
                more
            ),
            (vec!["oc"], 1)
        );
        assert_eq!(r.menu_entries, [".local/share/applications/oc.desktop"]);
        assert_eq!(
            r.groups,
            [Group {
                folder: ".opencode".into(),
                files: 1,
                bytes: 2_000
            }]
        );
        assert_eq!(r.temporary, 1);
        // Shell files and .cache aren't copied, nor folders left empty.
        let copied: Vec<&str> = r.copy.iter().map(|e| e.path.as_str()).collect();
        assert!(copied.contains(&".opencode/bin/opencode"));
        assert!(copied.contains(&".local/share"));
        assert!(!copied.contains(&".bashrc"));
        assert!(!copied.contains(&".config"));
        assert!(!copied.iter().any(|p| p.starts_with(".cache")));
        assert_eq!(r.shell.len(), 2);
        assert_eq!(r.shell[0].file, ".bashrc");
        assert_eq!(
            r.shell[0].lines,
            ["# opencode", "export PATH=$HOME/.opencode/bin:$PATH"]
        );
        assert_eq!(
            r.downloads,
            [Download {
                url: "https://opencode.ai/install".into(),
                to: "passed on".into(),
                capture: "#!/bin/bash\necho hi\n".into()
            }]
        );
        assert_eq!(
            r.system_lines,
            ["sudo apt-get install -y fzf", "systemctl --user enable oc"]
        );
        assert_eq!(r.missing, ["apt"]);
        assert_eq!(r.outside.len(), 1);
        assert!(r.installs_anything());
        assert_eq!(r.looked_for, ["The processor and kernel (uname)"]);
    }

    #[test]
    fn why_another_linux_in_words() {
        let looked = vec!["Which Linux this is (/etc/os-release)".to_string()];
        let missing = vec![
            "apt-get".to_string(),
            "curl".to_string(),
            "dpkg".to_string(),
        ];
        assert_eq!(
            other_linux_reason(&looked, &missing).as_deref(),
            Some(
                "It checked which Linux this is and tried apt-get and dpkg, which Gimbal OS doesn't have."
            )
        );
        assert_eq!(
            other_linux_reason(&[], &["apt".to_string()]).as_deref(),
            Some("It tried apt, which Gimbal OS doesn't have.")
        );
        assert_eq!(other_linux_reason(&[], &["curl".to_string()]), None);
    }

    #[test]
    fn an_installer_talking_about_nixos() {
        assert_eq!(
            nixos_said("Checking...\n\u{1b}[31mERROR: NixOS is not supported, install it from nixpkgs\u{1b}[0m\n").as_deref(),
            Some("ERROR: NixOS is not supported, install it from nixpkgs")
        );
        assert_eq!(
            nixos_said("On Nix, run: nix profile install nixpkgs#demo\n").as_deref(),
            Some("On Nix, run: nix profile install nixpkgs#demo")
        );
        assert_eq!(
            nixos_said("Detected nixos 26.11\nInstalling to ~/.demo\n"),
            None
        );
    }
}
