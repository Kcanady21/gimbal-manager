// SPDX-License-Identifier: GPL-3.0-or-later
//! Checking imported `.deb` apps for updates (gimbal-manager-prompts/
//! P5d-deb-updates.md), as the user, over https with `curl`, like the
//! AppImage checks. Nothing here needs root: an update is downloaded here,
//! checked, and installed through gimbald's `InstallDeb` like a new file.
//!
//! Every download this makes that isn't installed is deleted from the disk
//! at once, never moved to the Trash (U6): it's Gimbal's own cache.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gm_core::appimage_update::Available;
use gm_core::apps::DebApp;
use gm_core::deb_update::{self as upd, Query, Source, SourceEntry};
use serde::{Deserialize, Serialize};

use crate::appimage_update::{CHECK_EVERY, Fetch};

/// One app's last check.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DebCheck {
    pub checked: u64,
    /// The installed version the check was made against.
    pub installed: String,
    #[serde(default)]
    pub available: Option<Available>,
    #[serde(default)]
    pub error: Option<String>,
    /// Where it's checked, in plain words; empty when Gimbal doesn't know.
    #[serde(default)]
    pub source: String,
    /// Checked weekly by downloading (U6).
    #[serde(default)]
    pub weekly: bool,
    /// The newer file the weekly run downloaded, ready to install.
    #[serde(default)]
    pub downloaded: Option<PathBuf>,
}

/// One tar app's last GitHub release check (M52 / F8).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TarCheck {
    pub repo: String,
    /// Newer version found on GitHub releases, even if no matching tar asset exists.
    pub newer_version: Option<String>,
    /// Matching Linux x86_64/amd64 tar asset for the newer release, if any.
    pub available: Option<Available>,
    pub error: Option<String>,
}

/// Resolves the GitHub `owner/repo` to check for a tar app: saved source first,
/// else the app's download URL when it's a GitHub link.
pub fn tar_github_repo(
    app: &gm_core::apps::TarApp,
    saved: &BTreeMap<String, SourceEntry>,
) -> Option<String> {
    if let Some(entry) = saved.get(&app.id)
        && let Some(Source::GitHub(g)) = entry.source()
    {
        return Some(g.repo.clone());
    }
    app.url.as_deref().and_then(upd::github_repo_from_url)
}

/// Checks a tar app against GitHub releases (`owner/repo`). Never downloads or installs.
pub fn check_tar_github(app: &gm_core::apps::TarApp, repo: &str, fetch: Fetch<'_>) -> TarCheck {
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=10");
    let mut check = TarCheck {
        repo: repo.to_string(),
        ..TarCheck::default()
    };
    let body = match fetch(&url, Some("application/vnd.github+json")) {
        Ok(b) => b,
        Err(e) => {
            check.error = Some(e);
            return check;
        }
    };
    // The installed file's own name, when it came from a download address.
    let file = app
        .url
        .as_deref()
        .and_then(|u| u.split(['?', '#']).next())
        .and_then(|u| u.rsplit('/').next())
        .filter(|n| gm_core::tarapp::has_tar_suffix(&n.to_ascii_lowercase()));
    match upd::from_github_tar_releases(&body, file, &app.id) {
        Ok((tag, asset)) => {
            if gm_core::tarapp::worth_offering(&tag, &app.version) {
                check.newer_version = Some(tag);
                check.available = asset;
            }
        }
        Err(e) => check.error = Some(e),
    }
    check
}

/// Follows a link's redirects (blocking) and returns where it ends.
pub type Redirect<'a> = &'a dyn Fn(&str) -> Result<String, String>;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `~/.cache/gimbal-manager/deb-updates.json`.
pub fn cache_path() -> PathBuf {
    glib::user_cache_dir()
        .join("gimbal-manager")
        .join("deb-updates.json")
}

/// `~/.config/gimbal-manager/deb-sources.json`: sources the user set (U3).
pub fn sources_path() -> PathBuf {
    glib::user_config_dir()
        .join("gimbal-manager")
        .join("deb-sources.json")
}

fn read_json<T: Default + for<'de> Deserialize<'de>>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub fn read_cache(path: &Path) -> BTreeMap<String, DebCheck> {
    read_json(path)
}

pub fn write_cache(path: &Path, checks: &BTreeMap<String, DebCheck>) {
    let _ = write_json(path, checks);
}

pub fn read_sources(path: &Path) -> BTreeMap<String, SourceEntry> {
    read_json(path)
}

pub fn save_source(path: &Path, id: &str, source: &Source) -> Result<(), String> {
    let mut all = read_sources(path);
    all.insert(id.to_string(), SourceEntry::from_source(source));
    write_json(path, &all)
}

pub fn forget_source(path: &Path, id: &str) -> Result<(), String> {
    let mut all = read_sources(path);
    all.remove(id);
    write_json(path, &all)
}

/// Where a link ends up, without downloading it (one byte asked for).
pub fn redirect(url: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("Gimbal only checks over https.".into());
    }
    let out = std::process::Command::new("curl")
        .args([
            "-sSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "20",
            "-r",
            "0-0",
            "-o",
            "/dev/null",
            "-H",
            "User-Agent: gimbal-manager",
            "-w",
            "%{url_effective}",
        ])
        .arg(url)
        .output()
        .map_err(|e| format!("Couldn't run curl: {e}"))?;
    let end = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && end.starts_with("https://") {
        Ok(end)
    } else {
        Err("Couldn't reach the download link.".into())
    }
}

/// An apt index: plain `Packages`, else `Packages.gz` through `gzip -dc`.
fn packages(a: &gm_core::deb_update::AptSource, fetch: Fetch<'_>) -> Result<String, String> {
    let url = upd::packages_url(a);
    match fetch(&url, None) {
        Ok(text) => Ok(text),
        Err(first) => {
            let gz = format!("{url}.gz");
            let out = std::process::Command::new("sh")
                .args([
                    "-c",
                    "curl -fsSL --proto =https --proto-redir =https --max-time 30 --max-filesize 20000000 -- \"$1\" | gzip -dc",
                    "sh",
                    &gz,
                ])
                .output()
                .map_err(|_| first.clone())?;
            if out.status.success() && !out.stdout.is_empty() {
                Ok(String::from_utf8_lossy(&out.stdout).into_owned())
            } else {
                Err(first)
            }
        }
    }
}

/// What a source has now. `Fixed` has no version to find without
/// downloading, so it's an error here (the weekly run handles it).
pub fn check_source(
    source: &Source,
    package: &str,
    fetch: Fetch<'_>,
    redirect: Redirect<'_>,
) -> Result<Available, String> {
    match source {
        Source::Apt(a) => upd::from_packages(&packages(a, fetch)?, package, &a.repo),
        Source::GitHub(g) => {
            // The 20 newest releases: enough for repositories that ship
            // several apps (bitwarden/clients), and small enough for ones
            // with many files per release (brave/brave-browser, 4 MB at 50).
            let api = format!(
                "https://api.github.com/repos/{}/releases?per_page=20",
                g.repo
            );
            upd::from_github_releases(&fetch(&api, None)?, &g.asset)
        }
        Source::VsCode(platform) => upd::from_vscode(&fetch(
            &format!("https://update.code.visualstudio.com/api/update/{platform}/stable/latest"),
            None,
        )?),
        Source::Latest(url) => upd::from_redirect(&redirect(url)?),
        Source::Fixed(_) => Err("Checked once a week by downloading.".into()),
    }
}

/// Checks one app (`query` from `deb_update::query`).
pub fn check_one(
    app: &DebApp,
    query: Option<&Query>,
    fetch: Fetch<'_>,
    redirect: Redirect<'_>,
) -> DebCheck {
    let mut check = DebCheck {
        checked: now(),
        installed: app.version.clone(),
        ..DebCheck::default()
    };
    let Some(q) = query else {
        return check;
    };
    check.source = q.source.describe();
    if q.source.is_fixed() {
        check.weekly = true;
        return check;
    }
    match check_source(&q.source, &app.id, fetch, redirect) {
        Ok(a) if upd::is_newer(app, &a) => check.available = Some(a),
        Ok(_) => {}
        Err(e) => check.error = Some(e),
    }
    check
}

/// Checks every app whose last check is older than a day (all with
/// `force`). A weekly app keeps what its last weekly run found (and its
/// download) while the installed version is the same. Blocking.
pub fn check_all(
    apps: &[DebApp],
    hand_list: &BTreeMap<String, SourceEntry>,
    saved: &BTreeMap<String, SourceEntry>,
    cached: &BTreeMap<String, DebCheck>,
    force: bool,
    fetch: Fetch<'_>,
    redirect: Redirect<'_>,
) -> BTreeMap<String, DebCheck> {
    let mut out = BTreeMap::new();
    for app in apps {
        let q = upd::query(app, hand_list, saved);
        let old = cached.get(&app.id).filter(|c| c.installed == app.version);
        if let Some(c) = old
            && !force
            && now().saturating_sub(c.checked) < CHECK_EVERY
            && c.source == q.as_ref().map(|q| q.source.describe()).unwrap_or_default()
        {
            out.insert(app.id.clone(), c.clone());
            continue;
        }
        let mut check = check_one(app, q.as_ref(), fetch, redirect);
        if check.weekly
            && let Some(c) = old
        {
            check.available = c.available.clone();
            check.downloaded = c.downloaded.clone().filter(|p| p.is_file());
        }
        out.insert(app.id.clone(), check);
    }
    // Downloads for apps that are gone or updated since: deleted.
    for (id, c) in cached {
        if let Some(p) = &c.downloaded
            && out.get(id).and_then(|n| n.downloaded.as_ref()) != Some(p)
        {
            let _ = std::fs::remove_file(p);
        }
    }
    out
}

/// A source the user typed in or the assistant suggested, checked before
/// it's saved (U3): it must find **this** package. A download link that
/// doesn't name its version becomes a weekly one (U6). The found version,
/// when there is one, comes along.
pub fn verify_source(
    source: Source,
    app: &DebApp,
    app_name: &str,
    fetch: Fetch<'_>,
    redirect: Redirect<'_>,
) -> Result<(Source, Option<Available>), String> {
    let source = match source {
        Source::Latest(url) => {
            let end = redirect(&url)?;
            if upd::version_in_url(&end).is_none() {
                let file = end.split(['?', '#']).next().unwrap_or(&end);
                let file = file.rsplit('/').next().unwrap_or(file);
                if !file.ends_with(".deb") && !upd::names_match(file, &app.id, app_name) {
                    return Err(format!(
                        "That link leads to {file}, which doesn't look like {app_name}'s .deb."
                    ));
                }
                return Ok((Source::Fixed(url), None));
            }
            Source::Latest(url)
        }
        s => s,
    };
    let found = check_source(&source, &app.id, fetch, redirect)?;
    if !matches!(source, Source::Apt(_)) && !upd::names_match(&found.file_name, &app.id, app_name) {
        return Err(format!(
            "That source has {}, which doesn't look like {app_name}.",
            found.file_name
        ));
    }
    Ok((source, Some(found)))
}

/// Downloads a fixed link's file, reads its version, and keeps it only if
/// it's this app at a newer version (U6). The file is otherwise deleted at
/// once (not trashed). Returns what was found and, when newer, the file.
pub async fn download_check(
    app: &DebApp,
    url: &str,
    dir: &Path,
    dpkg_deb: &str,
    progress: impl FnMut(f64),
) -> Result<(Available, Option<PathBuf>), String> {
    let name = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or("update.deb");
    let wanted = Available {
        version: String::new(),
        url: url.to_string(),
        file_name: format!("{}-{name}", app.id),
        sha256: None,
        sha1: None,
        size: None,
    };
    let file = crate::appimage_update::download(&wanted, dir, progress).await?;
    let read = {
        let (f, tool) = (file.clone(), dpkg_deb.to_string());
        gio::spawn_blocking(move || crate::inspect_deb(&f, &tool))
            .await
            .unwrap_or_else(|_| Err("Reading the download failed.".into()))
    };
    let preview = match read {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_file(&file);
            return Err(e);
        }
    };
    let found = Available {
        version: preview.control.version.clone(),
        ..wanted
    };
    if preview.control.package != app.id {
        let _ = std::fs::remove_file(&file);
        return Err(format!(
            "The download is {}, not {}, so it was deleted.",
            preview.control.package, app.id
        ));
    }
    if upd::is_newer(app, &found) {
        Ok((found, Some(file)))
    } else {
        let _ = std::fs::remove_file(&file);
        Ok((found, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::deb_update::{AptSource, GitHubSource};

    fn app(id: &str, version: &str) -> DebApp {
        DebApp {
            id: id.into(),
            version: version.into(),
            ..DebApp::default()
        }
    }

    const PACKAGES: &str = "Package: slack-desktop\nVersion: 4.54.1\nArchitecture: amd64\nFilename: pool/s/slack-desktop/slack-desktop-4.54.1-amd64.deb\nSHA256: 4444444444444444444444444444444444444444444444444444444444444444\n";

    fn web(url: &str, _: Option<&str>) -> Result<String, String> {
        match url {
            "https://packagecloud.io/slack/debian/dists/jessie/main/binary-amd64/Packages" => {
                Ok(PACKAGES.into())
            }
            u if u.starts_with("https://api.github.com/repos/rustdesk/rustdesk/releases") => Ok(
                r#"[{"tag_name":"1.5.4","assets":[{"name":"rustdesk-1.5.4-x86_64.deb","browser_download_url":"https://github.com/rustdesk/rustdesk/releases/download/1.5.4/rustdesk-1.5.4-x86_64.deb"}]}]"#.into(),
            ),
            _ => Err("The update source wasn't found.".into()),
        }
    }

    fn ends(url: &str) -> Result<String, String> {
        match url {
            "https://zoom.us/client/latest/zoom_amd64.deb" => {
                Ok("https://cdn.zoom.us/prod/7.3.0.100/zoom_amd64.deb".into())
            }
            "https://binaries.webex.com/Webex.deb" => {
                Ok("https://binaries.webex.com/Webex.deb".into())
            }
            u => Ok(u.to_string()),
        }
    }

    fn apt() -> Source {
        Source::Apt(AptSource {
            repo: "https://packagecloud.io/slack/debian".into(),
            dist: "jessie".into(),
            component: "main".into(),
        })
    }

    #[test]
    fn checks_find_newer_versions_and_weekly_ones_wait() {
        let mut hand = BTreeMap::new();
        hand.insert(
            "slack-desktop".to_string(),
            SourceEntry::from_source(&apt()),
        );
        hand.insert(
            "webex".to_string(),
            SourceEntry::from_source(&Source::Fixed(
                "https://binaries.webex.com/Webex.deb".into(),
            )),
        );
        let apps = [
            app("slack-desktop", "4.53.292"),
            app("webex", "46.10.0.36042"),
            app("unknown-app", "1"),
        ];
        let checks = check_all(
            &apps,
            &hand,
            &BTreeMap::new(),
            &BTreeMap::new(),
            true,
            &web,
            &ends,
        );
        let slack = &checks["slack-desktop"];
        assert_eq!(slack.available.as_ref().unwrap().version, "4.54.1");
        assert_eq!(slack.source, "its apt repository at packagecloud.io");
        let webex = &checks["webex"];
        assert!(webex.weekly && webex.available.is_none() && webex.error.is_none());
        assert_eq!(checks["unknown-app"].source, "", "Gimbal doesn't know");

        // The same version installed: nothing to offer.
        let checks = check_all(
            &[app("slack-desktop", "4.54.1")],
            &hand,
            &BTreeMap::new(),
            &BTreeMap::new(),
            true,
            &web,
            &ends,
        );
        assert!(checks["slack-desktop"].available.is_none());
    }

    #[test]
    fn a_source_is_saved_only_if_it_finds_this_app() {
        let slack = app("slack-desktop", "4.53.292");
        let (s, found) = verify_source(apt(), &slack, "Slack", &web, &ends).unwrap();
        assert_eq!(s, apt());
        assert_eq!(found.unwrap().version, "4.54.1");
        // Another package's repository.
        let other = app("discord", "1");
        assert!(verify_source(apt(), &other, "Discord", &web, &ends).is_err());
        // A GitHub source whose file is another app's.
        let gh = Source::GitHub(GitHubSource {
            repo: "rustdesk/rustdesk".into(),
            asset: String::new(),
        });
        assert!(verify_source(gh.clone(), &slack, "Slack", &web, &ends).is_err());
        assert!(verify_source(gh, &app("rustdesk", "1.5.3"), "RustDesk", &web, &ends).is_ok());
        // A link that names its version stays "latest"; one that doesn't
        // becomes weekly.
        let zoom = app("zoom", "7.2.5.6661");
        let (s, found) = verify_source(
            Source::Latest("https://zoom.us/client/latest/zoom_amd64.deb".into()),
            &zoom,
            "Zoom",
            &web,
            &ends,
        )
        .unwrap();
        assert!(matches!(s, Source::Latest(_)));
        assert_eq!(found.unwrap().version, "7.3.0.100");
        let (s, found) = verify_source(
            Source::Latest("https://binaries.webex.com/Webex.deb".into()),
            &app("webex", "1"),
            "Webex",
            &web,
            &ends,
        )
        .unwrap();
        assert_eq!(
            s,
            Source::Fixed("https://binaries.webex.com/Webex.deb".into())
        );
        assert!(found.is_none());
    }

    #[test]
    fn saved_sources_round_trip_and_forget() {
        let path = std::env::temp_dir().join(format!("gm-deb-sources-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        save_source(&path, "slack-desktop", &apt()).unwrap();
        assert_eq!(read_sources(&path)["slack-desktop"].source(), Some(apt()));
        forget_source(&path, "slack-desktop").unwrap();
        assert!(read_sources(&path).is_empty());
        let _ = std::fs::remove_file(&path);
    }
}
