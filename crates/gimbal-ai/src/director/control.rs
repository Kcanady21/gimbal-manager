// SPDX-License-Identifier: GPL-3.0-or-later
//! The control socket (AI4 T6, AI-D11): `$XDG_RUNTIME_DIR/gimbal-ai/
//! control.sock`, its folder `0700` and the socket `0600`. Line-delimited
//! JSON, versioned (crate::protocol); `docs/director.md` documents every
//! method and event.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

use super::{Director, Fail};
use crate::protocol::{self, Hello, Request, Response};

/// Makes the socket's folder (0700) and binds it (0600). Err when another
/// director answers on it already.
pub fn bind(path: &Path) -> std::io::Result<UnixListener> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    if path.exists() {
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                "another gimbal-ai answers on its control socket",
            ));
        }
        std::fs::remove_file(path)?;
    }
    let l = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(l)
}

pub async fn serve(dir: Arc<Director>, listener: UnixListener) {
    loop {
        let stream = tokio::select! {
            a = listener.accept() => match a {
                Ok((s, _)) => s,
                Err(_) => continue,
            },
            _ = dir.stopped() => return,
        };
        let d = dir.clone();
        tokio::spawn(async move {
            let _ = connection(d, stream).await;
        });
    }
}

fn ok(id: u64, result: serde_json::Value) -> Response {
    Response {
        id,
        ok: true,
        result: Some(result),
        error: None,
        code: None,
    }
}

fn failed(id: u64, f: Fail) -> Response {
    Response {
        id,
        ok: false,
        result: f.data,
        error: Some(f.message),
        code: Some(f.code.to_string()),
    }
}

async fn write(
    w: &mut tokio::net::unix::OwnedWriteHalf,
    v: &impl serde::Serialize,
) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(v).map_err(std::io::Error::other)?;
    line.push(b'\n');
    w.write_all(&line).await
}

async fn connection(dir: Arc<Director>, stream: UnixStream) -> std::io::Result<()> {
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();
    while let Some(text) = lines.next_line().await? {
        if text.trim().is_empty() {
            continue;
        }
        let req: Request = match serde_json::from_str(&text) {
            Ok(r) => r,
            Err(e) => {
                write(
                    &mut w,
                    &failed(
                        0,
                        Fail::new(400, "bad", format!("That isn't a request ({e}).")),
                    ),
                )
                .await?;
                continue;
            }
        };
        if !protocol::VERSIONS.contains(&req.v) {
            let speaks: Vec<String> = protocol::VERSIONS.iter().map(u32::to_string).collect();
            write(
                &mut w,
                &failed(
                    req.id,
                    Fail::new(
                        400,
                        "version",
                        format!(
                            "This director speaks protocol version {}, not {}.",
                            speaks.join(", "),
                            req.v
                        ),
                    ),
                ),
            )
            .await?;
            continue;
        }
        if req.method == "events" {
            let mut rx = dir.subscribe();
            write(&mut w, &ok(req.id, serde_json::json!({ "events": true }))).await?;
            loop {
                tokio::select! {
                    e = rx.recv() => match e {
                        Ok(v) => write(&mut w, &v).await?,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                            write(&mut w, &serde_json::json!({ "event": "lagged", "missed": n })).await?;
                        }
                        Err(_) => return Ok(()),
                    },
                    _ = dir.stopped() => return Ok(()),
                }
            }
        }
        let answer = match call(&dir, &req).await {
            Ok(v) => ok(req.id, v),
            Err(f) => failed(req.id, f),
        };
        write(&mut w, &answer).await?;
    }
    Ok(())
}

fn to_value(v: impl serde::Serialize) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or_default()
}

async fn wait_tailnet_started(dir: &Director) {
    if *dir.tailnet_started.borrow() {
        return;
    }
    let mut rx = dir.tailnet_started.subscribe();
    while !*rx.borrow() {
        if rx.changed().await.is_err() {
            break;
        }
    }
}

async fn call(dir: &Arc<Director>, req: &Request) -> Result<serde_json::Value, Fail> {
    let p = &req.params;
    let name_param = || p.get("name").and_then(|n| n.as_str()).map(str::to_string);
    match req.method.as_str() {
        "hello" => Ok(to_value(Hello {
            versions: protocol::VERSIONS.to_vec(),
            program: "gimbal-ai".into(),
            version: dir.version.clone(),
            address: format!("http://127.0.0.1:{}/v1", dir.cfg.port),
        })),
        "status" => {
            let d = dir.clone();
            let s = tokio::task::spawn_blocking(move || d.status_blocking())
                .await
                .map_err(|_| Fail::new(500, "bad", "The status couldn't be read."))?;
            Ok(to_value(s))
        }
        "models" => Ok(to_value(dir.models())),
        "engines" => {
            let d = dir.clone();
            let s = tokio::task::spawn_blocking(move || d.status_blocking().engines)
                .await
                .unwrap_or_default();
            Ok(to_value(s))
        }
        "load" => {
            let wanted = name_param().ok_or_else(|| Fail::new(400, "bad", "load needs a name."))?;
            let name = dir.resolve(Some(&wanted))?;
            let anyway = p.get("anyway").and_then(|a| a.as_bool()).unwrap_or(false);
            let t = dir.acquire(&name, anyway).await?;
            let v = serde_json::json!({ "name": t.name, "engine": t.engine.id() });
            drop(t);
            Ok(v)
        }
        "unload" => {
            let name = match name_param() {
                Some(w) => Some(dir.resolve(Some(&w))?),
                None => None,
            };
            dir.unload(name).await?;
            Ok(serde_json::json!({ "unloaded": true }))
        }
        "rescan" => {
            let d = dir.clone();
            tokio::task::spawn_blocking(move || d.scan_blocking())
                .await
                .map_err(|_| Fail::new(500, "bad", "The scan stopped unexpectedly."))?;
            Ok(serde_json::json!({ "models": dir.models().len() }))
        }
        "settings.get" => Ok(to_value(dir.inner.lock().unwrap().settings.clone())),
        "settings.set" => dir.set_settings(p).map(to_value),
        // AI5: the tailnet door and its key's hash.
        "tailnet.get" => {
            wait_tailnet_started(dir).await;
            Ok(to_value(dir.tailnet_status()))
        }
        "tailnet.set" => {
            wait_tailnet_started(dir).await;
            let on = p
                .get("on")
                .and_then(|v| v.as_bool())
                .ok_or_else(|| Fail::new(400, "bad", "tailnet.set needs on (true or false)."))?;
            let key = super::tailnet::parse_key_change(p.get("key"))?;
            let found_tools = match p.get("found_tools") {
                None | Some(serde_json::Value::Null) => None,
                Some(v) if v.is_boolean() => v.as_bool(),
                Some(_) => {
                    return Err(Fail::new(400, "bad", "found_tools must be true or false."));
                }
            };
            let status = dir.tailnet_set(on, key, found_tools).await?;
            Ok(to_value(status))
        }
        "calibrate" => {
            let wanted =
                name_param().ok_or_else(|| Fail::new(400, "bad", "calibrate needs a name."))?;
            let name = dir.resolve(Some(&wanted))?;
            let mode = match p.get("mode").and_then(|m| m.as_str()).unwrap_or("quick") {
                "quick" => crate::calibration::Mode::Quick,
                "thorough" => crate::calibration::Mode::Thorough,
                m => {
                    return Err(Fail::new(
                        400,
                        "bad",
                        format!("mode is quick or thorough, not {m}."),
                    ));
                }
            };
            let flag = |k: &str| p.get(k).and_then(|b| b.as_bool()).unwrap_or(false);
            let id = dir.calibrate(super::calibrate::Job {
                name: name.clone(),
                mode,
                apply: flag("apply"),
                at_all: flag("at_all"),
            })?;
            Ok(serde_json::json!({ "id": id, "name": name, "mode": mode.id() }))
        }
        "calibrate.cancel" => {
            let wanted = name_param()
                .ok_or_else(|| Fail::new(400, "bad", "calibrate.cancel needs a name."))?;
            let name = dir.resolve(Some(&wanted))?;
            let stopped = dir.calibrate_cancel(&name).await?;
            Ok(serde_json::json!({ "stopped": stopped }))
        }
        "calibration" => {
            let wanted =
                name_param().ok_or_else(|| Fail::new(400, "bad", "calibration needs a name."))?;
            let name = dir.resolve(Some(&wanted))?;
            let d = dir.clone();
            let info = tokio::task::spawn_blocking(move || d.calibration_info(&name))
                .await
                .map_err(|_| Fail::new(500, "bad", "The result couldn't be read."))??;
            Ok(to_value(info))
        }
        // AI8: the Tools section. `tools` is the setup; `tools.found` reads
        // other apps' settings; `tools.list` is what one app gets; `tools.test`
        // runs one real check.
        "tools" => {
            let d = dir.clone();
            tokio::task::spawn_blocking(move || super::mcp::tools_state(&d))
                .await
                .map_err(|_| Fail::new(500, "tool", "The tools couldn't be read."))
        }
        "tools.found" => {
            let d = dir.clone();
            tokio::task::spawn_blocking(move || super::mcp::found_state(&d))
                .await
                .map_err(|_| Fail::new(500, "tool", "The other apps' settings couldn't be read."))
        }
        "tools.list" => {
            let app = p
                .get("app")
                .and_then(|a| a.as_str())
                .unwrap_or("other")
                .to_string();
            if !super::mcp::known_app(&app) {
                return Err(Fail::new(400, "bad", "There's no such app."));
            }
            let all = p.get("all").and_then(|a| a.as_bool()).unwrap_or(false);
            let d = dir.clone();
            tokio::task::spawn_blocking(move || super::mcp::tools_for_app(&d, &app, all))
                .await
                .map_err(|_| Fail::new(500, "tool", "The app's tools couldn't be listed."))
        }
        // AI8b: Add a tool…: the Registry, plans, pinned installs, updates,
        // settings changes and remove.
        "tools.registry" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::added::registry(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "tool", "The Registry search stopped unexpectedly."))?
        }
        "tools.plan" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::added::plan(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "tool", "The plan stopped unexpectedly."))?
        }
        "tools.add" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::added::add_job(&d, &p, false))
                .await
                .map_err(|_| Fail::new(500, "tool", "The install stopped unexpectedly."))?
        }
        "tools.update.check" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::added::update_check(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "tool", "The update check stopped unexpectedly."))?
        }
        "tools.update" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::added::add_job(&d, &p, true))
                .await
                .map_err(|_| Fail::new(500, "tool", "The update stopped unexpectedly."))?
        }
        "tools.change" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::added::change(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "tool", "The change stopped unexpectedly."))?
        }
        "tools.remove" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::added::remove(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "tool", "The remove stopped unexpectedly."))?
        }
        // AI8d: Gimbal's assistant. `assistant.ask` and `assistant.run`
        // answer {id} at once; the rest comes as events.
        "assistant.ask" => super::assistant::start(dir, p, super::assistant::Kind::Ask),
        "assistant.run" => super::assistant::start(dir, p, super::assistant::Kind::Run),
        "assistant.answer" => super::assistant::answer(dir, p),
        "assistant.stop" => super::assistant::stop(dir, p),
        "assistant.models" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::assistant::models(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "assistant", "The list stopped unexpectedly."))?
        }
        "assistant.undo" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::files::undo(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "assistant", "The undo stopped unexpectedly."))?
        }
        "assistant.log" => {
            let d = dir.clone();
            tokio::task::spawn_blocking(move || super::files::log_lines(&d))
                .await
                .map_err(|_| Fail::new(500, "assistant", "The log couldn't be read."))
        }
        // AI6 + AI7: the recommended model, a Hugging Face repo's rows and
        // the downloads.
        "recommend" => {
            let d = dir.clone();
            tokio::task::spawn_blocking(move || super::download::recommend(&d))
                .await
                .map_err(|_| Fail::new(500, "bad", "This computer couldn't be read."))
        }
        "hf.repo" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::download::repo(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "hub", "Reading the repo stopped unexpectedly."))?
        }
        "models.download" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::download::start(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "bad", "The download couldn't start."))?
        }
        "models.download.maya" => {
            let d = dir.clone();
            let p = p.clone();
            tokio::task::spawn_blocking(move || super::maya_job::start(&d, &p))
                .await
                .map_err(|_| Fail::new(500, "bad", "Maya's setup couldn't start."))?
        }
        "models.download.pause" => super::download::pause(dir, p),
        "models.download.resume" => super::download::resume(dir, p),
        "models.download.cancel" => super::download::cancel(dir, p),
        "models.downloads" => Ok(super::download::list(dir)),
        "tools.test" => {
            let id = p
                .get("id")
                .and_then(|i| i.as_str())
                .ok_or_else(|| Fail::new(400, "bad", "tools.test needs an id."))?
                .to_string();
            let d = dir.clone();
            tokio::task::spawn_blocking(move || super::mcp::test(&d, &id))
                .await
                .map_err(|_| Fail::new(500, "tool", "The test stopped unexpectedly."))?
                .map_err(super::mcp_client::fail)
        }
        m => Err(Fail::new(
            400,
            "bad",
            format!("{m} isn't a method this director has."),
        )),
    }
}
