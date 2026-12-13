// SPDX-License-Identifier: GPL-3.0-or-later
//! How the adapters reach the world: a command runner and an HTTP fetch,
//! given to them as parameters so tests feed them recorded answers.
//!
//! HTTP today is `curl`, as in Gimbal Manager's assistant: a few requests to
//! `127.0.0.1`, each with a 1 s connect timeout. AI4 picks the director's
//! server stack.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    /// The last line printed, as the reason a command stopped.
    pub fn reason(&self) -> String {
        let all = format!("{}\n{}", self.stdout, self.stderr);
        all.lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .unwrap_or("it stopped without saying why")
            .to_string()
    }
}

pub trait Runner: Send + Sync {
    /// The program on the PATH (or the system's profile), if installed.
    fn find(&self, program: &str) -> Option<PathBuf>;
    /// Runs it with `args`, waiting at most `timeout`. None when it
    /// couldn't start.
    fn run(&self, program: &Path, args: &[&str], timeout: Duration) -> Option<Output>;
}

pub trait Fetch: Send + Sync {
    /// One request to a local address: (status, body), or None when nothing
    /// answered.
    fn request(
        &self,
        method: &str,
        url: &str,
        body: Option<&str>,
        timeout: Duration,
    ) -> Option<(u16, String)>;
}

/// Everything an adapter may use.
pub struct Sys<'a> {
    pub run: &'a dyn Runner,
    pub http: &'a dyn Fetch,
    pub dirs: &'a crate::dirs::Dirs,
    /// Gimbal's `apps.json` (Strata's AppImage entry).
    pub apps_json: PathBuf,
}

impl Sys<'_> {
    /// GET `url` and parse the answer as JSON, when it's a 2xx.
    pub fn get_json(&self, url: &str, timeout: Duration) -> Option<serde_json::Value> {
        let (status, body) = self.http.request("GET", url, None, timeout)?;
        if !(200..300).contains(&status) {
            return None;
        }
        serde_json::from_str(&body).ok()
    }
}

/// The real runner.
pub struct System;

impl Runner for System {
    fn find(&self, program: &str) -> Option<PathBuf> {
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        dirs.push("/run/current-system/sw/bin".into());
        if let Some(h) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(h).join(".nix-profile/bin"));
        }
        dirs.into_iter().map(|d| d.join(program)).find(|p| {
            std::fs::metadata(p).is_ok_and(|m| {
                use std::os::unix::fs::PermissionsExt;
                m.is_file() && m.permissions().mode() & 0o111 != 0
            })
        })
    }

    fn run(&self, program: &Path, args: &[&str], timeout: Duration) -> Option<Output> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;
        let mut out = child.stdout.take()?;
        let mut err = child.stderr.take()?;
        let o = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = out.read_to_string(&mut s);
            s
        });
        let e = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            s
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if start.elapsed() > timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => break None,
            }
        };
        let stdout = o.join().unwrap_or_default();
        let mut stderr = e.join().unwrap_or_default();
        if status.is_none() {
            stderr.push_str("\nit took too long, so it was stopped");
        }
        Some(Output {
            ok: status.is_some_and(|s| s.success()),
            stdout,
            stderr,
        })
    }
}

/// Only this computer's own addresses are asked anything.
pub fn local_url(url: &str) -> bool {
    url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:")
}

impl Fetch for System {
    fn request(
        &self,
        method: &str,
        url: &str,
        body: Option<&str>,
        timeout: Duration,
    ) -> Option<(u16, String)> {
        if !local_url(url) {
            return None;
        }
        let secs = format!("{:.1}", timeout.as_secs_f64().max(1.0));
        let mut cmd = Command::new("curl");
        cmd.args([
            "-sS",
            "--connect-timeout",
            "1",
            "--max-time",
            &secs,
            "-X",
            method,
            "-A",
            "gimbal-ai",
            "-w",
            "\n%{http_code}",
        ]);
        if body.is_some() {
            cmd.args([
                "-H",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ]);
        }
        let mut child = cmd
            .arg("--")
            .arg(url)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(body.unwrap_or("").as_bytes());
        }
        let out = child.wait_with_output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let (body, code) = text.rsplit_once('\n')?;
        let code: u16 = code.trim().parse().ok()?;
        (code != 0).then(|| (code, body.to_string()))
    }
}

/// Recorded answers in a folder, for tests (here and Gimbal Manager's):
/// - `bin/PROGRAM` exists: the program is installed;
/// - `run/PROGRAM ARGS…` holds what it prints (`/` in the name is `|`), and
///   `run/… .exit` its exit code (else 0). A command with no file fails
///   like an unknown subcommand;
/// - `http/METHOD PATH` holds an answer (the URL after its port; `/` is
///   `|`), `http/… .status` its status (else 200). None: nothing answers.
///
/// Every call is added to `calls`.
pub struct Recorded {
    pub root: PathBuf,
}

fn file_name(s: &str) -> String {
    let name = s.replace('/', "|");
    // A long command (paths in its arguments) is cut and given a hash, to
    // stay inside the file system's 255 bytes.
    if name.len() <= 200 {
        return name;
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    name.hash(&mut h);
    let mut cut = 120;
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}#{:016x}", &name[..cut], h.finish())
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

impl Recorded {
    pub fn new(root: &Path) -> Self {
        Recorded {
            root: root.to_path_buf(),
        }
    }

    fn note(&self, line: &str) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join("calls"))
        {
            let _ = writeln!(f, "{line}");
        }
    }

    /// What `calls` says so far.
    pub fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Records `PROGRAM ARGS…` printing `out` (tests).
    pub fn answer(&self, command: &str, out: &str) {
        let dir = self.root.join("run");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(file_name(command)), out);
    }

    /// Records `METHOD PATH` answering `body` (tests).
    pub fn http_answer(&self, request: &str, body: &str) {
        let dir = self.root.join("http");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(file_name(request)), body);
    }

    /// Marks `program` installed (tests).
    pub fn install(&self, program: &str) {
        let dir = self.root.join("bin");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(program), "");
    }
}

impl Runner for Recorded {
    fn find(&self, program: &str) -> Option<PathBuf> {
        let p = self.root.join("bin").join(program);
        p.exists().then_some(p)
    }

    fn run(&self, program: &Path, args: &[&str], _timeout: Duration) -> Option<Output> {
        let name = program.file_name()?.to_string_lossy().into_owned();
        let line = std::iter::once(name.as_str())
            .chain(args.iter().copied())
            .collect::<Vec<_>>()
            .join(" ");
        self.note(&format!("run {line}"));
        let file = self.root.join("run").join(file_name(&line));
        let Ok(out) = std::fs::read_to_string(&file) else {
            return Some(Output {
                ok: false,
                stdout: String::new(),
                stderr: format!("{name}: unknown command {}", args.first().unwrap_or(&"")),
            });
        };
        let code = std::fs::read_to_string(with_suffix(&file, ".exit"))
            .ok()
            .and_then(|c| c.trim().parse::<i32>().ok())
            .unwrap_or(0);
        Some(Output {
            ok: code == 0,
            stdout: if code == 0 {
                out.clone()
            } else {
                String::new()
            },
            stderr: if code == 0 { String::new() } else { out },
        })
    }
}

impl Fetch for Recorded {
    fn request(
        &self,
        method: &str,
        url: &str,
        body: Option<&str>,
        _timeout: Duration,
    ) -> Option<(u16, String)> {
        self.note(&format!("http {method} {url} {}", body.unwrap_or("")));
        let path = url
            .split_once("://")
            .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
            .unwrap_or("/");
        let file = self
            .root
            .join("http")
            .join(file_name(&format!("{method} {path}")));
        let answer = std::fs::read_to_string(&file).ok()?;
        let status = std::fs::read_to_string(with_suffix(&file, ".status"))
            .ok()
            .and_then(|c| c.trim().parse().ok())
            .unwrap_or(200);
        Some((status, answer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_answers_and_calls() {
        let root = std::env::temp_dir().join(format!("gimbal-ai-sys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let r = Recorded::new(&root);
        assert!(r.find("ollama").is_none());
        r.install("ollama");
        let p = r.find("ollama").unwrap();
        r.answer("ollama --version", "ollama version is 0.40.17\n");
        let o = r.run(&p, &["--version"], Duration::from_secs(1)).unwrap();
        assert!(o.ok && o.stdout.contains("0.40.17"));
        let o = r.run(&p, &["nope"], Duration::from_secs(1)).unwrap();
        assert!(!o.ok);
        r.http_answer("GET /api/tags", r#"{"models":[]}"#);
        assert_eq!(
            r.request(
                "GET",
                "http://127.0.0.1:11434/api/tags",
                None,
                Duration::from_secs(1)
            ),
            Some((200, r#"{"models":[]}"#.into()))
        );
        assert_eq!(
            r.request(
                "GET",
                "http://127.0.0.1:11434/api/ps",
                None,
                Duration::from_secs(1)
            ),
            None
        );
        assert_eq!(r.calls().len(), 4);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_local_addresses_are_asked() {
        assert!(local_url("http://127.0.0.1:11434/api/tags"));
        assert!(!local_url("https://example.com/"));
        assert!(!local_url("http://127.0.0.10:1/"));
        assert_eq!(
            System.request("GET", "https://example.com/", None, Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn the_real_runner_times_out() {
        let sleep = System.find("sleep").expect("coreutils");
        let start = Instant::now();
        let o = System
            .run(&sleep, &["5"], Duration::from_millis(200))
            .unwrap();
        assert!(!o.ok);
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
