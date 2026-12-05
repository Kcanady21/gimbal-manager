// SPDX-License-Identifier: GPL-3.0-or-later
//! Screenshots for app pages (gimbal-manager-prompts/P5c-one-page-per-app.md,
//! G10): downloaded as the user with `curl`, only from Flathub's download
//! server, into `~/.cache/gimbal-manager/screenshots/` (at most 100 MB,
//! oldest removed first). A failure is only logged by the caller: the page
//! simply shows no screenshots. Blocking; run it off the main thread.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Where screenshots may come from.
pub const FLATHUB_MEDIA: &str = "https://dl.flathub.org/";
/// The cache's size limit.
pub const CAP: u64 = 100 * 1024 * 1024;
/// Seconds a download may take.
pub const TIMEOUT: u32 = 10;

#[derive(Debug, Clone)]
pub enum Fetcher {
    /// `curl`, for URLs that start with `allowed`.
    Curl { allowed: String },
    /// The tests' stand-in: files named by the URL's last part, in a folder.
    Local(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Screenshots {
    pub dir: PathBuf,
    pub cap: u64,
    pub fetcher: Fetcher,
}

impl Screenshots {
    pub fn system() -> Screenshots {
        Screenshots {
            dir: glib::user_cache_dir()
                .join("gimbal-manager")
                .join("screenshots"),
            cap: CAP,
            fetcher: Fetcher::Curl {
                allowed: FLATHUB_MEDIA.into(),
            },
        }
    }

    /// The cached file for a URL, downloading it first when needed.
    pub fn get(&self, url: &str) -> Result<PathBuf, String> {
        if let Fetcher::Curl { allowed } = &self.fetcher
            && !url.starts_with(allowed.as_str())
        {
            return Err(format!("Not from Flathub's download server: {url}"));
        }
        if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("Not a plain link.".into());
        }
        let file = self.dir.join(file_name(url));
        if file.is_file() {
            // Used again: newest, so the cap removes others first.
            if let Ok(f) = std::fs::File::options().append(true).open(&file) {
                let _ = f.set_modified(std::time::SystemTime::now());
            }
            return Ok(file);
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let tmp = file.with_extension("part");
        let result = match &self.fetcher {
            Fetcher::Curl { allowed } => curl(url, allowed, &tmp),
            Fetcher::Local(dir) => {
                let name = url.rsplit('/').next().unwrap_or("");
                std::fs::copy(dir.join(name), &tmp)
                    .map(|_| ())
                    .map_err(|e| format!("No stand-in for {name}: {e}"))
            }
        };
        if let Err(e) = result {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
        self.trim(&file);
        Ok(file)
    }

    /// Removes the oldest files until the cache fits its cap, never `keep`.
    fn trim(&self, keep: &Path) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                meta.is_file().then(|| {
                    (
                        meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                        meta.len(),
                        e.path(),
                    )
                })
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort();
        for (_, size, path) in files {
            if total <= self.cap {
                break;
            }
            if path == keep {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

fn curl(url: &str, allowed: &str, out: &Path) -> Result<(), String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-fsSL", "--max-filesize", "10M"])
        .args(["--max-time", &TIMEOUT.to_string()]);
    if allowed.starts_with("https://") {
        cmd.args(["--proto", "=https", "--proto-redir", "=https"]);
    }
    let output = cmd
        .arg("-o")
        .arg(out)
        .arg("--")
        .arg(url)
        .output()
        .map_err(|e| format!("Couldn't run curl: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "curl failed for {url}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// A stable file name for a URL: a 64-bit FNV-1a hash and the image's
/// extension.
fn file_name(url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let ext = url
        .rsplit('/')
        .next()
        .and_then(|last| last.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| ["png", "jpg", "jpeg", "webp"].contains(&e.as_str()))
        .unwrap_or_else(|| "img".into());
    format!("{hash:016x}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "gm-shots-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A one-thread HTTP server: `/ok-N.png` answers N bytes, anything else
    /// 404. Counts the requests.
    fn server() -> (String, Arc<AtomicUsize>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                c.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let size: Option<usize> = path
                    .strip_prefix("/ok-")
                    .and_then(|r| r.strip_suffix(".png"))
                    .and_then(|n| n.parse().ok());
                let reply = match size {
                    Some(n) => {
                        let body = vec![b'x'; n];
                        let mut r = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n"
                        )
                        .into_bytes();
                        r.extend(body);
                        r
                    }
                    None => {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    }
                };
                let _ = s.write_all(&reply);
            }
        });
        (base, count)
    }

    #[test]
    fn downloads_once_then_uses_the_cache() {
        let (base, count) = server();
        let shots = Screenshots {
            dir: dir("once"),
            cap: CAP,
            fetcher: Fetcher::Curl {
                allowed: base.clone(),
            },
        };
        let url = format!("{base}ok-100.png");
        let first = shots.get(&url).unwrap();
        assert_eq!(std::fs::metadata(&first).unwrap().len(), 100);
        assert!(first.extension().is_some_and(|e| e == "png"));
        assert_eq!(shots.get(&url).unwrap(), first);
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "the second came from the cache"
        );
    }

    #[test]
    fn only_the_allowed_server_and_failures_leave_nothing() {
        let (base, count) = server();
        let d = dir("refuse");
        let shots = Screenshots {
            dir: d.clone(),
            cap: CAP,
            fetcher: Fetcher::Curl {
                allowed: FLATHUB_MEDIA.into(),
            },
        };
        assert!(shots.get(&format!("{base}ok-10.png")).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 0, "never asked");
        let shots = Screenshots {
            fetcher: Fetcher::Curl {
                allowed: base.clone(),
            },
            ..shots
        };
        assert!(shots.get(&format!("{base}missing.png")).is_err());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0, "no partial file");
        assert!(shots.get(&format!("{base}ok 1.png")).is_err());
    }

    #[test]
    fn the_cap_removes_the_oldest_first() {
        let (base, _) = server();
        let d = dir("cap");
        let shots = Screenshots {
            dir: d.clone(),
            cap: 250,
            fetcher: Fetcher::Curl {
                allowed: base.clone(),
            },
        };
        let a = shots.get(&format!("{base}ok-100.png")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let b = shots.get(&format!("{base}ok-101.png")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        // a is used again, so b is now the oldest.
        shots.get(&format!("{base}ok-100.png")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let c = shots.get(&format!("{base}ok-102.png")).unwrap();
        assert!(a.is_file() && c.is_file());
        assert!(!b.is_file(), "the oldest went");

        // A single file bigger than the cap is still kept for the page.
        let tiny = Screenshots { cap: 10, ..shots };
        let big = tiny.get(&format!("{base}ok-200.png")).unwrap();
        assert!(big.is_file());
    }

    #[test]
    fn the_stand_in_reads_a_folder() {
        let src = dir("local-src");
        std::fs::write(src.join("image-1_752x500@1.png"), b"png").unwrap();
        let shots = Screenshots {
            dir: dir("local"),
            cap: CAP,
            fetcher: Fetcher::Local(src),
        };
        assert!(
            shots
                .get("https://dl.flathub.org/media/x/image-1_752x500@1.png")
                .is_ok()
        );
        assert!(
            shots
                .get("https://dl.flathub.org/media/x/other.png")
                .is_err()
        );
    }
}
