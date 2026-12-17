// SPDX-License-Identifier: GPL-3.0-or-later
//! The assistant's I/O (gimbal-manager-prompts/SCOPE-APPS.md, P6c3): its
//! settings file, the API key in the desktop keyring, the nixpkgs lookup,
//! and the request itself. All as the user; nothing here needs root.
//!
//! - **The key** lives in the Secret Service keyring (`secret-tool`), and
//!   travels only through pipes: to `secret-tool` on its standard input, and
//!   to `curl` as a header read from its standard input. Never on a command
//!   line, in a file, a log or the environment.
//! - **The lookup** asks Gimbal's own pinned nixpkgs (the `nixpkgs` flake in
//!   the system registry) with `nix search` and `nix eval`. The first search
//!   evaluates all of nixpkgs, which takes a while; Nix caches it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use gm_core::agents::AgentSettings;
use gm_core::assistant::{self, Answer, Candidate, Provider, Settings};
use serde_json::Value;

const NIX_FLAGS: [&str; 2] = ["--extra-experimental-features", "nix-command flakes"];

/// The agent settings, Gimbal-wide (D16, AG6): `~/.config/gimbal/agents.json`.
pub fn settings_path() -> PathBuf {
    glib::user_config_dir().join("gimbal").join("agents.json")
}

/// Gimbal Manager's own file before D16 (0.6.0 and earlier).
pub fn old_settings_path() -> PathBuf {
    glib::user_config_dir()
        .join("gimbal-manager")
        .join("assistant.json")
}

/// The agent settings at `path`. When there's none yet and `old` exists,
/// it's read, saved at `path`, and kept as `assistant.json.old` (once).
pub fn load_agents(path: &Path, old: &Path) -> AgentSettings {
    if let Ok(text) = std::fs::read_to_string(path) {
        return AgentSettings::parse(Some(&text));
    }
    let Ok(text) = std::fs::read_to_string(old) else {
        return AgentSettings::default();
    };
    let settings = AgentSettings::parse(Some(&text));
    if save_agents(path, &settings).is_ok() {
        let mut kept = old.as_os_str().to_owned();
        kept.push(".old");
        let _ = std::fs::rename(old, PathBuf::from(kept));
    }
    settings
}

pub fn save_agents(path: &Path, settings: &AgentSettings) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't save the settings: {e}"))?;
    }
    std::fs::write(path, settings.to_json()).map_err(|e| format!("Couldn't save the settings: {e}"))
}

/// The assistant's part of a settings file (either format), for the
/// `gm-assistant` example.
pub fn load_settings(path: &Path) -> Settings {
    AgentSettings::parse(std::fs::read_to_string(path).ok().as_deref()).assistant
}

/// Where API keys are kept.
#[derive(Debug, Clone, PartialEq)]
pub enum Keyring {
    /// The desktop keyring, through `secret-tool`.
    SecretService,
    /// The tests' stand-in: one file per provider in this folder.
    File(PathBuf),
}

async fn run(argv: &[&str], stdin: Option<&str>) -> Result<(bool, String, String), String> {
    let args: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    let mut flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE;
    if stdin.is_some() {
        flags |= gio::SubprocessFlags::STDIN_PIPE;
    }
    let child = gio::Subprocess::newv(&args, flags).map_err(|e| {
        if e.matches(gio::IOErrorEnum::NotFound) {
            format!("{} isn't installed.", argv[0])
        } else {
            format!("Couldn't start {}: {e}", argv[0])
        }
    })?;
    let (out, err) = child
        .communicate_utf8_future(stdin.map(str::to_string))
        .await
        .map_err(|e| format!("{}: {e}", argv[0]))?;
    Ok((
        child.is_successful(),
        out.map(|s| s.to_string()).unwrap_or_default(),
        err.map(|s| s.to_string()).unwrap_or_default(),
    ))
}

impl Keyring {
    fn attrs(provider: Provider) -> [&'static str; 4] {
        ["application", "gimbal-manager", "provider", provider.id()]
    }

    /// AI5's key for other devices: `application gimbal-ai key tailnet`.
    const TAILNET_ATTRS: [&'static str; 4] = ["application", "gimbal-ai", "key", "tailnet"];

    pub async fn store_tailnet(&self, key: &str) -> Result<(), String> {
        match self {
            Keyring::File(dir) => {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                std::fs::write(dir.join("tailnet"), key).map_err(|e| e.to_string())
            }
            Keyring::SecretService => {
                let mut argv = vec![
                    "secret-tool",
                    "store",
                    "--label",
                    "Gimbal: key for other devices",
                ];
                argv.extend(Self::TAILNET_ATTRS);
                let (ok, _, err) = run(&argv, Some(key)).await?;
                if ok {
                    Ok(())
                } else {
                    Err(format!(
                        "Couldn't save the key in the keyring: {}",
                        err.trim()
                    ))
                }
            }
        }
    }

    pub async fn load_tailnet(&self) -> Option<String> {
        match self {
            Keyring::File(dir) => std::fs::read_to_string(dir.join("tailnet")).ok(),
            Keyring::SecretService => {
                let mut argv = vec!["secret-tool", "lookup"];
                argv.extend(Self::TAILNET_ATTRS);
                match run(&argv, None).await {
                    Ok((true, out, _)) if !out.is_empty() => Some(out.trim_end().to_string()),
                    _ => None,
                }
            }
        }
        .filter(|k| !k.trim().is_empty())
    }

    pub async fn forget_tailnet(&self) -> Result<(), String> {
        match self {
            Keyring::File(dir) => {
                let _ = std::fs::remove_file(dir.join("tailnet"));
                Ok(())
            }
            Keyring::SecretService => {
                let mut argv = vec!["secret-tool", "clear"];
                argv.extend(Self::TAILNET_ATTRS);
                run(&argv, None).await.map(|_| ())
            }
        }
    }

    pub async fn store(&self, provider: Provider, key: &str) -> Result<(), String> {
        match self {
            Keyring::File(dir) => {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                std::fs::write(dir.join(provider.id()), key).map_err(|e| e.to_string())
            }
            Keyring::SecretService => {
                let label = format!("Gimbal Manager: {} API key", provider.label());
                let mut argv = vec!["secret-tool", "store", "--label", &label];
                argv.extend(Self::attrs(provider));
                let (ok, _, err) = run(&argv, Some(key)).await?;
                if ok {
                    Ok(())
                } else {
                    Err(format!(
                        "Couldn't save the key in the keyring: {}",
                        err.trim()
                    ))
                }
            }
        }
    }

    pub async fn load(&self, provider: Provider) -> Option<String> {
        match self {
            Keyring::File(dir) => std::fs::read_to_string(dir.join(provider.id())).ok(),
            Keyring::SecretService => {
                let mut argv = vec!["secret-tool", "lookup"];
                argv.extend(Self::attrs(provider));
                match run(&argv, None).await {
                    Ok((true, out, _)) if !out.is_empty() => Some(out.trim_end().to_string()),
                    _ => None,
                }
            }
        }
        .filter(|k| !k.trim().is_empty())
    }

    pub async fn forget(&self, provider: Provider) -> Result<(), String> {
        match self {
            Keyring::File(dir) => {
                let _ = std::fs::remove_file(dir.join(provider.id()));
                Ok(())
            }
            Keyring::SecretService => {
                let mut argv = vec!["secret-tool", "clear"];
                argv.extend(Self::attrs(provider));
                run(&argv, None).await.map(|_| ())
            }
        }
    }
}

/// Packages in Gimbal's nixpkgs matching a word, best first: the exact
/// name, then names starting with it, then the rest; at most `limit`.
pub async fn search(nix: &str, term: &str, limit: usize) -> Result<Vec<Candidate>, String> {
    if term.is_empty()
        || !term
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c))
    {
        return Ok(Vec::new());
    }
    // A regular expression matching the word literally.
    let pattern: String = term
        .chars()
        .map(|c| {
            if ".+".contains(c) {
                format!("\\{c}")
            } else {
                c.to_string()
            }
        })
        .collect();
    let mut argv = vec![nix];
    argv.extend(NIX_FLAGS);
    argv.extend(["search", "--json", "--quiet", "nixpkgs", &pattern]);
    let (ok, out, err) = run(&argv, None).await?;
    if !ok {
        return Err(format!(
            "Looking up packages failed: {}",
            err.lines().last().unwrap_or("no output")
        ));
    }
    let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
    // Best first: the exact name, then names starting with the word; top-level
    // packages before ones inside a set (`postgresql16Packages.age`).
    let mut found: Vec<((u8, bool), Candidate)> = Vec::new();
    if let Some(map) = v.as_object() {
        for (path, info) in map {
            // `legacyPackages.x86_64-linux.<attr>`
            let attr = path.splitn(3, '.').nth(2).unwrap_or(path).to_string();
            // nixpkgs' own test sets aren't software to install.
            if attr.starts_with("tests.") || attr.contains(".tests.") {
                continue;
            }
            let pname = info.get("pname").and_then(Value::as_str).unwrap_or("");
            let rank = if attr == term || pname == term {
                0
            } else if attr.starts_with(term) || pname.starts_with(term) {
                1
            } else {
                2
            };
            found.push((
                (rank, attr.contains('.')),
                Candidate {
                    attr,
                    version: info
                        .get("version")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    description: info
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .chars()
                        .take(120)
                        .collect(),
                },
            ));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.attr.len().cmp(&b.1.attr.len())));
    Ok(found.into_iter().take(limit).map(|(_, c)| c).collect())
}

/// The `bin` folders of a checked nixpkgs package (M42 C3), for one
/// sandbox run's PATH: `nix build --no-link` fetches it into the Nix store
/// as the user (the daemon does the work; nothing is installed on the
/// system and nothing outside the store changes).
pub async fn package_bins(nix: &str, attr: &str) -> Result<Vec<PathBuf>, String> {
    if !assistant::plain_attr(attr) {
        return Err(format!("{attr} isn't a package name."));
    }
    let installable = format!("nixpkgs#{attr}");
    let mut argv = vec![nix];
    argv.extend(NIX_FLAGS);
    argv.extend(["build", "--no-link", "--print-out-paths", &installable]);
    let (ok, out, err) = run(&argv, None).await?;
    if !ok {
        return Err(format!(
            "Getting {attr} failed: {}",
            err.lines().last().unwrap_or("no output")
        ));
    }
    let bins: Vec<PathBuf> = out
        .lines()
        .map(|l| PathBuf::from(l.trim()).join("bin"))
        .filter(|b| b.starts_with("/nix/store/") && b.is_dir())
        .collect();
    if bins.is_empty() {
        return Err(format!("{attr} has no programs to add."));
    }
    Ok(bins)
}

/// What Gimbal's nixpkgs says about an attribute.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub name: String,
    pub free: bool,
    pub broken: bool,
}

/// Looks one attribute up; `Ok(None)` when Gimbal's nixpkgs has no such
/// package.
pub async fn check(nix: &str, attr: &str) -> Result<Option<Checked>, String> {
    if !assistant::plain_attr(attr) {
        return Ok(None);
    }
    let installable = format!("nixpkgs#{attr}");
    let mut argv = vec![nix];
    argv.extend(NIX_FLAGS);
    argv.extend([
        "eval",
        "--json",
        &installable,
        "--apply",
        assistant::CHECK_EXPR,
    ]);
    let (ok, out, _) = run(&argv, None).await?;
    if !ok {
        return Ok(None);
    }
    let v: Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    Ok(Some(Checked {
        name: v.get("name").and_then(Value::as_str).unwrap_or("").into(),
        free: v.get("free").and_then(Value::as_bool).unwrap_or(false),
        broken: v.get("broken").and_then(Value::as_bool).unwrap_or(true),
    }))
}

/// Sends the request and reads the list back. `key` is `None` for a local
/// server without one. The body goes through a private file (it holds the
/// script, not the key); the key goes to curl on its standard input.
pub async fn ask(
    settings: &Settings,
    key: Option<&str>,
    user_message: &str,
    scratch: &Path,
) -> Result<Answer, String> {
    let out = ask_raw(
        settings,
        key,
        &assistant::translate_task(),
        user_message,
        scratch,
        false,
    )
    .await?;
    assistant::parse_reply(settings.provider, &out)
}

/// Any task's answer object (P5d's update-source question). `web` lets a
/// provider that can search the web do so, and only after the user agreed
/// (U10).
pub async fn ask_value(
    settings: &Settings,
    key: Option<&str>,
    task: &assistant::Task,
    user_message: &str,
    scratch: &Path,
    web: bool,
) -> Result<Value, String> {
    let out = ask_raw(settings, key, task, user_message, scratch, web).await?;
    assistant::parse_value(settings.provider, &out)
}

/// Sends a task and returns the provider's raw reply.
async fn ask_raw(
    settings: &Settings,
    key: Option<&str>,
    task: &assistant::Task,
    user_message: &str,
    scratch: &Path,
    web: bool,
) -> Result<String, String> {
    if let Some(problem) = settings.problem() {
        return Err(problem);
    }
    if settings.provider.is_agent() {
        let program = find_program(settings.provider).ok_or_else(|| {
            format!(
                "{} isn't installed, or Gimbal can't find it.",
                agent_name(settings.provider)
            )
        })?;
        return agent_raw(settings, &program, task, user_message, scratch, web).await;
    }
    if settings.provider.needs_key() && key.is_none() {
        return Err("Save an API key on the Assistant page in Settings first.".into());
    }
    let (extra, body) = assistant::request_for(settings, task, user_message);
    std::fs::create_dir_all(scratch).map_err(|e| e.to_string())?;
    let body_path = scratch.join(format!("assistant-request-{}.json", std::process::id()));
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&body_path)
            .map_err(|e| e.to_string())?;
        f.write_all(body.to_string().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let mut headers = String::from("content-type: application/json\n");
    for (k, v) in &extra {
        headers.push_str(&format!("{k}: {v}\n"));
    }
    if let Some(key) = key {
        headers.push_str(&assistant::key_header(settings.provider, key));
        headers.push('\n');
    }
    let url = settings.url();
    let data = format!("@{}", body_path.display());
    let argv = [
        "curl",
        "--silent",
        "--show-error",
        "--max-time",
        "600",
        "--request",
        "POST",
        "--header",
        "@-",
        "--data-binary",
        &data,
        &url,
    ];
    let result = run(&argv, Some(&headers)).await;
    let _ = std::fs::remove_file(&body_path);
    let (ok, out, err) = result?;
    if !ok && out.trim().is_empty() {
        return Err(format!(
            "Couldn't reach {}: {}",
            settings.host(),
            err.trim()
        ));
    }
    Ok(out)
}

fn agent_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Opencode => "OpenCode",
        _ => "Claude Code",
    }
}

/// Where an agent program is: on `PATH`, or where its own installer puts
/// it (an app started from the desktop menu may not have `~/.local/bin` on
/// its `PATH`).
pub fn find_program(provider: Provider) -> Option<PathBuf> {
    let name = provider.program()?;
    if let Some(found) = glib::find_program_in_path(name) {
        return Some(found);
    }
    let home = glib::home_dir();
    [
        ".local/bin",
        ".opencode/bin",
        ".claude/local",
        ".npm-global/bin",
        ".bun/bin",
    ]
    .iter()
    .map(|dir| home.join(dir).join(name))
    .find(|p| {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// Runs Claude Code or OpenCode once (`assistant::agent_run`): in an empty
/// folder of its own, so no project's settings or instructions are picked
/// up; the message on its standard input; at most 10 minutes.
pub async fn ask_agent(
    settings: &Settings,
    program: &Path,
    user_message: &str,
    scratch: &Path,
) -> Result<Answer, String> {
    let out = agent_raw(
        settings,
        program,
        &assistant::translate_task(),
        user_message,
        scratch,
        false,
    )
    .await?;
    assistant::parse_reply(settings.provider, &out)
}

/// Runs an agent program once for any task; its raw output.
async fn agent_raw(
    settings: &Settings,
    program: &Path,
    task: &assistant::Task,
    user_message: &str,
    scratch: &Path,
    web: bool,
) -> Result<String, String> {
    let run = assistant::agent_run_for(settings, task, user_message, web)
        .ok_or("This provider isn't a program Gimbal runs.")?;
    let name = agent_name(settings.provider);
    let dir = scratch.join(format!("assistant-agent-{}", std::process::id()));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let result = async {
        let launcher = gio::SubprocessLauncher::new(
            gio::SubprocessFlags::STDIN_PIPE
                | gio::SubprocessFlags::STDOUT_PIPE
                | gio::SubprocessFlags::STDERR_PIPE,
        );
        launcher.set_cwd(&work);
        if let Some(config) = &run.opencode_config {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let path = dir.join("opencode.json");
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| e.to_string())?;
            f.write_all(config.as_bytes()).map_err(|e| e.to_string())?;
            launcher.setenv("OPENCODE_CONFIG", &path, true);
        }
        let mut argv: Vec<&OsStr> = ["timeout", "--kill-after=10", "600"]
            .iter()
            .map(OsStr::new)
            .collect();
        argv.push(program.as_os_str());
        argv.extend(run.args.iter().map(OsStr::new));
        let child = launcher
            .spawn(&argv)
            .map_err(|e| format!("Couldn't start {name}: {e}"))?;
        let (out, err) = child
            .communicate_utf8_future(Some(run.stdin.clone()))
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        let out = out.map(|s| s.to_string()).unwrap_or_default();
        let err = err.map(|s| s.to_string()).unwrap_or_default();
        if child.has_exited() && child.exit_status() == 124 {
            return Err(format!(
                "{name} took longer than 10 minutes, so Gimbal stopped it."
            ));
        }
        if out.trim().is_empty() {
            let last = err
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            return Err(if last.is_empty() {
                format!("{name} stopped without an answer.")
            } else {
                format!("{name} stopped without an answer: {}", last.trim())
            });
        }
        Ok(out)
    }
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_older_file_moves_once_and_is_kept() {
        let dir = std::env::temp_dir().join(format!("gm-agents-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("gimbal-manager")).unwrap();
        let old = dir.join("gimbal-manager/assistant.json");
        let new = dir.join("gimbal/agents.json");
        std::fs::write(&old, r#"{"enabled":true,"provider":"openai","web":true}"#).unwrap();
        let s = load_agents(&new, &old);
        assert!(s.enabled);
        assert_eq!(s.web, gm_core::agents::Web::Always);
        assert!(new.is_file() && !old.exists());
        assert!(dir.join("gimbal-manager/assistant.json.old").is_file());
        // Changes go to the new file; the old one isn't read again.
        let mut changed = s.clone();
        changed.set_enabled(false);
        save_agents(&new, &changed).unwrap();
        std::fs::write(&old, r#"{"enabled":true}"#).unwrap();
        assert!(!load_agents(&new, &old).enabled);
        // Nothing at all: the vanilla default, and no file is written.
        let none = dir.join("nothing/agents.json");
        assert_eq!(
            load_agents(&none, &dir.join("missing.json")),
            AgentSettings::default()
        );
        assert!(!none.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
    use std::io::{BufRead, BufReader, Read, Write};

    /// One HTTP request on a local port: returns its headers and body, and
    /// answers with `reply`.
    fn serve_once(reply: String) -> (u16, std::thread::JoinHandle<(String, String)>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut headers = String::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                headers.push_str(&line);
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                reply.len(),
                reply
            )
            .unwrap();
            (headers, String::from_utf8(body).unwrap())
        });
        (port, handle)
    }

    #[test]
    fn a_request_carries_the_key_only_as_a_header_and_the_answer_comes_back() {
        if system_program_missing("curl") {
            eprintln!("skipped: no curl");
            return;
        }
        let list = r#"{"entries":[{"line":"sudo apt-get install -y nginx","action":"package","value":"nginx","why":"nixpkgs has it."}]}"#;
        let reply = serde_json::json!({"choices": [{"message": {"content": list}}]}).to_string();
        let (port, server) = serve_once(reply);
        let settings = Settings {
            provider: Provider::Compatible,
            model: "test-model".into(),
            endpoint: format!("http://127.0.0.1:{port}/v1"),
            thinking: Default::default(),
        };
        let scratch = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/assistant-request");
        let ctx = glib::MainContext::new();
        let answer = ctx
            .block_on(ask(&settings, Some("sk-test-key"), "the lines", &scratch))
            .unwrap();
        assert_eq!(answer.entries[0].value, "nginx");
        let (headers, body) = server.join().unwrap();
        assert!(headers.starts_with("POST /v1/chat/completions"));
        assert!(headers.contains("Authorization: Bearer sk-test-key"));
        assert!(!body.contains("sk-test-key"), "the key isn't in the body");
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["messages"][1]["content"], "the lines");
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(body["reasoning_effort"], "low");
        // The body file is gone afterwards.
        assert!(
            std::fs::read_dir(&scratch)
                .map(|d| d.count() == 0)
                .unwrap_or(true)
        );
    }

    fn system_program_missing(name: &str) -> bool {
        std::env::var_os("PATH")
            .map(|p| !std::env::split_paths(&p).any(|d| d.join(name).is_file()))
            .unwrap_or(true)
    }

    /// A stand-in agent program: records its arguments, standard input,
    /// folder and OpenCode config into `rec`, then prints `reply`.
    fn fake_agent(dir: &Path, reply: &str, exit: i32) -> (PathBuf, PathBuf) {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        let rec = dir.join("rec");
        std::fs::write(dir.join("reply"), reply).unwrap();
        let program = dir.join("agent");
        crate::write_script(
            &program,
            &format!(
                "#!/bin/sh\nrec='{rec}'\nmkdir -p \"$rec\"\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > \"$rec/args\"\ncat > \"$rec/stdin\"\npwd > \"$rec/cwd\"\nls -A > \"$rec/ls\"\n[ -n \"$OPENCODE_CONFIG\" ] && cp \"$OPENCODE_CONFIG\" \"$rec/config\" && echo \"$OPENCODE_CONFIG\" > \"$rec/config-path\"\necho 'not logged in' >&2\ncat '{reply}'\nexit {exit}\n",
                rec = rec.display(),
                reply = dir.join("reply").display(),
            ),
        )
        .unwrap();
        (program, rec)
    }

    fn agent_scratch(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch")
            .join(name)
    }

    #[test]
    fn claude_code_gets_the_message_on_stdin_in_an_empty_folder() {
        if system_program_missing("timeout") {
            eprintln!("skipped: no timeout");
            return;
        }
        let list = serde_json::json!({"entries": [{"line": "apt-get install -y jq",
            "action": "package", "value": "jq", "why": "nixpkgs has it."}]});
        let reply = serde_json::json!({"type": "result", "subtype": "success",
            "is_error": false, "result": "", "structured_output": list});
        let (program, rec) = fake_agent(&agent_scratch("fake-claude"), &reply.to_string(), 0);
        let scratch = agent_scratch("agent-claude");
        let settings = Settings {
            provider: Provider::ClaudeCode,
            ..Settings::default()
        };
        let answer = glib::MainContext::new()
            .block_on(ask_agent(&settings, &program, "the lines", &scratch))
            .unwrap();
        assert_eq!(answer.entries[0].value, "jq");
        let args = std::fs::read_to_string(rec.join("args")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(args[..4], ["-p", "--tools", "", "--restricted"]);
        assert_eq!(
            std::fs::read_to_string(rec.join("stdin")).unwrap(),
            "the lines"
        );
        assert!(
            std::fs::read_to_string(rec.join("cwd"))
                .unwrap()
                .trim()
                .ends_with("/work")
        );
        assert_eq!(
            std::fs::read_to_string(rec.join("ls")).unwrap(),
            "",
            "an empty folder"
        );
        assert!(
            !rec.join("config").exists(),
            "no OpenCode config for Claude Code"
        );
        assert!(
            std::fs::read_dir(&scratch)
                .map(|d| d.count() == 0)
                .unwrap_or(true),
            "its folder is gone afterwards"
        );
    }

    #[test]
    fn opencode_gets_its_no_tool_agent_in_a_private_file() {
        if system_program_missing("timeout") {
            eprintln!("skipped: no timeout");
            return;
        }
        let list = serde_json::json!({"entries": []}).to_string();
        let reply = [
            serde_json::json!({"type": "step_start", "part": {}}),
            serde_json::json!({"type": "text", "part": {"type": "text", "text": list}}),
        ]
        .map(|e| e.to_string())
        .join("\n");
        let (program, rec) = fake_agent(&agent_scratch("fake-opencode"), &reply, 0);
        let scratch = agent_scratch("agent-opencode");
        let settings = Settings {
            provider: Provider::Opencode,
            model: "strata/qwen36".into(),
            ..Settings::default()
        };
        let answer = glib::MainContext::new()
            .block_on(ask_agent(&settings, &program, "the lines", &scratch))
            .unwrap();
        assert!(answer.entries.is_empty());
        let config: Value =
            serde_json::from_str(&std::fs::read_to_string(rec.join("config")).unwrap()).unwrap();
        assert_eq!(
            config["agent"][assistant::OPENCODE_AGENT]["permission"]["*"],
            "deny"
        );
        let path = std::fs::read_to_string(rec.join("config-path")).unwrap();
        assert!(
            !Path::new(path.trim()).exists(),
            "the config file is gone afterwards"
        );
        let args = std::fs::read_to_string(rec.join("args")).unwrap();
        assert!(args.starts_with("run\n--standalone\n"));
        assert_eq!(
            std::fs::read_to_string(rec.join("stdin")).unwrap(),
            "the lines"
        );
    }

    #[test]
    fn an_agent_that_stops_says_why() {
        if system_program_missing("timeout") {
            eprintln!("skipped: no timeout");
            return;
        }
        let (program, _) = fake_agent(&agent_scratch("fake-failing"), "", 1);
        let settings = Settings {
            provider: Provider::ClaudeCode,
            ..Settings::default()
        };
        let err = glib::MainContext::new()
            .block_on(ask_agent(
                &settings,
                &program,
                "x",
                &agent_scratch("agent-failing"),
            ))
            .unwrap_err();
        assert_eq!(err, "Claude Code stopped without an answer: not logged in");
    }

    #[test]
    fn a_service_error_reads_plainly() {
        let reply = serde_json::json!({"error": {"message": "model not found"}}).to_string();
        let (port, server) = serve_once(reply);
        let settings = Settings {
            provider: Provider::Compatible,
            model: "nope".into(),
            endpoint: format!("http://127.0.0.1:{port}/v1"),
            thinking: Default::default(),
        };
        let scratch = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/assistant-error");
        let err = glib::MainContext::new()
            .block_on(ask(&settings, None, "x", &scratch))
            .unwrap_err();
        assert!(err.contains("model not found"), "{err}");
        let (headers, _) = server.join().unwrap();
        assert!(!headers.contains("Authorization"), "no key, no header");
    }
}
