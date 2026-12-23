// SPDX-License-Identifier: GPL-3.0-or-later
//! Checking imported AppImages for updates and downloading them (P5a part
//! 2, B11), as the user, over https with `curl`. Nothing here needs root:
//! the downloaded file is installed through gimbald's `InstallAppImage`,
//! like a new one, so it gets the same checks, password, rebuild and
//! rollback.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gm_core::appimage_update::{self as upd, Available, Query};
use gm_core::apps::AppImageApp;
use serde::{Deserialize, Serialize};

/// How long a check is trusted before the Apps tab checks again.
pub const CHECK_EVERY: u64 = 24 * 3600;

/// One app's last check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateCheck {
    pub checked: u64,
    /// The installed version the check was made against.
    pub installed: String,
    #[serde(default)]
    pub available: Option<Available>,
    /// Why it couldn't be checked, in plain words.
    #[serde(default)]
    pub error: Option<String>,
    /// Gimbal can't check this app at all.
    #[serde(default)]
    pub unsupported: bool,
}

/// `~/.cache/gimbal-manager/appimage-updates.json`.
pub fn cache_path() -> PathBuf {
    glib::user_cache_dir()
        .join("gimbal-manager")
        .join("appimage-updates.json")
}

pub fn read_cache(path: &Path) -> BTreeMap<String, UpdateCheck> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn write_cache(path: &Path, checks: &BTreeMap<String, UpdateCheck>) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(checks) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Fetches a small https answer with curl (blocking). `range` reads only
/// the first bytes (a `.zsync` file's header).
pub fn fetch(url: &str, range: Option<&str>) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("Gimbal only checks over https.".into());
    }
    let mut cmd = std::process::Command::new("curl");
    cmd.args([
        "-fsSL",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-time",
        "20",
        "--max-filesize",
        "4000000",
        "-H",
        "User-Agent: gimbal-manager",
        "-H",
        "Accept: application/vnd.github+json",
    ]);
    if let Some(r) = range {
        cmd.args(["-r", r]);
    }
    let out = cmd
        .arg(url)
        .output()
        .map_err(|e| format!("Couldn't run curl: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    if err.contains("403") || err.contains("429") {
        Err(
            "Couldn't check right now (the site is limiting requests). Gimbal tries again later."
                .into(),
        )
    } else if err.contains("404") {
        Err("The update source wasn't found.".into())
    } else {
        Err("Couldn't reach the update source.".into())
    }
}

/// The installed AppImage file, through gimbald's GC root.
pub fn installed_file(gcroots: &Path, id: &str) -> Option<PathBuf> {
    std::fs::read_link(gcroots.join(id)).ok()
}

/// A file's SHA-1, hex (sha1sum), for comparing with a `.zsync` header.
pub fn sha1_of(path: &Path) -> Option<String> {
    let out = std::process::Command::new("sha1sum")
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let sum = text.split_whitespace().next()?.to_ascii_lowercase();
    (out.status.success() && sum.len() == 40).then_some(sum)
}

/// Fetches a URL, with an optional byte range.
pub type Fetch<'a> = &'a dyn Fn(&str, Option<&str>) -> Result<String, String>;

/// Checks one app. `fetch` gets a URL and an optional byte range;
/// `installed_sha1` is the installed file's SHA-1, asked for only for a
/// `.zsync` source.
pub fn check_one(
    app: &AppImageApp,
    fetch: Fetch<'_>,
    installed_sha1: &dyn Fn() -> Option<String>,
) -> UpdateCheck {
    let mut check = UpdateCheck {
        checked: now(),
        installed: app.version.clone(),
        available: None,
        error: None,
        unsupported: false,
    };
    let found = match upd::query(app) {
        None => {
            check.unsupported = true;
            return check;
        }
        Some(Query::GitHub {
            api,
            pattern,
            zsync,
        }) => fetch(&api, None)
            .and_then(|body| upd::from_github_release(&body, &pattern, zsync))
            .map(|a| (a, None)),
        Some(Query::Zsync(url)) => fetch(&url, Some("0-65535"))
            .and_then(|header| upd::from_zsync_header(&header, &url))
            .map(|a| (a, installed_sha1())),
    };
    match found {
        Ok((available, sha1)) => {
            if upd::is_newer(app, &available, sha1.as_deref()) {
                check.available = Some(available);
            }
        }
        Err(e) => check.error = Some(e),
    }
    check
}

/// Checks every app whose last check is older than a day (all of them with
/// `force`), keeping the rest from the cache. Blocking.
pub fn check_all(
    apps: &[AppImageApp],
    cached: &BTreeMap<String, UpdateCheck>,
    force: bool,
    gcroots: &Path,
) -> BTreeMap<String, UpdateCheck> {
    let mut out = BTreeMap::new();
    for app in apps {
        if let Some(c) = cached.get(&app.id)
            && !force
            && c.installed == app.version
            && now().saturating_sub(c.checked) < CHECK_EVERY
        {
            out.insert(app.id.clone(), c.clone());
            continue;
        }
        let sha1 = || installed_file(gcroots, &app.id).and_then(|p| sha1_of(&p));
        out.insert(app.id.clone(), check_one(app, &fetch, &sha1));
    }
    out
}

/// Downloads an update into `dir` (https only), reporting progress as a
/// fraction when the size is known, then checks its SHA-256 or SHA-1 when
/// the source published one. Returns the file. A failed or mismatched
/// download is deleted.
pub async fn download(
    available: &Available,
    dir: &Path,
    mut progress: impl FnMut(f64),
) -> Result<PathBuf, String> {
    if !available.url.starts_with("https://") {
        return Err("Gimbal only downloads over https.".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let name: String = available
        .file_name
        .chars()
        .map(|c| if c == '/' || c.is_control() { '-' } else { c })
        .collect();
    let dest = dir.join(if name.is_empty() {
        "update.AppImage".into()
    } else {
        name
    });
    let part = dest.with_extension("part");
    let _ = std::fs::remove_file(&part);
    let child = gio::Subprocess::newv(
        &[
            std::ffi::OsStr::new("curl"),
            "-fsSL".as_ref(),
            "--proto".as_ref(),
            "=https".as_ref(),
            "--proto-redir".as_ref(),
            "=https".as_ref(),
            "-H".as_ref(),
            "User-Agent: gimbal-manager".as_ref(),
            "-o".as_ref(),
            part.as_os_str(),
            available.url.as_ref(),
        ],
        gio::SubprocessFlags::STDERR_SILENCE,
    )
    .map_err(|e| format!("Couldn't run curl: {e}"))?;
    let wait = child.wait_future();
    wait_with_progress(wait, &part, available.size, &mut progress).await;
    if !child.is_successful() {
        let _ = std::fs::remove_file(&part);
        return Err("The download failed. Nothing was changed.".into());
    }
    if !matches(available, &part) {
        let _ = std::fs::remove_file(&part);
        return Err(
            "The download doesn't match what the publisher lists, so it wasn't installed.".into(),
        );
    }
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// Waits for `wait`, reporting the partial file's size as progress.
async fn wait_with_progress<F: std::future::Future>(
    wait: F,
    part: &Path,
    size: Option<u64>,
    progress: &mut impl FnMut(f64),
) {
    let mut wait = std::pin::pin!(wait);
    loop {
        let tick = glib::timeout_future(std::time::Duration::from_millis(250));
        match select(wait.as_mut(), tick).await {
            Either::Left(_) => return,
            Either::Right(()) => {
                if let (Some(total), Ok(meta)) = (size, std::fs::metadata(part))
                    && total > 0
                {
                    progress((meta.len() as f64 / total as f64).min(1.0));
                }
            }
        }
    }
}

enum Either<A, B> {
    Left(A),
    Right(B),
}

/// The first of two futures to finish.
async fn select<A: std::future::Future + Unpin, B: std::future::Future>(
    mut a: A,
    b: B,
) -> Either<A::Output, B::Output> {
    let mut b = std::pin::pin!(b);
    std::future::poll_fn(|cx| {
        use std::task::Poll;
        if let Poll::Ready(v) = std::pin::Pin::new(&mut a).poll(cx) {
            return Poll::Ready(Either::Left(v));
        }
        if let Poll::Ready(v) = b.as_mut().poll(cx) {
            return Poll::Ready(Either::Right(v));
        }
        Poll::Pending
    })
    .await
}

/// Whether a downloaded file is the one the publisher lists: by the
/// strongest checksum the source gave, or yes when it gave none.
fn matches(available: &Available, file: &Path) -> bool {
    let (program, want) = match available {
        Available {
            sha512: Some(w), ..
        } => ("sha512sum", w),
        Available {
            sha256: Some(w), ..
        } => ("sha256sum", w),
        Available { sha1: Some(w), .. } => ("sha1sum", w),
        _ => return true,
    };
    sum_of(program, file).as_deref() == Some(want.as_str())
}

fn sum_of(program: &str, path: &Path) -> Option<String> {
    let out = std::process::Command::new(program)
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    out.status.success().then(|| {
        text.split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(version: &str, info: Option<&str>) -> AppImageApp {
        AppImageApp {
            id: "org.localsend.localsend_app".into(),
            name: "LocalSend".into(),
            version: version.into(),
            publisher: "x".into(),
            summary: String::new(),
            file: "f.AppImage".into(),
            sha256: "00".repeat(32),
            size: 1,
            url: None,
            update_info: info.map(str::to_string),
        }
    }

    const RELEASE: &str = r#"{"tag_name":"v1.19.0","assets":[
        {"name":"LocalSend-1.19.0-linux-x86-64.AppImage","browser_download_url":"https://github.com/l/l/releases/download/v1.19.0/LocalSend-1.19.0-linux-x86-64.AppImage","size":10},
        {"name":"LocalSend-1.19.0-linux-x86-64.AppImage.zsync","browser_download_url":"https://github.com/l/l/releases/download/v1.19.0/x.zsync"}]}"#;

    #[test]
    fn a_download_must_match_every_kind_of_checksum() {
        let f = std::env::temp_dir().join(format!("gm-sums-{}", std::process::id()));
        std::fs::write(&f, "gimbal").unwrap();
        let of = |sha512: Option<String>, sha256: Option<String>| Available {
            version: "1".into(),
            url: "https://example.com/a.deb".into(),
            file_name: "a.deb".into(),
            sha256,
            sha1: None,
            sha512,
            size: None,
        };
        let good = sum_of("sha512sum", &f);
        assert_eq!(good.as_deref().map(str::len), Some(128));
        assert!(matches(&of(good.clone(), None), &f));
        assert!(!matches(&of(Some("0".repeat(128)), None), &f));
        // A wrong SHA-512 isn't saved by a right SHA-256.
        let sha256 = sum_of("sha256sum", &f);
        assert!(!matches(&of(Some("0".repeat(128)), sha256.clone()), &f));
        assert!(matches(&of(None, sha256), &f));
        assert!(matches(&of(None, None), &f));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn checks_use_the_source_and_say_what_went_wrong() {
        let gh = app(
            "1.18.0",
            Some("gh-releases-zsync|l|l|latest|LocalSend-*-linux-x86-64.AppImage.zsync"),
        );
        let asked = std::cell::RefCell::new(Vec::new());
        let fetch = |url: &str, range: Option<&str>| {
            asked
                .borrow_mut()
                .push((url.to_string(), range.map(str::to_string)));
            Ok(RELEASE.to_string())
        };
        let c = check_one(&gh, &fetch, &|| panic!("no SHA-1 for GitHub"));
        assert_eq!(c.available.unwrap().version, "1.19.0");
        assert_eq!(
            asked.borrow()[0],
            (
                "https://api.github.com/repos/l/l/releases/latest".into(),
                None
            )
        );

        let current = check_one(&app("1.19.0", gh.update_info.as_deref()), &fetch, &|| None);
        assert!(current.available.is_none() && current.error.is_none());

        let limited = check_one(
            &gh,
            &|_: &str, _: Option<&str>| Err("Couldn't check right now.".into()),
            &|| None,
        );
        assert_eq!(limited.error.as_deref(), Some("Couldn't check right now."));

        let none = check_one(&app("1", None), &fetch, &|| None);
        assert!(none.unsupported);

        let zs = app("26.08.2", Some("zsync|https://example.org/k/latest.zsync"));
        let header = |_: &str, range: Option<&str>| {
            assert_eq!(range, Some("0-65535"));
            Ok("Filename: K-26.08.3-x86_64.AppImage\nURL: K-26.08.3-x86_64.AppImage\nSHA-1: 0123456789abcdef0123456789abcdef01234567\n\nbinary".to_string())
        };
        let same = check_one(&zs, &header, &|| {
            Some("0123456789abcdef0123456789abcdef01234567".into())
        });
        assert!(same.available.is_none());
        let newer = check_one(&zs, &header, &|| {
            Some("ffffffffffffffffffffffffffffffffffffffff".into())
        });
        assert_eq!(
            newer.available.unwrap().url,
            "https://example.org/k/K-26.08.3-x86_64.AppImage"
        );
    }

    #[test]
    fn the_cache_is_kept_for_a_day_and_dropped_after_an_update() {
        let dir = std::env::temp_dir().join(format!("gm-upd-cache-{}", std::process::id()));
        let path = dir.join("appimage-updates.json");
        let a = app("1.18.0", None);
        let mut cached = BTreeMap::new();
        cached.insert(
            a.id.clone(),
            UpdateCheck {
                checked: now(),
                installed: "1.18.0".into(),
                available: None,
                error: Some("from the cache".into()),
                unsupported: false,
            },
        );
        write_cache(&path, &cached);
        let back = read_cache(&path);
        assert_eq!(back, cached);
        // Fresh: kept without asking anyone (no update info here, so a
        // real check would say "unsupported").
        let kept = check_all(std::slice::from_ref(&a), &back, false, &dir);
        assert_eq!(kept[&a.id].error.as_deref(), Some("from the cache"));
        // After an update the cached check is for another version: redone.
        let updated = app("1.19.0", None);
        let redone = check_all(std::slice::from_ref(&updated), &back, false, &dir);
        assert!(redone[&a.id].unsupported);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_http_is_never_fetched() {
        assert!(fetch("http://example.org/x", None).is_err());
    }
}
