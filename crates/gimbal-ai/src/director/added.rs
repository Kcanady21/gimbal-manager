// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8b's Add a tool… in the director: the Registry, plans, pinned installs,
//! updates, settings changes, remove, and progress events.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Director, Fail};
use crate::tools::install::{self, Pin};
use crate::tools::plan::{self, ToolPlan};
use crate::tools::registry::{self, Resolved};
use crate::tools::{self, Added, Grants, Tools};

fn fail(message: impl Into<String>) -> Fail {
    Fail::new(400, "tool", message)
}

fn values_of(params: &Value) -> BTreeMap<String, String> {
    params
        .get("values")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| match v {
                    Value::String(s) => Some((k.clone(), s.clone())),
                    Value::Number(n) => Some((k.clone(), n.to_string())),
                    Value::Bool(b) => Some((k.clone(), b.to_string())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn grants_of(params: &Value, plan: &ToolPlan) -> Result<Grants, Fail> {
    match params.get("grants") {
        Some(v) if !v.is_null() => serde_json::from_value::<Grants>(v.clone())
            .map_err(|_| fail("The access choices weren't readable.")),
        _ => Ok(plan.access.clone()),
    }
}

pub fn docker_available(dir: &Director) -> bool {
    install::docker_available(&dir.world.apps_json)
}

fn taken_ids(dir: &Director) -> Vec<String> {
    let cfg = dir.tools_config();
    cfg.added
        .iter()
        .map(|a| a.id.clone())
        .chain(cfg.shared.iter().map(|s| s.id.clone()))
        .collect()
}

/// Probes an online tool once for OAuth sign-in (401 with
/// `WWW-Authenticate: … resource_metadata`). Failures are ignored.
fn probe_sign_in(dir: &Director, plan: &mut ToolPlan) {
    let Some(url) = plan.url.clone() else { return };
    if plan.blocked.is_some() {
        return;
    }
    let mut headers = BTreeMap::new();
    headers.insert(
        "Accept".into(),
        "application/json, text/event-stream".into(),
    );
    headers.insert("Content-Type".into(), "application/json".into());
    headers.insert("MCP-Protocol-Version".into(), "2026-07-28".into());
    // The plan's fixed headers only; keys aren't known yet.
    for (k, v) in &plan.headers {
        headers.insert(k.clone(), v.clone());
    }
    let body = json!({
        "jsonrpc":"2.0","id":1,"method":"server/discover","params":{},
        "_meta": {
            "io.modelcontextprotocol/protocolVersion":"2026-07-28",
            "io.modelcontextprotocol/clientInfo":{"name":"gimbal-ai","version":env!("CARGO_PKG_VERSION")},
            "io.modelcontextprotocol/clientCapabilities":{}
        }
    });
    let _ = dir;
    if let Ok(reply) = super::net::request(
        "POST",
        &url,
        &headers,
        Some(&body.to_string()),
        Duration::from_secs(4),
    ) && reply.status == 401
    {
        let auth = reply
            .headers
            .get("www-authenticate")
            .cloned()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if auth.contains("resource_metadata") {
            plan.blocked =
                Some("This tool needs you to sign in, which Gimbal can't do yet.".into());
            plan.blocked_code = Some("sign_in".into());
        }
    }
}

fn resolve_for_plan(
    dir: &Director,
    kind: &str,
    package: &str,
    version: Option<&str>,
) -> Result<Resolved, String> {
    if kind == "oci" && !docker_available(dir) {
        return Ok(Resolved::default());
    }
    match install::resolve_package(kind, package, version) {
        Ok(r) => Ok(r),
        Err(e) => {
            if version.is_none() && matches!(kind, "npm" | "pypi") {
                Err(e)
            } else {
                Ok(Resolved::default())
            }
        }
    }
}

/// `tools.plan {registry: {name, version?}} | {pasted: TEXT}`.
pub fn plan(dir: &Arc<Director>, params: &Value) -> Result<Value, Fail> {
    let taken = taken_ids(dir);
    let docker = docker_available(dir);
    if let Some(pasted) = params.get("pasted").and_then(Value::as_str) {
        let mut p = tools::paste::plan(pasted, &taken, docker, &dir.world.dirs.home, None);
        if p.blocked.is_none() && matches!(p.kind.as_str(), "npm" | "pypi" | "oci") {
            let pinned = if p.version.is_empty() || p.version == "latest" {
                None
            } else {
                Some(p.version.as_str())
            };
            match resolve_for_plan(dir, &p.kind, &p.package, pinned) {
                Ok(res)
                    if res.version.is_some()
                        || res.npm_bin.is_some()
                        || res.pypi_script.is_some() =>
                {
                    let again = tools::paste::plan(
                        pasted,
                        &taken,
                        docker,
                        &dir.world.dirs.home,
                        Some(&res),
                    );
                    p = again;
                }
                Err(e) => {
                    return Err(fail(format!(
                        "Gimbal couldn't find out which version of {} is current: {e}",
                        p.package
                    )));
                }
                _ => {}
            }
        }
        if p.kind == "url" {
            probe_sign_in(dir, &mut p);
        }
        plan::annotate_local_notes(&mut p);
        return serde_json::to_value(p).map_err(|e| fail(e.to_string()));
    }
    let reg = params
        .get("registry")
        .or_else(|| params.get("registry_name").map(|_| params))
        .ok_or_else(|| fail("tools.plan needs a registry entry or pasted text."))?;
    let name = reg
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| fail("The Registry entry needs a name."))?;
    let version = reg.get("version").and_then(Value::as_str);
    let entry = registry::fetch_entry(name, version).map_err(fail)?;
    let mut p = registry::plan_from_entry(&entry, &taken, docker, None);
    if p.blocked.is_none() && matches!(p.kind.as_str(), "npm" | "pypi") {
        let ver = if p.version.is_empty() || p.version == "latest" {
            None
        } else {
            Some(p.version.as_str())
        };
        if let Ok(res) = resolve_for_plan(dir, &p.kind, &p.package, ver)
            && (res.version.is_some() || res.npm_bin.is_some() || res.pypi_script.is_some())
        {
            p = registry::plan_from_entry(&entry, &taken, docker, Some(&res));
        }
    }
    if p.kind == "url" {
        probe_sign_in(dir, &mut p);
    }
    plan::annotate_local_notes(&mut p);
    serde_json::to_value(p).map_err(|e| fail(e.to_string()))
}

/// `tools.registry {query, cursor}` → short entries.
pub fn registry(dir: &Arc<Director>, params: &Value) -> Result<Value, Fail> {
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let cursor = params
        .get("cursor")
        .and_then(Value::as_str)
        .map(str::to_string);
    let _ = dir;
    let page = registry::fetch_search(&query, cursor.as_deref(), 20).map_err(fail)?;
    let entries: Vec<Value> = page.entries.iter().map(registry::short).collect();
    Ok(json!({
        "entries": entries,
        "next_cursor": page.next_cursor,
        "count": page.count,
    }))
}

fn grants_fields(grants: &Grants) -> Vec<(&'static str, String)> {
    let writes = grants.folders.iter().filter(|f| f.write).count();
    vec![
        ("folders", grants.folders.len().to_string()),
        ("folders_write", writes.to_string()),
        ("desktop", grants.desktop.to_string()),
        ("local_network", grants.local_network.to_string()),
    ]
}

fn log_tool(dir: &Director, kind: &str, added: &Added) {
    let mut fields: Vec<(&str, String)> = vec![
        ("id", added.id.clone()),
        ("kind", added.kind.clone()),
        ("version", added.version.clone()),
    ];
    for (k, v) in grants_fields(&added.grants) {
        fields.push((k, v));
    }
    dir.log(kind, &fields);
}

fn other_uses_digest(dir: &Director, exclude: &str, digest: &str) -> bool {
    let cfg = dir.tools_config();
    cfg.added.iter().any(|a| {
        if a.id == exclude || a.kind != "oci" {
            return false;
        }
        let p = dir.world.dirs.added_tool(&a.id);
        install::load_pin(&p)
            .and_then(|p| p.docker_digest)
            .is_some_and(|d| d == digest)
    })
}

fn lines_of(message: &str) -> (String, Vec<String>) {
    let mut it = message.lines();
    let first = it.next().unwrap_or("Install failed.").to_string();
    let mut rest: Vec<String> = it.map(str::to_string).collect();
    if rest.len() > 50 {
        rest = rest.split_off(rest.len() - 50);
    }
    (first, rest)
}

fn check_grants(dir: &Director, grants: &Grants) -> Result<(), Fail> {
    for f in &grants.folders {
        if tools::grant_refused(&f.path, &dir.world.dirs.runtime) {
            return Err(fail(tools::GRANT_REFUSED_MESSAGE));
        }
        if !std::path::Path::new(&f.path).is_dir() {
            return Err(fail(format!("The folder {} isn't there.", f.path)));
        }
    }
    Ok(())
}

/// `tools.add {plan, values, grants}` and `tools.update {id, plan, values,
/// grants}`: start a job, emit progress lines, then done or failed.
pub fn add_job(dir: &Arc<Director>, params: &Value, update: bool) -> Result<Value, Fail> {
    let mut plan: ToolPlan = params
        .get("plan")
        .cloned()
        .ok_or_else(|| fail("tools.add needs a plan."))
        .and_then(|v| {
            serde_json::from_value(v).map_err(|e| fail(format!("The plan wasn't readable: {e}")))
        })?;
    if let Some(blocked) = &plan.blocked {
        return Err(fail(blocked.clone()));
    }
    let values = values_of(params);
    let grants = grants_of(params, &plan)?;
    check_grants(dir, &grants)?;
    let cfg = dir.tools_config();
    let mut id = if update {
        params
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| fail("tools.update needs an id."))?
            .to_string()
    } else {
        if plan.id.is_empty() {
            return Err(fail("The plan has no id."));
        }
        let clean = tools::clean_id(&plan.id);
        if cfg.added.iter().any(|a| a.id == clean) || cfg.shared.iter().any(|s| s.id == clean) {
            cfg.unique_id(&clean)
        } else {
            clean
        }
    };
    plan.id = id.clone();
    if update && cfg.added_named(&id).is_none() {
        return Err(fail("There's no such added tool."));
    }
    let present: BTreeSet<String> = plan
        .settings
        .iter()
        .filter(|s| s.secret && dir.tool_key(&id, &s.name).is_some())
        .map(|s| s.name.clone())
        .collect();
    let applied =
        plan::apply_values_keyed(&plan, &values, Some(grants), Some(&present)).map_err(fail)?;
    let mut added = plan::into_added(&plan, &id, applied);
    let old_pin = if update {
        install::load_pin(&dir.world.dirs.added_tool(&id))
    } else {
        None
    };
    let old_added = cfg.added_named(&id).cloned();
    let job = dir.next_tool_job();
    let progress = if update {
        "tools.update.progress"
    } else {
        "tools.add.progress"
    };
    let done = if update {
        "tools.update.done"
    } else {
        "tools.add.done"
    };
    let failed = if update {
        "tools.update.failed"
    } else {
        "tools.add.failed"
    };
    let d = dir.clone();
    let dirs = dir.world.dirs.clone();
    let tool_dir = if update {
        dirs.added_tools_root()
            .join(format!(".{id}.new-{}", std::process::id()))
    } else {
        dirs.added_tool(&id)
    };
    let _ = &mut id;
    std::thread::spawn(move || {
        let mut on_line = |line: &str| {
            d.emit(json!({
                "event": progress, "job": job, "id": added.id,
                "line": line,
            }));
        };
        let installed = install::install(
            &dirs,
            &added.id,
            &plan,
            &added,
            &tool_dir,
            &values,
            &mut on_line,
        );
        match installed {
            Err(message) => {
                let (first, lines) = lines_of(&message);
                d.log(
                    "tool-install-failed",
                    &[
                        ("id", added.id.clone()),
                        ("kind", added.kind.clone()),
                        ("version", added.version.clone()),
                        ("reason", first.clone()),
                    ],
                );
                let _ = std::fs::remove_dir_all(&tool_dir);
                if update {
                    // The old tool and its folder stay.
                }
                d.emit(json!({
                    "event": failed, "job": job, "id": added.id,
                    "message": message, "lines": lines,
                }));
            }
            Ok(pin) => {
                // The installer may have found the real bin or console
                // script; use what it recorded. `tools.json` keeps the
                // director's own copy of the pin (AI8b r1, F1).
                added.version = pin.version.clone();
                added.pin = pin.pin.clone();
                if !pin.command.is_empty() {
                    added.command = pin.command.clone();
                }
                added.args = pin.args.clone();
                if update {
                    let old_dir = dirs.added_tool(&added.id);
                    let backup = dirs.added_tools_root().join(format!(
                        ".{}.old-{}",
                        added.id,
                        std::process::id()
                    ));
                    let _ = std::fs::remove_dir_all(&backup);
                    let had_old = old_dir.exists();
                    if had_old && let Err(e) = std::fs::rename(&old_dir, &backup) {
                        d.emit(json!({"event": failed, "job": job, "id": added.id,
                            "message": format!("Couldn't swap the new version in ({e})."), "lines": []}));
                        return;
                    }
                    if let Err(e) = std::fs::rename(&tool_dir, &old_dir) {
                        if had_old {
                            let _ = std::fs::rename(&backup, &old_dir);
                        }
                        d.emit(json!({"event": failed, "job": job, "id": added.id,
                            "message": format!("Couldn't swap the new version in ({e})."), "lines": []}));
                        return;
                    }
                    if had_old {
                        let _ = std::fs::remove_dir_all(&backup);
                    }
                }
                // tools.json under its lock.
                let mut removed_keys: Vec<String> = Vec::new();
                let saved = Tools::update(&dirs.tools(), |t| {
                    if let Some(old) = t.added.iter().find(|a| a.id == added.id) {
                        for k in old.env_keys.iter().chain(old.header_keys.iter()) {
                            if !added.env_keys.contains(k)
                                && !added.header_keys.contains(k)
                                && !removed_keys.contains(k)
                            {
                                removed_keys.push(k.clone());
                            }
                        }
                    }
                    t.added.retain(|a| a.id != added.id);
                    t.added.push(added.clone());
                    t.added.sort_by(|a, b| a.id.cmp(&b.id));
                });
                if let Err(e) = saved {
                    d.emit(json!({"event": failed, "job": job, "id": added.id,
                        "message": format!("Couldn't save the tool: {e}"), "lines": []}));
                    return;
                }
                d.forget_tool_keys(&added.id);
                super::mcp_client::stop(&d, &added.id);
                super::mcp_client::forget_tool_lists(&d, &added.id);
                // Old Docker image, when an update moved to another digest.
                if let (Some(old), Some(op)) = (old_added.as_ref(), old_pin.as_ref())
                    && old.kind == "oci"
                    && let Some(od) = &op.docker_digest
                    && let Some(new_pin) = install::load_pin(&dirs.added_tool(&added.id))
                    && new_pin.docker_digest.as_deref() != Some(od.as_str())
                {
                    let used = other_uses_digest(&d, &added.id, od);
                    let _ = install::remove_docker_image(&added.id, od, used, &mut |_| {});
                }
                log_tool(
                    &d,
                    if update { "tool-updated" } else { "tool-added" },
                    &added,
                );
                let tool_count =
                    super::mcp_client::tools_for_added(&d, &added, Duration::from_secs(30))
                        .map(|t| t.len())
                        .unwrap_or(0);
                d.emit(json!({
                    "event": done, "job": job, "id": added.id,
                    "tool_count": tool_count, "title": added.title,
                    "version": added.version, "removed_keys": removed_keys,
                }));
            }
        }
    });
    Ok(json!({"job": job, "id": id}))
}

fn build_plan_from_pin(added: &Added, pin: &Pin) -> ToolPlan {
    ToolPlan {
        id: added.id.clone(),
        title: added.title.clone(),
        description: String::new(),
        version: added.version.clone(),
        kind: added.kind.clone(),
        package: added.package.clone(),
        source: added.source.clone(),
        registry_name: added.registry_name.clone(),
        command: pin.command.clone(),
        program: pin.command.clone(),
        args: pin.args_template.clone(),
        url: pin.url.clone(),
        headers: pin.plan_headers.clone(),
        env: pin.plan_env.clone(),
        settings: pin.settings.clone(),
        access: added.grants.clone(),
        blocked: None,
        blocked_code: None,
        sandbox: added.kind != "url" && added.kind != "oci",
        ..Default::default()
    }
}

/// `tools.change {id, values, grants}`: settings and access after adding.
pub fn change(dir: &Arc<Director>, params: &Value) -> Result<Value, Fail> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| fail("tools.change needs an id."))?;
    let cfg = dir.tools_config();
    let old = cfg
        .added_named(id)
        .cloned()
        .ok_or_else(|| fail("There's no such added tool."))?;
    let tool_dir = dir.world.dirs.added_tool(id);
    let Some(mut pin) = install::load_pin(&tool_dir) else {
        return Err(fail("The tool's pin is missing."));
    };
    let values = values_of(params);
    let grants = match params.get("grants") {
        Some(v) if !v.is_null() => serde_json::from_value::<Grants>(v.clone())
            .map_err(|_| fail("The access choices weren't readable."))?,
        _ => old.grants.clone(),
    };
    check_grants(dir, &grants)?;
    let plan = build_plan_from_pin(&old, &pin);
    let present: BTreeSet<String> = plan
        .settings
        .iter()
        .filter(|s| s.secret && dir.tool_key(id, &s.name).is_some())
        .map(|s| s.name.clone())
        .collect();
    let applied =
        plan::apply_values_keyed(&plan, &values, Some(grants), Some(&present)).map_err(fail)?;
    let mut added = plan::into_added(&plan, id, applied);
    added.title = old.title.clone();
    added.version = old.version.clone();
    added.registry_name = old.registry_name.clone();
    pin.command = added.command.clone();
    pin.args = added.args.clone();
    pin.values = values
        .iter()
        .filter(|(k, _)| !plan.settings.iter().any(|s| s.name == **k && s.secret))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    pin.pin = install::pin_string(
        &pin.version,
        &pin.kind,
        &pin.package,
        pin.npm_integrity.as_deref(),
        &pin.pypi_hashes,
        pin.docker_digest.as_deref(),
        &added.command,
        &added.args,
    );
    added.pin = pin.pin.clone();
    install::save_pin(&tool_dir, &pin).map_err(fail)?;
    Tools::update(&dir.world.dirs.tools(), |t| {
        if let Some(a) = t.added.iter_mut().find(|a| a.id == id) {
            *a = added.clone();
        }
    })
    .map_err(|e| fail(e.to_string()))?;
    dir.forget_tool_keys(id);
    super::mcp_client::stop(dir, id);
    super::mcp_client::forget_tool_lists(dir, id);
    log_tool(dir, "tool-updated", &added);
    Ok(json!({"ok": true}))
}

fn change_list(old: &Added, old_pin: Option<&Pin>, plan: &ToolPlan) -> Vec<String> {
    let mut out = Vec::new();
    if plan.version != old.version {
        out.push(format!("Version {} → {}", old.version, plan.version));
    }
    let old_settings: BTreeSet<String> = old_pin
        .map(|p| p.settings.iter().map(|s| s.name.clone()).collect())
        .unwrap_or_default();
    for s in &plan.settings {
        if !old_settings.contains(&s.name) {
            out.push(format!("New setting: {}", s.name));
        }
        if s.file_path && !old_settings.contains(&s.name) {
            out.push(format!("New access asked for: a folder for {}", s.name));
        }
    }
    for f in &plan.access.folders {
        if !old.grants.folders.iter().any(|g| g.path == f.path) {
            out.push(format!("New access asked for: folder {}", f.path));
        }
    }
    if plan.program != old_pin.map(|p| p.command.as_str()).unwrap_or("") && !plan.program.is_empty()
    {
        out.push("How it runs changed".into());
    }
    out
}

/// `tools.update.check {id}`: a new plan and what changed, or "This is the
/// newest".
pub fn update_check(dir: &Arc<Director>, params: &Value) -> Result<Value, Fail> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| fail("tools.update.check needs an id."))?;
    let cfg = dir.tools_config();
    let added = cfg
        .added_named(id)
        .cloned()
        .ok_or_else(|| fail("There's no such added tool."))?;
    let tool_dir = dir.world.dirs.added_tool(id);
    let old_pin = install::load_pin(&tool_dir);
    let docker = docker_available(dir);
    let taken: Vec<String> = taken_ids(dir)
        .into_iter()
        .filter(|t| t != &added.id)
        .collect();
    let newest = |msg: &str| Ok(json!({"newest": true, "message": msg}));
    if added.kind == "url" || added.kind == "program" {
        return newest("This is the newest version.");
    }
    let mut plan = if added.source == "registry" && !added.registry_name.is_empty() {
        let entry = registry::fetch_entry(&added.registry_name, None).map_err(fail)?;
        let mut p = registry::plan_from_entry(&entry, &taken, docker, None);
        p.id = added.id.clone();
        if (p.kind == "npm" || p.kind == "pypi")
            && let Ok(res) = resolve_for_plan(dir, &p.kind, &p.package, Some(&p.version))
        {
            let mut p2 = registry::plan_from_entry(&entry, &taken, docker, Some(&res));
            p2.id = added.id.clone();
            p = p2;
        }
        p
    } else {
        // Pasted: check the same package kind for a newer version.
        let res = resolve_for_plan(dir, &added.kind, &added.package, None);
        match res {
            Ok(r) => match added.kind.as_str() {
                "npm" | "pypi" => {
                    let new_ver = r.version.clone().unwrap_or_default();
                    if new_ver.is_empty() || new_ver == added.version {
                        return newest("This is the newest version.");
                    }
                    let mut input = registry::PastedPlanInput {
                        source_text: String::new(),
                        kind: added.kind.clone(),
                        package: added.package.clone(),
                        version: new_ver,
                        title: added.title.clone(),
                        description: String::new(),
                        program: old_pin
                            .as_ref()
                            .map(|p| p.command.clone())
                            .unwrap_or_default(),
                        args: old_pin
                            .as_ref()
                            .map(|p| args_without_npm_bin(&added, p))
                            .unwrap_or_default(),
                        url: None,
                        env: old_pin
                            .as_ref()
                            .map(|p| p.plan_env.clone())
                            .unwrap_or_default(),
                        headers: old_pin
                            .as_ref()
                            .map(|p| p.plan_headers.clone())
                            .unwrap_or_default(),
                        settings: old_pin
                            .as_ref()
                            .map(|p| p.settings.clone())
                            .unwrap_or_default(),
                        leaves_out: Vec::new(),
                        blocked: None,
                        home: dir.world.dirs.home.clone(),
                        npm_bin: r.npm_bin.clone(),
                        script: r.pypi_script.clone(),
                    };
                    if added.kind == "npm" {
                        input.args = old_pin
                            .as_ref()
                            .map(|p| {
                                let mut a = p.args_template.clone();
                                if !a.is_empty() && a[0].starts_with("node_modules/") {
                                    a.remove(0);
                                }
                                a
                            })
                            .unwrap_or_default();
                    }
                    let mut p = registry::plan_from_pasted(input, &taken, docker, Some(&r));
                    p.id = added.id.clone();
                    p
                }
                "oci" => {
                    let new_digest = r.oci_digest.or(r.version);
                    let same_as_old = new_digest.as_deref().is_some_and(|n| {
                        old_pin
                            .as_ref()
                            .and_then(|p| p.docker_digest.as_deref())
                            .is_some_and(|d| d == n || d.ends_with(n))
                    });
                    if new_digest.is_none()
                        || same_as_old
                        || new_digest.as_deref() == Some(added.version.as_str())
                    {
                        return newest("This is the newest version.");
                    }
                    let input = registry::PastedPlanInput {
                        source_text: String::new(),
                        kind: "oci".into(),
                        package: added.package.clone(),
                        version: new_digest.unwrap_or_default(),
                        title: added.title.clone(),
                        description: String::new(),
                        program: "docker".into(),
                        args: old_pin
                            .as_ref()
                            .map(|p| p.args_template.clone())
                            .unwrap_or_default(),
                        url: None,
                        env: BTreeMap::new(),
                        headers: BTreeMap::new(),
                        settings: old_pin
                            .as_ref()
                            .map(|p| p.settings.clone())
                            .unwrap_or_default(),
                        leaves_out: Vec::new(),
                        blocked: None,
                        home: dir.world.dirs.home.clone(),
                        npm_bin: None,
                        script: None,
                    };
                    let mut p = registry::plan_from_pasted(input, &taken, docker, None);
                    p.id = added.id.clone();
                    p
                }
                _ => return newest("This is the newest version."),
            },
            Err(_) => return newest("This is the newest version."),
        }
    };
    if plan.kind == "url" {
        probe_sign_in(dir, &mut plan);
    }
    if plan.blocked.is_some() {
        return Err(fail(
            plan.blocked
                .clone()
                .unwrap_or_else(|| "This tool can't be updated.".into()),
        ));
    }
    plan::annotate_local_notes(&mut plan);
    let changes = change_list(&added, old_pin.as_ref(), &plan);
    if changes.is_empty() {
        return newest("This is the newest version.");
    }
    Ok(json!({"newest": false, "plan": plan, "changes": changes}))
}

fn args_without_npm_bin(added: &Added, pin: &Pin) -> Vec<String> {
    if added.kind == "npm" && pin.args.len() > 1 {
        pin.args[1..].to_vec()
    } else {
        pin.args.clone()
    }
}

/// `tools.remove {id}`: stops it, deletes its folder (and Docker image if
/// no other tool uses it), and answers the keyring names to clear.
pub fn remove(dir: &Arc<Director>, params: &Value) -> Result<Value, Fail> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| fail("tools.remove needs an id."))?;
    let cfg = dir.tools_config();
    let added = cfg
        .added_named(id)
        .cloned()
        .ok_or_else(|| fail("There's no such added tool."))?;
    let tool_dir = dir.world.dirs.added_tool(id);
    let pin = install::load_pin(&tool_dir);
    super::mcp_client::stop(dir, id);
    if tool_dir.exists() {
        std::fs::remove_dir_all(&tool_dir)
            .map_err(|e| fail(format!("Couldn't delete the tool's folder: {e}")))?;
    }
    let mut keys: Vec<String> = Vec::new();
    for k in added.env_keys.iter().chain(added.header_keys.iter()) {
        if !keys.contains(k) {
            keys.push(k.clone());
        }
    }
    Tools::update(&dir.world.dirs.tools(), |t| {
        t.added.retain(|a| a.id != id);
    })
    .map_err(|e| fail(e.to_string()))?;
    dir.forget_tool_keys(id);
    super::mcp_client::forget_tool_lists(dir, id);
    if added.kind == "oci"
        && let Some(digest) = pin.and_then(|p| p.docker_digest)
    {
        let used = other_uses_digest(dir, id, &digest);
        let _ = install::remove_docker_image(id, &digest, used, &mut |_| {});
    }
    log_tool(dir, "tool-removed", &added);
    Ok(json!({"removed": true, "id": id, "keys": keys}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::director::World;
    use std::sync::Arc;

    fn dir(root: &std::path::Path) -> Arc<Director> {
        let dirs = crate::dirs::Dirs::under(root);
        std::fs::create_dir_all(dirs.config_home.join("gimbal-ai")).unwrap();
        std::fs::create_dir_all(dirs.config_home.join("gimbal")).unwrap();
        std::fs::write(dirs.agents(), r#"{"enabled":true}"#).unwrap();
        let world = World {
            run: Arc::new(crate::sys::System),
            http: Arc::new(crate::sys::System),
            dirs,
            apps_json: root.join("apps.json"),
            root: root.to_path_buf(),
            ai_tools: root.join("ai-tools.json"),
            secret_tool: None,
            endpoints: crate::director::Endpoints::default(),
            agent_bin_dir: None,
            hf_program: None,
        };
        Director::with(
            crate::director::Config::default(),
            world,
            Vec::new(),
            Box::new(|_, _| crate::Found::default()),
        )
    }

    fn wait_added(dir: &Arc<Director>, id: &str) -> Added {
        for _ in 0..200 {
            if let Some(a) = dir.tools_config().added_named(id).cloned() {
                return a;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{id} was never added");
    }

    #[test]
    fn add_change_remove_and_the_log_never_carry_values() {
        let root = std::env::temp_dir().join(format!("gimbal-ai8b-added-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = dir(&root);
        let plan = ToolPlan {
            id: "prog".into(),
            title: "Prog".into(),
            description: "test".into(),
            version: "local".into(),
            kind: "program".into(),
            source: "pasted".into(),
            command: "/bin/sh".into(),
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "exit 0".into()],
            settings: vec![plan::PlanSetting {
                name: "SECRET_TOKEN".into(),
                secret: true,
                required: false,
                target: "env".into(),
                target_name: "SECRET_TOKEN".into(),
                ..Default::default()
            }],
            sandbox: true,
            ..Default::default()
        };
        // An optional secret with a plain value sent is stored plainly.
        let params = json!({
            "plan": plan,
            "values": {"SECRET_TOKEN": "sekret-value"},
            "grants": {"folders": [], "desktop": false, "local_network": false},
        });
        add_job(&d, &params, false).unwrap();
        let added = wait_added(&d, "prog");
        assert_eq!(added.command, "/bin/sh");
        assert_eq!(
            added.env.get("SECRET_TOKEN").map(String::as_str),
            Some("sekret-value")
        );
        let tool_dir = d.world.dirs.added_tool("prog");
        assert!(tool_dir.join("pin.json").exists());
        assert!(!added.pin.is_empty(), "tools.json has the director's pin");
        let pin_json = install::load_pin(&tool_dir).unwrap().pin;
        assert_eq!(added.pin, pin_json);
        // A refused system folder is turned away before install.
        for bad in ["/", "/etc", "/proc", "/run"] {
            let err = add_job(
                &d,
                &json!({
                    "plan": plan,
                    "values": {"SECRET_TOKEN": "sekret-value"},
                    "grants": {"folders": [{"path": bad, "write": false}],
                               "desktop": false, "local_network": false},
                }),
                false,
            )
            .unwrap_err();
            assert_eq!(err.message, tools::GRANT_REFUSED_MESSAGE, "{bad}");
        }
        // Another tool's folder stays when this one is removed.
        let other = d.world.dirs.added_tool("other");
        std::fs::create_dir_all(&other).unwrap();
        // Change its settings and access.
        let changed = change(
            &d,
            &json!({"id": "prog", "values": {"SECRET_TOKEN": "new-value"},
                    "grants": {"folders": [], "desktop": true, "local_network": true}}),
        )
        .unwrap();
        assert_eq!(changed["ok"], true);
        let added2 = d.tools_config().added_named("prog").cloned().unwrap();
        assert!(added2.grants.desktop && added2.grants.local_network);
        assert_eq!(added2.pin, added.pin, "change keeps the pin copy");
        // change refuses a system folder too.
        let err = change(
            &d,
            &json!({"id": "prog",
                    "grants": {"folders": [{"path": "/sys", "write": false}],
                               "desktop": false, "local_network": false}}),
        )
        .unwrap_err();
        assert_eq!(err.message, tools::GRANT_REFUSED_MESSAGE);
        // Update check for a program is the newest.
        let check = update_check(&d, &json!({"id": "prog"})).unwrap();
        assert_eq!(check["newest"], true);
        let removed = remove(&d, &json!({"id": "prog"})).unwrap();
        assert_eq!(removed["removed"], true);
        assert!(!tool_dir.exists());
        assert!(other.exists(), "remove deleted another tool's folder");
        assert!(d.tools_config().added_named("prog").is_none());
        let log = std::fs::read_to_string(d.world.dirs.log()).unwrap();
        assert!(log.contains("tool-added"));
        assert!(log.contains("tool-updated"));
        assert!(log.contains("tool-removed"));
        assert!(!log.contains("sekret-value"));
        assert!(!log.contains("new-value"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
