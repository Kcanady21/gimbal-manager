// SPDX-License-Identifier: GPL-3.0-or-later
//! Update checks for imported AppImages (P5a-appimages.md, part 2, B11).
//! Pure: gm-system fetches, this reads what came back.
//!
//! Sources, in order:
//! - the AppImage's own update information (`gimbal::appimage::
//!   UpdateSource`): `gh-releases-zsync` asks GitHub's releases API for the
//!   `.zsync` asset matching its pattern, and the AppImage is that name
//!   without `.zsync`; `zsync|URL` reads the `.zsync` file's header;
//! - with none, a GitHub release download link the AppImage came from
//!   (`https://github.com/O/R/releases/download/TAG/FILE`): the latest
//!   release's asset whose name matches FILE with its version replaced by
//!   `*` (Zen, for example, ships no update information).
//!
//! No delta downloads: the whole new AppImage is downloaded and installed
//! like a new file.

use std::cmp::Ordering;

use crate::appimage::{UpdateSource, update_source, version_from_file_name};
use crate::apps::AppImageApp;
use crate::nixindex::compare;

/// What to ask for, for one app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    /// A GitHub releases API URL, and the glob the wanted asset matches.
    /// `zsync`: the glob names the `.zsync` asset (strip it for the
    /// AppImage).
    GitHub {
        api: String,
        pattern: String,
        zsync: bool,
    },
    /// A `.zsync` file's URL (only its header is read).
    Zsync(String),
}

/// A newer version, ready to download.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Available {
    pub version: String,
    /// https only.
    pub url: String,
    pub file_name: String,
    /// Hex SHA-256 when the source publishes one (GitHub's asset digest).
    #[serde(default)]
    pub sha256: Option<String>,
    /// Hex SHA-1 from a `.zsync` header.
    #[serde(default)]
    pub sha1: Option<String>,
    /// Hex SHA-512 from an electron-updater feed (M54).
    #[serde(default)]
    pub sha512: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
}

/// How to check an app for updates, or `None` when Gimbal can't.
pub fn query(app: &AppImageApp) -> Option<Query> {
    if let Some(info) = &app.update_info {
        return match update_source(info)? {
            UpdateSource::GitHub {
                owner,
                repo,
                tag,
                pattern,
            } => Some(Query::GitHub {
                api: releases_api(&owner, &repo, &tag),
                pattern,
                zsync: true,
            }),
            UpdateSource::Zsync(url) => Some(Query::Zsync(url)),
        };
    }
    let (owner, repo, _tag, file) = github_download(app.url.as_deref()?)?;
    Some(Query::GitHub {
        api: releases_api(&owner, &repo, "latest"),
        pattern: version_glob(&file),
        zsync: false,
    })
}

fn releases_api(owner: &str, repo: &str, tag: &str) -> String {
    if tag == "latest" {
        format!("https://api.github.com/repos/{owner}/{repo}/releases/latest")
    } else {
        format!("https://api.github.com/repos/{owner}/{repo}/releases/tags/{tag}")
    }
}

/// `https://github.com/O/R/releases/download/TAG/FILE` -> its parts.
pub fn github_download(url: &str) -> Option<(String, String, String, String)> {
    let rest = url.strip_prefix("https://github.com/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [owner, repo, "releases", "download", tag, file]
            if [owner, repo, tag, file].iter().all(|p| !p.is_empty()) =>
        {
            Some((
                owner.to_string(),
                repo.to_string(),
                tag.to_string(),
                file.to_string(),
            ))
        }
        _ => None,
    }
}

/// A file name with its version replaced by `*`: `zen-x86_64-1.2.AppImage`
/// stays as is (no version), `LocalSend-1.17.0-linux-x86-64.AppImage`
/// becomes `LocalSend-*-linux-x86-64.AppImage`.
pub fn version_glob(file: &str) -> String {
    match version_from_file_name(file) {
        Some(v) => {
            // The version as written: with or without its `v`.
            let with_v = format!("v{v}");
            if file.contains(&with_v) {
                file.replacen(&with_v, "*", 1)
            } else {
                file.replacen(&v, "*", 1)
            }
        }
        None => file.to_string(),
    }
}

/// `*` and `?` glob matching, the rest literal.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    go(&p, &n)
}

/// Whether `name` matches a pattern made by `version_glob` with only a
/// version in place of its `*` (digits and dots, maybe after a `v`), so
/// `Obsidian-*.AppImage` takes `Obsidian-1.15.1.AppImage` but not
/// `Obsidian-1.15.1-arm64.AppImage`.
pub fn version_glob_match(pattern: &str, name: &str) -> bool {
    let Some((prefix, suffix)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(middle) = name
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
    else {
        return false;
    };
    let middle = middle.strip_prefix('v').unwrap_or(middle);
    !middle.is_empty()
        && middle.chars().next().is_some_and(|c| c.is_ascii_digit())
        && middle.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// Reads a GitHub releases API answer (one release) for the asset the
/// query wants. A publisher's own pattern (`zsync`) is a plain glob; one
/// Gimbal made from a download link only takes a version for its `*`.
pub fn from_github_release(body: &str, pattern: &str, zsync: bool) -> Result<Available, String> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|_| "GitHub's answer couldn't be read.".to_string())?;
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .ok_or("GitHub's answer has no release.")?;
    let assets = v
        .get("assets")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    let name_of = |a: &serde_json::Value| {
        a.get("name")
            .and_then(|n| n.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let matches = |name: &str| {
        if zsync {
            glob_match(pattern, name)
        } else {
            version_glob_match(pattern, name)
        }
    };
    let wanted = assets
        .iter()
        .find(|a| matches(&name_of(a)))
        .ok_or("The latest release has no matching AppImage.")?;
    let appimage = if zsync {
        let image_name = name_of(wanted)
            .strip_suffix(".zsync")
            .unwrap_or_default()
            .to_string();
        assets
            .iter()
            .find(|a| name_of(a) == image_name)
            .ok_or("The latest release has no matching AppImage.")?
    } else {
        wanted
    };
    let url = appimage
        .get("browser_download_url")
        .and_then(|u| u.as_str())
        .unwrap_or_default();
    if !url.starts_with("https://") {
        return Err("The latest release's download isn't https.".into());
    }
    let file_name = name_of(appimage);
    let version = version_from_file_name(&file_name)
        .unwrap_or_else(|| tag.trim_start_matches('v').to_string());
    Ok(Available {
        version,
        url: url.to_string(),
        file_name,
        sha256: appimage
            .get("digest")
            .and_then(|d| d.as_str())
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|d| d.len() == 64 && d.chars().all(|c| c.is_ascii_hexdigit()))
            .map(|d| d.to_ascii_lowercase()),
        sha1: None,
        sha512: None,
        size: appimage.get("size").and_then(|s| s.as_u64()),
    })
}

/// Reads a `.zsync` file's header (up to its first blank line). `URL:` is
/// relative to the `.zsync` file's own link.
pub fn from_zsync_header(header: &str, zsync_url: &str) -> Result<Available, String> {
    let mut file_name = String::new();
    let mut url = String::new();
    let mut sha1 = None;
    let mut size = None;
    for line in header.lines() {
        if line.trim().is_empty() {
            break;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim();
        match k.trim() {
            "Filename" => file_name = v.to_string(),
            "URL" => url = v.to_string(),
            "SHA-1" if v.len() == 40 && v.chars().all(|c| c.is_ascii_hexdigit()) => {
                sha1 = Some(v.to_ascii_lowercase())
            }
            "Length" => size = v.parse().ok(),
            _ => {}
        }
    }
    if url.is_empty() {
        return Err("The update file has no download link.".into());
    }
    let url = if url.starts_with("https://") {
        url
    } else if url.contains("://") {
        return Err("The update's download isn't https.".into());
    } else {
        let base = &zsync_url[..zsync_url.rfind('/').map_or(0, |i| i + 1)];
        format!("{base}{url}")
    };
    if !url.starts_with("https://") {
        return Err("The update's download isn't https.".into());
    }
    if file_name.is_empty() {
        file_name = url.rsplit('/').next().unwrap_or_default().to_string();
    }
    Ok(Available {
        version: version_from_file_name(&file_name).unwrap_or_else(|| "a newer version".into()),
        url,
        file_name,
        sha256: None,
        sha1,
        sha512: None,
        size,
    })
}

/// Whether `found` is newer than what's installed. GitHub: by version. A
/// `.zsync` file names the current file's SHA-1: newer when it differs from
/// the installed file's (`installed_sha1`, computed by gm-system).
pub fn is_newer(installed: &AppImageApp, found: &Available, installed_sha1: Option<&str>) -> bool {
    if let (Some(new), Some(old)) = (&found.sha1, installed_sha1) {
        return new != old;
    }
    match compare(&found.version, &installed.version) {
        Some(o) => o == Ordering::Greater,
        // Versions that can't be compared: offer it only when it's a
        // different version than the one installed.
        None => found.version != installed.version && found.version != "a newer version",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(version: &str, info: Option<&str>, url: Option<&str>) -> AppImageApp {
        AppImageApp {
            id: "org.localsend.localsend_app".into(),
            name: "LocalSend".into(),
            version: version.into(),
            publisher: "x".into(),
            summary: String::new(),
            file: "f.AppImage".into(),
            sha256: "00".repeat(32),
            size: 1,
            url: url.map(str::to_string),
            update_info: info.map(str::to_string),
        }
    }

    // Trimmed from GitHub's real answer for localsend/localsend, Dec 4, 2026.
    const RELEASE: &str = r#"{"tag_name":"v1.19.0","assets":[
        {"name":"LocalSend-1.19.0-linux-arm-64.AppImage","browser_download_url":"https://github.com/localsend/localsend/releases/download/v1.19.0/LocalSend-1.19.0-linux-arm-64.AppImage","size":1},
        {"name":"LocalSend-1.19.0-linux-x86-64.AppImage","browser_download_url":"https://github.com/localsend/localsend/releases/download/v1.19.0/LocalSend-1.19.0-linux-x86-64.AppImage","size":61752512,"digest":"sha256:e72ce88383a32beec9701583c22e298037f7683f9590cea7b3a281f58c2ec2b3"},
        {"name":"LocalSend-1.19.0-linux-x86-64.AppImage.zsync","browser_download_url":"https://github.com/localsend/localsend/releases/download/v1.19.0/LocalSend-1.19.0-linux-x86-64.AppImage.zsync","size":2}]}"#;

    #[test]
    fn github_update_information_finds_the_appimage_beside_its_zsync() {
        let a = app(
            "1.18.0",
            Some(
                "gh-releases-zsync|localsend|localsend|latest|LocalSend-*-linux-x86-64.AppImage.zsync",
            ),
            None,
        );
        let Some(Query::GitHub {
            api,
            pattern,
            zsync,
        }) = query(&a)
        else {
            panic!()
        };
        assert_eq!(
            api,
            "https://api.github.com/repos/localsend/localsend/releases/latest"
        );
        assert!(zsync);
        let found = from_github_release(RELEASE, &pattern, zsync).unwrap();
        assert_eq!(found.version, "1.19.0");
        assert_eq!(found.file_name, "LocalSend-1.19.0-linux-x86-64.AppImage");
        assert_eq!(found.size, Some(61752512));
        assert_eq!(
            found.sha256.as_deref(),
            Some("e72ce88383a32beec9701583c22e298037f7683f9590cea7b3a281f58c2ec2b3")
        );
        assert!(is_newer(&a, &found, None));
        assert!(!is_newer(&app("1.19.0", None, None), &found, None));
        assert!(!is_newer(&app("1.20.1", None, None), &found, None));
    }

    #[test]
    fn a_github_download_link_is_checked_without_update_information() {
        let a = app(
            "1.18.0",
            None,
            Some(
                "https://github.com/localsend/localsend/releases/download/v1.18.0/LocalSend-1.18.0-linux-x86-64.AppImage",
            ),
        );
        let Some(Query::GitHub {
            api,
            pattern,
            zsync,
        }) = query(&a)
        else {
            panic!()
        };
        assert_eq!(
            api,
            "https://api.github.com/repos/localsend/localsend/releases/latest"
        );
        assert_eq!(pattern, "LocalSend-*-linux-x86-64.AppImage");
        assert!(!zsync);
        let found = from_github_release(RELEASE, &pattern, zsync).unwrap();
        assert_eq!(found.file_name, "LocalSend-1.19.0-linux-x86-64.AppImage");
        assert_eq!(
            version_glob("Obsidian-v1.15.1.AppImage"),
            "Obsidian-*.AppImage"
        );
        assert_eq!(version_glob("zen-x86_64.AppImage"), "zen-x86_64.AppImage");
        // Found in the build VM against GitHub: a plain glob took the ARM
        // build listed first.
        let obsidian = r#"{"tag_name":"v1.15.1","assets":[
            {"name":"Obsidian-1.15.1-arm64.AppImage","browser_download_url":"https://github.com/o/o/releases/download/v1.15.1/Obsidian-1.15.1-arm64.AppImage"},
            {"name":"Obsidian-1.15.1.AppImage","browser_download_url":"https://github.com/o/o/releases/download/v1.15.1/Obsidian-1.15.1.AppImage"}]}"#;
        let found = from_github_release(obsidian, &version_glob("Obsidian-1.14.0.AppImage"), false)
            .unwrap();
        assert_eq!(found.file_name, "Obsidian-1.15.1.AppImage");
        assert!(version_glob_match("Zen-*.AppImage", "Zen-v1.2.3.AppImage"));
        assert!(!version_glob_match("Zen-*.AppImage", "Zen-beta.AppImage"));
        // Links elsewhere, or no link and no update information: no check.
        assert_eq!(
            query(&app("1", None, Some("https://example.com/x.AppImage"))),
            None
        );
        assert_eq!(query(&app("1", None, None)), None);
        assert_eq!(query(&app("1", Some("pling-v1-zsync|123"), None)), None);
    }

    #[test]
    fn a_release_without_the_asset_says_so() {
        assert_eq!(
            from_github_release(RELEASE, "Other-*.AppImage", false).unwrap_err(),
            "The latest release has no matching AppImage."
        );
        assert!(from_github_release("{}", "*", false).is_err());
        let insecure = RELEASE.replace("https://github.com", "http://github.com");
        assert!(
            from_github_release(&insecure, "LocalSend-*-linux-x86-64.AppImage", false).is_err()
        );
    }

    #[test]
    fn a_zsync_header_gives_the_download_and_the_files_sha1() {
        let header = "zsync: 0.6.2\nFilename: Kdenlive-26.08.3-x86_64.AppImage\nMTime: Mon, 01 Dec 2026\nBlocksize: 2048\nLength: 214346232\nHash-Lengths: 2,2,5\nURL: kdenlive-26.08.3-x86_64.AppImage\nSHA-1: 0123456789abcdef0123456789abcdef01234567\n\n\u{0}\u{1}binary";
        let found = from_zsync_header(
            header,
            "https://download.kde.org/stable/kdenlive/26.08/linux/kdenlive-latest.AppImage.zsync",
        )
        .unwrap();
        assert_eq!(
            found.url,
            "https://download.kde.org/stable/kdenlive/26.08/linux/kdenlive-26.08.3-x86_64.AppImage"
        );
        assert_eq!(found.version, "26.08.3");
        assert_eq!(found.size, Some(214346232));
        let a = app("26.08.2", Some("zsync|https://x/y.zsync"), None);
        assert!(is_newer(
            &a,
            &found,
            Some("ffffffffffffffffffffffffffffffffffffffff")
        ));
        assert!(!is_newer(
            &a,
            &found,
            Some("0123456789abcdef0123456789abcdef01234567")
        ));
        assert!(
            from_zsync_header("URL: http://insecure/x.AppImage\n", "https://a/b.zsync").is_err()
        );
        assert!(from_zsync_header("Filename: x\n", "https://a/b.zsync").is_err());
    }

    #[test]
    fn globs() {
        assert!(glob_match(
            "LocalSend-*-linux-x86-64.AppImage.zsync",
            "LocalSend-1.19.0-linux-x86-64.AppImage.zsync"
        ));
        assert!(!glob_match(
            "LocalSend-*-linux-x86-64.AppImage.zsync",
            "LocalSend-1.19.0-linux-arm-64.AppImage.zsync"
        ));
        assert!(glob_match("a?c*", "abcdef"));
        assert!(!glob_match("a?c", "ac"));
    }
}
