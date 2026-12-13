// SPDX-License-Identifier: GPL-3.0-or-later
//! The director against a fake engine (AI4 "How to test"): a small server
//! that speaks OpenAI's routes on a scratch port, streams N chunks with a
//! delay and sees a client hang up; and a fake adapter that loads into it,
//! can be told to fail a load, and counts loads and unloads. No real model,
//! no graphics card, no systemd: scratch XDG folders under /tmp.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::engines::{Adapter, EngineState, Live, Loaded, Place};
use crate::finder::Found;
use crate::model::{EngineId, Format, Model};
use crate::settings::{ModelSettings, Settings};

// ------------------------------------------------------------ the fake engine

#[derive(Default)]
struct Engine {
    port: u16,
    active: AtomicUsize,
    most: AtomicUsize,
    done: AtomicUsize,
    cancelled: AtomicUsize,
    seen: Mutex<Vec<String>>,
    delay: Mutex<Duration>,
    chunks: AtomicUsize,
}

impl Engine {
    fn start() -> Arc<Engine> {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let e = Arc::new(Engine {
            port: l.local_addr().unwrap().port(),
            delay: Mutex::new(Duration::from_millis(20)),
            chunks: AtomicUsize::new(5),
            ..Engine::default()
        });
        let me = e.clone();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let me = me.clone();
                std::thread::spawn(move || me.serve(s));
            }
        });
        e
    }

    fn serve(&self, s: TcpStream) {
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut len = 0usize;
        let mut first = String::new();
        if r.read_line(&mut first).is_err() {
            return;
        }
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                break;
            }
            if let Some(v) = h.to_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0u8; len];
        let _ = r.read_exact(&mut body);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let model = v
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        self.seen.lock().unwrap().push(model.clone());
        let n = v
            .get("max_tokens")
            .and_then(|m| m.as_u64())
            .map_or(self.chunks.load(Ordering::SeqCst), |m| m as usize);
        let delay = *self.delay.lock().unwrap();
        let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        let mut w = s;
        let stream = v.get("stream").and_then(|s| s.as_bool()).unwrap_or(false);
        let ok = if stream {
            let mut ok = w
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n")
                .is_ok();
            for i in 0..n {
                if !ok {
                    break;
                }
                std::thread::sleep(delay);
                ok = w
                    .write_all(format!("data: {{\"i\":{i},\"model\":\"{model}\"}}\n\n").as_bytes())
                    .and_then(|()| w.flush())
                    .is_ok();
            }
            ok && w.write_all(b"data: [DONE]\n\n").is_ok()
        } else {
            std::thread::sleep(delay * n as u32);
            let b =
                format!(r#"{{"model":"{model}","choices":[{{"message":{{"content":"ok"}}}}]}}"#);
            w.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                    b.len()
                )
                .as_bytes(),
            )
            .is_ok()
        };
        if ok {
            self.done.fetch_add(1, Ordering::SeqCst);
        } else {
            self.cancelled.fetch_add(1, Ordering::SeqCst);
        }
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}

// ----------------------------------------------------------- the fake adapter

struct Fake {
    engine: Arc<Engine>,
    load_delay: Mutex<Duration>,
    fail: Mutex<BTreeMap<String, String>>,
    log: Mutex<Vec<String>>,
    live: Mutex<Vec<(String, String)>>,
    need_mib: Mutex<Option<u64>>,
}

impl Fake {
    fn new(engine: Arc<Engine>) -> Arc<Fake> {
        Arc::new(Fake {
            engine,
            load_delay: Mutex::new(Duration::from_millis(30)),
            fail: Mutex::new(BTreeMap::new()),
            log: Mutex::new(Vec::new()),
            live: Mutex::new(Vec::new()),
            need_mib: Mutex::new(Some(1024)),
        })
    }
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl Adapter for Fake {
    fn id(&self) -> EngineId {
        EngineId::LlamaCpp
    }
    fn find(&self, _sys: &Sys) -> EngineState {
        let mut s = EngineState::missing(EngineId::LlamaCpp);
        s.installed = true;
        s
    }
    fn load(
        &self,
        _sys: &Sys,
        _st: &EngineState,
        _m: &Model,
        context: u64,
        place: &Place,
    ) -> Result<Loaded, String> {
        std::thread::sleep(*self.load_delay.lock().unwrap());
        if let Some(why) = self.fail.lock().unwrap().get(&place.name) {
            return Err(why.clone());
        }
        self.log
            .lock()
            .unwrap()
            .push(format!("load {} {context}", place.name));
        self.live
            .lock()
            .unwrap()
            .push((place.name.clone(), place.unit.clone()));
        Ok(Loaded {
            address: format!("http://127.0.0.1:{}", self.engine.port),
            engine_name: format!("engine-{}", place.name),
            unit: Some(place.unit.clone()),
            key: None,
        })
    }
    fn unload_loaded(
        &self,
        _sys: &Sys,
        _st: &EngineState,
        _m: &Model,
        l: &Loaded,
    ) -> Result<(), String> {
        let name = l.engine_name.trim_start_matches("engine-").to_string();
        self.log.lock().unwrap().push(format!("unload {name}"));
        self.live.lock().unwrap().retain(|(n, _)| *n != name);
        Ok(())
    }
    fn loaded(&self, _sys: &Sys, _st: &EngineState) -> Vec<Live> {
        self.live
            .lock()
            .unwrap()
            .iter()
            .map(|(n, u)| Live {
                name: format!("engine-{n}"),
                address: String::new(),
                unit: Some(u.clone()),
            })
            .collect()
    }
    fn estimate(&self, _m: &Model, _c: u64) -> Option<u64> {
        *self.need_mib.lock().unwrap()
    }
}

// ------------------------------------------------------------------ set-up

fn model(name: &str, offline: bool) -> Model {
    let mut m = Model::stub(&format!("path:/models/{name}.gguf"));
    m.name = name.into();
    m.bits = Some(4);
    m.format = Format::Gguf;
    m.main = PathBuf::from(format!("/models/{name}.gguf"));
    m.trained_context = Some(32_768);
    m.engines = vec![EngineId::LlamaCpp];
    m.offline = offline;
    if offline {
        m.drive = Some(crate::model::DriveRef {
            name: "Gone drive".into(),
            ..Default::default()
        });
    }
    m
}

struct T {
    root: PathBuf,
    dir: Arc<Director>,
    fake: Arc<Fake>,
    engine: Arc<Engine>,
    port: u16,
    serving: tokio::task::JoinHandle<Result<(), String>>,
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn put(root: &Path, p: &str, text: &str) {
    let f = root.join(p);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, text).unwrap();
}

/// A scratch computer with 64 GiB free and no cards, AI on, and four
/// models: alpha, beta and delta, and gamma on a drive that isn't
/// connected.
async fn start(name: &str, settings: Settings, cfg: impl FnOnce(&mut Config)) -> T {
    let root = std::env::temp_dir().join(format!("gimbal-ai4-dir-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    put(
        &root,
        "sys-root/proc/meminfo",
        "MemTotal: 70000000 kB\nMemAvailable: 67108864 kB\n",
    );
    put(
        &root,
        "home/.config/gimbal/agents.json",
        r#"{"enabled": true}"#,
    );
    let mut dirs = crate::dirs::Dirs::under(&root.join("home"));
    // A socket's path is at most 108 bytes.
    dirs.runtime = PathBuf::from(format!("/tmp/gai4-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dirs.runtime);
    settings.save(&dirs.settings()).unwrap();
    let rec = Arc::new(crate::sys::Recorded::new(&root.join("rec")));
    std::fs::create_dir_all(&rec.root).unwrap();
    let world = World {
        run: rec.clone(),
        http: rec,
        dirs,
        apps_json: root.join("apps.json"),
        root: root.join("sys-root"),
    };
    let engine = Engine::start();
    let fake = Fake::new(engine.clone());
    let port = free_port();
    let mut c = Config {
        port,
        engine_ports: (41310, 41399),
        load_timeout: Duration::from_secs(10),
        load_poll: Duration::from_millis(5),
        stop_wait: Duration::from_secs(3),
        keepalive: Duration::from_millis(100),
        loaded_poll: Duration::from_millis(50),
        rescan_every: Duration::from_secs(3600),
        ai_check: Duration::from_millis(50),
        tick: Duration::from_millis(10),
        bind_to: None,
        body_limit: 64 << 20,
    };
    cfg(&mut c);
    let scanner: Scanner = Box::new(|_, _| {
        let mut e = EngineState::missing(EngineId::LlamaCpp);
        e.installed = true;
        Found {
            engines: vec![e],
            models: vec![
                model("Alpha", false),
                model("Beta", false),
                model("Delta", false),
                model("Gamma", true),
            ],
            done: true,
            ..Found::default()
        }
    });
    let dir = Director::with(c, world, vec![fake.clone() as Arc<dyn Adapter>], scanner);
    let serving = tokio::spawn(serve(dir.clone()));
    // Up when the socket answers.
    let sock = dir.world.dirs.socket();
    for _ in 0..200 {
        if std::os::unix::net::UnixStream::connect(&sock).is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    T {
        root,
        dir,
        fake,
        engine,
        port,
        serving,
    }
}

impl T {
    async fn stop(self) {
        self.dir.shutdown().await;
        let _ = tokio::time::timeout(Duration::from_secs(5), self.serving).await;
        let _ = std::fs::remove_dir_all(&self.dir.world.dirs.runtime);
        let _ = std::fs::remove_dir_all(&self.root);
    }

    async fn call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, crate::client::Failed> {
        let sock = self.dir.world.dirs.socket();
        let m = method.to_string();
        tokio::task::spawn_blocking(move || {
            let mut c = crate::client::Client::connect(&sock, Some(Duration::from_secs(20)))?;
            c.call_value(&m, params)
        })
        .await
        .unwrap()
    }

    async fn post(&self, body: &str) -> (u16, String) {
        self.req("POST", "/v1/chat/completions", &[], body).await
    }

    async fn req(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, String) {
        let (port, m, p, b) = (
            self.port,
            method.to_string(),
            path.to_string(),
            body.to_string(),
        );
        let h: Vec<(String, String)> = headers
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        tokio::task::spawn_blocking(move || raw(port, &m, &p, &h, &b))
            .await
            .unwrap()
    }

    fn loaded(&self) -> Vec<String> {
        self.dir
            .inner
            .lock()
            .unwrap()
            .slots
            .iter()
            .map(|s| s.name.clone())
            .collect()
    }

    fn queued(&self) -> usize {
        self.dir.inner.lock().unwrap().queue.len()
    }
}

/// One HTTP/1.1 request (Connection: close): status and body (de-chunked).
fn raw(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: &str,
) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut extra = String::new();
    let mut host = format!("127.0.0.1:{port}");
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("host") {
            host = v.clone();
        } else {
            extra.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, rest) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let body = if head.to_lowercase().contains("transfer-encoding: chunked") {
        dechunk(rest)
    } else {
        rest.to_string()
    };
    (status, format!("{}\n\n{body}", head.to_lowercase()))
}

fn dechunk(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((size, rest)) = s.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 || rest.len() < n {
            break;
        }
        out.push_str(&rest[..n]);
        s = rest[n..].trim_start_matches("\r\n");
    }
    out
}

/// A streaming request read until `until` shows, then the socket dropped.
fn stream_then_hang_up(port: u16, body: &str, until: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut seen = String::new();
    let mut buf = [0u8; 512];
    while !seen.contains(until) {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => seen.push_str(&String::from_utf8_lossy(&buf[..n])),
        }
    }
    let _ = s.shutdown(std::net::Shutdown::Both);
    seen
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "waited too long for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// -------------------------------------------------------------------- tests

/// Routing: no model and no default (400), the default, an unknown name
/// (404 with the names), a model on a disconnected drive (409).
#[tokio::test(flavor = "multi_thread")]
async fn routing_default_unknown_and_offline() {
    let t = start("routing", Settings::default(), |_| {}).await;
    let (s, b) = t.post(r#"{"messages":[]}"#).await;
    assert_eq!(s, 400, "{b}");
    assert!(
        b.contains("Choose a default model in Gimbal Manager"),
        "{b}"
    );
    assert!(b.contains(r#""type":"invalid_request_error""#), "{b}");
    let (s, b) = t.post(r#"{"model":"nope","messages":[]}"#).await;
    assert_eq!(s, 404);
    assert!(
        b.contains("No model named nope. Models here: alpha-q4, beta-q4, delta-q4."),
        "{b}"
    );
    let (s, b) = t.post(r#"{"model":"gamma-q4","messages":[]}"#).await;
    assert_eq!(s, 409);
    assert!(
        b.contains("gamma-q4 is on a drive that isn't connected: Gone drive."),
        "{b}"
    );
    t.call(
        "settings.set",
        serde_json::json!({ "default_model": "beta-q4" }),
    )
    .await
    .unwrap();
    let (s, b) = t.post(r#"{"messages":[],"model":"default"}"#).await;
    assert_eq!(s, 200, "{b}");
    assert!(
        b.contains(r#""model":"engine-beta-q4""#),
        "the engine's own name: {b}"
    );
    // No model at all: the default, put into the body.
    let (s, _) = t.post(r#"{"messages":[]}"#).await;
    assert_eq!(s, 200);
    assert_eq!(
        t.engine.seen.lock().unwrap().last().unwrap(),
        "engine-beta-q4"
    );
    // The engine's own name and an alias find it too.
    let (s, _) = t.post(r#"{"model":"engine-beta-q4","messages":[]}"#).await;
    assert_eq!(s, 404, "the engine's name only through its registration");
    // /v1/models: the three online models, their context, loaded.
    let (s, b) = t.req("GET", "/v1/models", &[], "").await;
    assert_eq!(s, 200);
    let v: serde_json::Value = serde_json::from_str(b.split_once("\n\n").unwrap().1).unwrap();
    let ids: Vec<&str> = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["alpha-q4", "beta-q4", "delta-q4"]);
    assert_eq!(v["data"][1]["loaded"], true);
    assert_eq!(v["data"][1]["context_length"], 32_768);
    assert_eq!(v["data"][1]["meta"]["n_ctx"], 32_768);
    let (_, b) = t.req("GET", "/health", &[], "").await;
    assert!(b.contains(r#"{"loaded":"beta-q4","ok":true}"#), "{b}");
    let (_, b) = t.req("GET", "/api/tags", &[], "").await;
    assert!(b.contains(r#""name":"alpha-q4""#), "{b}");
    let (_, b) = t
        .req("POST", "/api/show", &[], r#"{"model":"alpha-q4"}"#)
        .await;
    assert!(b.contains(r#""llama.context_length":32768"#), "{b}");
    t.stop().await;
}

/// Host and Origin checks (DNS rebinding, web pages), no CORS headers, and
/// the body cap.
#[tokio::test(flavor = "multi_thread")]
async fn host_origin_and_the_body_cap() {
    let t = start("safety", Settings::default(), |c| c.body_limit = 1024).await;
    let (s, b) = t
        .req("GET", "/v1/models", &[("Host", "evil.example:13300")], "")
        .await;
    assert_eq!(s, 403, "{b}");
    let (s, b) = t
        .req(
            "GET",
            "/v1/models",
            &[("Origin", "http://evil.example")],
            "",
        )
        .await;
    assert_eq!(s, 403);
    assert!(b.contains("Requests from web pages aren't allowed."), "{b}");
    assert!(!b.contains("access-control"), "no CORS headers: {b}");
    let origin = format!("http://localhost:{}", t.port);
    let host = format!("localhost:{}", t.port);
    let (s, _) = t
        .req(
            "GET",
            "/v1/models",
            &[("Origin", &origin), ("Host", &host)],
            "",
        )
        .await;
    assert_eq!(s, 200);
    let big = format!(
        r#"{{"model":"alpha-q4","messages":"{}"}}"#,
        "x".repeat(2000)
    );
    let (s, b) = t.post(&big).await;
    assert_eq!(s, 413, "{b}");
    assert!(
        t.fake.log().is_empty(),
        "nothing loaded for a refused request"
    );
    t.stop().await;
}

/// Two clients on one model at once: both forwarded, not serialized.
#[tokio::test(flavor = "multi_thread")]
async fn two_clients_on_one_model_at_once() {
    let t = start("two", Settings::default(), |_| {}).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    *t.engine.delay.lock().unwrap() = Duration::from_millis(60);
    let body = r#"{"model":"alpha-q4","stream":true,"max_tokens":6}"#;
    let (a, b) = tokio::join!(t.post(body), t.post(body));
    assert_eq!((a.0, b.0), (200, 200));
    assert!(a.1.contains("data: [DONE]") && b.1.contains("data: [DONE]"));
    assert_eq!(t.engine.most.load(Ordering::SeqCst), 2, "at the same time");
    assert_eq!(t.fake.log(), ["load alpha-q4 32768"]);
    t.stop().await;
}

/// A swap waits for the answer in progress; new requests for the old model
/// queue behind it (the doors close), and go after the new model.
#[tokio::test(flavor = "multi_thread")]
async fn a_swap_waits_for_the_answer_and_the_doors_close() {
    let t = start("swap", Settings::default(), |_| {}).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    *t.engine.delay.lock().unwrap() = Duration::from_millis(40);
    let order = Arc::new(Mutex::new(Vec::new()));
    let long = {
        let (port, order) = (t.port, order.clone());
        tokio::task::spawn_blocking(move || {
            let r = raw(
                port,
                "POST",
                "/v1/chat/completions",
                &[],
                r#"{"model":"alpha-q4","stream":true,"max_tokens":20}"#,
            );
            order.lock().unwrap().push("alpha-long");
            r
        })
    };
    until("the long answer", || {
        t.engine.active.load(Ordering::SeqCst) == 1
    })
    .await;
    let swap = {
        let (port, order) = (t.port, order.clone());
        tokio::task::spawn_blocking(move || {
            let r = raw(
                port,
                "POST",
                "/v1/chat/completions",
                &[],
                r#"{"model":"beta-q4","max_tokens":1}"#,
            );
            order.lock().unwrap().push("beta");
            r
        })
    };
    until("beta queued", || t.queued() == 1).await;
    let behind = {
        let (port, order) = (t.port, order.clone());
        tokio::task::spawn_blocking(move || {
            let r = raw(
                port,
                "POST",
                "/v1/chat/completions",
                &[],
                r#"{"model":"alpha-q4","max_tokens":1}"#,
            );
            order.lock().unwrap().push("alpha-behind");
            r
        })
    };
    until("alpha queued behind", || t.queued() == 2).await;
    assert_eq!(
        t.loaded(),
        ["alpha-q4"],
        "still the old model while it answers"
    );
    let (l, s, b) = (
        long.await.unwrap(),
        swap.await.unwrap(),
        behind.await.unwrap(),
    );
    assert_eq!((l.0, s.0, b.0), (200, 200, 200));
    assert!(
        l.1.contains("data: [DONE]"),
        "the answer in progress finished"
    );
    assert_eq!(t.engine.cancelled.load(Ordering::SeqCst), 0);
    assert_eq!(
        *order.lock().unwrap(),
        ["alpha-long", "beta", "alpha-behind"]
    );
    assert_eq!(
        t.fake.log(),
        [
            "load alpha-q4 32768",
            "unload alpha-q4",
            "load beta-q4 32768",
            "unload beta-q4",
            "load alpha-q4 32768"
        ]
    );
    let st = t.dir.status_blocking();
    let sw = st.last_swap.unwrap();
    assert_eq!(
        (sw.from.as_deref(), sw.to.as_str()),
        (Some("beta-q4"), "alpha-q4")
    );
    let log = std::fs::read_to_string(t.dir.world.dirs.log()).unwrap();
    assert!(
        log.contains("\tevent\tload\tengine=llama-cpp\tmodel=beta-q4\tcontext=32768"),
        "{log}"
    );
    assert!(
        log.contains("\tevent\trequest\t") && log.contains("waited_ms="),
        "{log}"
    );
    assert!(
        !log.contains("max_tokens") && !log.contains("messages"),
        "never the request's text"
    );
    t.stop().await;
}

/// A waiting client that hangs up leaves the queue: the swap it asked for
/// never happens, and the old model's doors open again.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_client_that_hangs_up_leaves_the_queue() {
    let t = start("leave", Settings::default(), |_| {}).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    *t.engine.delay.lock().unwrap() = Duration::from_millis(40);
    let long = {
        let port = t.port;
        tokio::task::spawn_blocking(move || {
            raw(
                port,
                "POST",
                "/v1/chat/completions",
                &[],
                r#"{"model":"alpha-q4","stream":true,"max_tokens":15}"#,
            )
        })
    };
    until("the long answer", || {
        t.engine.active.load(Ordering::SeqCst) == 1
    })
    .await;
    let port = t.port;
    let leaver = std::thread::spawn(move || {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let body = r#"{"model":"beta-q4","messages":[]}"#;
        s.write_all(
            format!(
                "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .unwrap();
        s
    });
    let s = leaver.join().unwrap();
    until("beta queued", || t.queued() == 1).await;
    drop(s);
    until("beta left the queue", || t.queued() == 0).await;
    let (st, _) = t.post(r#"{"model":"alpha-q4","max_tokens":1}"#).await;
    assert_eq!(st, 200, "alpha's doors are open again");
    assert_eq!(long.await.unwrap().0, 200);
    assert_eq!(t.fake.log(), ["load alpha-q4 32768"], "beta never loaded");
    t.stop().await;
}

/// A streaming client that hangs up mid-answer closes the engine's
/// connection: the engine stops, and the answer no longer counts.
#[tokio::test(flavor = "multi_thread")]
async fn a_streaming_client_that_hangs_up_stops_the_engine() {
    let t = start("hangup", Settings::default(), |_| {}).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    *t.engine.delay.lock().unwrap() = Duration::from_millis(30);
    let port = t.port;
    let seen = tokio::task::spawn_blocking(move || {
        stream_then_hang_up(
            port,
            r#"{"model":"alpha-q4","stream":true,"max_tokens":200}"#,
            "\"i\":2",
        )
    })
    .await
    .unwrap();
    assert!(seen.contains("\"i\":2"));
    until("the engine saw it", || {
        t.engine.cancelled.load(Ordering::SeqCst) == 1
    })
    .await;
    until("the answer stopped counting", || {
        t.dir
            .inner
            .lock()
            .unwrap()
            .slots
            .iter()
            .all(|s| s.in_flight == 0)
    })
    .await;
    assert_eq!(t.engine.done.load(Ordering::SeqCst), 0);
    t.stop().await;
}

/// "May stay loaded beside others": it loads without unloading, and a
/// later swap leaves it.
#[tokio::test(flavor = "multi_thread")]
async fn beside_others_stays_loaded() {
    let mut s = Settings::default();
    s.models.insert(
        "beta-q4".into(),
        ModelSettings {
            beside_others: true,
            ..ModelSettings::default()
        },
    );
    let t = start("beside", s, |_| {}).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    assert_eq!(t.post(r#"{"model":"beta-q4","max_tokens":1}"#).await.0, 200);
    assert_eq!(t.loaded(), ["alpha-q4", "beta-q4"]);
    assert_eq!(
        t.post(r#"{"model":"delta-q4","max_tokens":1}"#).await.0,
        200
    );
    assert_eq!(t.loaded(), ["beta-q4", "delta-q4"]);
    assert_eq!(
        t.fake.log(),
        [
            "load alpha-q4 32768",
            "load beta-q4 32768",
            "unload alpha-q4",
            "load delta-q4 32768"
        ]
    );
    t.stop().await;
}

/// Idle unload, with a clock moved forward.
#[tokio::test(flavor = "multi_thread")]
async fn idle_unload_with_a_fake_clock() {
    let s = Settings {
        idle_unload_min: Some(5),
        ..Settings::default()
    };
    let t = start("idle", s, |_| {}).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(t.loaded(), ["alpha-q4"], "not yet");
    t.dir.clock.advance(Duration::from_secs(4 * 60));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(t.loaded(), ["alpha-q4"], "4 minutes: not yet");
    t.dir.clock.advance(Duration::from_secs(2 * 60));
    until("the idle unload", || t.loaded().is_empty()).await;
    assert_eq!(t.fake.log(), ["load alpha-q4 32768", "unload alpha-q4"]);
    t.stop().await;
}

/// A streaming request waiting for a slow load gets SSE comments, then the
/// answer; a failed load ends the stream with one error event.
#[tokio::test(flavor = "multi_thread")]
async fn keepalive_comments_while_loading_and_the_error_event() {
    let t = start("sse", Settings::default(), |_| {}).await;
    *t.fake.load_delay.lock().unwrap() = Duration::from_millis(450);
    let (s, b) = t
        .post(r#"{"model":"alpha-q4","stream":true,"max_tokens":2}"#)
        .await;
    assert_eq!(s, 200);
    assert!(b.contains("content-type: text/event-stream"), "{b}");
    assert!(b.matches(": loading alpha-q4\n\n").count() >= 4, "{b}");
    assert!(
        b.contains(r#"data: {"i":1,"model":"engine-alpha-q4"}"#),
        "{b}"
    );
    t.fake
        .fail
        .lock()
        .unwrap()
        .insert("beta-q4".into(), "it ran out of memory".into());
    let (s, b) = t.post(r#"{"model":"beta-q4","stream":true}"#).await;
    assert_eq!(s, 200);
    assert!(b.contains(": loading beta-q4"), "{b}");
    let last = b.trim_end().lines().last().unwrap();
    assert!(last.starts_with(r#"data: {"error":"#), "{b}");
    assert!(
        last.contains("llama.cpp couldn't load beta-q4: it ran out of memory"),
        "{last}"
    );
    t.stop().await;
}

/// A load that dies is a plain error naming the engine and the reason; it
/// never hangs. The old model stays loaded and usable.
#[tokio::test(flavor = "multi_thread")]
async fn a_load_that_dies_is_a_plain_error() {
    let t = start("dies", Settings::default(), |_| {}).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    t.fake.fail.lock().unwrap().insert(
        "beta-q4".into(),
        "llama.cpp stopped while loading. Its last lines:\nerror loading model".into(),
    );
    let started = Instant::now();
    let (s, b) = t.post(r#"{"model":"beta-q4","messages":[]}"#).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(s, 502, "{b}");
    assert!(
        b.contains("llama.cpp couldn't load beta-q4: llama.cpp stopped while loading."),
        "{b}"
    );
    assert!(b.contains(r#""type":"server_error""#));
    t.stop().await;
}

/// The memory check: 507 through the endpoint (never loaded anyway),
/// `memory` through the socket with the numbers; Load anyway once; Always
/// load this model skips it.
#[tokio::test(flavor = "multi_thread")]
async fn the_memory_check_load_anyway_and_always_load() {
    let t = start("memory", Settings::default(), |_| {}).await;
    put(
        &t.root,
        "sys-root/proc/meminfo",
        "MemTotal: 8000000 kB\nMemAvailable: 6291456 kB\n",
    );
    *t.fake.need_mib.lock().unwrap() = Some(50 * 1024);
    let (s, b) = t.post(r#"{"model":"alpha-q4","messages":[]}"#).await;
    assert_eq!(s, 507, "{b}");
    assert!(
        b.contains("Needs about 50 GB; 6 GB is free (RAM 6 GB), keeping 3.5 GB for the screens. Load it from Gimbal Manager → AI → Local AI to load it anyway."),
        "{b}"
    );
    let e = t
        .call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap_err();
    assert_eq!(e.code.as_deref(), Some("memory"));
    let check: crate::protocol::MemoryCheck = serde_json::from_value(e.data.unwrap()).unwrap();
    assert_eq!(check.need_mib, Some(50 * 1024));
    assert!(t.fake.log().is_empty());
    t.call(
        "load",
        serde_json::json!({ "name": "alpha-q4", "anyway": true }),
    )
    .await
    .unwrap();
    assert_eq!(t.fake.log(), ["load alpha-q4 32768"]);
    t.call(
        "settings.set",
        serde_json::json!({ "models": { "beta-q4": { "always_load": true } } }),
    )
    .await
    .unwrap();
    assert_eq!(t.post(r#"{"model":"beta-q4","max_tokens":1}"#).await.0, 200);
    let log = std::fs::read_to_string(t.dir.world.dirs.log()).unwrap();
    assert!(
        log.contains("model=beta-q4\tcontext=32768") && log.contains("checked=false"),
        "{log}"
    );
    t.stop().await;
}

/// The socket: its permissions, every method, a bad version, settings
/// checked, and events in order.
#[tokio::test(flavor = "multi_thread")]
async fn the_socket_methods_versions_and_events() {
    use std::os::unix::fs::PermissionsExt;
    let t = start("socket", Settings::default(), |_| {}).await;
    let sock = t.dir.world.dirs.socket();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&sock), 0o600);
    assert_eq!(mode(sock.parent().unwrap()), 0o700);
    let hello = t.call("hello", serde_json::json!({})).await.unwrap();
    assert_eq!(hello["versions"], serde_json::json!([1]));
    assert_eq!(hello["program"], "gimbal-ai");
    let models = t.call("models", serde_json::json!({})).await.unwrap();
    assert_eq!(models.as_array().unwrap().len(), 4);
    assert_eq!(models[0]["name"], "alpha-q4");
    assert!(
        t.call("engines", serde_json::json!({})).await.unwrap()[0]["installed"]
            .as_bool()
            .unwrap()
    );
    assert_eq!(
        t.call("settings.get", serde_json::json!({})).await.unwrap()["reserve_mib"],
        3584
    );
    let e = t
        .call("settings.set", serde_json::json!({ "reserve_mib": "lots" }))
        .await
        .unwrap_err();
    assert_eq!(e.code.as_deref(), Some("bad"));
    let e = t
        .call(
            "settings.set",
            serde_json::json!({ "models": { "nope": { "context": 8192 } } }),
        )
        .await
        .unwrap_err();
    assert!(e.message.contains("nope isn't one of the models"), "{e}");
    let s = t
        .call(
            "settings.set",
            serde_json::json!({ "reserve_mib": 4096, "slow_when_busy": true, "idle_unload_min": 15,
                                "models": { "alpha-q4": { "context": 16384 } } }),
        )
        .await
        .unwrap();
    assert_eq!(
        (s["reserve_mib"].as_u64(), s["slow_when_busy"].as_bool()),
        (Some(4096), Some(true))
    );
    let on_disk = Settings::load(&t.dir.world.dirs.settings());
    assert_eq!(on_disk.model("alpha-q4").context, Some(16_384));
    assert_eq!(
        t.call("rescan", serde_json::json!({})).await.unwrap()["models"],
        4
    );
    let e = t
        .call("calibrate", serde_json::json!({}))
        .await
        .unwrap_err();
    assert_eq!(e.message, "Calibration comes in a later version.");
    let e = t.call("nope", serde_json::json!({})).await.unwrap_err();
    assert!(e.message.contains("isn't a method"));
    // A version this director doesn't speak.
    let sock2 = sock.clone();
    let answer = tokio::task::spawn_blocking(move || {
        let mut s = std::os::unix::net::UnixStream::connect(&sock2).unwrap();
        s.write_all(b"{\"v\": 7, \"id\": 3, \"method\": \"hello\"}\n")
            .unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        line
    })
    .await
    .unwrap();
    assert!(
        answer.contains("This director speaks protocol version 1, not 7."),
        "{answer}"
    );
    assert!(answer.contains(r#""id":3"#) && answer.contains(r#""code":"version""#));
    // Events, in order, while another connection loads.
    let sock3 = sock.clone();
    let events = tokio::task::spawn_blocking(move || {
        let c = crate::client::Client::connect(&sock3, Some(Duration::from_secs(10))).unwrap();
        let mut got = Vec::new();
        let _ = c.events(|e| {
            let kind = e["event"].as_str().unwrap_or("").to_string();
            let done = kind == "loaded";
            got.push(kind);
            !done
        });
        got
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    let got = events.await.unwrap();
    let kinds: Vec<&str> = got
        .iter()
        .map(String::as_str)
        .filter(|k| *k != "queue")
        .collect();
    assert_eq!(kinds, ["loading", "loaded"]);
    assert!(got.first().is_some_and(|k| k == "queue"), "{got:?}");
    // The context the person set is the one it loads at; status says so.
    assert_eq!(t.fake.log(), ["load alpha-q4 16384"]);
    let st: crate::protocol::Status =
        serde_json::from_value(t.call("status", serde_json::json!({})).await.unwrap()).unwrap();
    assert_eq!(st.loaded[0].name, "alpha-q4");
    assert_eq!(st.loaded[0].context, 16_384);
    assert_eq!(st.memory.reserve_mib, 4096);
    t.call("unload", serde_json::json!({})).await.unwrap();
    assert!(t.loaded().is_empty());
    t.stop().await;
}

/// AI off at the start: the director exits at once and binds nothing.
#[tokio::test(flavor = "multi_thread")]
async fn ai_off_at_the_start_exits() {
    let root = std::env::temp_dir().join(format!("gimbal-ai4-dir-off-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    put(
        &root,
        "home/.config/gimbal/agents.json",
        r#"{"enabled": false}"#,
    );
    let rec = Arc::new(crate::sys::Recorded::new(&root.join("rec")));
    let port = free_port();
    let dirs = crate::dirs::Dirs::under(&root.join("home"));
    let world = World {
        run: rec.clone(),
        http: rec,
        dirs,
        apps_json: root.join("apps.json"),
        root: root.clone(),
    };
    let cfg = Config {
        port,
        ..Config::default()
    };
    let dir = Director::with(cfg, world, Vec::new(), Box::new(|_, _| Found::default()));
    let r = tokio::time::timeout(Duration::from_secs(2), serve(dir.clone())).await;
    assert_eq!(r, Ok(Ok(())));
    assert!(
        TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "nothing listens"
    );
    assert!(!dir.world.dirs.socket().exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// AI turned off while it runs: it unloads what it loaded, then exits.
#[tokio::test(flavor = "multi_thread")]
async fn ai_turned_off_while_running_unloads_then_exits() {
    let t = start("turned-off", Settings::default(), |_| {}).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    put(
        &t.root,
        "home/.config/gimbal/agents.json",
        r#"{"enabled": false}"#,
    );
    let T {
        serving,
        fake,
        root,
        port,
        dir,
        ..
    } = t;
    let r = tokio::time::timeout(Duration::from_secs(5), serving).await;
    assert!(matches!(r, Ok(Ok(Ok(())))), "it exited");
    assert_eq!(fake.log(), ["load alpha-q4 32768", "unload alpha-q4"]);
    assert!(
        TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "the port is free"
    );
    assert!(!dir.world.dirs.socket().exists(), "the socket is gone");
    let _ = std::fs::remove_dir_all(&dir.world.dirs.runtime);
    let _ = std::fs::remove_dir_all(&root);
}

/// The fit targets: the reserve on the display card in ROCm's order.
#[test]
fn fit_target_puts_the_reserve_on_the_display_card() {
    let root = std::env::temp_dir().join(format!("gimbal-ai4-fit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (n, loc, simd) in [(0, 0, 0), (1, 4352, 168), (2, 768, 168)] {
        put(
            &root,
            &format!("sys/class/kfd/kfd/topology/nodes/{n}/properties"),
            &format!("simd_count {simd}\nlocation_id {loc}\ndomain 0\n"),
        );
    }
    put(
        &root,
        "sys/class/drm/card1/device/uevent",
        "PCI_SLOT_NAME=0000:03:00.0\n",
    );
    put(&root, "sys/class/drm/card1-DP-1/status", "connected\n");
    // ROCm0 is 11:00.0 here, ROCm1 the display card.
    assert_eq!(fit_target(&root, 3584), "1024,3584");
    // What the desktop uses on a card already is added (ROCm doesn't see it).
    put(
        &root,
        "sys/class/drm/card1/device/mem_info_vram_used",
        "1283457024\n",
    );
    assert_eq!(fit_target(&root, 3584), "1024,4808");
    assert_eq!(fit_target(&root.join("none"), 3584), "1024");
    let _ = std::fs::remove_dir_all(&root);
}
