// SPDX-License-Identifier: GPL-3.0-or-later
//! Pasted tools (AI8b T0.5, T1): README commands, addresses and Claude
//! Desktop / VS Code JSON blocks, turned into the same plan as a Registry
//! entry. Anything not understood becomes a plan that says so and lists
//! what Gimbal could read.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use super::plan::{PlanSetting, ToolPlan, looks_secret};
use super::registry::{PastedPlanInput, Resolved, package_slug, plan_from_pasted};

#[derive(Debug, Clone, Default)]
pub struct Pasted {
    pub kind: String,
    pub package: String,
    pub version: String,
    pub script: Option<String>,
    pub program: String,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub env: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub settings: Vec<PlanSetting>,
    pub leaves_out: Vec<String>,
    pub blocked: Option<(String, String)>,
    pub title: String,
    pub description: String,
}

/// A small shell-like tokenizer: quotes and backslash escapes, no shell.
pub fn tokens(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut any = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                    }
                } else {
                    cur.push(c);
                }
                any = true;
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    any = true;
                }
                '\\' => {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                    }
                    any = true;
                }
                c if c.is_whitespace() => {
                    if any {
                        out.push(std::mem::take(&mut cur));
                        any = false;
                    }
                }
                _ => {
                    cur.push(c);
                    any = true;
                }
            },
        }
    }
    if quote.is_some() {
        return Err("A quote isn't closed.".into());
    }
    if any {
        out.push(cur);
    }
    Ok(out)
}

fn basename(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

fn split_npm(spec: &str) -> (String, String) {
    if let Some(rest) = spec.strip_prefix('@') {
        // @scope/name[@version]
        if let Some((scope, name_ver)) = rest.split_once('/') {
            let (name, ver) = match name_ver.rsplit_once('@') {
                Some((n, v)) => (n, v),
                None => (name_ver, ""),
            };
            return (format!("@{scope}/{name}"), ver.to_string());
        }
    }
    match spec.rsplit_once('@') {
        Some((n, v)) if !n.is_empty() => (n.to_string(), v.to_string()),
        _ => (spec.to_string(), String::new()),
    }
}

fn split_pypi(spec: &str) -> (String, String) {
    if let Some((n, v)) = spec.split_once("==") {
        return (n.to_string(), v.to_string());
    }
    if let Some((n, v)) = spec.rsplit_once('@') {
        return (n.to_string(), v.to_string());
    }
    (spec.to_string(), String::new())
}

fn env_settings(map: &BTreeMap<String, String>, target: &str) -> Vec<PlanSetting> {
    map.iter()
        .map(|(k, v)| {
            let secret = looks_secret(k, v);
            PlanSetting {
                name: k.clone(),
                description: String::new(),
                required: false,
                secret,
                secret_guessed: secret,
                default: if v.is_empty() { None } else { Some(v.clone()) },
                choices: Vec::new(),
                file_path: false,
                format: String::new(),
                local_note: false,
                target: target.to_string(),
                target_name: k.clone(),
                value_template: None,
                boolean: false,
            }
        })
        .collect()
}

fn map_from_json(v: &Value) -> BTreeMap<String, String> {
    v.as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, val)| val.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn parse_npx(
    toks: &[String],
    env: &BTreeMap<String, String>,
    headers: &BTreeMap<String, String>,
) -> Result<Pasted, String> {
    let mut i = 1;
    let mut pkg: Option<String> = None;
    if toks.get(i).map(|s| s.as_str()) == Some("-p")
        || toks.get(i).map(|s| s.as_str()) == Some("--package")
    {
        i += 1;
        pkg = toks.get(i).cloned();
        i += 1;
    }
    while i < toks.len() {
        let t = &toks[i];
        if pkg.is_none() && (t == "-y" || t == "--yes" || t == "-q" || t == "--quiet") {
            i += 1;
            continue;
        }
        if pkg.is_none() {
            if t.starts_with('-') {
                // An npx option we don't know: skip it.
                i += 1;
                continue;
            }
            pkg = Some(t.clone());
            i += 1;
            break;
        }
    }
    let pkg = pkg.ok_or("npx without a package")?;
    let (name, version) = split_npm(&pkg);
    let args = toks[i..].to_vec();
    let mut settings = env_settings(env, "env");
    settings.extend(env_settings(headers, "header"));
    Ok(Pasted {
        kind: "npm".into(),
        package: name.clone(),
        version,
        title: title_of(&package_slug(&name)),
        description: format!("Pasted command: npx {pkg}"),
        program: "node".into(),
        args,
        settings,
        leaves_out: vec![
            "-y / --yes (Gimbal pins the version instead of fetching the newest)".into(),
        ],
        ..Default::default()
    })
}

fn parse_uvx(
    toks: &[String],
    env: &BTreeMap<String, String>,
    headers: &BTreeMap<String, String>,
) -> Result<Pasted, String> {
    let mut i = 1;
    let mut from: Option<String> = None;
    let mut pkg: Option<String> = None;
    while i < toks.len() {
        let t = &toks[i];
        if t == "--from" {
            i += 1;
            from = toks.get(i).cloned();
            i += 1;
            continue;
        }
        if t == "--with" || t == "--python" || t == "-p" || t == "--index" || t == "--index-url" {
            i += 2;
            continue;
        }
        if pkg.is_none() && t.starts_with('-') {
            i += 1;
            continue;
        }
        if pkg.is_none() {
            pkg = Some(t.clone());
            i += 1;
            break;
        }
        i += 1;
    }
    let had_from = from.is_some();
    let raw = from.clone().or(pkg).ok_or("uvx without a package")?;
    let (name, version) = split_pypi(&raw);
    let mut script: Option<String> = None;
    let mut args = Vec::new();
    if had_from
        && let Some(cmd) = toks.get(i)
        && !cmd.starts_with('-')
    {
        script = Some(cmd.clone());
        i += 1;
    }
    args.extend_from_slice(&toks[i..]);
    let mut settings = env_settings(env, "env");
    settings.extend(env_settings(headers, "header"));
    Ok(Pasted {
        kind: "pypi".into(),
        package: name.clone(),
        version,
        script: script.clone().or_else(|| Some(package_slug(&name))),
        title: title_of(&package_slug(&name)),
        description: format!("Pasted command: uvx {raw}"),
        program: String::new(),
        args,
        settings,
        ..Default::default()
    })
}

fn docker_value_option(tok: &str) -> bool {
    matches!(
        tok,
        "-e" | "--env"
            | "--env-file"
            | "-v"
            | "--volume"
            | "--mount"
            | "-p"
            | "--publish"
            | "--name"
            | "--hostname"
            | "-h"
            | "--user"
            | "-u"
            | "--workdir"
            | "-w"
            | "--entrypoint"
            | "--network"
            | "--net"
            | "--pull"
            | "--restart"
            | "--device"
            | "--cap-add"
            | "--cap-drop"
            | "--security-opt"
            | "--add-host"
            | "--label"
            | "--pid"
            | "--uts"
            | "--ipc"
            | "--userns"
            | "--cgroupns"
            | "--log-driver"
            | "--log-opt"
            | "--runtime"
            | "--platform"
            | "--tmpfs"
            | "--ulimit"
            | "--sysctl"
            | "--link"
            | "--network-alias"
            | "--expose"
            | "--memory"
            | "-m"
            | "--cpus"
            | "--detach"
            | "--host"
    )
}

fn parse_docker(toks: &[String]) -> Result<Pasted, String> {
    // toks: docker run [options] IMAGE [args...]
    if toks.get(1).map(|s| s.as_str()) != Some("run") {
        return Err("only docker run is understood".into());
    }
    let mut i = 2;
    let mut leaves = Vec::new();
    let mut image: Option<String> = None;
    while i < toks.len() {
        let t = &toks[i];
        if t == "--" {
            i += 1;
            image = toks.get(i).cloned();
            i += 1;
            break;
        }
        if t.starts_with('-') && t != "-" {
            if let Some(eq) = t.find('=') {
                leaves.push(t.clone());
                let _ = eq;
                i += 1;
                continue;
            }
            if docker_value_option(t) && i + 1 < toks.len() {
                leaves.push(format!("{t} {}", toks[i + 1]));
                i += 2;
                continue;
            }
            leaves.push(t.clone());
            i += 1;
            continue;
        }
        image = Some(t.clone());
        i += 1;
        break;
    }
    let image = image.ok_or("docker run without an image")?;
    let args = toks[i..].to_vec();
    let version = docker_version(&image);
    let name = package_slug(&image);
    Ok(Pasted {
        kind: "oci".into(),
        package: image.clone(),
        version,
        title: title_of(&name),
        description: format!("Pasted command: docker run … {image}"),
        program: "docker".into(),
        args,
        leaves_out: leaves,
        ..Default::default()
    })
}

pub fn docker_version(image: &str) -> String {
    if let Some((_, digest)) = image.split_once('@') {
        return digest.to_string();
    }
    let no_reg_port = image.rsplit_once(':');
    match no_reg_port {
        Some((_, tag)) if !tag.contains('/') && tag != "latest" => tag.to_string(),
        _ => String::new(),
    }
}

fn title_of(slug: &str) -> String {
    let parts: Vec<String> = slug
        .split(['-', '_', '.'])
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            let mut o = String::new();
            if let Some(f) = c.next() {
                o.extend(f.to_uppercase());
                o.push_str(c.as_str());
            }
            o
        })
        .collect();
    if parts.is_empty() {
        slug.to_string()
    } else {
        parts.join(" ")
    }
}

fn from_tokens(toks: &[String], home: &Path) -> Result<Pasted, String> {
    if toks.is_empty() {
        return Err("nothing to read".into());
    }
    let first = &toks[0];
    let b = basename(first);
    if b == "npx" {
        return parse_npx(toks, &BTreeMap::new(), &BTreeMap::new());
    }
    if b == "uvx" || (b == "uv" && toks.get(1).map(|s| s.as_str()) == Some("tool")) {
        if b == "uv" {
            let mut t = toks.to_vec();
            t.remove(1);
            t[0] = "uvx".into();
            return parse_uvx(&t, &BTreeMap::new(), &BTreeMap::new());
        }
        return parse_uvx(toks, &BTreeMap::new(), &BTreeMap::new());
    }
    if b == "docker" {
        return parse_docker(toks);
    }
    if first.starts_with("http://") || first.starts_with("https://") {
        let url = first.clone();
        return Ok(Pasted {
            kind: "url".into(),
            url: Some(url.clone()),
            title: title_of(&super::registry::url_host_path_slug(&url)),
            description: format!("Pasted address: {url}"),
            version: "online".into(),
            ..Default::default()
        });
    }
    if first.starts_with('/')
        || first.starts_with("./")
        || first.starts_with("../")
        || first.starts_with("~/")
    {
        let expanded = if let Some(rest) = first.strip_prefix("~/") {
            home.join(rest).display().to_string()
        } else {
            first.clone()
        };
        let name = basename(&expanded).to_string();
        return Ok(Pasted {
            kind: "program".into(),
            program: expanded.clone(),
            args: toks[1..].to_vec(),
            title: title_of(&name),
            description: format!("Pasted command: {}", toks.join(" ")),
            version: "local".into(),
            ..Default::default()
        });
    }
    Err("not a command Gimbal knows".into())
}

fn parse_json(v: &Value, home: &Path) -> Result<Pasted, String> {
    let server = if let Some(obj) = v.get("mcpServers").and_then(Value::as_object) {
        obj.values()
            .next()
            .cloned()
            .ok_or("no server in mcpServers")?
    } else if let Some(obj) = v.get("servers").and_then(Value::as_object) {
        obj.values().next().cloned().ok_or("no server in servers")?
    } else if v.get("command").is_some() || v.get("url").is_some() {
        v.clone()
    } else {
        return Err("no command, url or mcpServers".into());
    };
    let mut env = map_from_json(
        server
            .get("env")
            .or_else(|| server.get("environment"))
            .unwrap_or(&Value::Null),
    );
    let headers = map_from_json(server.get("headers").unwrap_or(&Value::Null));
    let p = if let Some(url) = server.get("url").and_then(Value::as_str) {
        let ty = server.get("type").and_then(Value::as_str).unwrap_or("");
        let mut settings = env_settings(&env, "env");
        settings.extend(env_settings(&headers, "header"));
        Pasted {
            kind: "url".into(),
            url: Some(url.to_string()),
            title: title_of(&super::registry::url_host_path_slug(url)),
            description: format!("Pasted address: {url}"),
            version: "online".into(),
            settings,
            blocked: if ty == "sse" {
                Some((
                    "Uses an older connection Gimbal doesn't support.".into(),
                    "sse".into(),
                ))
            } else {
                None
            },
            ..Default::default()
        }
    } else {
        let command = match server.get("command") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
            _ => return Err("no command or url".to_string()),
        };
        let mut toks = command;
        if let Some(a) = server.get("args").and_then(Value::as_array) {
            toks.extend(a.iter().filter_map(|x| x.as_str().map(str::to_string)));
        }
        let mut parsed = from_tokens(&toks, home)?;
        if matches!(parsed.kind.as_str(), "npm" | "pypi" | "oci") {
            let mut base_env = std::mem::take(&mut env);
            let mut env_map = BTreeMap::new();
            let mut settings = parsed.settings;
            for (k, val) in base_env.iter() {
                let secret = looks_secret(k, val);
                settings.push(PlanSetting {
                    name: k.clone(),
                    description: String::new(),
                    required: false,
                    secret,
                    secret_guessed: secret,
                    default: (!val.is_empty()).then(|| val.clone()),
                    choices: Vec::new(),
                    file_path: false,
                    format: String::new(),
                    local_note: false,
                    target: "env".into(),
                    target_name: k.clone(),
                    value_template: None,
                    boolean: false,
                });
                let _ = env_map.insert(k.clone(), val.clone());
            }
            // headers are unusual for stdio, keep as settings too
            for (k, val) in &headers {
                let secret = looks_secret(k, val);
                settings.push(PlanSetting {
                    name: k.clone(),
                    description: String::new(),
                    required: false,
                    secret,
                    secret_guessed: secret,
                    default: (!val.is_empty()).then(|| val.clone()),
                    choices: Vec::new(),
                    file_path: false,
                    format: String::new(),
                    local_note: false,
                    target: "header".into(),
                    target_name: k.clone(),
                    value_template: None,
                    boolean: false,
                });
            }
            parsed.settings = settings;
            base_env.clear();
        } else {
            let mut settings = env_settings(&env, "env");
            settings.extend(env_settings(&headers, "header"));
            parsed.settings = settings;
            env.clear();
        }
        parsed
    };
    let _ = &mut env;
    // A direct url from JSON can carry headers; the simple address parser
    // already made settings above.
    if p.kind != "url" {
        // headers were moved into settings for command servers
    }
    Ok(p)
}

/// Reads any of the pasted forms into a plan. `resolved` carries what the
/// director learned from npm/PyPI/Docker for an unpinned version.
pub fn plan(
    text: &str,
    taken: &[String],
    docker_available: bool,
    home: &Path,
    resolved: Option<&Resolved>,
) -> ToolPlan {
    let trimmed = text.trim();
    let source_text = trimmed.to_string();
    let pasted = if trimmed.starts_with('{') || trimmed.starts_with('[') {
        serde_json::from_str::<Value>(trimmed)
            .map_err(|_| "the JSON isn't readable".to_string())
            .and_then(|v| parse_json(&v, home))
    } else {
        tokens(trimmed).and_then(|t| from_tokens(&t, home))
    };
    let p = match pasted {
        Ok(p) => p,
        Err(e) => {
            let preview: String = trimmed.chars().take(120).collect();
            let blocked = format!(
                "Gimbal can't tell what this runs. What it could read: {}",
                if preview.trim().is_empty() {
                    "(nothing)"
                } else {
                    preview.trim()
                }
            );
            let title = "Pasted tool".to_string();
            let description = format!("Pasted text: {preview}");
            let input = PastedPlanInput {
                source_text: source_text.clone(),
                kind: "program".into(),
                package: String::new(),
                version: "local".into(),
                title,
                description,
                program: String::new(),
                args: Vec::new(),
                url: None,
                env: BTreeMap::new(),
                headers: BTreeMap::new(),
                settings: Vec::new(),
                leaves_out: vec![format!("Couldn't read: {e}")],
                blocked: Some((blocked, "unreadable".into())),
                home: home.to_path_buf(),
                npm_bin: None,
                script: None,
            };
            return plan_from_pasted(input, taken, docker_available, resolved);
        }
    };
    let input = PastedPlanInput {
        source_text: source_text.clone(),
        kind: p.kind.clone(),
        package: p.package.clone(),
        version: p.version.clone(),
        title: p.title.clone(),
        description: p.description.clone(),
        program: p.program.clone(),
        args: p.args.clone(),
        url: p.url.clone(),
        env: p.env.clone(),
        headers: p.headers.clone(),
        settings: p.settings.clone(),
        leaves_out: p.leaves_out.clone(),
        blocked: p.blocked.clone(),
        home: home.to_path_buf(),
        npm_bin: None,
        script: p.script.clone(),
    };
    plan_from_pasted(input, taken, docker_available, resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/paste")
                .join(name),
        )
        .unwrap()
    }

    #[test]
    fn every_pasted_form_becomes_a_plan() {
        let home = PathBuf::from("/home/person");
        let cases = [
            ("npx-y.txt", "npm", "pkg", "latest"),
            ("npx-pinned.txt", "npm", "pkg", "1.2.3"),
            ("uvx.txt", "pypi", "pkg", "latest"),
            ("uvx-from.txt", "pypi", "pkg", "latest"),
            ("docker-run.txt", "oci", "ghcr.io/example/tool:1.0", "1.0"),
            ("program.txt", "program", "", "local"),
            ("address.txt", "url", "", "online"),
            ("claude-desktop.json", "npm", "pkg", "latest"),
            ("vscode.json", "program", "", "local"),
            ("single.json", "program", "", "local"),
        ];
        for (file, kind, package, version) in cases {
            let text = fixture(file);
            let plan = plan(&text, &[], true, &home, None);
            assert_eq!(plan.kind, kind, "{file}: {}", plan.command);
            assert_eq!(plan.package, package, "{file}");
            assert_eq!(plan.version, version, "{file}");
            assert!(plan.blocked.is_none(), "{file}: {:?}", plan.blocked);
        }
        let docker = plan(&fixture("docker-run.txt"), &[], true, &home, None);
        assert!(
            docker.leaves_out.iter().any(|l| l.contains("-v /:/host")),
            "{:?}",
            docker.leaves_out
        );
        assert!(docker.leaves_out.iter().any(|l| l == "--privileged"));
        assert!(
            docker
                .leaves_out
                .iter()
                .any(|l| l.contains("--network host"))
        );
    }

    #[test]
    fn an_unreadable_paste_says_so() {
        let plan = plan("do the thing", &[], true, Path::new("/home/p"), None);
        assert_eq!(plan.kind, "program");
        assert!(
            plan.blocked
                .as_deref()
                .unwrap()
                .contains("Gimbal can't tell what this runs")
        );
        assert!(plan.blocked.as_deref().unwrap().contains("do the thing"));
    }

    #[test]
    fn json_env_becomes_settings_with_secrets_guessed() {
        let plan = plan(
            &fixture("claude-desktop.json"),
            &[],
            true,
            Path::new("/home/p"),
            None,
        );
        assert!(
            plan.settings
                .iter()
                .any(|s| s.name == "API_KEY" && s.secret)
        );
    }
}
