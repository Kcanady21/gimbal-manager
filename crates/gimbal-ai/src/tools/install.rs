// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8b's pinned installs (decisions 2, 3): npm with `--save-exact`, PyPI in
//! a uv venv with Nix's Python, Docker pulled once and recorded by digest.
//! npm and uv's install scripts run in the same sandbox as the tool, with
//! their caches inside the tool's own folder. Output lines stream to the
//! caller; the last 50 are kept for a failure, and a failed install deletes
//! the folder.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(feature = "director")]
use std::time::Duration;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::plan::{PlanSetting, ToolPlan};
use super::registry::Resolved;
use super::sandbox::{self, SandboxCommand, SandboxPaths, SandboxSpec};
use super::{Added, Tools};
use crate::dirs::Dirs;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Pin {
    pub schema: u32,
    pub id: String,
    pub version: String,
    pub kind: String,
    pub package: String,
    pub source: String,
    #[serde(default)]
    pub registry_name: String,
    /// The string `/etc/gimbal/ai-tools.json` matches for Run without the
    /// sandbox: version plus a fingerprint of what was installed and run.
    pub pin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npm_integrity: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pypi_hashes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker_digest: Option<String>,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub args_template: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plan_env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plan_headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<PlanSetting>,
    #[serde(default)]
    pub installed_at: u64,
}

pub fn load_pin(tool_dir: &Path) -> Option<Pin> {
    let text = std::fs::read_to_string(tool_dir.join("pin.json")).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn save_pin(tool_dir: &Path, pin: &Pin) -> Result<(), String> {
    let text = serde_json::to_string_pretty(pin).map_err(|e| e.to_string())? + "\n";
    crate::dirs::write_whole(&tool_dir.join("pin.json"), &text)
        .map_err(|e| format!("Couldn't write the tool's pin: {e}"))
}

fn fnv64(text: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// The exact pin string: the version and a fingerprint of the recorded
/// artifact and command line. Changing the command or updating the version
/// changes it, so the unsandboxed list stops matching.
#[allow(clippy::too_many_arguments)]
pub fn pin_string(
    version: &str,
    kind: &str,
    package: &str,
    npm_integrity: Option<&str>,
    pypi_hashes: &BTreeMap<String, String>,
    docker_digest: Option<&str>,
    command: &str,
    args: &[String],
) -> String {
    let hashes: Vec<String> = pypi_hashes
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    let what = format!(
        "{version}\u{1f}{kind}\u{1f}{package}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{command}\u{1f}{}",
        npm_integrity.unwrap_or(""),
        hashes.join(","),
        docker_digest.unwrap_or(""),
        args.join("\u{1f}")
    );
    format!("{version}:{:016x}", fnv64(&what))
}

/// The lines an install printed, and whether it succeeded.
#[derive(Debug, Clone, Default)]
pub struct RunResult {
    pub ok: bool,
    pub code: Option<i32>,
    pub lines: Vec<String>,
    pub last_lines: Vec<String>,
}

/// Runs a sandbox command, streaming each output line, keeping the last 50.
pub fn run_streamed(
    cmd: &SandboxCommand,
    on_line: &mut dyn FnMut(&str),
) -> Result<RunResult, String> {
    if cmd.argv.is_empty() {
        return Err("The command is empty.".into());
    }
    let mut c = Command::new(&cmd.argv[0]);
    c.args(&cmd.argv[1..])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in &cmd.env {
        c.env(k, v);
    }
    let mut child = c
        .spawn()
        .map_err(|e| format!("Couldn't start the installer ({e})."))?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let tx2 = tx.clone();
    let t1 = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx2.send(line);
        }
    });
    let t2 = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let mut lines = Vec::new();
    let mut last: Vec<String> = Vec::new();
    while let Ok(line) = rx.recv() {
        let line = line.trim_end_matches(['\r', '\n']).to_string();
        on_line(&line);
        lines.push(line.clone());
        last.push(line);
        if last.len() > 50 {
            last.remove(0);
        }
    }
    let _ = t1.join();
    let _ = t2.join();
    let status = child.wait().map_err(|e| e.to_string())?;
    Ok(RunResult {
        ok: status.success(),
        code: status.code(),
        lines,
        last_lines: last,
    })
}

fn run_simple(
    argv: &[String],
    env: Option<&BTreeMap<String, String>>,
    on_line: &mut dyn FnMut(&str),
) -> Result<RunResult, String> {
    let mut cmd = SandboxCommand {
        argv: argv.to_vec(),
        env: BTreeMap::new(),
    };
    if let Some(e) = env {
        cmd.env = e.clone();
    } else {
        cmd.env = std::env::vars().collect();
    }
    run_streamed(&cmd, on_line)
}

fn tool_program(key: &str, name: &str) -> PathBuf {
    if let Some(p) = std::env::var_os(key).filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    for d in std::env::split_paths(&path) {
        let p = d.join(name);
        if p.is_file() {
            return p;
        }
    }
    PathBuf::from(name)
}

fn docker_program() -> PathBuf {
    tool_program("GIMBAL_DOCKER", "docker")
}

fn docker_available_in(apps_json: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(apps_json) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    v.get("recipes")
        .and_then(|r| r.as_array())
        .is_some_and(|a| {
            a.iter()
                .any(|r| r.get("id").and_then(|i| i.as_str()) == Some("docker"))
        })
}

/// Whether Gimbal's Docker recipe is installed (apps.json) and docker is
/// on the PATH.
pub fn docker_available(apps_json: &Path) -> bool {
    docker_available_in(apps_json) && docker_program().exists()
}

/// The sandbox command for an install: the same profile with the network,
/// no grants, caches inside the target folder.
fn install_command(
    paths: &SandboxPaths,
    target: &Path,
    program: &Path,
    args: &[String],
    env: BTreeMap<String, String>,
) -> SandboxCommand {
    let spec = SandboxSpec {
        tool_dir: target.to_path_buf(),
        real_home: std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| target.to_path_buf()),
        grants: Default::default(),
        program: program.display().to_string(),
        args: args.to_vec(),
        env,
        desktop_socket: None,
        bind_program: None,
    };
    sandbox::sandbox_command(paths, &spec)
}

fn fail_install(target: &Path, message: String) -> String {
    let _ = std::fs::remove_dir_all(target);
    message
}

fn last_lines_text(last: &[String]) -> String {
    if last.is_empty() {
        String::new()
    } else {
        format!("\n{}", last.join("\n"))
    }
}

fn read_npm_integrity(target: &Path, package: &str) -> Option<String> {
    let text = std::fs::read_to_string(target.join("package-lock.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let lock_key = format!("node_modules/{package}");
    if let Some(p) = v.get("packages").and_then(|p| p.get(&lock_key))
        && let Some(i) = p.get("integrity").and_then(|i| i.as_str())
    {
        return Some(i.to_string());
    }
    v.get("dependencies")
        .and_then(|d| d.get(package))
        .and_then(|p| p.get("integrity"))
        .and_then(|i| i.as_str())
        .map(str::to_string)
}

fn read_npm_bin(target: &Path, package: &str) -> Option<String> {
    let text = std::fs::read_to_string(
        target
            .join("node_modules")
            .join(package)
            .join("package.json"),
    )
    .ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    match v.get("bin") {
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(serde_json::Value::Object(m)) => {
            let base = package.rsplit('/').next().unwrap_or(package);
            m.get(base)
                .and_then(|x| x.as_str())
                .or_else(|| m.values().next().and_then(|x| x.as_str()))
                .map(str::to_string)
        }
        _ => None,
    }
}

fn pypi_script_name(target: &Path, wanted: &str) -> Option<String> {
    let bin = target.join(".venv/bin");
    if bin.join(wanted).is_file() {
        return Some(wanted.to_string());
    }
    let mut candidates: Vec<String> = std::fs::read_dir(&bin)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with("python")
                || n == "activate"
                || n.starts_with("pip")
                || n.starts_with("uv")
            {
                None
            } else {
                Some(n)
            }
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

#[cfg(feature = "director")]
fn fetch_pypi_hashes(package: &str, version: &str) -> Result<BTreeMap<String, String>, String> {
    use crate::director::net;
    let url = format!("https://pypi.org/pypi/{package}/{version}/json");
    let (status, v) = net::json("GET", &url, &BTreeMap::new(), None, Duration::from_secs(20))?;
    if status >= 400 {
        return Ok(BTreeMap::new());
    }
    let mut out = BTreeMap::new();
    if let Some(urls) = v.get("urls").and_then(|u| u.as_array()) {
        for f in urls {
            if let (Some(name), Some(sha)) = (
                f.get("filename").and_then(|x| x.as_str()),
                f.pointer("/digests/sha256").and_then(|x| x.as_str()),
            ) {
                out.insert(name.to_string(), sha.to_string());
            }
        }
    }
    Ok(out)
}

#[cfg(not(feature = "director"))]
fn fetch_pypi_hashes(_package: &str, _version: &str) -> Result<BTreeMap<String, String>, String> {
    Ok(BTreeMap::new())
}

/// Resolves an unpinned version and npm's bin metadata through the network
/// (the Registry itself only carries pinned package versions).
#[cfg(feature = "director")]
pub fn resolve_package(
    kind: &str,
    package: &str,
    version: Option<&str>,
) -> Result<Resolved, String> {
    use crate::director::net;
    match kind {
        "npm" => {
            let enc = package.replace('/', "%2f");
            let url = format!(
                "https://registry.npmjs.org/{enc}/{}",
                version.filter(|v| !v.is_empty()).unwrap_or("latest")
            );
            let (status, v) =
                net::json("GET", &url, &BTreeMap::new(), None, Duration::from_secs(20))?;
            if status >= 400 {
                return Err(format!("Couldn't find {package} on npm."));
            }
            let ver = v
                .get("version")
                .and_then(|x| x.as_str())
                .map(str::to_string);
            let bin = match v.get("bin") {
                Some(serde_json::Value::String(s)) => Some(s.clone()),
                Some(serde_json::Value::Object(m)) => {
                    let base = package.rsplit('/').next().unwrap_or(package);
                    m.get(base)
                        .and_then(|x| x.as_str())
                        .or_else(|| m.values().next().and_then(|x| x.as_str()))
                        .map(str::to_string)
                }
                _ => None,
            };
            Ok(Resolved {
                version: ver,
                npm_bin: bin,
                ..Default::default()
            })
        }
        "pypi" => {
            let url = format!("https://pypi.org/pypi/{package}/json");
            let (status, v) =
                net::json("GET", &url, &BTreeMap::new(), None, Duration::from_secs(20))?;
            if status >= 400 {
                return Err(format!("Couldn't find {package} on PyPI."));
            }
            let ver = v
                .pointer("/info/version")
                .and_then(|x| x.as_str())
                .map(str::to_string);
            Ok(Resolved {
                version: ver,
                pypi_script: Some(super::registry::package_slug(package)),
                ..Default::default()
            })
        }
        "oci" => {
            // Ask Docker for the manifest digest (no pull). If it can't,
            // the tag stays and the pull records the digest.
            let docker = docker_program();
            let mut args = vec![
                "manifest".to_string(),
                "inspect".to_string(),
                "--verbose".to_string(),
            ];
            args.push(package.to_string());
            if let Ok(out) = Command::new(&docker).args(&args).output()
                && out.status.success()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
                    && let Some(d) = v
                        .pointer("/Descriptor/digest")
                        .or_else(|| v.get("digest"))
                        .and_then(|x| x.as_str())
                {
                    return Ok(Resolved {
                        version: Some(d.to_string()),
                        oci_digest: Some(d.to_string()),
                        ..Default::default()
                    });
                }
            }
            Ok(Resolved::default())
        }
        _ => Ok(Resolved::default()),
    }
}

#[cfg(not(feature = "director"))]
pub fn resolve_package(
    _kind: &str,
    _package: &str,
    _version: Option<&str>,
) -> Result<Resolved, String> {
    Ok(Resolved::default())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn build_pin(
    id: &str,
    plan: &ToolPlan,
    command: String,
    args: Vec<String>,
    npm_integrity: Option<String>,
    pypi_hashes: BTreeMap<String, String>,
    docker_digest: Option<String>,
    values: &BTreeMap<String, String>,
) -> Pin {
    let pin = pin_string(
        &plan.version,
        &plan.kind,
        &plan.package,
        npm_integrity.as_deref(),
        &pypi_hashes,
        docker_digest.as_deref(),
        &command,
        &args,
    );
    Pin {
        schema: 1,
        id: id.to_string(),
        version: plan.version.clone(),
        kind: plan.kind.clone(),
        package: plan.package.clone(),
        source: plan.source.clone(),
        registry_name: plan.registry_name.clone(),
        pin,
        npm_integrity,
        pypi_hashes,
        docker_digest,
        command,
        args,
        args_template: plan.args.clone(),
        plan_env: plan.env.clone(),
        plan_headers: plan.headers.clone(),
        url: plan.url.clone(),
        values: values
            .iter()
            .filter(|(k, _)| !plan.settings.iter().any(|s| s.name == **k && s.secret))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        settings: plan.settings.clone(),
        installed_at: now(),
    }
}

/// Installs a plan into `target` (a fresh folder) and writes its `pin.json`.
/// Returns the pin (whose command/args may have the resolved script/bin).
pub fn install(
    dirs: &Dirs,
    id: &str,
    plan: &ToolPlan,
    added: &Added,
    target: &Path,
    values: &BTreeMap<String, String>,
    on_line: &mut dyn FnMut(&str),
) -> Result<Pin, String> {
    if target.exists() {
        let _ = std::fs::remove_dir_all(target);
    }
    std::fs::create_dir_all(target.join("home"))
        .map_err(|e| format!("Couldn't make the tool's folder: {e}"))?;
    let resolv = target.parent().unwrap_or(target).join(format!(
        ".{}.resolv.conf",
        target.file_name().unwrap_or_default().to_string_lossy()
    ));
    let paths = sandbox::real_paths(target, &resolv)?;
    let _ = dirs;
    match plan.kind.as_str() {
        "npm" => {
            let npm = tool_program("GIMBAL_NPM", "npm");
            let node_dir = tool_program("GIMBAL_NODE", "node");
            let cache = target.join(".npm-cache");
            let mut extra = BTreeMap::new();
            extra.insert("NPM_CONFIG_CACHE".into(), cache.display().to_string());
            extra.insert("NPM_CONFIG_UPDATE_NOTIFIER".into(), "false".into());
            extra.insert("NPM_CONFIG_FUND".into(), "false".into());
            extra.insert("NPM_CONFIG_AUDIT".into(), "false".into());
            // Ensure node's folder is on PATH inside the sandbox.
            let mut p2 = paths.clone();
            if let Some(d) = node_dir.parent() {
                let d = d.display().to_string();
                if !p2.path_dirs.contains(&d) {
                    p2.path_dirs.insert(0, d);
                }
            }
            if let Some(d) = npm.parent() {
                let d = d.display().to_string();
                if !p2.path_dirs.contains(&d) {
                    p2.path_dirs.insert(0, d);
                }
            }
            std::fs::write(
                target.join("package.json"),
                format!(
                    "{{\"name\":\"gimbal-tool-{}\",\"version\":\"0.0.0\",\"private\":true}}\n",
                    super::clean_id(id)
                ),
            )
            .map_err(|e| format!("Couldn't write the tool's folder: {e}"))?;
            let args = vec![
                "install".to_string(),
                "--save-exact".to_string(),
                format!("{}@{}", plan.package, plan.version),
                "--no-audit".to_string(),
                "--no-fund".to_string(),
                "--progress=false".to_string(),
            ];
            let cmd = install_command(&p2, target, &npm, &args, extra);
            let r = run_streamed(&cmd, on_line).map_err(|e| fail_install(target, e))?;
            if !r.ok {
                return Err(fail_install(
                    target,
                    format!(
                        "Couldn't install {} {}.{}",
                        plan.title,
                        plan.version,
                        last_lines_text(&r.last_lines)
                    ),
                ));
            }
            let integrity = read_npm_integrity(target, &plan.package);
            let bin = read_npm_bin(target, &plan.package).or(plan.npm_bin.clone());
            let mut final_args = added.args.clone();
            if let (Some(bin), Some(first)) = (&bin, final_args.first_mut()) {
                let rel = if bin.starts_with("./") {
                    bin.clone()
                } else {
                    format!("./{bin}")
                };
                *first = format!("node_modules/{}/{rel}", plan.package);
            }
            let command = "node".to_string();
            let pin = build_pin(
                id,
                plan,
                command,
                final_args,
                integrity,
                BTreeMap::new(),
                None,
                values,
            );
            save_pin(target, &pin)?;
            Ok(pin)
        }
        "pypi" => {
            let uv = tool_program("GIMBAL_UV", "uv");
            let python = tool_program("GIMBAL_PYTHON", "python3");
            let mut extra = BTreeMap::new();
            extra.insert("UV_PYTHON_DOWNLOADS".into(), "never".into());
            extra.insert("UV_PYTHON".into(), python.display().to_string());
            extra.insert(
                "UV_CACHE_DIR".into(),
                target.join(".uv-cache").display().to_string(),
            );
            let mut p2 = paths.clone();
            for prog in [&uv, &python] {
                if let Some(d) = prog.parent() {
                    let d = d.display().to_string();
                    if !p2.path_dirs.contains(&d) {
                        p2.path_dirs.insert(0, d);
                    }
                }
            }
            let venv_args = vec![
                "venv".to_string(),
                ".venv".to_string(),
                "--python".to_string(),
                python.display().to_string(),
            ];
            let cmd = install_command(&p2, target, &uv, &venv_args, extra.clone());
            let r = run_streamed(&cmd, on_line).map_err(|e| fail_install(target, e))?;
            if !r.ok {
                return Err(fail_install(
                    target,
                    format!(
                        "Couldn't make the Python environment for {}.{}",
                        plan.title,
                        last_lines_text(&r.last_lines)
                    ),
                ));
            }
            let inst_args = vec![
                "pip".to_string(),
                "install".to_string(),
                "--python".to_string(),
                ".venv/bin/python".to_string(),
                format!("{}=={}", plan.package, plan.version),
            ];
            let cmd = install_command(&p2, target, &uv, &inst_args, extra);
            let r = run_streamed(&cmd, on_line).map_err(|e| fail_install(target, e))?;
            if !r.ok {
                return Err(fail_install(
                    target,
                    format!(
                        "Couldn't install {} {}.{}",
                        plan.title,
                        plan.version,
                        last_lines_text(&r.last_lines)
                    ),
                ));
            }
            let wanted = plan
                .script
                .clone()
                .unwrap_or_else(|| super::registry::package_slug(&plan.package));
            let Some(script) = pypi_script_name(target, &wanted) else {
                return Err(fail_install(
                    target,
                    format!("{} didn't install a program Gimbal could run.", plan.title),
                ));
            };
            let hashes = fetch_pypi_hashes(&plan.package, &plan.version).unwrap_or_default();
            let command = format!(".venv/bin/{script}");
            let pin = build_pin(
                id,
                plan,
                command,
                added.args.clone(),
                None,
                hashes,
                None,
                values,
            );
            save_pin(target, &pin)?;
            Ok(pin)
        }
        "oci" => {
            let docker = docker_program();
            let image = plan.package.clone();
            let argv = vec![docker.display().to_string(), "pull".into(), image.clone()];
            let r = run_simple(&argv, None, on_line).map_err(|e| fail_install(target, e))?;
            if !r.ok {
                return Err(fail_install(
                    target,
                    format!(
                        "Couldn't pull {}.{}",
                        plan.package,
                        last_lines_text(&r.last_lines)
                    ),
                ));
            }
            let inspect = [
                "image",
                "inspect",
                "--format",
                "{{range .RepoDigests}}{{println .}}{{end}}",
                &image,
            ];
            let out = Command::new(&docker)
                .args(&inspect[1..])
                .output()
                .map_err(|e| fail_install(target, e.to_string()))?;
            let text = String::from_utf8_lossy(&out.stdout);
            let repo = image.split('@').next().unwrap_or(&image);
            let repo = repo
                .rsplit_once(':')
                .map(|(r, t)| if t.contains('/') { image.as_str() } else { r })
                .unwrap_or(repo);
            let digest = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .find(|l| l.starts_with(&format!("{repo}@")))
                .or_else(|| text.lines().map(str::trim).find(|l| !l.is_empty()))
                .map(str::to_string);
            let pin = build_pin(
                id,
                plan,
                "docker".into(),
                added.args.clone(),
                None,
                BTreeMap::new(),
                digest,
                values,
            );
            save_pin(target, &pin)?;
            Ok(pin)
        }
        "program" => {
            let command = added.command.clone();
            if command.is_empty() || !Path::new(&command).exists() {
                return Err(fail_install(
                    target,
                    format!(
                        "{} isn't there.",
                        if command.is_empty() {
                            plan.title.clone()
                        } else {
                            command
                        }
                    ),
                ));
            }
            let pin = build_pin(
                id,
                plan,
                command,
                added.args.clone(),
                None,
                BTreeMap::new(),
                None,
                values,
            );
            save_pin(target, &pin)?;
            Ok(pin)
        }
        "url" => {
            let pin = build_pin(
                id,
                plan,
                String::new(),
                Vec::new(),
                None,
                BTreeMap::new(),
                None,
                values,
            );
            save_pin(target, &pin)?;
            Ok(pin)
        }
        other => Err(fail_install(
            target,
            format!("Gimbal doesn't know how to install a {other} tool."),
        )),
    }
}

/// Whether another added tool uses this Docker digest.
pub fn docker_digest_in_use(tools: &Tools, exclude_id: &str, digest: &str) -> bool {
    tools.added.iter().any(|a| {
        if a.id == exclude_id || a.kind != "oci" {
            return false;
        }
        let dir = crate::dirs::Dirs::from_env().added_tool(&a.id);
        let d = load_pin(&dir)
            .and_then(|p| p.docker_digest)
            .unwrap_or_default();
        d == digest
    })
}

/// Removes a tool's Docker image when no other tool uses it. Called after
/// the tools.json entry is gone (or with exclude id).
pub fn remove_docker_image(
    id: &str,
    digest: &str,
    others_use_it: bool,
    on_line: &mut dyn FnMut(&str),
) -> Result<(), String> {
    if others_use_it || digest.is_empty() {
        return Ok(());
    }
    let docker = docker_program();
    let argv = vec![
        docker.display().to_string(),
        "rmi".into(),
        digest.to_string(),
    ];
    let r = run_simple(&argv, None, on_line)?;
    if !r.ok {
        // Another tag of the same image, or already gone, isn't a failure
        // for the tool's remove.
        return Err(format!("Couldn't remove Docker image {digest}."));
    }
    let _ = id;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_change_with_version_artifact_and_command() {
        let mut hashes: BTreeMap<String, String> = BTreeMap::new();
        hashes.insert("a.whl".into(), "abc".into());
        let a = pin_string(
            "1.0",
            "npm",
            "pkg",
            Some("sha512-x"),
            &BTreeMap::new(),
            None,
            "node",
            &["b.js".into()],
        );
        let b = pin_string(
            "1.1",
            "npm",
            "pkg",
            Some("sha512-x"),
            &BTreeMap::new(),
            None,
            "node",
            &["b.js".into()],
        );
        assert_ne!(a, b);
        let c = pin_string(
            "1.0",
            "npm",
            "pkg",
            Some("sha512-y"),
            &BTreeMap::new(),
            None,
            "node",
            &["b.js".into()],
        );
        assert_ne!(a, c);
        let d = pin_string(
            "1.0",
            "npm",
            "pkg",
            Some("sha512-x"),
            &BTreeMap::new(),
            None,
            "node",
            &["c.js".into()],
        );
        assert_ne!(a, d);
        assert!(a.starts_with("1.0:"));
        let _ = hashes;
    }

    #[test]
    fn docker_digest_in_use_checks_other_tools() {
        let t = Tools {
            added: vec![
                Added {
                    id: "a".into(),
                    kind: "oci".into(),
                    ..Default::default()
                },
                Added {
                    id: "b".into(),
                    kind: "oci".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // No pin files in this test's home: no digest matches, so false.
        assert!(!docker_digest_in_use(&t, "a", "sha256:x"));
    }
}
