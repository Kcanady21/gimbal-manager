// SPDX-License-Identifier: GPL-3.0-or-later
//! Update checks for imported `.deb` apps (gimbal-manager-prompts/
//! P5d-deb-updates.md). Pure: gm-system fetches, this reads what came back.
//!
//! Where an app is checked, in order (U2, U3):
//! 1. gimbal-nix's hand list (`lib/deb-updates.nix`, the index's
//!    `debUpdates`), by `Package:` name;
//! 2. a source the user set (`~/.config/gimbal-manager/deb-sources.json`),
//!    typed in or suggested by the assistant, and checked before it was
//!    saved;
//! 3. the GitHub release link the file was downloaded from, if it was.
//!
//! Never by the app's name alone.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::appimage::version_from_file_name;
use crate::appimage_update::{Available, github_download, version_glob};
use crate::apps::DebApp;
use crate::debver;

/// One source, as the hand list and the saved-sources file write it: exactly
/// one of the fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apt: Option<AptSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<GitHubSource>,
    /// VS Code's update API platform, such as `linux-deb-x64`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vscode: Option<String>,
    /// A link whose redirect names the version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    /// A link that never names the version: checked weekly by downloading
    /// (U6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed: Option<String>,
}

/// A vendor's apt repository. An empty `component` is a flat repository
/// (`deb https://download.sublimetext.com/ apt/stable/`): its index is
/// `REPO/DIST/Packages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AptSource {
    pub repo: String,
    pub dist: String,
    #[serde(default)]
    pub component: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubSource {
    /// `owner/name`.
    pub repo: String,
    /// The asset's name with its version as `*`; empty means "the release's
    /// amd64 `.deb`".
    #[serde(default)]
    pub asset: String,
}

/// Where to check one app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Apt(AptSource),
    GitHub(GitHubSource),
    VsCode(String),
    Latest(String),
    Fixed(String),
}

impl SourceEntry {
    pub fn source(&self) -> Option<Source> {
        let https = |u: &String| u.starts_with("https://");
        if let Some(a) = &self.apt {
            return https(&a.repo).then(|| Source::Apt(a.clone()));
        }
        if let Some(g) = &self.github {
            return valid_repo(&g.repo).then(|| Source::GitHub(g.clone()));
        }
        if let Some(v) = &self.vscode {
            return Some(Source::VsCode(v.clone()));
        }
        if let Some(u) = &self.latest {
            return https(u).then(|| Source::Latest(u.clone()));
        }
        if let Some(u) = &self.fixed {
            return https(u).then(|| Source::Fixed(u.clone()));
        }
        None
    }

    pub fn from_source(source: &Source) -> SourceEntry {
        let mut e = SourceEntry::default();
        match source {
            Source::Apt(a) => e.apt = Some(a.clone()),
            Source::GitHub(g) => e.github = Some(g.clone()),
            Source::VsCode(v) => e.vscode = Some(v.clone()),
            Source::Latest(u) => e.latest = Some(u.clone()),
            Source::Fixed(u) => e.fixed = Some(u.clone()),
        }
        e
    }
}

fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

impl Source {
    /// In plain words, for the page: "Slack's apt repository at
    /// packagecloud.io".
    pub fn describe(&self) -> String {
        let host = |u: &str| {
            u.trim_start_matches("https://")
                .split('/')
                .next()
                .unwrap_or("")
                .to_string()
        };
        match self {
            Source::Apt(a) => format!("its apt repository at {}", host(&a.repo)),
            Source::GitHub(g) => format!("its GitHub releases ({})", g.repo),
            Source::VsCode(_) => "VS Code's update service".into(),
            Source::Latest(u) | Source::Fixed(u) => format!("its download link at {}", host(u)),
        }
    }

    /// Checked weekly by downloading (U6), not in the daily check.
    pub fn is_fixed(&self) -> bool {
        matches!(self, Source::Fixed(_))
    }
}

/// How the app is checked, and where that came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub source: Source,
    pub from: From,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    HandList,
    Saved,
    DownloadLink,
}

/// Where to check an app, or `None` when Gimbal doesn't know (U2, U3).
pub fn query(
    app: &DebApp,
    hand_list: &BTreeMap<String, SourceEntry>,
    saved: &BTreeMap<String, SourceEntry>,
) -> Option<Query> {
    if let Some(s) = hand_list.get(&app.id).and_then(SourceEntry::source) {
        return Some(Query {
            source: s,
            from: From::HandList,
        });
    }
    if let Some(s) = saved.get(&app.id).and_then(SourceEntry::source) {
        return Some(Query {
            source: s,
            from: From::Saved,
        });
    }
    let (owner, repo, _tag, file) = github_download(app.url.as_deref()?)?;
    Some(Query {
        source: Source::GitHub(GitHubSource {
            repo: format!("{owner}/{repo}"),
            asset: version_glob(&file),
        }),
        from: From::DownloadLink,
    })
}

/// The apt `Packages` index for amd64.
pub fn packages_url(a: &AptSource) -> String {
    if a.component.is_empty() {
        return format!(
            "{}/{}/Packages",
            a.repo.trim_end_matches('/'),
            a.dist.trim_matches('/')
        );
    }
    format!(
        "{}/dists/{}/{}/binary-amd64/Packages",
        a.repo.trim_end_matches('/'),
        a.dist.trim_matches('/'),
        a.component.trim_matches('/')
    )
}

/// The newest `package` for amd64 (or `all`) in an apt `Packages` index
/// (U4).
pub fn from_packages(text: &str, package: &str, repo: &str) -> Result<Available, String> {
    let mut best: Option<BTreeMap<String, String>> = None;
    for stanza in text.split("\n\n") {
        let mut fields = BTreeMap::new();
        let mut last = String::new();
        for line in stanza.lines() {
            if line.starts_with([' ', '\t']) {
                continue; // a continued field (Description); not needed
            }
            if let Some((k, v)) = line.split_once(':') {
                last = k.trim().to_string();
                fields.insert(last.clone(), v.trim().to_string());
            }
        }
        let _ = last;
        if fields.get("Package").map(String::as_str) != Some(package) {
            continue;
        }
        let arch = fields.get("Architecture").map(String::as_str);
        if !matches!(arch, Some("amd64") | Some("all")) {
            continue;
        }
        let version = fields.get("Version").cloned().unwrap_or_default();
        let newer = best.as_ref().is_none_or(|b| {
            debver::is_newer(&version, b.get("Version").map(String::as_str).unwrap_or(""))
        });
        if newer {
            best = Some(fields);
        }
    }
    let f = best.ok_or_else(|| format!("The repository doesn't list {package}."))?;
    let file = f.get("Filename").cloned().unwrap_or_default();
    if file.is_empty() || file.starts_with('/') {
        return Err("The repository's entry has no usable file.".into());
    }
    if !repo.starts_with("https://") {
        return Err("The repository isn't https.".into());
    }
    let url = resolve(repo, &file).ok_or("The repository's entry has no usable file.")?;
    Ok(Available {
        version: f.get("Version").cloned().unwrap_or_default(),
        file_name: file.rsplit('/').next().unwrap_or(&file).to_string(),
        url,
        sha256: f
            .get("SHA256")
            .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
            .map(|s| s.to_ascii_lowercase()),
        sha1: None,
        size: f.get("Size").and_then(|s| s.parse().ok()),
    })
}

/// `file` relative to the repository's address, `..` included (Warp's index
/// says `../../stable/…`): on the same host, never above its root.
fn resolve(repo: &str, file: &str) -> Option<String> {
    let rest = repo.strip_prefix("https://")?.trim_end_matches('/');
    let (host, base) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty() {
        return None;
    }
    let mut path: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in file.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                path.pop()?;
            }
            p => path.push(p),
        }
    }
    Some(format!("https://{host}/{}", path.join("/")))
}

/// VS Code's update API answer (`productVersion`, `url`, `sha256hash`).
pub fn from_vscode(body: &str) -> Result<Available, String> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|_| "VS Code's answer couldn't be read.".to_string())?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let url = s("url");
    if !url.starts_with("https://") {
        return Err("VS Code's answer has no https download.".into());
    }
    Ok(Available {
        version: s("productVersion"),
        file_name: url.rsplit('/').next().unwrap_or("code.deb").to_string(),
        url,
        sha256: Some(s("sha256hash").to_ascii_lowercase())
            .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())),
        sha1: None,
        size: None,
    })
}

/// The version a "latest" link's final address names: in the file name
/// (`cursor_3.32.25_amd64.deb`), else a folder (`…/prod/7.2.5.6661/…`).
pub fn version_in_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let mut segments: Vec<&str> = path.split('/').collect();
    let file = segments.pop().unwrap_or("");
    if let Some(v) = version_from_file_name(file) {
        return Some(v);
    }
    segments.iter().rev().take(3).find_map(|s| {
        let s = s.strip_prefix('v').unwrap_or(s);
        let parts: Vec<&str> = s.split('.').collect();
        (parts.len() >= 2
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())))
        .then(|| s.to_string())
    })
}

/// A "latest" link's result from where it ends up.
pub fn from_redirect(final_url: &str) -> Result<Available, String> {
    if !final_url.starts_with("https://") {
        return Err("The download link doesn't end at https.".into());
    }
    let version =
        version_in_url(final_url).ok_or("The download link doesn't say which version it is.")?;
    Ok(Available {
        version,
        file_name: final_url
            .split(['?', '#'])
            .next()
            .unwrap_or(final_url)
            .rsplit('/')
            .next()
            .unwrap_or("update.deb")
            .to_string(),
        url: final_url.to_string(),
        sha256: None,
        sha1: None,
        size: None,
    })
}

/// GitHub's releases list (`/repos/O/R/releases`): the newest release that
/// isn't a draft or prerelease and has a matching `.deb`.
pub fn from_github_releases(body: &str, asset: &str) -> Result<Available, String> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|_| "GitHub's answer couldn't be read.".to_string())?;
    let releases = v.as_array().ok_or("GitHub's answer has no releases.")?;
    for r in releases {
        let flag = |k: &str| r.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        if flag("draft") || flag("prerelease") {
            continue;
        }
        let pattern = if asset.is_empty() {
            match any_amd64_deb(r) {
                Some(name) => name,
                None => continue,
            }
        } else {
            asset.to_string()
        };
        let exact = !pattern.contains('*');
        let single = serde_json::to_string(r).unwrap_or_default();
        let found = if exact {
            exact_asset(r, &pattern)
        } else {
            crate::appimage_update::from_github_release(&single, &pattern, false).ok()
        };
        if let Some(mut a) = found {
            if a.version.is_empty() || version_from_file_name(&a.file_name).is_none() {
                a.version = r
                    .get("tag_name")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .trim_start_matches(|c: char| !c.is_ascii_digit())
                    .to_string();
            }
            return Ok(a);
        }
    }
    Err("No release has a matching .deb.".into())
}

/// The release's one `.deb` for amd64 (when the source names none).
fn any_amd64_deb(release: &serde_json::Value) -> Option<String> {
    let names: Vec<String> = release
        .get("assets")?
        .as_array()?
        .iter()
        .filter_map(|a| a.get("name").and_then(|n| n.as_str()).map(String::from))
        .filter(|n| n.ends_with(".deb"))
        .filter(|n| {
            let l = n.to_lowercase();
            !["arm64", "aarch64", "armhf", "i386", "armv7"]
                .iter()
                .any(|a| l.contains(a))
        })
        .collect();
    match names.as_slice() {
        [one] => Some(one.clone()),
        many => many
            .iter()
            .find(|n| n.contains("amd64") || n.contains("x86_64"))
            .cloned(),
    }
}

/// Extracts `owner/repo` from a GitHub URL (repo page, releases page, or
/// release download link).
pub fn github_repo_from_url(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("https://github.com/")?;
    let mut parts = rest.split(['/', '?', '#']).filter(|s| !s.is_empty());
    let owner = parts.next()?;
    let repo = parts.next()?.trim_end_matches(".git");
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    let valid = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    (valid(owner) && valid(repo)).then(|| format!("{owner}/{repo}"))
}

fn is_tar_asset(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [
        ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.zst", ".tzst", ".tar.bz2", ".tbz2", ".tar",
    ]
    .iter()
    .any(|ext| l.ends_with(ext))
}

/// A tar file name without its version: `foo-1.2-linux-x86_64.tar.gz` and
/// `foo-2.0-linux-x86_64.tar.xz` are the same file of two releases.
fn tar_name_shape(name: &str) -> Vec<String> {
    let low = name.to_ascii_lowercase();
    crate::tarapp::strip_suffix(&low)
        .unwrap_or(&low)
        .split(['-', '_', '.', ' ', '+'])
        .filter(|w| {
            let w = w.strip_prefix('v').unwrap_or(w);
            !w.is_empty() && !w.starts_with(|c: char| c.is_ascii_digit())
        })
        .map(str::to_string)
        .collect()
}

/// Words that say which computer or build a file is for, not which app.
const BUILD_WORDS: &[&str] = &[
    "linux", "linux64", "x86", "x64", "amd64", "unknown", "pc", "gnu", "glibc", "musl", "static",
];

/// Picks the release's tar for the installed app: the file named like the
/// installed one (`installed_file`), else the one Linux x86-64 file that can
/// be meant. More than one left means none is picked (M52 r2 G3).
fn matching_tar(
    release: &serde_json::Value,
    installed_file: Option<&str>,
    id: &str,
) -> Option<String> {
    let names: Vec<String> = release
        .get("assets")?
        .as_array()?
        .iter()
        .filter_map(|a| a.get("name").and_then(|n| n.as_str()).map(String::from))
        .filter(|n| is_tar_asset(n))
        .collect();
    if let Some(file) = installed_file {
        let shape = tar_name_shape(file);
        let same: Vec<&String> = names
            .iter()
            .filter(|n| tar_name_shape(n) == shape)
            .collect();
        let ending = |n: &str| n.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if let Some(n) = same
            .iter()
            .find(|n| ending(n) == ending(file))
            .or(same.first())
        {
            return Some(n.to_string());
        }
    }
    let has = |n: &str, words: &[&str]| {
        let l = n.to_ascii_lowercase();
        words.iter().any(|w| l.contains(w))
    };
    let mut left: Vec<String> = names
        .into_iter()
        .filter(|n| {
            // Other systems, other processors, source code, debug files.
            !has(
                n,
                &[
                    "arm64", "aarch64", "armhf", "armv7", "armv6", "i386", "i686", "ia32",
                    "linux32", "riscv", "ppc64", "s390", "loong", "mips", "darwin", "macos", "osx",
                    "apple", "win32", "win64", "windows", "freebsd", "openbsd", "netbsd",
                    "android", "source", "src", "debug", "dbgsym", "symbols", "dsym",
                ],
            )
        })
        .collect();
    // Each step keeps what it can, and is skipped when it would leave none.
    let mut keep = |test: &dyn Fn(&str) -> bool| {
        let kept: Vec<String> = left.iter().filter(|n| test(n)).cloned().collect();
        if !kept.is_empty() {
            left = kept;
        }
    };
    let x86 = |n: &str| has(n, &["x86_64", "amd64", "x64", "linux64"]);
    keep(&|n| x86(n) && has(n, &["linux"]));
    keep(&x86);
    keep(&|n| {
        let app: Vec<String> = tar_name_shape(n)
            .into_iter()
            .filter(|w| !BUILD_WORDS.contains(&w.as_str()))
            .collect();
        app.join("-") == id.to_ascii_lowercase()
    });
    keep(&|n| !has(n, &["musl"]));
    let first = left.first()?;
    // It has to say it's for this computer.
    if !x86(first) && !has(first, &["linux"]) {
        return None;
    }
    // The same file packed two ways (.tar.gz and .tar.xz) is one choice.
    left.iter()
        .all(|n| tar_name_shape(n) == tar_name_shape(first))
        .then(|| first.clone())
}

/// The newest non-draft, non-prerelease GitHub release's version and optional
/// matching Linux x86_64 tar asset. Returns `(version, Option<Available>)`.
pub fn from_github_tar_releases(
    body: &str,
    installed_file: Option<&str>,
    id: &str,
) -> Result<(String, Option<Available>), String> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|_| "GitHub's answer couldn't be read.".to_string())?;
    let releases = v.as_array().ok_or("GitHub's answer has no releases.")?;
    for r in releases {
        let flag = |k: &str| r.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        if flag("draft") || flag("prerelease") {
            continue;
        }
        let tag = r
            .get("tag_name")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .trim_start_matches(|c: char| !c.is_ascii_digit())
            .to_string();
        if tag.is_empty() {
            continue;
        }
        let asset = matching_tar(r, installed_file, id).and_then(|name| {
            let mut a = exact_asset(r, &name)?;
            // One name for the release: the tag was compared with what's
            // installed, so it's what the updated app is recorded as (G2).
            a.version = tag.clone();
            Some(a)
        });
        return Ok((tag, asset));
    }
    Err("No published release was found.".into())
}

fn exact_asset(release: &serde_json::Value, name: &str) -> Option<Available> {
    let a = release
        .get("assets")?
        .as_array()?
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))?;
    let url = a.get("browser_download_url")?.as_str()?;
    url.starts_with("https://").then(|| Available {
        version: version_from_file_name(name).unwrap_or_default(),
        url: url.to_string(),
        file_name: name.to_string(),
        sha256: a
            .get("digest")
            .and_then(|d| d.as_str())
            .and_then(|d| d.strip_prefix("sha256:"))
            .map(|d| d.to_ascii_lowercase()),
        sha1: None,
        size: a.get("size").and_then(|s| s.as_u64()),
    })
}

/// What the user pasted (U3): a GitHub link, an apt line, or a download
/// link. A download link becomes `latest` here; the check decides whether
/// it names its version (else `fixed`).
pub fn parse_source(text: &str) -> Result<Source, String> {
    let t = text.trim();
    // `deb [signed-by=…] https://REPO DIST COMPONENT…`
    if let Some(rest) = t.strip_prefix("deb ") {
        let mut words: Vec<&str> = Vec::new();
        let mut in_options = false;
        for w in rest.split_whitespace() {
            if w.starts_with('[') {
                in_options = !w.ends_with(']');
                continue;
            }
            if in_options {
                in_options = !w.ends_with(']');
                continue;
            }
            words.push(w);
        }
        return match words.as_slice() {
            [repo, dist, component, ..] if repo.starts_with("https://") => {
                Ok(Source::Apt(AptSource {
                    repo: repo.trim_end_matches('/').to_string(),
                    dist: dist.to_string(),
                    component: component.to_string(),
                }))
            }
            // A flat repository: `deb URI DIR/`.
            [repo, dir] if repo.starts_with("https://") && dir.ends_with('/') => {
                Ok(Source::Apt(AptSource {
                    repo: repo.trim_end_matches('/').to_string(),
                    dist: dir.trim_matches('/').to_string(),
                    component: String::new(),
                }))
            }
            [repo, ..] if !repo.starts_with("https://") => {
                Err("Gimbal only checks https repositories.".into())
            }
            _ => Err("That apt line needs an address, a distribution and a component.".into()),
        };
    }
    if !t.starts_with("https://") || t.contains(char::is_whitespace) {
        return Err(
            "Paste a GitHub link, the apt line from the developer's site, or an https download link."
                .into(),
        );
    }
    if let Some((owner, repo, _tag, file)) = github_download(t) {
        return Ok(Source::GitHub(GitHubSource {
            repo: format!("{owner}/{repo}"),
            asset: version_glob(&file),
        }));
    }
    if let Some(rest) = t.strip_prefix("https://github.com/") {
        let parts: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
        if parts.len() >= 2 && valid_repo(&format!("{}/{}", parts[0], parts[1])) {
            return Ok(Source::GitHub(GitHubSource {
                repo: format!("{}/{}", parts[0], parts[1]),
                asset: String::new(),
            }));
        }
        return Err("That GitHub link doesn't name a repository.".into());
    }
    Ok(Source::Latest(t.to_string()))
}

/// Whether a found file is this app's (U3): its name contains the
/// package's name or the app's, ignoring case and punctuation.
pub fn names_match(file_name: &str, id: &str, app_name: &str) -> bool {
    let squash = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let file = squash(file_name);
    let wanted = [squash(id), squash(app_name)];
    wanted
        .iter()
        .any(|w| w.len() >= 3 && file.contains(w.as_str()))
}

/// Whether what was found is newer than the installed app.
pub fn is_newer(app: &DebApp, found: &Available) -> bool {
    debver::is_newer(&found.version, &app.version)
}

/// What the weekly run (U6) sees when it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    pub now: u64,
    /// When it last finished, or 0.
    pub last_run: u64,
    /// The latest Saturday 01:00 (local) at or before `now`: the run is due
    /// once a week from then (P5e, S6), so its results are fresh for the
    /// Saturday 06:00 notification.
    pub week_start: u64,
    /// Local hour, 0-23.
    pub hour: u8,
    pub on_ac: bool,
    pub metered: bool,
    pub free_bytes: u64,
    /// Seconds the user has been idle, if the session says.
    pub idle_seconds: Option<u64>,
}

pub const WEEK: u64 = 7 * 24 * 3600;
/// The off-hours window, local time: 01:00 to 05:59.
pub const OFF_HOURS: std::ops::Range<u8> = 1..6;
pub const MIN_FREE: u64 = 2_000_000_000;
pub const IDLE_ENOUGH: u64 = 15 * 60;

/// Whether the weekly run goes ahead now, or why not (in plain words, for
/// its log). The timer starts it hourly; this decides.
pub fn weekly_go(m: &Moment) -> Result<(), &'static str> {
    if m.last_run >= m.week_start {
        return Err("not due: it already ran this week (it runs from Saturday 01:00)");
    }
    if !m.on_ac {
        return Err("not now: on battery");
    }
    if m.metered {
        return Err("not now: the connection is metered");
    }
    if m.free_bytes < MIN_FREE {
        return Err("not now: less than 2 GB free");
    }
    if OFF_HOURS.contains(&m.hour) || m.idle_seconds.is_some_and(|s| s >= IDLE_ENOUGH) {
        Ok(())
    } else {
        Err("not now: outside the night window and the computer is in use")
    }
}

#[cfg(test)]
mod tests {
    fn tar_release(names: &[&str]) -> String {
        let assets: Vec<serde_json::Value> = names
            .iter()
            .map(|n| {
                serde_json::json!({
                    "name": n,
                    "browser_download_url":
                        format!("https://github.com/o/r/releases/download/v2.0/{n}"),
                })
            })
            .collect();
        serde_json::json!([{ "tag_name": "v2.0", "assets": assets }]).to_string()
    }

    /// M52 r2 G3.
    #[test]
    fn a_tar_apps_update_is_the_file_named_like_the_installed_one() {
        let pick = |names: &[&str], installed: Option<&str>, id: &str| {
            let (tag, a) = from_github_tar_releases(&tar_release(names), installed, id).unwrap();
            assert_eq!(tag, "2.0");
            a.map(|a| {
                assert_eq!(a.version, "2.0");
                a.file_name
            })
        };
        let gnu = "foo-x86_64-unknown-linux-gnu.tar.gz";
        let server = "foo-server-x86_64-unknown-linux-gnu.tar.gz";
        let musl = "foo-x86_64-unknown-linux-musl.tar.gz";
        // Two programs in one release: by the installed file, else the app.
        assert_eq!(pick(&[server, gnu], Some(gnu), "foo").as_deref(), Some(gnu));
        assert_eq!(
            pick(&[server, gnu], Some(server), "foo").as_deref(),
            Some(server)
        );
        assert_eq!(pick(&[server, gnu], None, "foo").as_deref(), Some(gnu));
        assert_eq!(pick(&[server, gnu], None, "other"), None);
        // The version in the name doesn't matter, a musl build stays musl.
        assert_eq!(
            pick(
                &[
                    "foo-2.0-linux-x86_64-debug.tar.gz",
                    "foo-2.0-linux-x86_64.tar.gz"
                ],
                Some("foo-1.9.3-linux-x86_64.tar.gz"),
                "foo"
            )
            .as_deref(),
            Some("foo-2.0-linux-x86_64.tar.gz")
        );
        assert_eq!(pick(&[gnu, musl], Some(musl), "foo").as_deref(), Some(musl));
        assert_eq!(pick(&[musl, gnu], None, "foo").as_deref(), Some(gnu));
        // Debug files and other computers are never picked.
        assert_eq!(
            pick(
                &["foo-2.0-linux-x64-debug.tar.gz", "foo-2.0-linux-x64.tar.gz"],
                None,
                "bar"
            )
            .as_deref(),
            Some("foo-2.0-linux-x64.tar.gz")
        );
        assert_eq!(
            pick(
                &["foo-linux-aarch64.tar.gz", "foo-macos-x86_64.tar.gz"],
                None,
                "foo"
            ),
            None
        );
        // One file packed two ways; one file that names no system.
        assert_eq!(
            pick(
                &["foo-linux-x64.tar.gz", "foo-linux-x64.tar.xz"],
                Some("foo-linux-x64.tar.xz"),
                "foo"
            )
            .as_deref(),
            Some("foo-linux-x64.tar.xz")
        );
        assert_eq!(pick(&["foo-2.0.tar.gz"], None, "foo"), None);
        assert_eq!(
            pick(&["foo-2.0.tar.gz"], Some("foo-1.0.tar.gz"), "foo").as_deref(),
            Some("foo-2.0.tar.gz")
        );
    }

    #[test]
    fn posits_latest_link_says_its_version() {
        // Where rstudio.org's latest stable .deb led on Dec 9, 2026.
        let a = super::from_redirect(
            "https://s3.amazonaws.com/rstudio-desktop/electron/jammy/amd64/rstudio-2026.11.1-204-amd64.deb",
        )
        .unwrap();
        // The build number (-204) isn't read: a same-version rebuild from
        // Posit isn't offered, a new version is.
        assert_eq!(a.version, "2026.11.1");
        assert_eq!(a.file_name, "rstudio-2026.11.1-204-amd64.deb");
    }

    #[test]
    fn the_weekly_run_waits_for_a_quiet_moment() {
        let ok = Moment {
            now: 10 * WEEK,
            last_run: 9 * WEEK - 1,
            week_start: 10 * WEEK - 7200,
            hour: 3,
            on_ac: true,
            metered: false,
            free_bytes: 5_000_000_000,
            idle_seconds: None,
        };
        assert_eq!(weekly_go(&ok), Ok(()));
        assert!(
            weekly_go(&Moment {
                last_run: 10 * WEEK - 100,
                ..ok
            })
            .is_err(),
            "ran since Saturday 01:00"
        );
        // Ran on Friday: due again from Saturday 01:00, not seven days later.
        assert_eq!(
            weekly_go(&Moment {
                last_run: 10 * WEEK - 86_400,
                ..ok
            }),
            Ok(())
        );
        assert!(weekly_go(&Moment { on_ac: false, ..ok }).is_err());
        assert!(
            weekly_go(&Moment {
                metered: true,
                ..ok
            })
            .is_err()
        );
        assert!(
            weekly_go(&Moment {
                free_bytes: 1_000_000,
                ..ok
            })
            .is_err()
        );
        let day = Moment { hour: 14, ..ok };
        assert!(weekly_go(&day).is_err(), "in use in the afternoon");
        assert_eq!(
            weekly_go(&Moment {
                idle_seconds: Some(16 * 60),
                ..day
            }),
            Ok(())
        );
        assert!(
            weekly_go(&Moment {
                idle_seconds: Some(60),
                ..day
            })
            .is_err()
        );
    }

    use super::*;

    fn deb(id: &str, version: &str, url: Option<&str>) -> DebApp {
        DebApp {
            id: id.into(),
            version: version.into(),
            url: url.map(String::from),
            ..DebApp::default()
        }
    }

    /// Shaped like the real indexes (gimbal-nix-prompts/deb-test-set/
    /// manifest.json): Chrome 158.0.8127.107-1's SHA-256 is the published
    /// one; the other entries are made up for the edge cases (an older
    /// version, another package, another architecture, an epoch).
    const CHROME: &str = "Package: google-chrome-stable\nVersion: 158.0.8127.98-1\nArchitecture: amd64\nFilename: pool/main/g/google-chrome-stable/google-chrome-stable_158.0.8127.98-1_amd64.deb\nSize: 120000000\nSHA256: 1111111111111111111111111111111111111111111111111111111111111111\nDescription: The web browser from Google\n Google Chrome is a browser.\n\nPackage: google-chrome-stable\nVersion: 158.0.8127.107-1\nArchitecture: amd64\nFilename: pool/main/g/google-chrome-stable/google-chrome-stable_158.0.8127.107-1_amd64.deb\nSize: 145000000\nSHA256: FAD824640CF22C30D0107952E4FA725DA307E249E3401FFCE67106E9229D6C78\nDescription: The web browser from Google\n\nPackage: google-chrome-beta\nVersion: 159.0.1-1\nArchitecture: amd64\nFilename: pool/main/g/google-chrome-beta/x.deb\n\nPackage: google-chrome-stable\nVersion: 160.0.1-1\nArchitecture: arm64\nFilename: pool/main/g/google-chrome-stable/arm.deb\n";
    const STEAM: &str = "Package: steam-launcher\nVersion: 1:1.0.0.86\nArchitecture: all\nFilename: pool/steam/s/steam/steam-launcher_1.0.0.86_all.deb\n\nPackage: steam-launcher\nVersion: 1:1.0.0.87\nArchitecture: all\nFilename: pool/steam/s/steam/steam-launcher_1.0.0.87_all.deb\nSHA256: 2222222222222222222222222222222222222222222222222222222222222222\n";

    #[test]
    fn the_newest_amd64_entry_of_the_package() {
        let a = from_packages(
            CHROME,
            "google-chrome-stable",
            "https://dl.google.com/linux/chrome/deb/",
        )
        .unwrap();
        assert_eq!(a.version, "158.0.8127.107-1");
        assert_eq!(
            a.url,
            "https://dl.google.com/linux/chrome/deb/pool/main/g/google-chrome-stable/google-chrome-stable_158.0.8127.107-1_amd64.deb"
        );
        assert_eq!(
            a.file_name,
            "google-chrome-stable_158.0.8127.107-1_amd64.deb"
        );
        assert_eq!(
            a.sha256.as_deref(),
            Some("fad824640cf22c30d0107952e4fa725da307e249e3401ffce67106e9229d6c78")
        );
        assert_eq!(a.size, Some(145000000));
        let s = from_packages(
            STEAM,
            "steam-launcher",
            "https://repo.steampowered.com/steam",
        )
        .unwrap();
        assert_eq!(s.version, "1:1.0.0.87", "the epoch counts");
        assert!(from_packages(CHROME, "slack-desktop", "https://x").is_err());
        // Warp's real entry names its file relative to the repository.
        let warp = "Package: warp-terminal\nVersion: 0.2026.12.02.08.21.stable.02\nArchitecture: amd64\nFilename: ../../stable/v0.2026.12.02.08.21.stable_02/warp-terminal_0.2026.12.02.08.21.stable.02_amd64.deb\n";
        assert_eq!(
            from_packages(warp, "warp-terminal", "https://releases.warp.dev/linux/deb")
                .unwrap()
                .url,
            "https://releases.warp.dev/stable/v0.2026.12.02.08.21.stable_02/warp-terminal_0.2026.12.02.08.21.stable.02_amd64.deb"
        );
        let escape =
            "Package: x\nVersion: 1\nArchitecture: amd64\nFilename: ../../../../etc/x.deb\n";
        assert!(
            from_packages(escape, "x", "https://example.com/a").is_err(),
            "never above the root"
        );
        assert!(from_packages(CHROME, "google-chrome-stable", "http://x").is_err());
        assert_eq!(
            packages_url(&AptSource {
                repo: "https://dl.google.com/linux/chrome/deb/".into(),
                dist: "stable".into(),
                component: "main".into()
            }),
            "https://dl.google.com/linux/chrome/deb/dists/stable/main/binary-amd64/Packages"
        );
    }

    /// Real indexes, fetched in the build VM on Dec 5, 2026 (the fields
    /// Gimbal reads): the answers are what the live check found that day
    /// (gimbal-nix-prompts/p5d-logs/hand-list-check.txt).
    #[test]
    fn real_indexes() {
        let real = |name: &str| {
            std::fs::read_to_string(format!(
                "{}/testdata/apt/{name}.Packages",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap()
        };
        let chrome = from_packages(
            &real("chrome"),
            "google-chrome-stable",
            "https://dl.google.com/linux/chrome/deb",
        )
        .unwrap();
        assert_eq!(chrome.version, "158.0.8127.107-1");
        assert!(chrome.sha256.is_some() && chrome.size == Some(152350628));
        let slack = from_packages(
            &real("slack"),
            "slack-desktop",
            "https://packagecloud.io/slacktechnologies/slack/debian",
        )
        .unwrap();
        assert_eq!(slack.version, "4.53.292", "the newest of 40");
        let steam = from_packages(
            &real("steam"),
            "steam-launcher",
            "https://repo.steampowered.com/steam",
        )
        .unwrap();
        assert_eq!(steam.version, "1:1.0.0.87");
        let warp = from_packages(
            &real("warp"),
            "warp-terminal",
            "https://releases.warp.dev/linux/deb",
        )
        .unwrap();
        assert!(
            warp.url
                .starts_with("https://releases.warp.dev/stable/v0.2026.12.02.08.21.stable_02/"),
            "{}",
            warp.url
        );
    }

    #[test]
    fn vscode_redirects_and_github() {
        let v = from_vscode(r#"{"url":"https://update.code.visualstudio.com/1.150.0/linux-deb-x64/stable","name":"1.150.0","productVersion":"1.150.0","sha256hash":"ABCDEFabcdef0123456789abcdef0123456789abcdef0123456789abcdef0123"}"#).unwrap();
        assert_eq!(v.version, "1.150.0");
        assert_eq!(v.sha256.as_deref().map(str::len), Some(64));

        // Real final addresses (manifest.json).
        let zoom = from_redirect("https://cdn.zoom.us/prod/7.2.5.6661/zoom_amd64.deb").unwrap();
        assert_eq!(zoom.version, "7.2.5.6661");
        assert_eq!(zoom.file_name, "zoom_amd64.deb");
        let discord = from_redirect(
            "https://stable.dl2.discordapp.net/distro/app/stable/linux/x64/1.0.172/Discord.deb",
        )
        .unwrap();
        assert_eq!(discord.version, "1.0.172");
        let cursor = from_redirect("https://downloads.cursor.com/production/d3b7354f6e7809088c6623719f50cfbdf33a048f/linux/x64/deb/amd64/deb/cursor_3.32.25_amd64.deb").unwrap();
        assert_eq!(cursor.version, "3.32.25");
        assert!(
            from_redirect(
                "https://binaries.webex.com/WebexDesktop-Ubuntu-Official-Package/Webex.deb"
            )
            .is_err()
        );

        let releases = r#"[
          {"tag_name":"v2.0.0-beta","prerelease":true,"assets":[{"name":"heroic-2.0.0-beta-linux-amd64.deb","browser_download_url":"https://github.com/x/y/releases/download/v2.0.0-beta/a.deb"}]},
          {"tag_name":"desktop-v2026.12.0","prerelease":false,"assets":[
             {"name":"Bitwarden-2026.12.0-amd64.deb","browser_download_url":"https://github.com/bitwarden/clients/releases/download/desktop-v2026.12.0/Bitwarden-2026.12.0-amd64.deb","digest":"sha256:3333333333333333333333333333333333333333333333333333333333333333","size":123},
             {"name":"Bitwarden-2026.12.0-arm64.deb","browser_download_url":"https://example.invalid/arm.deb"}]}
        ]"#;
        let b = from_github_releases(releases, "Bitwarden-*-amd64.deb").unwrap();
        assert_eq!(b.version, "2026.12.0");
        assert_eq!(b.size, Some(123));
        assert!(b.sha256.is_some());
        let any = from_github_releases(releases, "").unwrap();
        assert_eq!(any.file_name, "Bitwarden-2026.12.0-amd64.deb");
        assert!(from_github_releases(releases, "Obsidian-*.deb").is_err());
    }

    #[test]
    fn where_to_check_and_never_by_name() {
        let mut hand = BTreeMap::new();
        hand.insert(
            "slack-desktop".to_string(),
            SourceEntry {
                apt: Some(AptSource {
                    repo: "https://packagecloud.io/slacktechnologies/slack/debian".into(),
                    dist: "jessie".into(),
                    component: "main".into(),
                }),
                ..SourceEntry::default()
            },
        );
        let mut saved = BTreeMap::new();
        saved.insert(
            "slack-desktop".to_string(),
            SourceEntry {
                latest: Some("https://example.com/slack.deb".into()),
                ..SourceEntry::default()
            },
        );
        saved.insert(
            "tool".to_string(),
            SourceEntry {
                fixed: Some("https://example.com/tool.deb".into()),
                ..SourceEntry::default()
            },
        );
        let q = query(&deb("slack-desktop", "4.53.292", None), &hand, &saved).unwrap();
        assert_eq!(q.from, From::HandList, "the hand list wins");
        let q = query(&deb("tool", "1", None), &hand, &saved).unwrap();
        assert!(q.source.is_fixed());
        assert_eq!(q.from, From::Saved);
        let q = query(
            &deb(
                "heroic",
                "2.22.4",
                Some("https://github.com/Heroic-Games-Launcher/HeroicGamesLauncher/releases/download/v2.22.4/Heroic-2.22.4-linux-amd64.deb"),
            ),
            &hand,
            &saved,
        )
        .unwrap();
        assert_eq!(q.from, From::DownloadLink);
        assert_eq!(
            q.source,
            Source::GitHub(GitHubSource {
                repo: "Heroic-Games-Launcher/HeroicGamesLauncher".into(),
                asset: "Heroic-*-linux-amd64.deb".into()
            })
        );
        assert_eq!(query(&deb("zoom", "1", None), &hand, &saved), None);
        assert_eq!(
            query(
                &deb(
                    "zoom",
                    "1",
                    Some("https://zoom.us/client/latest/zoom_amd64.deb")
                ),
                &hand,
                &saved
            ),
            None,
            "a non-GitHub link isn't guessed at"
        );
    }

    #[test]
    fn what_a_user_can_paste() {
        assert_eq!(
            parse_source("deb [arch=amd64 signed-by=/usr/share/keyrings/slack.gpg] https://packagecloud.io/slacktechnologies/slack/debian/ jessie main").unwrap(),
            Source::Apt(AptSource {
                repo: "https://packagecloud.io/slacktechnologies/slack/debian".into(),
                dist: "jessie".into(),
                component: "main".into()
            })
        );
        assert!(matches!(
            parse_source("deb https://dl.google.com/linux/chrome/deb/ stable main"),
            Ok(Source::Apt(_))
        ));
        assert!(parse_source("deb http://insecure.example stable main").is_err());
        // A flat repository (Sublime Text's).
        let flat = parse_source("deb https://download.sublimetext.com/ apt/stable/").unwrap();
        let Source::Apt(a) = &flat else { panic!() };
        assert_eq!(
            packages_url(a),
            "https://download.sublimetext.com/apt/stable/Packages"
        );
        assert_eq!(
            parse_source("https://github.com/rustdesk/rustdesk/releases").unwrap(),
            Source::GitHub(GitHubSource {
                repo: "rustdesk/rustdesk".into(),
                asset: String::new()
            })
        );
        assert_eq!(
            parse_source("https://github.com/rustdesk/rustdesk/releases/download/1.5.3/rustdesk-1.5.3-x86_64.deb").unwrap(),
            Source::GitHub(GitHubSource {
                repo: "rustdesk/rustdesk".into(),
                asset: "rustdesk-*-x86_64.deb".into()
            })
        );
        assert_eq!(
            parse_source(" https://zoom.us/client/latest/zoom_amd64.deb ").unwrap(),
            Source::Latest("https://zoom.us/client/latest/zoom_amd64.deb".into())
        );
        assert!(parse_source("zoom").is_err());
        assert!(parse_source("https://github.com/").is_err());
        assert!(names_match(
            "slack-desktop-4.54.1-amd64.deb",
            "slack-desktop",
            "Slack"
        ));
        assert!(names_match(
            "Heroic-2.22.5-linux-amd64.deb",
            "heroic",
            "Heroic"
        ));
        assert!(!names_match("other-1.0.deb", "slack-desktop", "Slack"));
        assert!(is_newer(
            &deb("x", "1.0-1", None),
            &from_redirect("https://a/b/x_1.1_amd64.deb").unwrap()
        ));
    }
}
