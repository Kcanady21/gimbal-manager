// SPDX-License-Identifier: GPL-3.0-or-later
//! The chat endpoint (AI4 T2, AI-D3) on `127.0.0.1:13300`:
//!
//! - `GET /v1/models`: every model that isn't offline, by stable name, with
//!   its context size (`context_length`, `meta.n_ctx`) and whether it's
//!   loaded;
//! - `POST /v1/*` with a JSON body: forwarded to the model's engine, the
//!   model name swapped for the engine's own, everything else byte for byte;
//! - `GET /api/tags`, `POST /api/show`: Ollama-style, from the same list;
//! - `GET /health`.
//!
//! Safety, since any web page can send requests to 127.0.0.1: only
//! `Host: 127.0.0.1:13300` or `localhost:13300` (DNS rebinding); a request
//! with any other `Origin` is refused (403), and no CORS headers are sent;
//! a body over 64 MiB gets 413.
//!
//! A streaming request that has to wait for a load gets `200` and
//! `text/event-stream` at once, an SSE comment (`: loading NAME`) every 10
//! s, then the engine's answer; a failure after that is one `data:
//! {"error": …}` event. A client that hangs up leaves the queue, or (once
//! answering) closes the engine's connection, so the engine stops.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Instant;

use bytes::Bytes;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Frame, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioIo};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};

use super::mcp::Access;
use super::{Director, Fail, Ticket};
use crate::rewrite;
use crate::tailnet as ts;

/// How a connection came in: this computer's TCP port, or the tailnet door
/// (its peer uid from `/proc/net/tcp`, or a test's fixed one).
#[derive(Clone, Copy)]
enum Conn {
    Local(SocketAddr),
    Tailnet(Option<u32>),
}

/// Who may use the tailnet door right now.
struct TailnetAccess {
    on: bool,
    host: String,
    owner: Option<String>,
    key_sha: Option<String>,
}

type BoxErr = Box<dyn std::error::Error + Send + Sync>;
pub type Out = UnsyncBoxBody<Bytes, BoxErr>;
pub(super) type Upstream = Client<HttpConnector, Full<Bytes>>;

pub(super) fn full(b: impl Into<Bytes>) -> Out {
    Full::new(b.into())
        .map_err(|e: Infallible| match e {})
        .boxed_unsync()
}

fn json(status: u16, v: &serde_json::Value) -> Response<Out> {
    let mut r = Response::new(full(serde_json::to_vec(v).unwrap_or_default()));
    *r.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    r
}

/// OpenAI's error shape, in plain words.
pub fn error_body(f: &Fail) -> serde_json::Value {
    serde_json::json!({ "error": {
        "message": f.message,
        "type": if f.status < 500 { "invalid_request_error" } else { "server_error" },
        "code": f.code,
    }})
}

pub(super) fn error(f: &Fail) -> Response<Out> {
    json(f.status, &error_body(f))
}

/// One request's line in the log, written when it ends.
struct Line {
    dir: Arc<Director>,
    client: String,
    route: String,
    model: String,
    started: Instant,
    waited_ms: u128,
    first_ms: Option<u128>,
    status: u16,
    tailnet: bool,
    auth: Access,
    refused: Option<&'static str>,
}

impl Drop for Line {
    fn drop(&mut self) {
        let mut fields: Vec<(&str, String)> = vec![
            ("client", self.client.clone()),
            ("route", self.route.clone()),
            ("model", self.model.clone()),
            ("waited_ms", self.waited_ms.to_string()),
            (
                "first_ms",
                self.first_ms.map_or("-".into(), |m| m.to_string()),
            ),
            ("total_ms", self.started.elapsed().as_millis().to_string()),
            ("status", self.status.to_string()),
        ];
        if self.tailnet {
            fields.push(("via", "tailnet".into()));
            if let Some(reason) = self.refused {
                fields.push(("refused", reason.to_string()));
            } else {
                match self.auth {
                    Access::TailnetOwner => fields.push(("login", "owner".into())),
                    Access::TailnetKey => fields.push(("key", "yes".into())),
                    Access::Local => {}
                }
            }
        }
        self.dir.log("request", &fields);
    }
}

/// The engine's answer passed through, holding the ticket (the swap queue
/// counts it) until it ends or the client hangs up.
struct Guarded {
    inner: Incoming,
    _ticket: Ticket,
    line: Line,
}

impl Body for Guarded {
    type Data = Bytes;
    type Error = BoxErr;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxErr>>> {
        let this = self.get_mut();
        let r = Pin::new(&mut this.inner).poll_frame(cx);
        if let Poll::Ready(Some(Ok(_))) = &r
            && this.line.first_ms.is_none()
        {
            this.line.first_ms = Some(this.line.started.elapsed().as_millis());
        }
        r.map(|o| o.map(|x| x.map_err(Into::into)))
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
}

/// An SSE body fed by a task.
struct Channel(mpsc::Receiver<Bytes>);

impl Body for Channel {
    type Data = Bytes;
    type Error = BoxErr;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxErr>>> {
        self.get_mut()
            .0
            .poll_recv(cx)
            .map(|o| o.map(|b| Ok(Frame::data(b))))
    }
}

/// Serves the endpoint until the director stops.
pub async fn serve(dir: Arc<Director>, listener: TcpListener) {
    let client: Upstream = Client::builder(TokioExecutor::new()).build_http();
    loop {
        let (stream, peer) = tokio::select! {
            a = listener.accept() => match a {
                Ok(x) => x,
                Err(_) => continue,
            },
            _ = dir.stopped() => return,
        };
        let d = dir.clone();
        let c = client.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req| handle(d.clone(), c.clone(), Conn::Local(peer), req));
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), svc)
                .await;
        });
    }
}

/// Serves the tailnet door on its loopback port until the door is turned
/// off or the director stops. Only uid 0 (tailscaled) is accepted, checked
/// by the connecting socket's owner in `/proc/net/tcp` (or the test's peer
/// check).
pub async fn serve_tailnet(
    dir: Arc<Director>,
    listener: TcpListener,
    mut stop: watch::Receiver<bool>,
) {
    let client: Upstream = Client::builder(TokioExecutor::new()).build_http();
    let our_port = listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(crate::tailnet::PORT);
    loop {
        let (stream, peer) = tokio::select! {
            a = listener.accept() => match a {
                Ok(x) => x,
                Err(_) => continue,
            },
            _ = dir.stopped() => break,
            _ = stop.changed() => break,
        };
        let uid = dir.tailnet_peer_uid(peer, our_port);
        let d = dir.clone();
        let c = client.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req| handle(d.clone(), c.clone(), Conn::Tailnet(uid), req));
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), svc)
                .await;
        });
    }
}

fn allowed_host(dir: &Director, req: &Request<Incoming>) -> bool {
    let port = dir.cfg.port;
    req.headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"))
}

fn allowed_origin(dir: &Director, req: &Request<Incoming>) -> bool {
    let port = dir.cfg.port;
    match req.headers().get(header::ORIGIN) {
        None => true,
        Some(o) => o.to_str().is_ok_and(|o| {
            o == format!("http://127.0.0.1:{port}") || o == format!("http://localhost:{port}")
        }),
    }
}

async fn body_of(dir: &Director, b: Incoming) -> Result<Bytes, Fail> {
    match Limited::new(b, dir.cfg.body_limit).collect().await {
        Ok(c) => Ok(c.to_bytes()),
        Err(e) if e.downcast_ref::<LengthLimitError>().is_some() => Err(Fail::new(
            413,
            "too_large",
            format!(
                "The request is too large: the limit is {} MB.",
                dir.cfg.body_limit >> 20
            ),
        )),
        Err(_) => Err(Fail::new(
            400,
            "bad",
            "The request's body couldn't be read.",
        )),
    }
}

fn tailnet_refuse(dir: &Arc<Director>, path: &str, reason: &'static str, f: Fail) -> Response<Out> {
    let line = Line {
        dir: dir.clone(),
        client: "tailnet".into(),
        route: path.to_string(),
        model: "-".into(),
        started: Instant::now(),
        waited_ms: 0,
        first_ms: None,
        status: f.status,
        tailnet: true,
        auth: Access::Local,
        refused: Some(reason),
    };
    let r = error(&f);
    drop(line);
    r
}

fn tailnet_state(dir: &Director) -> TailnetAccess {
    let r = dir.tailnet.lock().unwrap();
    TailnetAccess {
        on: r.open,
        host: r.host.clone().unwrap_or_default(),
        owner: r.owner_login.clone(),
        key_sha: r.key_sha256.clone(),
    }
}

fn tailnet_header<'a>(req: &'a Request<Incoming>, name: &str) -> Option<&'a str> {
    req.headers().get(name).and_then(|h| h.to_str().ok())
}

fn tailnet_auth(
    dir: &Arc<Director>,
    path: &str,
    req: &Request<Incoming>,
    st: &TailnetAccess,
) -> Result<Access, Response<Out>> {
    let login = tailnet_header(req, "Tailscale-User-Login").map(str::trim);
    let owner = st
        .owner
        .as_deref()
        .is_some_and(|o| login.is_some_and(|l| l == o));
    match &st.key_sha {
        Some(sha) => {
            if let Some(authz) = tailnet_header(req, "Authorization") {
                let token = authz.strip_prefix("Bearer ").map(str::trim).unwrap_or("");
                if ts::key_matches(token, sha) {
                    return Ok(Access::TailnetKey);
                }
                return Err(tailnet_refuse(
                    dir,
                    path,
                    "key",
                    Fail::new(403, "forbidden", ts::WRONG_KEY),
                ));
            }
            if owner {
                Ok(Access::TailnetOwner)
            } else {
                Err(tailnet_refuse(
                    dir,
                    path,
                    "login",
                    Fail::new(403, "forbidden", ts::ONLY_OWN_KEY),
                ))
            }
        }
        None => {
            if owner {
                Ok(Access::TailnetOwner)
            } else {
                Err(tailnet_refuse(
                    dir,
                    path,
                    "login",
                    Fail::new(403, "forbidden", ts::ONLY_OWN),
                ))
            }
        }
    }
}

async fn handle(
    dir: Arc<Director>,
    client: Upstream,
    conn: Conn,
    req: Request<Incoming>,
) -> Result<Response<Out>, Infallible> {
    let path = req.uri().path().to_string();
    let access;
    let tailnet = match conn {
        Conn::Local(_peer) => {
            if !allowed_host(&dir, &req) {
                return Ok(error(&Fail::new(
                    403,
                    "forbidden",
                    format!("This address answers only as 127.0.0.1:{}.", dir.cfg.port),
                )));
            }
            if !allowed_origin(&dir, &req) {
                return Ok(error(&Fail::new(
                    403,
                    "forbidden",
                    "Requests from web pages aren't allowed.",
                )));
            }
            access = Access::Local;
            false
        }
        Conn::Tailnet(uid) => {
            if uid != Some(0) {
                return Ok(tailnet_refuse(
                    &dir,
                    &path,
                    "peer",
                    Fail::new(403, "forbidden", ts::DOOR_ONLY_TAILSCALE),
                ));
            }
            let st = tailnet_state(&dir);
            if !st.on {
                return Ok(tailnet_refuse(
                    &dir,
                    &path,
                    "off",
                    Fail::new(403, "forbidden", "The tailnet door is off."),
                ));
            }
            let host_ok = req
                .headers()
                .get(header::HOST)
                .and_then(|h| h.to_str().ok())
                .is_some_and(|h| {
                    let h = h.to_ascii_lowercase();
                    let host = st.host.to_ascii_lowercase();
                    h == host || h == format!("{host}:443")
                });
            if !host_ok {
                return Ok(tailnet_refuse(
                    &dir,
                    &path,
                    "host",
                    Fail::new(
                        403,
                        "forbidden",
                        format!("This address answers only as {}.", st.host),
                    ),
                ));
            }
            let origin_ok = match req.headers().get(header::ORIGIN) {
                None => true,
                Some(o) => o.to_str().is_ok_and(|o| {
                    let o = o.to_ascii_lowercase();
                    let host = st.host.to_ascii_lowercase();
                    o == format!("https://{host}") || o == format!("https://{host}:443")
                }),
            };
            if !origin_ok {
                return Ok(tailnet_refuse(
                    &dir,
                    &path,
                    "origin",
                    Fail::new(403, "forbidden", "Requests from web pages aren't allowed."),
                ));
            }
            match tailnet_auth(&dir, &path, &req, &st) {
                Ok(a) => access = a,
                Err(r) => return Ok(r),
            }
            // What the tailnet door serves: /v1/*, /api/tags, /api/show,
            // /health and /mcp. Never /mcp/<app> (nor /mcp/gimbal).
            let method = req.method().clone();
            let allowed = (method == Method::POST && path.starts_with("/v1/"))
                || (method == Method::GET
                    && matches!(path.as_str(), "/v1/models" | "/api/tags" | "/health"))
                || (method == Method::POST && matches!(path.as_str(), "/api/show" | "/mcp"))
                || (path == "/mcp");
            if !allowed {
                return Ok(tailnet_refuse(
                    &dir,
                    &path,
                    "route",
                    Fail::new(
                        403,
                        "forbidden",
                        "The tailnet address only serves the models and /mcp for tools.",
                    ),
                ));
            }
            true
        }
    };
    // Tailnet requests that don't go through `forward` still get a request
    // line with via=tailnet and who used it.
    let mut tail_line = if tailnet && !(req.method() == Method::POST && path.starts_with("/v1/")) {
        Some(Line {
            dir: dir.clone(),
            client: "tailnet".into(),
            route: path.clone(),
            model: "-".into(),
            started: Instant::now(),
            waited_ms: 0,
            first_ms: None,
            status: 0,
            tailnet: true,
            auth: access,
            refused: None,
        })
    } else {
        None
    };
    let r = match (req.method(), path.as_str()) {
        (&Method::GET, "/health") => {
            let st = models_loaded(&dir);
            json(
                200,
                &serde_json::json!({ "ok": true, "loaded": st.first() }),
            )
        }
        (&Method::GET, "/v1/models") => json(200, &v1_models(&dir)),
        (&Method::GET, "/api/tags") => json(200, &api_tags(&dir)),
        (&Method::POST, "/api/show") => match body_of(&dir, req.into_body()).await {
            Ok(b) => api_show(&dir, &b),
            Err(f) => error(&f),
        },
        (&Method::POST, "/mcp") => mcp_post(dir, "other", None, req, access).await,
        (&Method::POST, p) if !tailnet && p.starts_with("/mcp/") => {
            let app = p.trim_start_matches("/mcp/");
            if app == crate::tools::ASSISTANT_APP {
                // AI8d: only a running question's token opens the
                // assistant's tools (its file tools above all).
                let token = req
                    .headers()
                    .get("Authorization")
                    .and_then(|h| h.to_str().ok())
                    .and_then(|h| h.strip_prefix("Bearer "))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                match dir.assistant.job_for_token(&token) {
                    Some(job) => mcp_post(dir, app, Some(job), req, access).await,
                    None => error(&Fail::new(
                        401,
                        "unauthorized",
                        "This tools address is only for Gimbal's assistant while it answers.",
                    )),
                }
            } else if super::mcp::known_app(app) {
                mcp_post(dir, app, None, req, access).await
            } else {
                error(&Fail::new(404, "not_found", "No such tools address."))
            }
        }
        (_, p) if !tailnet && (p == "/mcp" || p.starts_with("/mcp/")) => error(&Fail::new(
            405,
            "method",
            "The tools address takes POST requests.",
        )),
        (_, p) if tailnet && p == "/mcp" => error(&Fail::new(
            405,
            "method",
            "The tools address takes POST requests.",
        )),
        // AI9: speech, on the same address (and the tailnet door).
        (&Method::POST, "/v1/audio/transcriptions") => {
            let (parts, b) = req.into_parts();
            match body_of(&dir, b).await {
                Ok(body) => super::speech::transcribe(dir, client, &parts.headers, body).await,
                Err(f) => error(&f),
            }
        }
        (&Method::POST, "/v1/audio/speech") => match body_of(&dir, req.into_body()).await {
            Ok(body) => super::speech::speak(dir, body).await,
            Err(f) => error(&f),
        },
        (&Method::POST, "/v1/audio/translations") => error(&Fail::new(
            404,
            "not_found",
            "Translating speech isn't offered yet.",
        )),
        (&Method::POST, p) if p.starts_with("/v1/") => {
            let peer = match conn {
                Conn::Local(p) => p.to_string(),
                Conn::Tailnet(_) => "tailnet".into(),
            };
            forward(dir, client, peer, tailnet, access, req).await
        }
        (m, p) => error(&Fail::new(
            404,
            "not_found",
            format!("No such route: {m} {p}."),
        )),
    };
    if let Some(l) = tail_line.as_mut() {
        l.status = r.status().as_u16();
    }
    Ok(r)
}

async fn mcp_post(
    dir: Arc<Director>,
    app: &str,
    job: Option<Arc<super::assistant::Job>>,
    req: Request<Incoming>,
    access: Access,
) -> Response<Out> {
    let (parts, body) = req.into_parts();
    let body = match body_of(&dir, body).await {
        Ok(b) => b,
        Err(f) => return error(&f),
    };
    match super::mcp::post_for(dir, app, job, &parts.headers, &body, access).await {
        super::mcp::Reply::Json(v) => json(200, &v),
        super::mcp::Reply::Status(status, v) => json(status, &v),
        super::mcp::Reply::Accepted => {
            let mut r = Response::new(full(Bytes::new()));
            *r.status_mut() = StatusCode::ACCEPTED;
            r
        }
    }
}

fn models_loaded(dir: &Director) -> Vec<String> {
    dir.models()
        .into_iter()
        .filter(|m| m.loaded)
        .map(|m| m.name)
        .collect()
}

fn v1_models(dir: &Director) -> serde_json::Value {
    let data: Vec<serde_json::Value> = dir
        .models()
        .into_iter()
        .filter(|m| !m.offline && m.engine.is_some())
        .map(|m| {
            serde_json::json!({
                "id": m.name, "object": "model", "created": 0,
                "owned_by": m.engine, "context_length": m.context,
                "meta": { "n_ctx": m.context }, "loaded": m.loaded,
            })
        })
        .collect();
    serde_json::json!({ "object": "list", "data": data })
}

fn quant_of(dir: &Director, name: &str) -> (u64, String, Option<String>) {
    let i = dir.inner.lock().unwrap();
    super::Director::model_named(&i, name)
        .map(|m| {
            let arch = crate::gguf::read(&m.main).ok().and_then(|h| h.arch);
            (m.size, m.quant.clone().unwrap_or_default(), arch)
        })
        .unwrap_or_default()
}

fn api_tags(dir: &Director) -> serde_json::Value {
    let models: Vec<serde_json::Value> = dir
        .models()
        .into_iter()
        .filter(|m| !m.offline && m.engine.is_some())
        .map(|m| {
            let (size, quant, _) = quant_of(dir, &m.name);
            serde_json::json!({
                "name": m.name, "model": m.name, "size": size,
                "details": { "quantization_level": quant },
            })
        })
        .collect();
    serde_json::json!({ "models": models })
}

fn api_show(dir: &Director, body: &[u8]) -> Response<Out> {
    let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let wanted = v
        .get("model")
        .or_else(|| v.get("name"))
        .and_then(|m| m.as_str());
    let name = match dir.resolve(wanted) {
        Ok(n) => n,
        Err(f) => return error(&f),
    };
    let Some(m) = dir.models().into_iter().find(|m| m.name == name) else {
        return error(&Fail::new(
            404,
            "unknown",
            format!("No model named {name}."),
        ));
    };
    let (_, quant, arch) = quant_of(dir, &name);
    let arch = arch.unwrap_or_else(|| "llama".into());
    let mut info = serde_json::Map::new();
    info.insert("general.architecture".into(), arch.clone().into());
    info.insert(format!("{arch}.context_length"), m.context.into());
    json(
        200,
        &serde_json::json!({
            "details": { "quantization_level": quant },
            "model_info": info,
            "parameters": format!("num_ctx {}", m.context),
        }),
    )
}

/// The request to the engine, with its own model name.
fn upstream_request(
    t: &Ticket,
    path_q: &str,
    headers: &hyper::HeaderMap,
    body: Vec<u8>,
) -> Request<Full<Bytes>> {
    let mut b = Request::post(format!("{}{path_q}", t.address));
    for h in [header::CONTENT_TYPE, header::ACCEPT, header::USER_AGENT] {
        if let Some(v) = headers.get(&h) {
            b = b.header(h, v);
        }
    }
    if headers.get(header::CONTENT_TYPE).is_none() {
        b = b.header(header::CONTENT_TYPE, "application/json");
    }
    if let Some(k) = &t.key {
        b = b.header(header::AUTHORIZATION, format!("Bearer {k}"));
    }
    b.body(Full::new(Bytes::from(body)))
        .expect("a plain request")
}

async fn send(
    client: &Upstream,
    t: &Ticket,
    path_q: &str,
    headers: &hyper::HeaderMap,
    body: &[u8],
    read: &rewrite::Read,
) -> Result<Response<Incoming>, Fail> {
    let b = rewrite::with_model(body, read, &t.engine_name);
    client
        .request(upstream_request(t, path_q, headers, b))
        .await
        .map_err(|e| {
            Fail::new(
                502,
                "engine",
                format!("{} didn't answer ({e}).", t.engine.name()),
            )
        })
}

fn passed_on(resp: Response<Incoming>, t: Ticket, line: Line) -> Response<Out> {
    let (parts, inner) = resp.into_parts();
    let mut out = Response::new(
        Guarded {
            inner,
            _ticket: t,
            line,
        }
        .boxed_unsync(),
    );
    *out.status_mut() = parts.status;
    for h in [header::CONTENT_TYPE, header::CACHE_CONTROL] {
        if let Some(v) = parts.headers.get(&h) {
            out.headers_mut().insert(h, v.clone());
        }
    }
    out
}

fn sse(data: &serde_json::Value) -> Bytes {
    Bytes::from(format!("data: {data}\n\n"))
}

async fn forward(
    dir: Arc<Director>,
    client: Upstream,
    peer: String,
    tailnet: bool,
    access: Access,
    req: Request<Incoming>,
) -> Response<Out> {
    let started = Instant::now();
    let path_q = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_default();
    let route = req.uri().path().to_string();
    let (parts, b) = req.into_parts();
    let mut line = Line {
        dir: dir.clone(),
        client: peer,
        route,
        model: "-".into(),
        started,
        waited_ms: 0,
        first_ms: None,
        status: 0,
        tailnet,
        auth: access,
        refused: None,
    };
    let body = match body_of(&dir, b).await {
        Ok(b) => b,
        Err(f) => {
            line.status = f.status;
            return error(&f);
        }
    };
    let read = match rewrite::read(&body) {
        Ok(r) => r,
        Err(e) => {
            line.status = 400;
            return error(&Fail::new(400, "bad", e));
        }
    };
    let name = match dir.resolve(read.model.as_deref()) {
        Ok(n) => n,
        Err(f) => {
            line.status = f.status;
            return error(&f);
        }
    };
    line.model = name.clone();
    // Loaded: straight through.
    if let Some(t) = dir.try_acquire(&name) {
        return match send(&client, &t, &path_q, &parts.headers, &body, &read).await {
            Ok(resp) => {
                line.status = resp.status().as_u16();
                passed_on(resp, t, line)
            }
            Err(f) => {
                line.status = f.status;
                error(&f)
            }
        };
    }
    if !read.stream {
        // Waits for its turn; a client that hangs up drops this future,
        // which takes it out of the queue.
        let t = match dir.acquire(&name, false).await {
            Ok(t) => t,
            Err(f) => {
                line.status = f.status;
                return error(&f);
            }
        };
        line.waited_ms = started.elapsed().as_millis();
        return match send(&client, &t, &path_q, &parts.headers, &body, &read).await {
            Ok(resp) => {
                line.status = resp.status().as_u16();
                passed_on(resp, t, line)
            }
            Err(f) => {
                line.status = f.status;
                error(&f)
            }
        };
    }
    // Streaming and waiting: 200 now, comments while it loads.
    let (tx, rx) = mpsc::channel::<Bytes>(32);
    line.status = 200;
    let keepalive = dir.cfg.keepalive;
    tokio::spawn(async move {
        let mut line = line;
        let comment = Bytes::from(format!(": loading {name}\n\n"));
        if tx.send(comment.clone()).await.is_err() {
            return;
        }
        let acquire = dir.acquire(&name, false);
        tokio::pin!(acquire);
        let mut tick = tokio::time::interval(keepalive);
        tick.tick().await;
        let got = loop {
            tokio::select! {
                r = &mut acquire => break r,
                _ = tick.tick() => {
                    if tx.send(comment.clone()).await.is_err() {
                        return;
                    }
                }
                _ = tx.closed() => return,
            }
        };
        line.waited_ms = line.started.elapsed().as_millis();
        let t = match got {
            Ok(t) => t,
            Err(f) => {
                line.status = f.status;
                let _ = tx.send(sse(&error_body(&f))).await;
                return;
            }
        };
        let resp = match send(&client, &t, &path_q, &parts.headers, &body, &read).await {
            Ok(r) => r,
            Err(f) => {
                line.status = f.status;
                let _ = tx.send(sse(&error_body(&f))).await;
                return;
            }
        };
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            line.status = status;
            let text = resp
                .into_body()
                .collect()
                .await
                .map(|c| c.to_bytes())
                .unwrap_or_default();
            let message = serde_json::from_slice::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/message")
                        .or_else(|| v.get("error"))
                        .and_then(|m| m.as_str().map(str::to_string))
                })
                .unwrap_or_else(|| String::from_utf8_lossy(&text).trim().to_string());
            let f = Fail::new(
                status,
                "engine",
                format!("{} said: {message}", t.engine.name()),
            );
            let _ = tx.send(sse(&error_body(&f))).await;
            return;
        }
        let mut b = resp.into_body();
        loop {
            tokio::select! {
                frame = b.frame() => match frame {
                    Some(Ok(f)) => {
                        if let Ok(d) = f.into_data() {
                            if line.first_ms.is_none() {
                                line.first_ms = Some(line.started.elapsed().as_millis());
                            }
                            if tx.send(d).await.is_err() {
                                break;
                            }
                        }
                    }
                    Some(Err(_)) => {
                        let f = Fail::new(502, "engine", format!("{} stopped mid-answer.", t.engine.name()));
                        let _ = tx.send(sse(&error_body(&f))).await;
                        break;
                    }
                    None => break,
                },
                // The client hung up: dropping the engine's body closes its
                // connection, and the engine stops generating.
                _ = tx.closed() => break,
            }
        }
        drop(b);
        drop(t);
    });
    let mut r = Response::new(Channel(rx).boxed_unsync());
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    r
}
