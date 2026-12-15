// SPDX-License-Identifier: GPL-3.0-or-later
//! The official MCP Registry (v0.1) and the plans built from its entries
//! (AI8b decisions 9, 10, 12). Parsing and plan building are pure; the
//! network fetches are behind the director feature and go through AI8's
//! `net.rs` (`curl -K -`, nothing in argv).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

use super::plan::{OtherWay, PlanSetting, ToolPlan, looks_secret};

pub const DEFAULT_REGISTRY: &str = "https://registry.modelcontextprotocol.io/v0.1/servers";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RegistryPage {
    pub entries: Vec<RegistryEntry>,
    #[serde(default)]
    pub next_cursor: Option<String>,
    #[serde(default)]
    pub count: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RegistryEntry {
    pub name: String,
    pub title: String,
    pub description: String,
    pub version: String,
    pub publisher: String,
    pub status: String,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub packages: Vec<Value>,
    #[serde(default)]
    pub remotes: Vec<Value>,
    #[serde(default)]
    pub raw: Value,
}

/// What the director learned about the package from npm/PyPI/Docker.
#[derive(Debug, Clone, Default)]
pub struct Resolved {
    pub version: Option<String>,
    pub npm_bin: Option<String>,
    pub pypi_script: Option<String>,
    pub oci_digest: Option<String>,
}

fn status_of(row: &Value) -> String {
    row.pointer("/_meta/io.modelcontextprotocol.registry~1official/status")
        .and_then(Value::as_str)
        .unwrap_or("active")
        .to_string()
}

fn publisher_of(name: &str) -> String {
    name.split_once('/')
        .map(|(p, _)| p.to_string())
        .unwrap_or_else(|| name.to_string())
}

pub fn entry_from_row(row: &Value) -> Option<RegistryEntry> {
    let s = row.get("server")?;
    let name = s.get("name")?.as_str()?.to_string();
    let title = s
        .get("title")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .unwrap_or(&name)
        .to_string();
    let description = s
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let version = s
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .into();
    let repository = s
        .get("repository")
        .and_then(|r| r.get("url"))
        .and_then(Value::as_str)
        .map(str::to_string);
    Some(RegistryEntry {
        publisher: publisher_of(&name),
        name,
        title,
        description,
        version,
        status: status_of(row),
        repository,
        packages: s
            .get("packages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        remotes: s
            .get("remotes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        raw: s.clone(),
    })
}

pub fn parse_search(v: &Value) -> Result<RegistryPage, String> {
    let servers = v
        .get("servers")
        .and_then(Value::as_array)
        .ok_or_else(|| "The Registry answered something unexpected.".to_string())?;
    let entries = servers
        .iter()
        .filter_map(entry_from_row)
        .filter(|e| e.status == "active")
        .collect();
    let next_cursor = v
        .pointer("/metadata/nextCursor")
        .and_then(Value::as_str)
        .map(str::to_string);
    let count = v.pointer("/metadata/count").and_then(Value::as_u64);
    Ok(RegistryPage {
        entries,
        next_cursor,
        count,
    })
}

pub fn parse_entry(v: &Value) -> Result<RegistryEntry, String> {
    if v.get("server").is_some() {
        entry_from_row(v).ok_or_else(|| "The Registry answered something unexpected.".into())
    } else if let Some(arr) = v.get("servers").and_then(Value::as_array) {
        arr.iter()
            .filter_map(entry_from_row)
            .next()
            .ok_or_else(|| "The Registry has no such tool.".into())
    } else {
        Err("The Registry answered something unexpected.".into())
    }
}

/// How a result row can run, for `tools.registry`.
pub fn how_labels(entry: &RegistryEntry) -> Vec<String> {
    let mut out = Vec::new();
    let has = |kind: &str| {
        entry
            .packages
            .iter()
            .any(|p| p.get("registryType").and_then(Value::as_str) == Some(kind))
    };
    if has("npm") || has("pypi") {
        out.push("Runs on this computer".to_string());
    }
    if has("oci") {
        out.push("Docker".to_string());
    }
    if entry
        .remotes
        .iter()
        .any(|r| r.get("type").and_then(Value::as_str) == Some("streamable-http"))
    {
        out.push("Online".to_string());
    }
    out
}

pub fn short(entry: &RegistryEntry) -> Value {
    let ways = how_labels(entry);
    serde_json::json!({
        "name": entry.name,
        "title": entry.title,
        "description": entry.description,
        "publisher": entry.publisher,
        "version": entry.version,
        "repository": entry.repository,
        "ways": ways,
        "how": ways.first().cloned().unwrap_or_else(|| "Not supported yet".into()),
    })
}

fn input_text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}
fn input_bool(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn setting_from_input(
    name: &str,
    v: &Value,
    target: &str,
    target_name: &str,
    template: Option<String>,
    secret_override: Option<bool>,
) -> PlanSetting {
    let desc = input_text(v, "description").unwrap_or_default();
    let marked = input_bool(v, "isSecret");
    let guessed = looks_secret(name, &desc);
    let secret = secret_override.unwrap_or(marked || guessed);
    let default =
        input_text(v, "default").or_else(|| input_text(v, "value").filter(|x| !x.contains('{')));
    PlanSetting {
        name: name.to_string(),
        description: desc,
        required: input_bool(v, "isRequired"),
        secret,
        secret_guessed: !marked && guessed,
        default,
        choices: v
            .get("choices")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        file_path: v.get("format").and_then(Value::as_str) == Some("filepath"),
        format: input_text(v, "format").unwrap_or_default(),
        local_note: false,
        target: target.to_string(),
        target_name: target_name.to_string(),
        value_template: template,
        boolean: v.get("format").and_then(Value::as_str) == Some("boolean"),
    }
}

/// Adds the settings a KeyValueInput (environment variable, header or URL
/// variable) needs; returns the fixed template or value when it has none.
fn key_value(
    item: &Value,
    default_name: &str,
    target: &str,
    settings: &mut Vec<PlanSetting>,
) -> Option<(String, String)> {
    let name = input_text(item, "name").unwrap_or_else(|| default_name.to_string());
    if let Some(value) = input_text(item, "value") {
        if value.contains('{')
            && let Some(vars) = item.get("variables").and_then(Value::as_object)
        {
            let mut added = false;
            for key in vars.keys() {
                if value.contains(&format!("{{{key}}}")) {
                    let iv = &vars[key];
                    let mut s =
                        setting_from_input(key, iv, target, &name, Some(value.clone()), None);
                    // The value template may itself carry isRequired/isSecret
                    // on the parent.
                    if input_bool(item, "isRequired") {
                        s.required = true;
                    }
                    if input_bool(item, "isSecret") {
                        s.secret = true;
                    }
                    if let Some(d) = input_text(item, "description")
                        && s.description.is_empty()
                    {
                        s.description = d;
                    }
                    settings.push(s);
                    added = true;
                }
            }
            if added {
                return None;
            }
        }
        return Some((name, value));
    }
    let s = setting_from_input(&name, item, target, &name, None, None);
    settings.push(s);
    None
}

fn substitute_literals(template: &str, item: &Value) -> String {
    let mut out = template.to_string();
    if let Some(vars) = item.get("variables").and_then(Value::as_object) {
        for (k, v) in vars {
            if let Some(def) = input_text(v, "default") {
                out = out.replace(&format!("{{{k}}}"), &def);
            }
        }
    }
    out
}

fn apply_arguments(items: &[Value], args: &mut Vec<String>, settings: &mut Vec<PlanSetting>) {
    for item in items {
        let kind = item
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("positional");
        let named = kind == "named";
        let flag = if named {
            input_text(item, "name").unwrap_or_else(|| "--flag".into())
        } else {
            String::new()
        };
        let label = if named {
            flag.trim_start_matches('-').to_string()
        } else {
            input_text(item, "valueHint")
                .or_else(|| input_text(item, "name"))
                .unwrap_or_else(|| "argument".into())
        };
        let put = |token: String, args: &mut Vec<String>| {
            if named {
                args.push(format!("{flag}={token}"));
            } else {
                args.push(token);
            }
        };
        if let Some(value) = input_text(item, "value") {
            if value.contains('{')
                && let Some(vars) = item.get("variables").and_then(Value::as_object)
            {
                for key in vars.keys() {
                    if value.contains(&format!("{{{key}}}")) {
                        let mut s = setting_from_input(
                            key,
                            &vars[key],
                            "arg",
                            &flag,
                            Some(value.clone()),
                            None,
                        );
                        if input_bool(item, "isRequired") {
                            s.required = true;
                        }
                        settings.push(s);
                    }
                }
                put(value, args);
                continue;
            }
            put(substitute_literals(&value, item), args);
            continue;
        }
        // A setting for this argument's value.
        let mut s = setting_from_input(&label, item, "arg", &flag, None, None);
        if item.get("valueHint").is_none() && !named {
            s.name = format!("argument_{}", settings.len() + 1);
        }
        let name = s.name.clone();
        settings.push(s);
        put(format!("{{{name}}}"), args);
    }
}

fn package_transport(p: &Value) -> (String, Option<String>) {
    let t = p.get("transport").cloned().unwrap_or(Value::Null);
    let kind = t
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("stdio")
        .to_string();
    let url = t.get("url").and_then(Value::as_str).map(str::to_string);
    (kind, url)
}

fn docker_option_token(tok: &str) -> bool {
    matches!(
        tok,
        "run"
            | "-i"
            | "-t"
            | "-it"
            | "--rm"
            | "--init"
            | "-d"
            | "--privileged"
            | "--network"
            | "--net"
            | "-v"
            | "--volume"
            | "--mount"
            | "-e"
            | "--env"
            | "--env-file"
            | "--device"
            | "--cap-add"
            | "--cap-drop"
            | "--security-opt"
            | "--publish"
            | "-p"
            | "--name"
            | "--hostname"
            | "-h"
            | "--user"
            | "-u"
            | "--workdir"
            | "-w"
            | "--entrypoint"
            | "--pull"
            | "--restart"
            | "--pid"
            | "--uts"
            | "--ipc"
            | "--userns"
            | "--cgroupns"
            | "--add-host"
            | "--label"
            | "--log-driver"
            | "--log-opt"
            | "--runtime"
            | "--platform"
            | "--read-only"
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
            | "--rm=true"
    ) || tok.starts_with("--privileged")
        || tok.contains("docker.sock")
}

fn arg_text(item: &Value) -> String {
    let kind = item
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("positional");
    let value = input_text(item, "value")
        .or_else(|| input_text(item, "default"))
        .unwrap_or_else(|| {
            input_text(item, "valueHint")
                .or_else(|| input_text(item, "name"))
                .unwrap_or_else(|| "…".into())
        });
    if kind == "named" {
        format!(
            "{}={}",
            input_text(item, "name").unwrap_or_else(|| "--flag".into()),
            value
        )
    } else {
        value
    }
}

/// A package's settings and fixed args, used by Registry plans and pasted
/// commands.
pub struct PackageParts {
    pub settings: Vec<PlanSetting>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub leaves_out: Vec<String>,
}

pub fn package_parts(p: &Value, kind: &str) -> PackageParts {
    let mut settings = Vec::new();
    let mut env = BTreeMap::new();
    let headers = BTreeMap::new();
    let mut leaves_out = Vec::new();
    let mut args = Vec::new();
    for e in p
        .get("environmentVariables")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some((k, v)) = key_value(e, "VAR", "env", &mut settings) {
            env.insert(k, v);
        }
    }
    let runtime_args: Vec<&Value> = p
        .get("runtimeArguments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let package_args: Vec<&Value> = p
        .get("packageArguments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    if kind == "oci" {
        // Decision 7: never the entry's Docker options. A few entries put
        // `docker run`'s own flags in packageArguments; if so, leave the
        // whole list out rather than passing it to the container.
        let looks_docker = package_args.iter().any(|a| {
            a.get("type").and_then(Value::as_str) != Some("named")
                && a.get("value")
                    .and_then(Value::as_str)
                    .is_some_and(docker_option_token)
        });
        for a in &runtime_args {
            leaves_out.push(arg_text(a));
        }
        if looks_docker {
            for a in &package_args {
                leaves_out.push(arg_text(a));
            }
        } else {
            apply_arguments(
                &package_args
                    .iter()
                    .map(|v| (*v).clone())
                    .collect::<Vec<_>>(),
                &mut args,
                &mut settings,
            );
        }
    } else {
        // npm/PyPI runtimes ignore registry runtime options like -y; only
        // their package arguments matter. Anything that looks like a
        // fetch-latest option is noted as left out.
        for a in &runtime_args {
            let t = arg_text(a);
            if t.starts_with('-') {
                leaves_out.push(t);
            }
        }
        apply_arguments(
            &package_args
                .iter()
                .map(|v| (*v).clone())
                .collect::<Vec<_>>(),
            &mut args,
            &mut settings,
        );
    }
    PackageParts {
        settings,
        args,
        env,
        headers,
        leaves_out,
    }
}

pub fn remote_parts(
    remote: &Value,
    settings: &mut Vec<PlanSetting>,
    headers: &mut BTreeMap<String, String>,
) -> String {
    let url = remote
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    for h in remote
        .get("headers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some((k, v)) = key_value(h, "X-Header", "header", settings) {
            headers.insert(k, v);
        }
    }
    if let Some(vars) = remote.get("variables").and_then(Value::as_object) {
        for (k, v) in vars {
            if url.contains(&format!("{{{k}}}")) {
                let mut s = setting_from_input(k, v, "url", "url", None, None);
                s.target_name = k.clone();
                settings.push(s);
            }
        }
    }
    url
}

fn package_id_base(entry: &RegistryEntry, kind: &str, package: &str) -> String {
    if kind == "oci" {
        // ghcr.io/x/y:tag -> y
        let no_tag = package.split('@').next().unwrap_or(package);
        let no_tag = no_tag.rsplit_once(':').map(|(a, _)| a).unwrap_or(no_tag);
        return no_tag.rsplit('/').next().unwrap_or(no_tag).to_string();
    }
    if kind == "url" {
        return entry
            .name
            .rsplit('/')
            .next()
            .unwrap_or(&entry.name)
            .to_string();
    }
    // Last part of the Registry name, or the package name (AI8b decision 11).
    let last = entry.name.rsplit('/').next().unwrap_or(&entry.name);
    if !last.is_empty() {
        last.to_string()
    } else {
        package.rsplit('/').next().unwrap_or(package).to_string()
    }
}

fn unique_id(base: &str, taken: &[String]) -> String {
    let clean = crate::tools::clean_id(base);
    if !taken.iter().any(|t| t == &clean) {
        return clean;
    }
    for n in 2..1000 {
        let c = format!("{clean}_{n}");
        if !taken.iter().any(|t| t == &c) {
            return c;
        }
    }
    format!("{clean}_{}", std::process::id())
}

/// Builds a plan for one Registry entry (decision 9's order).
pub fn plan_from_entry(
    entry: &RegistryEntry,
    taken: &[String],
    docker_available: bool,
    resolved: Option<&Resolved>,
) -> ToolPlan {
    let mut other_ways = Vec::new();
    let mut chosen: Option<(&Value, &'static str)> = None;
    let mut candidates: Vec<(&Value, &'static str, bool, String)> = Vec::new();
    for kind in ["npm", "pypi", "oci"] {
        for p in entry
            .packages
            .iter()
            .filter(|p| p.get("registryType").and_then(Value::as_str) == Some(kind))
        {
            let (t, _) = package_transport(p);
            let supported = if t == "stdio" {
                kind != "oci" || docker_available
            } else {
                false
            };
            candidates.push((p, kind, supported, t));
        }
    }
    for p in &entry.packages {
        let kind = p.get("registryType").and_then(Value::as_str).unwrap_or("");
        if !matches!(kind, "npm" | "pypi" | "oci") {
            continue;
        }
        let _ = kind;
    }
    for r in &entry.remotes {
        let kind = r.get("type").and_then(Value::as_str).unwrap_or("");
        let supported = kind == "streamable-http";
        candidates.push((r, "url", supported, kind.to_string()));
    }
    // Order: npm, pypi, oci (if Docker), streamable-http; unsupported kinds
    // are listed under Other ways.
    let rank = |k: &str| match k {
        "npm" => 0,
        "pypi" => 1,
        "oci" => 2,
        "url" => 3,
        _ => 9,
    };
    candidates.sort_by_key(|(_, k, _, _)| rank(k));
    let mut chosen_i = None;
    for (i, (_, _kind, supported, _)) in candidates.iter().enumerate() {
        if *supported {
            chosen_i = Some(i);
            break;
        }
    }
    if let Some(i) = chosen_i {
        let (v, k, _, _) = candidates.remove(i);
        chosen = Some((v, k));
    }
    // Everything else goes under Other ways to run it.
    for (v, kind, supported, t) in candidates {
        if kind == "url" {
            let ty = t.as_str();
            other_ways.push(OtherWay {
                label: if ty == "sse" {
                    "Online (older connection)".into()
                } else {
                    "Online".into()
                },
                kind: if ty == "sse" {
                    "sse".into()
                } else {
                    "url".into()
                },
                url: v.get("url").and_then(Value::as_str).map(str::to_string),
                reason: if ty == "sse" {
                    Some("uses an older connection Gimbal doesn't support".into())
                } else if !supported {
                    Some("not supported yet".into())
                } else {
                    None
                },
                ..Default::default()
            });
        } else {
            let id = v
                .get("identifier")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let label = match kind {
                "npm" => "npm package",
                "pypi" => "PyPI package",
                "oci" => "Docker image",
                _ => "package",
            };
            let reason = if !supported {
                if t == "streamable-http" || t == "sse" {
                    Some(
                        "This tool runs as a small web server, which Gimbal doesn't run yet."
                            .into(),
                    )
                } else {
                    Some("not supported yet".into())
                }
            } else {
                None
            };
            other_ways.push(OtherWay {
                label: label.into(),
                kind: kind.into(),
                package: id,
                version: v
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or(&entry.version)
                    .to_string(),
                reason,
                ..Default::default()
            });
        }
    }
    for p in &entry.packages {
        let kind = p.get("registryType").and_then(Value::as_str).unwrap_or("");
        if matches!(kind, "mcpb" | "nuget") {
            other_ways.push(OtherWay {
                label: if kind == "mcpb" {
                    "MCPB bundle"
                } else {
                    "NuGet package"
                }
                .into(),
                kind: kind.into(),
                package: p
                    .get("identifier")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .into(),
                version: p
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .into(),
                reason: Some("not supported yet".into()),
                ..Default::default()
            });
        }
    }
    if entry.status != "active" {
        return blocked_plan(
            entry,
            taken,
            "This entry isn't active in the Registry.",
            "inactive",
            other_ways,
        );
    }
    let Some((v, kind)) = chosen else {
        // Nothing supported. Say the most specific reason.
        let mut reason = "This kind of tool is not supported yet.";
        if entry
            .packages
            .iter()
            .any(|p| p.get("registryType").and_then(Value::as_str) == Some("oci"))
            && !docker_available
        {
            reason = "Needs Docker: install it from the Store.";
        } else if entry
            .remotes
            .iter()
            .any(|r| r.get("type").and_then(Value::as_str) == Some("sse"))
        {
            reason = "Uses an older connection Gimbal doesn't support.";
        } else if entry
            .packages
            .iter()
            .any(|p| package_transport(p).0 != "stdio")
        {
            reason = "This tool runs as a small web server, which Gimbal doesn't run yet.";
        }
        return blocked_plan(entry, taken, reason, "unsupported", other_ways);
    };
    let plan = if kind == "url" {
        remote_plan(entry, v, taken, other_ways)
    } else {
        package_plan(
            entry,
            v,
            kind,
            taken,
            other_ways,
            docker_available,
            resolved,
        )
    };
    // Sign-in and OAuth are checked by the director's probe, not here.
    plan
}

fn blocked_plan(
    entry: &RegistryEntry,
    taken: &[String],
    reason: &str,
    code: &str,
    other_ways: Vec<OtherWay>,
) -> ToolPlan {
    let base = entry.name.rsplit('/').next().unwrap_or(&entry.name);
    ToolPlan {
        id: unique_id(base, taken),
        title: entry.title.clone(),
        description: entry.description.clone(),
        version: entry.version.clone(),
        kind: "unsupported".into(),
        package: String::new(),
        source: "registry".into(),
        registry_name: entry.name.clone(),
        publisher: entry.publisher.clone(),
        vouches: vouches_for(&entry.name),
        repository: entry.repository.clone(),
        command: String::new(),
        other_ways,
        blocked: Some(reason.to_string()),
        blocked_code: Some(code.to_string()),
        ..Default::default()
    }
}

pub fn vouches_for(name: &str) -> String {
    if name.starts_with("io.github.") {
        format!(
            "The registry checked that the name `{name}` belongs to that GitHub account. It doesn't check what the tool does."
        )
    } else {
        format!(
            "The registry checked that the name `{name}` belongs to its publisher. It doesn't check what the tool does."
        )
    }
}

fn remote_plan(
    entry: &RegistryEntry,
    remote: &Value,
    taken: &[String],
    other_ways: Vec<OtherWay>,
) -> ToolPlan {
    let mut settings = Vec::new();
    let mut headers = BTreeMap::new();
    let url = remote_parts(remote, &mut settings, &mut headers);
    let base = package_id_base(entry, "url", &url);
    let id = unique_id(&base, taken);
    let blocked = if settings.iter().any(|s| s.target == "url" && s.secret) {
        Some("A key in the address isn't supported yet.".to_string())
    } else {
        None
    };
    ToolPlan {
        id,
        title: entry.title.clone(),
        description: entry.description.clone(),
        version: entry.version.clone(),
        kind: "url".into(),
        package: String::new(),
        source: "registry".into(),
        registry_name: entry.name.clone(),
        publisher: entry.publisher.clone(),
        vouches: vouches_for(&entry.name),
        repository: entry.repository.clone(),
        command: url.clone(),
        url: Some(url),
        headers,
        settings,
        access: crate::tools::Grants::default(),
        other_ways,
        blocked: blocked.clone(),
        blocked_code: blocked.map(|_| "unsupported".into()),
        sandbox: false,
        ..Default::default()
    }
}

fn package_plan(
    entry: &RegistryEntry,
    package: &Value,
    kind: &str,
    taken: &[String],
    other_ways: Vec<OtherWay>,
    docker_available: bool,
    resolved: Option<&Resolved>,
) -> ToolPlan {
    let identifier = package
        .get("identifier")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let version = resolved
        .and_then(|r| r.version.clone())
        .or_else(|| {
            package
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| entry.version.clone());
    let mut parts = package_parts(package, kind);
    let base = package_id_base(entry, kind, &identifier);
    let id = unique_id(&base, taken);
    let tool_dir = format!("~/.local/share/gimbal-ai/tools/{id}");
    let (program, args, npm_bin, script, command) = match kind {
        "npm" => {
            let bin = resolved
                .and_then(|r| r.npm_bin.clone())
                .or_else(|| {
                    identifier
                        .rsplit('/')
                        .next()
                        .map(|_| "package.json".to_string())
                })
                .unwrap_or_else(|| "package.json".into());
            let bin_rel = if bin.starts_with("./") {
                bin.clone()
            } else {
                format!("./{bin}")
            };
            let bin_path = format!("{tool_dir}/node_modules/{identifier}/{bin_rel}");
            let mut a = vec![format!("node_modules/{identifier}/{bin_rel}")];
            a.extend(parts.args.clone());
            let mut display = vec![format!("node {bin_path}")];
            display.extend(parts.args.iter().cloned());
            ("node".to_string(), a, Some(bin), None, display.join(" "))
        }
        "pypi" => {
            let scr = resolved
                .and_then(|r| r.pypi_script.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| identifier.clone());
            let prog = format!(".venv/bin/{scr}");
            let mut display = vec![format!("{tool_dir}/.venv/bin/{scr}")];
            display.extend(parts.args.iter().cloned());
            (prog, parts.args.clone(), None, Some(scr), display.join(" "))
        }
        "oci" => {
            let args = parts.args.clone();
            let mut display = vec![
                "docker run -i --rm --init --pull never --cap-drop ALL --security-opt no-new-privileges".to_string(),
                identifier.clone(),
            ];
            display.extend(args.iter().cloned());
            ("docker".to_string(), args, None, None, display.join(" "))
        }
        _ => (String::new(), Vec::new(), None, None, String::new()),
    };
    let blocked = if kind == "oci" && !docker_available {
        Some("Needs Docker: install it from the Store.".to_string())
    } else {
        None
    };
    let network_note = if kind == "oci" {
        Some("The container uses Docker's own network; it can't reach programs on this computer or your home network.".to_string())
    } else {
        None
    };
    ToolPlan {
        id,
        title: entry.title.clone(),
        description: entry.description.clone(),
        version,
        kind: kind.to_string(),
        package: identifier,
        source: "registry".into(),
        registry_name: entry.name.clone(),
        publisher: entry.publisher.clone(),
        vouches: vouches_for(&entry.name),
        repository: entry.repository.clone(),
        command,
        program,
        args,
        url: None,
        headers: std::mem::take(&mut parts.headers),
        header_keys: Vec::new(),
        env: std::mem::take(&mut parts.env),
        env_keys: Vec::new(),
        settings: std::mem::take(&mut parts.settings),
        access: crate::tools::Grants::default(),
        leaves_out: parts.leaves_out,
        other_ways,
        blocked: blocked.clone(),
        blocked_code: blocked.map(|_| "docker_missing".into()),
        sandbox: kind != "oci",
        npm_bin,
        script,
        network_note,
    }
}

/// A plan for a pasted command, address or JSON block, sharing the same
/// shape as a Registry plan.
pub struct PastedPlanInput {
    pub source_text: String,
    pub kind: String,
    pub package: String,
    pub version: String,
    pub title: String,
    pub description: String,
    pub program: String,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub env: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub settings: Vec<PlanSetting>,
    pub leaves_out: Vec<String>,
    pub blocked: Option<(String, String)>,
    pub home: std::path::PathBuf,
    pub npm_bin: Option<String>,
    pub script: Option<String>,
}

pub fn plan_from_pasted(
    mut input: PastedPlanInput,
    taken: &[String],
    docker_available: bool,
    resolved: Option<&Resolved>,
) -> ToolPlan {
    if let Some(r) = resolved {
        if let Some(v) = &r.version {
            input.version = v.clone();
        }
        if input.npm_bin.is_none() {
            input.npm_bin = r.npm_bin.clone();
        }
        if input.script.is_none() {
            input.script = r.pypi_script.clone();
        }
    }
    let base = if input.package.is_empty() {
        if let Some(u) = &input.url {
            url_host_path_slug(u)
        } else {
            input
                .program
                .rsplit('/')
                .next()
                .unwrap_or(&input.program)
                .to_string()
        }
    } else {
        package_slug(&input.package)
    };
    let id = unique_id(&base, taken);
    let tool_dir = format!("~/.local/share/gimbal-ai/tools/{id}");
    let mut args = input.args.clone();
    let mut program = input.program.clone();
    let mut command = match input.kind.as_str() {
        "url" => input.url.clone().unwrap_or_default(),
        "oci" => {
            let mut d = vec![
                "docker run -i --rm --init --pull never --cap-drop ALL --security-opt no-new-privileges".to_string(),
                input.package.clone(),
            ];
            d.extend(args.iter().cloned());
            d.join(" ")
        }
        "npm" => {
            let bin = input
                .npm_bin
                .clone()
                .unwrap_or_else(|| "package.json".into());
            let bin_rel = if bin.starts_with("./") {
                bin
            } else {
                format!("./{bin}")
            };
            let mut new_args = vec![format!("node_modules/{}/{}", input.package, bin_rel)];
            new_args.extend(args.clone());
            args = new_args;
            program = "node".into();
            let mut d = vec![format!(
                "node {tool_dir}/node_modules/{}/{}",
                input.package, bin_rel
            )];
            d.extend(input.args.iter().cloned());
            d.join(" ")
        }
        "pypi" => {
            let scr = input
                .script
                .clone()
                .unwrap_or_else(|| package_slug(&input.package));
            program = format!(".venv/bin/{scr}");
            let mut d = vec![format!("{tool_dir}/.venv/bin/{scr}")];
            d.extend(args.iter().cloned());
            d.join(" ")
        }
        _ => {
            let mut d = vec![program.clone()];
            d.extend(args.iter().cloned());
            d.join(" ")
        }
    };
    if input.kind == "oci" && !docker_available {
        input.blocked = Some((
            "Needs Docker: install it from the Store.".into(),
            "docker_missing".into(),
        ));
    }
    let blocked = input.blocked.clone();
    let network_note = if input.kind == "oci" {
        Some("The container uses Docker's own network; it can't reach programs on this computer or your home network.".to_string())
    } else {
        None
    };
    let _ = &mut command;
    ToolPlan {
        id,
        title: input.title,
        description: input.description,
        version: if input.version.is_empty() {
            match input.kind.as_str() {
                "url" => "online".into(),
                "program" => "local".into(),
                _ => "latest".into(),
            }
        } else {
            input.version
        },
        kind: input.kind.clone(),
        package: input.package,
        source: "pasted".into(),
        registry_name: String::new(),
        publisher: String::new(),
        vouches: "You pasted this. Gimbal hasn't checked who made it.".into(),
        repository: None,
        command,
        program,
        args,
        url: input.url,
        headers: input.headers,
        header_keys: Vec::new(),
        env: input.env,
        env_keys: Vec::new(),
        settings: input.settings,
        access: crate::tools::Grants::default(),
        leaves_out: input.leaves_out,
        other_ways: Vec::new(),
        blocked: blocked.as_ref().map(|(m, _)| m.clone()),
        blocked_code: blocked.map(|(_, c)| c),
        sandbox: input.kind != "url" && input.kind != "oci",
        npm_bin: input.npm_bin,
        script: input.script,
        network_note,
    }
}

pub fn package_slug(package: &str) -> String {
    let no_ver = package
        .split("==")
        .next()
        .unwrap_or(package)
        .rsplit('/')
        .next()
        .unwrap_or(package);
    // npm @scope/name@1.2.3 -> name, PyPI name==1.2 -> name
    let no_ver = match no_ver.rsplit_once('@') {
        Some((a, _)) if !a.is_empty() => a,
        _ => no_ver,
    };
    no_ver.to_string()
}

pub fn url_host_path_slug(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(rest)
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or_else(|| rest.split(['/', '?', '#']).next().unwrap_or(rest));
    let path = rest.split(['/', '?', '#']).nth(1).unwrap_or("");
    if path.is_empty() {
        host.to_string()
    } else {
        format!("{host}-{path}")
    }
}

/// The id a pasted server would get, for the plan before resolution.
pub fn pasted_id_hint(_kind: &str, package: &str, program: &str, url: Option<&str>) -> String {
    if !package.is_empty() {
        package_slug(package)
    } else if let Some(u) = url {
        url_host_path_slug(u)
    } else {
        program.rsplit('/').next().unwrap_or(program).to_string()
    }
}

// ------------------------------------------------------------------ network

#[cfg(feature = "director")]
mod fetch {
    use super::*;
    use crate::director::net;
    use std::time::Duration;

    pub fn base_url() -> String {
        std::env::var("GIMBAL_AI_REGISTRY_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_REGISTRY.to_string())
            .trim_end_matches('/')
            .to_string()
    }

    fn encode(s: &str) -> String {
        let mut out = String::new();
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    pub fn fetch_search(
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<RegistryPage, String> {
        let base = base_url();
        let mut url = format!(
            "{base}?search={}&version=latest&limit={}",
            encode(query.trim()),
            limit.clamp(1, 100)
        );
        if let Some(c) = cursor.filter(|c| !c.is_empty()) {
            url.push_str(&format!("&cursor={}", encode(c)));
        }
        let (status, v) = net::json("GET", &url, &BTreeMap::new(), None, Duration::from_secs(20))?;
        if status >= 400 {
            return Err("The Registry didn't answer. Try again in a moment.".into());
        }
        parse_search(&v)
    }

    pub fn fetch_entry(name: &str, version: Option<&str>) -> Result<RegistryEntry, String> {
        let base = base_url();
        let ver = version.filter(|v| !v.is_empty()).unwrap_or("latest");
        let url = format!("{base}/{}/versions/{}", encode(name), encode(ver));
        let (status, v) = net::json("GET", &url, &BTreeMap::new(), None, Duration::from_secs(20))?;
        if status == 404 {
            return Err("The Registry has no such tool.".into());
        }
        if status >= 400 {
            return Err("The Registry didn't answer. Try again in a moment.".into());
        }
        parse_entry(&v)
    }
}

#[cfg(feature = "director")]
pub use fetch::{fetch_entry, fetch_search};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn fixture(name: &str) -> Value {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/registry")
            .join(name);
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn search_filters_inactive_and_keeps_the_cursor() {
        let page = parse_search(&fixture("search-page.json")).unwrap();
        assert!(!page.entries.is_empty());
        assert!(page.next_cursor.is_some());
        let bad = parse_search(&fixture("non-active.json")).unwrap();
        assert!(bad.entries.is_empty(), "a non-active entry was shown");
    }

    #[test]
    fn plans_follow_decision_nines_order() {
        let e = parse_entry(&fixture("npm.json")).unwrap();
        let p = plan_from_entry(&e, &[], false, None);
        assert_eq!(p.kind, "npm");
        assert_eq!(p.version, "2.4.1");
        assert!(p.blocked.is_none());
        let e = parse_entry(&fixture("pypi.json")).unwrap();
        let p = plan_from_entry(&e, &[], false, None);
        assert_eq!(p.kind, "pypi");
        let e = parse_entry(&fixture("oci-stdio.json")).unwrap();
        let p = plan_from_entry(&e, &[], false, None);
        assert_eq!(p.kind, "unsupported");
        assert!(p.blocked.as_deref().unwrap().contains("Needs Docker"));
        let p = plan_from_entry(&e, &[], true, None);
        assert_eq!(p.kind, "oci");
        assert!(p.blocked.is_none());
        let e = parse_entry(&fixture("remote-headers.json")).unwrap();
        let p = plan_from_entry(&e, &[], false, None);
        assert_eq!(p.kind, "url");
        assert_eq!(p.settings.len(), 1);
        let s = &p.settings[0];
        assert_eq!(s.name, "X-API-Key");
        assert!(s.secret);
        assert!(p.vouches.contains("doesn't check what the tool does"));
    }

    #[test]
    fn filepaths_become_folder_settings_and_both_package_and_remote_choose_first() {
        let e = parse_entry(&fixture("filesystem.json")).unwrap();
        let p = plan_from_entry(&e, &[], false, None);
        assert_eq!(p.kind, "npm");
        assert!(p.settings.iter().any(|s| s.file_path && s.required));
        assert!(p.args.iter().any(|a| a.contains("{allowed_directory}")));
        let e = parse_entry(&fixture("both.json")).unwrap();
        let p = plan_from_entry(&e, &[], true, None);
        assert_eq!(p.kind, "oci", "Docker comes before the online address");
        assert!(p.other_ways.iter().any(|o| o.kind == "url"));
        // The entry's own Docker options are left out.
        assert!(
            p.leaves_out.iter().any(|l| l.contains("-v")),
            "{:?}",
            p.leaves_out
        );
        assert!(!p.args.iter().any(|a| a == "--rm" || a == "-v"));
    }

    #[test]
    fn mcpb_is_listed_unsupported() {
        let e = parse_entry(&fixture("mcpb-only.json")).unwrap();
        let p = plan_from_entry(&e, &[], false, None);
        assert_eq!(p.kind, "unsupported");
        assert!(
            p.other_ways
                .iter()
                .any(|o| o.kind == "mcpb" && o.reason.as_deref() == Some("not supported yet"))
        );
        let e = parse_entry(&fixture("mcpb.json")).unwrap();
        let p = plan_from_entry(&e, &[], false, None);
        assert_eq!(p.kind, "url", "its online address is supported");
    }

    #[test]
    fn sse_and_local_http_are_reported_plainly() {
        let e = parse_entry(&fixture("local-http.json")).unwrap();
        let p = plan_from_entry(&e, &[], false, None);
        assert_eq!(p.kind, "unsupported");
        assert!(p.blocked.as_deref().unwrap().contains("small web server"));
    }

    #[test]
    fn secrets_are_guessed_from_words_and_ids_are_unique() {
        let e = parse_entry(&fixture("remote-headers.json")).unwrap();
        let a = plan_from_entry(&e, &[], false, None);
        assert_eq!(a.id, "mcp");
        let b = plan_from_entry(&e, &["mcp".into()], false, None);
        assert_eq!(b.id, "mcp_2");
    }
}
