// SPDX-License-Identifier: GPL-3.0-or-later
//! AI5's other apps: Connect, Update and Disconnect for OpenCode (a JSON
//! edit), Claude Code (`claude mcp add`), and Hermes (its own commands);
//! the dated backups beside each file (the newest 5 kept), and finding the
//! apps' real config folders from their own environment variables, then
//! their defaults. Tests use scratch folders and stand-in programs.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gm_core::other_apps as core;

/// Where the apps keep their settings and where their programs are looked
/// for. The real environment, or a test's scratch home.
#[derive(Debug, Clone)]
pub struct Env {
    pub home: PathBuf,
    pub config_home: PathBuf,
    pub claude_config_dir: Option<PathBuf>,
    pub hermes_home: Option<PathBuf>,
    pub opencode_config: Option<PathBuf>,
    pub program_dirs: Vec<PathBuf>,
}

fn abs_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
}

impl Env {
    pub fn from_env() -> Env {
        let home = abs_env("HOME").unwrap_or_else(glib::home_dir);
        let config_home = abs_env("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let claude_config_dir = abs_env("CLAUDE_CONFIG_DIR");
        let hermes_home = abs_env("HERMES_HOME");
        let opencode_config = std::env::var_os("OPENCODE_CONFIG")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty() && p.is_absolute());
        let mut program_dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        for p in [
            PathBuf::from("/run/current-system/sw/bin"),
            home.join(".local/bin"),
            home.join(".opencode/bin"),
            home.join(".claude/local"),
            home.join(".npm-global/bin"),
            home.join(".bun/bin"),
        ] {
            if !program_dirs.contains(&p) {
                program_dirs.push(p);
            }
        }
        if let Some(user) = std::env::var_os("USER") {
            let mut u = OsStr::new("/etc/profiles/per-user").to_os_string();
            u.push("/");
            u.push(&user);
            u.push("/bin");
            program_dirs.push(PathBuf::from(u));
        }
        Env {
            home,
            config_home,
            claude_config_dir,
            hermes_home,
            opencode_config,
            program_dirs,
        }
    }

    /// A scratch home for tests and the fake source: no process environment
    /// variables, and programs come from `<home>/bin` and the usual
    /// folders under `<home>`.
    pub fn scratch(home: &Path) -> Env {
        let config_home = home.join(".config");
        Env {
            home: home.to_path_buf(),
            config_home: config_home.clone(),
            claude_config_dir: Some(home.to_path_buf()),
            hermes_home: Some(home.join(".hermes")),
            opencode_config: None,
            program_dirs: vec![
                home.join("bin"),
                home.join(".local/bin"),
                home.join(".opencode/bin"),
                home.join(".claude/local"),
                home.join(".npm-global/bin"),
                home.join(".bun/bin"),
            ],
        }
    }

    pub fn opencode_path(&self) -> PathBuf {
        match &self.opencode_config {
            Some(p) => p.clone(),
            None => self.config_home.join("opencode/opencode.json"),
        }
    }

    pub fn claude_path(&self) -> PathBuf {
        match &self.claude_config_dir {
            Some(d) => d.join(".claude.json"),
            None => self.home.join(".claude.json"),
        }
    }

    pub fn hermes_path(&self) -> PathBuf {
        match &self.hermes_home {
            Some(h) => h.join("config.yaml"),
            None => self.home.join(".hermes/config.yaml"),
        }
    }

    pub fn connected_path(&self) -> PathBuf {
        self.config_home.join("gimbal-ai/connected.json")
    }

    pub fn find_program(&self, name: &str) -> Option<PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        self.program_dirs.iter().map(|d| d.join(name)).find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    }
}

fn home_shown(env: &Env, path: &Path) -> String {
    match path.strip_prefix(&env.home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

pub fn timeline_stamp() -> String {
    glib::DateTime::now_utc()
        .ok()
        .and_then(|d| d.format("%Y%m%d-%H%M%S").ok().map(|s| s.to_string()))
        .unwrap_or_else(|| {
            let s = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("{s}")
        })
}

/// `FILE.gimbal-YYYYMMDD-HHMMSS` beside `path`.
pub fn backup_path_at(path: &Path, stamp: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".gimbal-{stamp}"));
    PathBuf::from(name)
}

pub fn backup_path(path: &Path) -> PathBuf {
    backup_path_at(path, &timeline_stamp())
}

/// The newest `keep` backups of `path`, oldest first.
pub fn backups(path: &Path) -> Vec<PathBuf> {
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    let Some(base) = path.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let prefix = format!("{base}.gimbal-");
    let Ok(rd) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(&prefix) && n.len() > prefix.len())
        })
        .map(|e| e.path())
        .filter(|p| p.metadata().is_ok_and(|m| m.is_file()))
        .collect();
    out.sort();
    out
}

/// Removes all but the newest `keep` backups of `path`.
pub fn prune_backups(path: &Path, keep: usize) {
    let all = backups(path);
    if all.len() > keep {
        for old in &all[..all.len() - keep] {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// Copies `path` to a dated backup beside it, keeping the newest 5. Two
/// writes in the same second get distinct backups (the second waits for
/// the clock's next second).
pub fn make_backup(path: &Path) -> Result<Option<PathBuf>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let mut dst = backup_path(path);
    if dst.exists() {
        let now = std::time::SystemTime::now();
        let ms = now
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_millis())
            .unwrap_or(0);
        std::thread::sleep(Duration::from_millis(u64::from(1005 - (ms % 1000))));
        dst = backup_path(path);
        while dst.exists() {
            std::thread::sleep(Duration::from_millis(1000));
            dst = backup_path(path);
        }
    }
    std::fs::copy(path, &dst)
        .map_err(|e| format!("The backup of {} couldn't be made ({e}).", path.display()))?;
    prune_backups(path, 5);
    Ok(Some(dst))
}

pub fn make_backup_at(path: &Path, stamp: &str) -> Result<Option<PathBuf>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let dst = backup_path_at(path, stamp);
    std::fs::copy(path, &dst)
        .map_err(|e| format!("The backup of {} couldn't be made ({e}).", path.display()))?;
    prune_backups(path, 5);
    Ok(Some(dst))
}

fn restore(path: &Path, backup: Option<&Path>, existed: bool) {
    match backup {
        Some(b) => {
            let _ = std::fs::copy(b, path);
        }
        None if !existed => {
            let _ = std::fs::remove_file(path);
        }
        None => {}
    }
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)
            .map_err(|e| format!("{} couldn't be made ({e}).", d.display()))?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)
        .map_err(|e| format!("{} couldn't be written ({e}).", path.display()))?;
    if let Ok(m) = std::fs::metadata(path) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            &tmp,
            std::fs::Permissions::from_mode(m.permissions().mode()),
        );
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{} couldn't be written ({e}).", path.display())
    })
}

// ------------------------------------------------------------- previews

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub app: &'static str,
    pub title: &'static str,
    pub path: PathBuf,
    pub path_text: String,
    pub lines: String,
    pub fallback: bool,
    pub fallback_reason: Option<String>,
    pub conflicts: Vec<String>,
    pub note: String,
    pub extra_line: Option<String>,
    /// Hermes: the "Turn off Hermes's own web tools" box appears.
    pub web_off_option: bool,
}

fn backup_note(path: &Path, exists: bool) -> String {
    if exists {
        let name = backup_path(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("A copy of the file is kept as {name} first.")
    } else {
        "Gimbal will create the file.".into()
    }
}

fn opencode_conflicts(text: Option<&str>, connected: Option<&core::ConnectedApp>) -> Vec<String> {
    let Some(text) = text else { return Vec::new() };
    let (has_local, has_gimbal) = core::opencode_existing(text);
    let old = connected.and_then(|c| c.block.as_ref());
    let owns_local = old.is_some_and(|b| b.pointer("/provider/local").is_some());
    let owns_gimbal = old.is_some_and(|b| b.pointer("/mcp/servers/gimbal").is_some());
    let mut out = Vec::new();
    if has_local && !owns_local {
        out.push("local".into());
    }
    if has_gimbal && !owns_gimbal {
        out.push("gimbal".into());
    }
    out
}

pub fn opencode_preview(
    env: &Env,
    base_url: &str,
    tools_url: &str,
    models: &[core::ConnectModel],
    connected: Option<&core::ConnectedApp>,
) -> Preview {
    let path = env.opencode_path();
    let text = std::fs::read_to_string(&path).ok();
    let fallback_reason = core::opencode_fallback_reason(text.as_deref());
    let fallback = fallback_reason.is_some();
    let lines = core::opencode_added_text(base_url, tools_url, models);
    let conflicts = opencode_conflicts(text.as_deref(), connected);
    let extra_line = text.as_deref().and_then(core::opencode_maya_warning);
    let note = if fallback {
        "Nothing will be written.".to_string()
    } else {
        backup_note(&path, text.is_some())
    };
    Preview {
        app: core::OPENCODE,
        title: "OpenCode",
        path_text: home_shown(env, &path),
        note,
        fallback,
        fallback_reason,
        conflicts,
        lines,
        extra_line,
        path,
        web_off_option: false,
    }
}

fn claude_conflicts(path: &Path, connected: Option<&core::ConnectedApp>) -> Vec<String> {
    let exists = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .is_some_and(|v| v.pointer("/mcpServers/gimbal").is_some());
    let owns = connected.is_some_and(|c| {
        c.commands
            .iter()
            .any(|cmd| cmd.iter().any(|a| a == core::GIMBAL_NAME))
            || c.block
                .as_ref()
                .is_some_and(|b| b.pointer("/mcp/gimbal").is_some())
    });
    if exists && !owns {
        vec!["gimbal".into()]
    } else {
        Vec::new()
    }
}

pub fn claude_preview(
    env: &Env,
    tools_url: &str,
    connected: Option<&core::ConnectedApp>,
) -> Preview {
    let path = env.claude_path();
    let exists = path.exists();
    let lines = core::command_line("claude", &core::claude_add_args(tools_url));
    let conflicts = claude_conflicts(&path, connected);
    Preview {
        app: core::CLAUDE_CODE,
        title: "Claude Code",
        path_text: home_shown(env, &path),
        note: backup_note(&path, exists),
        lines,
        fallback: false,
        fallback_reason: None,
        conflicts,
        extra_line: Some(
            "Claude Code talks to Anthropic's API, so it can't use Local AI's models.".into(),
        ),
        path,
        web_off_option: false,
    }
}

fn yaml_has_child(text: &str, parent: &str, child: &str) -> bool {
    let mut in_parent = false;
    for line in text.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim_start().starts_with('#') || trimmed.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 {
            in_parent =
                trimmed == format!("{parent}:") || trimmed.starts_with(&format!("{parent}: "));
            continue;
        }
        if in_parent && indent > 0 {
            let key = trimmed.trim_start();
            if key == format!("{child}:")
                || key.starts_with(&format!("{child}: "))
                || key.starts_with(&format!("\"{child}\":"))
                || key.starts_with(&format!("'{child}':"))
            {
                return true;
            }
        }
    }
    false
}

fn hermes_conflicts(text: Option<&str>, connected: Option<&core::ConnectedApp>) -> Vec<String> {
    let Some(text) = text else { return Vec::new() };
    let old = connected.and_then(|c| c.block.as_ref());
    let owns_local = old.is_some_and(|b| b.pointer("/provider/local").is_some());
    let owns_gimbal = old.is_some_and(|b| b.pointer("/mcp/servers/gimbal").is_some());
    let mut out = Vec::new();
    if yaml_has_child(text, "providers", "local") && !owns_local {
        out.push("local".into());
    }
    if yaml_has_child(text, "mcp_servers", "gimbal") && !owns_gimbal {
        out.push("gimbal".into());
    }
    out
}

pub fn hermes_preview(
    env: &Env,
    base_url: &str,
    tools_url: &str,
    web_off: bool,
    connected: Option<&core::ConnectedApp>,
) -> Preview {
    let path = env.hermes_path();
    let text = std::fs::read_to_string(&path).ok();
    let mut lines = Vec::new();
    for cmd in core::hermes_base_commands(base_url, web_off) {
        lines.push(core::command_line("hermes", &cmd));
    }
    lines.push(core::command_line(
        "hermes",
        &core::hermes_mcp_add_args(tools_url),
    ));
    Preview {
        app: core::HERMES,
        title: "Hermes",
        path_text: home_shown(env, &path),
        note: backup_note(&path, text.is_some()),
        lines: lines.join("\n"),
        fallback: false,
        fallback_reason: None,
        conflicts: hermes_conflicts(text.as_deref(), connected),
        extra_line: None,
        path,
        web_off_option: true,
    }
}

pub fn preview(
    env: &Env,
    app: &str,
    base_url: &str,
    tools_url: &str,
    models: &[core::ConnectModel],
    web_off: bool,
) -> Option<Preview> {
    let connected = core::Connected::load(&env.connected_path());
    let rec = connected.apps.get(app);
    match app {
        core::OPENCODE => Some(opencode_preview(env, base_url, tools_url, models, rec)),
        core::CLAUDE_CODE => Some(claude_preview(env, tools_url, rec)),
        core::HERMES => Some(hermes_preview(env, base_url, tools_url, web_off, rec)),
        _ => None,
    }
}

// ------------------------------------------------------------- commands

struct CmdOut {
    ok: bool,
    out: String,
    err: String,
}

fn run_command(
    program: &Path,
    args: &[String],
    envs: &[(&str, &Path)],
    stdin_text: Option<&str>,
) -> Result<CmdOut, String> {
    use std::io::{Read, Write};
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(if stdin_text.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{} couldn't start ({e}).", program.display()))?;
    if let Some(text) = stdin_text
        && let Some(mut s) = child.stdin.take()
    {
        let _ = s.write_all(text.as_bytes());
    }
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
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
            Ok(None) if start.elapsed() > Duration::from_secs(60) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break None,
        }
    };
    let out = o.join().unwrap_or_default();
    let mut err = e.join().unwrap_or_default();
    if status.is_none() {
        err.push_str("\nit took too long, so it was stopped");
    }
    Ok(CmdOut {
        ok: status.is_some_and(|s| s.success()),
        out,
        err,
    })
}

fn reason(o: &CmdOut) -> String {
    let all = format!("{}\n{}", o.out, o.err);
    all.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("it stopped without saying why")
        .to_string()
}

fn run_app(
    env: &Env,
    program_name: &str,
    args: &[String],
    stdin_text: Option<&str>,
    display: &str,
) -> Result<CmdOut, String> {
    let program = env
        .find_program(program_name)
        .ok_or_else(|| format!("{display} isn't installed, or Gimbal can't find it."))?;
    let mut envs: Vec<(&str, &Path)> = Vec::new();
    let claude_dir;
    let hermes_dir;
    match program_name {
        "claude" => {
            if let Some(d) = &env.claude_config_dir {
                claude_dir = d.clone();
                envs.push(("CLAUDE_CONFIG_DIR", &claude_dir));
            }
        }
        "hermes" => {
            hermes_dir = env
                .hermes_home
                .clone()
                .unwrap_or_else(|| env.home.join(".hermes"));
            envs.push(("HERMES_HOME", &hermes_dir));
        }
        _ => {}
    }
    run_command(&program, args, &envs, stdin_text)
}

fn command_failed(display: &str, o: &CmdOut) -> String {
    format!("{display} refused: {}", reason(o))
}

/// One step to undo with Hermes's own commands after a failed Connect or
/// Disconnect.
enum HermesUndo {
    RemoveGimbal,
    UnsetProvider,
    RestoreDisabled(Vec<String>),
    AddGimbal(String),
    SetProvider { base_url: String, name: String },
}

fn hermes_undo_commands(step: &HermesUndo) -> Vec<(Vec<String>, Option<&'static str>)> {
    match step {
        HermesUndo::RemoveGimbal => vec![(core::hermes_mcp_remove_args(), Some("y\n"))],
        HermesUndo::UnsetProvider => vec![(core::hermes_provider_unset_args(), None)],
        HermesUndo::RestoreDisabled(list) => {
            let value = serde_json::to_string(list).unwrap_or_else(|_| "[]".into());
            vec![(
                vec![
                    "config".into(),
                    "set".into(),
                    "agent.disabled_toolsets".into(),
                    value,
                ],
                None,
            )]
        }
        HermesUndo::AddGimbal(url) => {
            vec![(core::hermes_mcp_add_args(url), Some("n\ny\ny\ny\n"))]
        }
        HermesUndo::SetProvider { base_url, name } => vec![
            (
                vec![
                    "config".into(),
                    "set".into(),
                    "providers.local.base_url".into(),
                    base_url.clone(),
                ],
                None,
            ),
            (
                vec![
                    "config".into(),
                    "set".into(),
                    "providers.local.name".into(),
                    name.clone(),
                ],
                None,
            ),
        ],
    }
}

/// Runs a failed action's undo steps in the order given. True when every
/// step Hermes accepted.
fn hermes_undo(env: &Env, undo: &[HermesUndo]) -> bool {
    let mut all_ok = true;
    for step in undo {
        for (args, stdin) in hermes_undo_commands(step) {
            match run_app(env, "hermes", &args, stdin, "Hermes") {
                Ok(out) if out.ok => {}
                _ => all_ok = false,
            }
        }
    }
    all_ok
}

fn hermes_half_changed(error: String, backup: Option<&Path>) -> String {
    match backup {
        Some(b) => format!(
            "{error} Hermes's settings may be half changed; a copy is at {}.",
            b.display()
        ),
        None => format!("{error} Hermes's settings may be half changed."),
    }
}

fn record_app(
    env: &Env,
    app: &str,
    backup: Option<&Path>,
    block: Option<serde_json::Value>,
    commands: Vec<Vec<String>>,
    web_off: Option<bool>,
) -> Result<core::ConnectedApp, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let rec = core::ConnectedApp {
        at: now,
        backup: backup.map(|p| p.display().to_string()),
        block,
        commands,
        web_off,
    };
    let path = env.connected_path();
    let r = rec.clone();
    core::Connected::update(&path, |c| {
        c.apps.insert(app.to_string(), r);
    })
    .map_err(|e| format!("The connected list couldn't be saved ({e})."))?;
    Ok(rec)
}

fn remove_record(env: &Env, app: &str) -> Result<(), String> {
    core::Connected::update(&env.connected_path(), |c| {
        c.apps.remove(app);
    })
    .map(|_| ())
    .map_err(|e| format!("The connected list couldn't be saved ({e})."))
}

// ------------------------------------------------------------- Connect

pub fn connect(
    env: &Env,
    app: &str,
    base_url: &str,
    tools_url: &str,
    models: &[core::ConnectModel],
    web_off: bool,
    replace_untracked: bool,
) -> Result<core::ConnectedApp, String> {
    let connected = core::Connected::load(&env.connected_path());
    let rec = connected.apps.get(app);
    match app {
        core::OPENCODE => {
            let path = env.opencode_path();
            let existed = path.exists();
            let text = std::fs::read_to_string(&path).ok();
            let conflicts = opencode_conflicts(text.as_deref(), rec);
            if !conflicts.is_empty() && !replace_untracked {
                return Err(format!(
                    "OpenCode already has {}. Ask before replacing it.",
                    conflicts.join(" and ")
                ));
            }
            let new_text = core::opencode_apply(text.as_deref(), base_url, tools_url, models)?;
            let backup = make_backup(&path)?;
            if let Err(e) = write_atomic(&path, &new_text) {
                restore(&path, backup.as_deref(), existed);
                return Err(e);
            }
            let block = core::opencode_added(base_url, tools_url, models);
            record_app(env, app, backup.as_deref(), Some(block), Vec::new(), None)
        }
        core::CLAUDE_CODE => {
            let path = env.claude_path();
            let conflicts = claude_conflicts(&path, rec);
            if !conflicts.is_empty() && !replace_untracked {
                return Err(
                    "Claude Code already has a gimbal server. Ask before replacing it.".into(),
                );
            }
            let args = core::claude_add_args(tools_url);
            let backup = make_backup(&path)?;
            let out = run_app(env, "claude", &args, None, "Claude Code")?;
            if !out.ok {
                return Err(command_failed("Claude Code", &out));
            }
            let block = serde_json::json!({"mcp":{"gimbal":{"type":"http","url":tools_url}}});
            let mut cmd = vec!["claude".to_string()];
            cmd.extend(args);
            record_app(env, app, backup.as_deref(), Some(block), vec![cmd], None)
        }
        core::HERMES => {
            let path = env.hermes_path();
            let text = std::fs::read_to_string(&path).ok();
            let conflicts = hermes_conflicts(text.as_deref(), rec);
            if !conflicts.is_empty() && !replace_untracked {
                return Err(format!(
                    "Hermes already has {}. Ask before replacing it.",
                    conflicts.join(" and ")
                ));
            }
            // Current disabled toolsets, when we may turn Hermes's own web
            // tools off.
            let mut disabled: Vec<String> = Vec::new();
            let mut commands: Vec<Vec<String>> = Vec::new();
            if web_off {
                let args = vec![
                    "config".to_string(),
                    "get".to_string(),
                    "agent.disabled_toolsets".to_string(),
                ];
                if let Ok(o) = run_app(env, "hermes", &args, None, "Hermes")
                    && o.ok
                {
                    let text = o.out.trim();
                    if text.starts_with('[') {
                        if let Ok(list) = serde_json::from_str::<Vec<String>>(text) {
                            disabled = list;
                        }
                    } else {
                        for line in o.out.lines() {
                            let t = line.trim();
                            if let Some(item) = t.strip_prefix("- ") {
                                disabled.push(item.trim().trim_matches('"').to_string());
                            }
                        }
                    }
                }
            }
            let previous_disabled = disabled.clone();
            if !disabled.iter().any(|x| x == "web") {
                disabled.push("web".into());
            }
            let list = serde_json::to_string(&disabled).unwrap_or_else(|_| "[\"web\"]".into());
            let mut base_cmds = core::hermes_base_commands(base_url, false);
            if web_off {
                base_cmds.push(vec![
                    "config".into(),
                    "set".into(),
                    "agent.disabled_toolsets".into(),
                    list,
                ]);
            }
            let backup = make_backup(&path)?;
            let mut run =
                |args: &[String], stdin: Option<&str>, display: &str| -> Result<(), String> {
                    let out = run_app(env, "hermes", args, stdin, "Hermes")?;
                    if !out.ok {
                        return Err(command_failed(display, &out));
                    }
                    let mut cmd = vec!["hermes".to_string()];
                    cmd.extend(args.iter().cloned());
                    commands.push(cmd);
                    Ok(())
                };
            let mut undo: Vec<HermesUndo> = Vec::new();
            let result = (|| -> Result<(), String> {
                // Replace an old gimbal MCP entry cleanly if one is there.
                let has_gimbal = text
                    .as_deref()
                    .is_some_and(|t| yaml_has_child(t, "mcp_servers", "gimbal"));
                if has_gimbal {
                    let _ = run_app(
                        env,
                        "hermes",
                        &core::hermes_mcp_remove_args(),
                        Some("y\n"),
                        "Hermes",
                    );
                }
                for (i, cmd) in base_cmds.iter().enumerate() {
                    run(cmd, None, "Hermes")?;
                    if web_off && i == base_cmds.len() - 1 {
                        undo.push(HermesUndo::RestoreDisabled(previous_disabled.clone()));
                    } else if !undo.iter().any(|u| matches!(u, HermesUndo::UnsetProvider)) {
                        undo.push(HermesUndo::UnsetProvider);
                    }
                }
                let add = core::hermes_mcp_add_args(tools_url);
                run(&add, Some("n\ny\ny\ny\n"), "Hermes")?;
                undo.insert(0, HermesUndo::RemoveGimbal);
                Ok(())
            })();
            if let Err(e) = result {
                if hermes_undo(env, &undo) {
                    return Err(e);
                }
                return Err(hermes_half_changed(e, backup.as_deref()));
            }
            let mut block = serde_json::json!({
                "provider": {"local": {"base_url": base_url, "name": core::LOCAL_DISPLAY}},
                "mcp": {"gimbal": {"url": tools_url}},
            });
            if web_off {
                block["web_off"] = serde_json::json!(true);
            }
            record_app(
                env,
                app,
                backup.as_deref(),
                Some(block),
                commands,
                web_off.then_some(true),
            )
        }
        _ => Err("That app has no Connect.".into()),
    }
}

// ------------------------------------------------------------- Update

/// OpenCode's list changed: rewrite only Gimbal's entries (and only when
/// the person said yes to replacing a hand-edited entry).
pub fn update_opencode(
    env: &Env,
    base_url: &str,
    tools_url: &str,
    models: &[core::ConnectModel],
    replace_hand_edited: bool,
) -> Result<core::ConnectedApp, String> {
    let connected = core::Connected::load(&env.connected_path());
    let rec = connected
        .apps
        .get(core::OPENCODE)
        .cloned()
        .ok_or("OpenCode isn't connected.")?;
    let path = env.opencode_path();
    let existed = path.exists();
    let text = std::fs::read_to_string(&path).ok();
    if let Some(text) = &text
        && let Some(block) = &rec.block
        && core::opencode_hand_edited(text, block)
        && !replace_hand_edited
    {
        return Err(
            "Gimbal's entry in OpenCode's file was changed by hand. Ask before replacing it."
                .into(),
        );
    }
    let new_text = core::opencode_apply(text.as_deref(), base_url, tools_url, models)?;
    let backup = make_backup(&path)?;
    if let Err(e) = write_atomic(&path, &new_text) {
        restore(&path, backup.as_deref(), existed);
        return Err(e);
    }
    let block = core::opencode_added(base_url, tools_url, models);
    record_app(
        env,
        core::OPENCODE,
        backup.as_deref(),
        Some(block),
        Vec::new(),
        None,
    )
}

// ------------------------------------------------------------- Disconnect

pub fn disconnect(env: &Env, app: &str) -> Result<Option<PathBuf>, String> {
    let connected = core::Connected::load(&env.connected_path());
    let rec = connected.apps.get(app).cloned();
    let done = match app {
        core::OPENCODE => {
            let path = env.opencode_path();
            let existed = path.exists();
            let Some(text) = std::fs::read_to_string(&path).ok() else {
                remove_record(env, app)?;
                return Ok(None);
            };
            if let Some(reason) = core::opencode_fallback_reason(Some(&text)) {
                return Err(reason);
            }
            let new_text = core::opencode_remove(&text)?;
            let backup = make_backup(&path)?;
            if new_text != text
                && let Err(e) = write_atomic(&path, &new_text)
            {
                restore(&path, backup.as_deref(), existed);
                return Err(e);
            }
            remove_record(env, app)?;
            backup
        }
        core::CLAUDE_CODE => {
            let path = env.claude_path();
            let backup = make_backup(&path)?;
            let out = run_app(
                env,
                "claude",
                &core::claude_remove_args(),
                None,
                "Claude Code",
            )?;
            if !out.ok {
                return Err(command_failed("Claude Code", &out));
            }
            remove_record(env, app)?;
            backup
        }
        core::HERMES => {
            let path = env.hermes_path();
            let backup = make_backup(&path)?;
            let web_off = rec.as_ref().and_then(|r| r.web_off).unwrap_or_else(|| {
                rec.as_ref()
                    .and_then(|r| r.block.as_ref())
                    .and_then(|b| b.pointer("/web_off"))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
            });
            let block = rec.as_ref().and_then(|r| r.block.as_ref());
            let old_url = block
                .and_then(|b| b.pointer("/mcp/gimbal/url"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            let old_provider = block
                .and_then(|b| b.pointer("/provider/local/base_url"))
                .and_then(serde_json::Value::as_str)
                .map(|base_url| {
                    let name = block
                        .and_then(|b| b.pointer("/provider/local/name"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(core::LOCAL_DISPLAY)
                        .to_string();
                    (base_url.to_string(), name)
                });
            let mut undo: Vec<HermesUndo> = Vec::new();
            let mut undo_missing = false;
            let result = (|| -> Result<(), String> {
                let out = run_app(
                    env,
                    "hermes",
                    &core::hermes_mcp_remove_args(),
                    Some("y\n"),
                    "Hermes",
                )?;
                if !out.ok {
                    return Err(command_failed("Hermes", &out));
                }
                match &old_url {
                    Some(url) => undo.push(HermesUndo::AddGimbal(url.clone())),
                    None => undo_missing = true,
                }
                let out = run_app(
                    env,
                    "hermes",
                    &core::hermes_provider_unset_args(),
                    None,
                    "Hermes",
                )?;
                if !out.ok {
                    return Err(command_failed("Hermes", &out));
                }
                match &old_provider {
                    Some((base_url, name)) => undo.push(HermesUndo::SetProvider {
                        base_url: base_url.clone(),
                        name: name.clone(),
                    }),
                    None => undo_missing = true,
                }
                if web_off {
                    let mut remaining: Vec<String> = Vec::new();
                    let mut before: Vec<String> = Vec::new();
                    let args = vec![
                        "config".to_string(),
                        "get".to_string(),
                        "agent.disabled_toolsets".to_string(),
                    ];
                    if let Ok(o) = run_app(env, "hermes", &args, None, "Hermes")
                        && o.ok
                    {
                        let text = o.out.trim();
                        if text.starts_with('[') {
                            if let Ok(list) = serde_json::from_str::<Vec<String>>(text) {
                                before = list.clone();
                                remaining = list.into_iter().filter(|x| x != "web").collect();
                            }
                        } else {
                            for line in o.out.lines() {
                                if let Some(item) = line.trim().strip_prefix("- ") {
                                    let item = item.trim().trim_matches('"');
                                    before.push(item.to_string());
                                    if item != "web" {
                                        remaining.push(item.to_string());
                                    }
                                }
                            }
                        }
                    }
                    let out = run_app(
                        env,
                        "hermes",
                        &core::hermes_web_restore_args(&remaining),
                        None,
                        "Hermes",
                    )?;
                    if !out.ok {
                        return Err(command_failed("Hermes", &out));
                    }
                    undo.push(HermesUndo::RestoreDisabled(before));
                }
                Ok(())
            })();
            if let Err(e) = result {
                undo.reverse();
                if !undo_missing && hermes_undo(env, &undo) {
                    return Err(e);
                }
                return Err(hermes_half_changed(e, backup.as_deref()));
            }
            remove_record(env, app)?;
            backup
        }
        _ => return Err("That app has no Disconnect.".into()),
    };
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(name: &str) -> (PathBuf, Env) {
        let root =
            std::env::temp_dir().join(format!("gimbal-connect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let env = Env::scratch(&root);
        (root, env)
    }

    fn models() -> Vec<core::ConnectModel> {
        vec![core::ConnectModel {
            name: "qwen4-35b-a3b-q4".into(),
            title: "Qwen4-35B-A3B".into(),
            context: 262_144,
            attachment: true,
        }]
    }

    fn stand_in(env: &Env, name: &str, body: &str) {
        let dir = env.home.join("bin");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn opencode_connect_update_disconnect_and_backups() {
        let (root, env) = scratch("opencode");
        let path = env.opencode_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = "{\n  \"provider\": {\n    \"maya\": {\n      \"options\": {\n        \"baseURL\": \"http://127.0.0.1:8080/v1\"\n      }\n    }\n  }\n}\n";
        std::fs::write(&path, original).unwrap();
        let base = "http://127.0.0.1:13300/v1";
        let tools = "http://127.0.0.1:13300/mcp/opencode";
        let rec = connect(&env, core::OPENCODE, base, tools, &models(), false, false).unwrap();
        assert!(rec.backup.is_some());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"local\": {"));
        assert!(text.contains("http://127.0.0.1:8080/v1"));
        assert!(env.connected_path().exists());
        assert_eq!(backups(&path).len(), 1);
        // Out of date -> update rewrites only Gimbal's entries.
        let more = vec![
            models()[0].clone(),
            core::ConnectModel {
                name: "gemma-q4".into(),
                title: "Gemma".into(),
                context: 8192,
                attachment: false,
            },
        ];
        update_opencode(&env, base, tools, &more, false).unwrap();
        let text2 = std::fs::read_to_string(&path).unwrap();
        assert!(text2.contains("gemma-q4"));
        assert!(text2.contains("http://127.0.0.1:8080/v1"));
        assert_eq!(backups(&path).len(), 2);
        // Hand edit needs a yes.
        let edited = text2.replace("Local AI (Gimbal)", "Mine");
        std::fs::write(&path, edited).unwrap();
        assert!(update_opencode(&env, base, tools, &models(), false).is_err());
        update_opencode(&env, base, tools, &models(), true).unwrap();
        // Disconnect removes only Gimbal's entries.
        disconnect(&env, core::OPENCODE).unwrap();
        let back = std::fs::read_to_string(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&back).unwrap();
        assert!(v.pointer("/provider/local").is_none());
        assert!(v.pointer("/mcp/servers/gimbal").is_none());
        assert_eq!(
            v.pointer("/provider/maya/options/baseURL")
                .and_then(|x| x.as_str()),
            Some("http://127.0.0.1:8080/v1")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn untracked_names_ask_first() {
        let (root, env) = scratch("conflict");
        let path = env.opencode_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            "{\n  \"provider\": {\n    \"local\": {\n      \"name\": \"Mine\"\n    }\n  }\n}\n",
        )
        .unwrap();
        let base = "http://127.0.0.1:13300/v1";
        let tools = "http://127.0.0.1:13300/mcp/opencode";
        let p = preview(&env, core::OPENCODE, base, tools, &models(), false).unwrap();
        assert_eq!(p.conflicts, ["local"]);
        assert!(connect(&env, core::OPENCODE, base, tools, &models(), false, false).is_err());
        connect(&env, core::OPENCODE, base, tools, &models(), false, true).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("Local AI (Gimbal)"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn backups_keep_the_newest_five() {
        let (root, env) = scratch("backups");
        let path = env.home.join("file.json");
        std::fs::write(&path, "x").unwrap();
        for i in 0..8 {
            make_backup_at(&path, &format!("2026010{i}-000000")).unwrap();
        }
        let list = backups(&path);
        assert_eq!(list.len(), 5);
        assert!(list[0].to_string_lossy().contains("20260103"));
        assert!(list[4].to_string_lossy().contains("20260107"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn claude_connect_uses_its_command_and_a_stand_in() {
        let (root, env) = scratch("claude");
        let path = env.claude_path();
        std::fs::write(&path, "{\n  \"mcpServers\": {}\n}\n").unwrap();
        let log = root.join("claude-calls");
        stand_in(
            &env,
            "claude",
            &format!(
                "echo \"$@\" >> {}\ncase \"$*\" in\n  *\"mcp add\"*) printf '%s' '{{\"mcpServers\":{{\"gimbal\":{{}}}}}}' > \"$CLAUDE_CONFIG_DIR/.claude.json\" ;;\n  *\"mcp remove\"*) printf '%s' '{{\"mcpServers\":{{}}}}' > \"$CLAUDE_CONFIG_DIR/.claude.json\" ;;\nesac\nexit 0",
                log.display()
            ),
        );
        let tools = "http://127.0.0.1:13300/mcp/claude-code";
        let rec = connect(
            &env,
            core::CLAUDE_CODE,
            "http://127.0.0.1:13300/v1",
            tools,
            &models(),
            false,
            false,
        )
        .unwrap();
        assert!(rec.backup.is_some());
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.contains("mcp add --scope user --transport http gimbal http://127.0.0.1:13300/mcp/claude-code"), "{calls}");
        assert!(backups(&path).len() == 1);
        disconnect(&env, core::CLAUDE_CODE).unwrap();
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.contains("mcp remove --scope user gimbal"), "{calls}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hermes_connect_and_disconnect_with_a_stand_in_and_refusal_restores() {
        let (root, env) = scratch("hermes");
        let path = env.hermes_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = "providers:\n  other:\n    base_url: x\n# keep me\n";
        std::fs::write(&path, original).unwrap();
        let log = root.join("hermes-calls");
        let body = format!(
            r#"echo "$@" >> {log}
case "$1 $2" in
  "config set")
    printf '%s: %s\n' "$3" "$4" >> "$HERMES_HOME/config.yaml"
    ;;
  "config unset")
    echo removed >> "$HERMES_HOME/config.yaml"
    ;;
  "mcp add")
    echo "mcp_servers:" >> "$HERMES_HOME/config.yaml"
    echo "  gimbal:" >> "$HERMES_HOME/config.yaml"
    ;;
  "mcp remove")
    echo removed >> "$HERMES_HOME/config.yaml"
    ;;
esac
exit 0"#,
            log = log.display()
        );
        stand_in(&env, "hermes", &body);
        let base = "http://127.0.0.1:13300/v1";
        let tools = "http://127.0.0.1:13300/mcp/hermes";
        let rec = connect(&env, core::HERMES, base, tools, &models(), false, false).unwrap();
        assert!(rec.backup.is_some());
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.contains("config set providers.local.base_url http://127.0.0.1:13300/v1"));
        assert!(calls.contains("config set providers.local.name Local AI (Gimbal)"));
        assert!(calls.contains("mcp add gimbal --url http://127.0.0.1:13300/mcp/hermes"));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("# keep me")
        );
        disconnect(&env, core::HERMES).unwrap();
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.contains("mcp remove gimbal"));
        assert!(calls.contains("config unset providers.local"));
        // A refusing stand-in leaves the file exactly as it was, and the
        // backup is kept.
        std::fs::write(&path, original).unwrap();
        let before = backups(&path).len();
        stand_in(&env, "hermes", "echo nope >&2\nexit 1");
        assert!(connect(&env, core::HERMES, base, tools, &models(), false, true).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert_eq!(backups(&path).len(), before + 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn claude_refusal_keeps_another_writers_change_and_the_backup() {
        let (root, env) = scratch("claude-refuse");
        let path = env.claude_path();
        std::fs::write(&path, "{\n  \"mcpServers\": {}\n}\n").unwrap();
        stand_in(
            &env,
            "claude",
            "printf '%s' 'other-writer' >> \"$CLAUDE_CONFIG_DIR/.claude.json\"\necho nope >&2\nexit 1",
        );
        let tools = "http://127.0.0.1:13300/mcp/claude-code";
        let err = connect(
            &env,
            core::CLAUDE_CODE,
            "http://127.0.0.1:13300/v1",
            tools,
            &models(),
            false,
            false,
        )
        .unwrap_err();
        assert!(err.contains("Claude Code refused: nope"), "{err}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("other-writer"),
            "the other writer's change stays: {text}"
        );
        assert_eq!(backups(&path).len(), 1, "the backup is kept");
        assert!(
            std::fs::read_to_string(&backups(&path)[0])
                .unwrap()
                .contains("{\n  \"mcpServers\": {}\n}\n")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hermes_refusal_undoes_only_the_succeeded_steps_and_keeps_the_backup() {
        let (root, env) = scratch("hermes-undo");
        let path = env.hermes_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = "providers:\n  other:\n    base_url: x\n# keep me\n";
        std::fs::write(&path, original).unwrap();
        let log = root.join("hermes-calls");
        let body = format!(
            r#"echo "$@" >> {log}
case "$1 $2" in
  "config set")
    printf '%s: %s\n' "$3" "$4" >> "$HERMES_HOME/config.yaml"
    exit 0
    ;;
  "config unset")
    if grep -q '^providers\.local' "$HERMES_HOME/config.yaml"; then
      grep -v '^providers\.local' "$HERMES_HOME/config.yaml" > "$HERMES_HOME/config.tmp"
      mv "$HERMES_HOME/config.tmp" "$HERMES_HOME/config.yaml"
    fi
    exit 0
    ;;
  "mcp add")
    echo "no mcp add" >&2
    exit 1
    ;;
esac
exit 0"#,
            log = log.display()
        );
        stand_in(&env, "hermes", &body);
        let base = "http://127.0.0.1:13300/v1";
        let tools = "http://127.0.0.1:13300/mcp/hermes";
        let err = connect(&env, core::HERMES, base, tools, &models(), false, true).unwrap_err();
        assert!(err.contains("no mcp add"), "{err}");
        let calls: Vec<String> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(
            calls.last().map(String::as_str),
            Some("config unset providers.local"),
            "{calls:?}"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("providers.local"), "{text}");
        assert!(text.contains("# keep me"), "{text}");
        assert_eq!(backups(&path).len(), 1, "the backup is kept");
        assert_eq!(
            std::fs::read_to_string(&backups(&path)[0]).unwrap(),
            original
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hermes_refusal_with_a_failed_undo_says_the_settings_may_be_half_changed() {
        let (root, env) = scratch("hermes-undo-fail");
        let path = env.hermes_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "providers:\n  other:\n    base_url: x\n").unwrap();
        let body = r#"case "$1 $2" in
  "config set")
    printf '%s: %s\n' "$3" "$4" >> "$HERMES_HOME/config.yaml"
    exit 0
    ;;
  "config unset")
    echo "unset refused" >&2
    exit 1
    ;;
  "mcp add")
    echo "no mcp add" >&2
    exit 1
    ;;
esac
exit 0"#;
        stand_in(&env, "hermes", body);
        let base = "http://127.0.0.1:13300/v1";
        let tools = "http://127.0.0.1:13300/mcp/hermes";
        let err = connect(&env, core::HERMES, base, tools, &models(), false, true).unwrap_err();
        assert!(
            err.contains("Hermes's settings may be half changed"),
            "{err}"
        );
        let backup = backups(&path);
        assert_eq!(backup.len(), 1);
        assert!(
            err.contains(&backup[0].display().to_string()),
            "says where the copy is: {err}"
        );
        assert_eq!(backups(&path).len(), 1, "the backup is kept");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hermes_web_checkbox_undo_puts_the_toolsets_back() {
        let (root, env) = scratch("hermes-web-undo");
        let path = env.hermes_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = "providers:\n  other:\n    base_url: x\n";
        std::fs::write(&path, original).unwrap();
        let log = root.join("hermes-calls");
        let body = format!(
            r#"echo "$@" >> {log}
case "$1 $2" in
  "config get")
    printf '%s' '["browser","web"]'
    exit 0
    ;;
  "config set")
    printf '%s: %s\n' "$3" "$4" >> "$HERMES_HOME/config.yaml"
    exit 0
    ;;
  "config unset")
    exit 0
    ;;
  "mcp add")
    echo "no mcp add" >&2
    exit 1
    ;;
esac
exit 0"#,
            log = log.display()
        );
        stand_in(&env, "hermes", &body);
        let base = "http://127.0.0.1:13300/v1";
        let tools = "http://127.0.0.1:13300/mcp/hermes";
        assert!(connect(&env, core::HERMES, base, tools, &models(), true, true).is_err());
        let calls: Vec<String> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(
            calls.last().map(String::as_str),
            Some("config set agent.disabled_toolsets [\"browser\",\"web\"]"),
            "{calls:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
