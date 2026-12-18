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
    /// AI4b: a fill this long (tokens, 4 characters each) crashes it.
    crash_at: AtomicUsize,
    /// AI4b: the fill's answer has the number.
    right: std::sync::atomic::AtomicBool,
    /// AI4b: how long a fill takes.
    fill_delay: Mutex<Duration>,
    fills: AtomicUsize,
}

impl Engine {
    fn start() -> Arc<Engine> {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let e = Arc::new(Engine {
            port: l.local_addr().unwrap().port(),
            delay: Mutex::new(Duration::from_millis(20)),
            chunks: AtomicUsize::new(5),
            crash_at: AtomicUsize::new(usize::MAX),
            right: std::sync::atomic::AtomicBool::new(true),
            fill_delay: Mutex::new(Duration::from_millis(10)),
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
        if self.calibration(&first, &v, s.try_clone().unwrap()) {
            return;
        }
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

impl Engine {
    /// AI4b's routes: `/tokenize` (4 characters a token) and Thorough's
    /// fill (a chat request asking for the code), which can crash, answer
    /// right or wrong, and sees a client that hangs up.
    fn calibration(&self, first: &str, v: &serde_json::Value, mut w: TcpStream) -> bool {
        let reply = |w: &mut TcpStream, b: String| {
            let _ = w.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                    b.len()
                )
                .as_bytes(),
            );
        };
        if first.contains("/tokenize") {
            let n = v["content"].as_str().unwrap_or("").len() / 4;
            reply(
                &mut w,
                serde_json::json!({ "tokens": vec![0; n] }).to_string(),
            );
            return true;
        }
        let Some(text) = v.pointer("/messages/0/content").and_then(|c| c.as_str()) else {
            return false;
        };
        let Some(i) = text.find("the code for today is ") else {
            return false;
        };
        let tokens = text.len() / 4;
        self.fills.fetch_add(1, Ordering::SeqCst);
        // Reading the prompt, in small steps: a client that hangs up is
        // seen (and counted as cancelled).
        let until = Instant::now() + *self.fill_delay.lock().unwrap();
        w.set_nonblocking(true).unwrap();
        while Instant::now() < until {
            let mut b = [0u8; 1];
            match w.peek(&mut b) {
                Ok(0) => {
                    self.cancelled.fetch_add(1, Ordering::SeqCst);
                    return true;
                }
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        w.set_nonblocking(false).unwrap();
        if tokens >= self.crash_at.load(Ordering::SeqCst) {
            // Out of memory: the connection just closes.
            return true;
        }
        let code: String = text[i + 22..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        let answer = if self.right.load(Ordering::SeqCst) {
            code
        } else {
            "I don't know.".into()
        };
        self.done.fetch_add(1, Ordering::SeqCst);
        reply(
            &mut w,
            serde_json::json!({
                "choices": [{ "message": { "content": answer } }],
                "timings": { "prompt_n": tokens, "prompt_per_second": 1000.0,
                             "predicted_n": 128, "predicted_per_second": 50.0 },
            })
            .to_string(),
        );
        true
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
    /// AI4b: on the cards up to the first size, loads at all up to the
    /// second.
    sizes: Mutex<(u64, u64)>,
    /// AI4b: the scratch screens' card fills by this much a token (bytes)
    /// as a test load runs, from what it used before.
    card: Mutex<Option<(PathBuf, u64)>>,
    per_token: Mutex<u64>,
    aborted: std::sync::atomic::AtomicBool,
    /// AI4b: a test load is in progress, and how long one takes.
    testing: std::sync::atomic::AtomicBool,
    test_delay: Mutex<Duration>,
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
            sizes: Mutex::new((u64::MAX, u64::MAX)),
            card: Mutex::new(None),
            per_token: Mutex::new(0),
            aborted: std::sync::atomic::AtomicBool::new(false),
            testing: std::sync::atomic::AtomicBool::new(false),
            test_delay: Mutex::new(Duration::from_millis(30)),
        })
    }

    /// The scratch card's use: what it used before, plus `context` tokens.
    fn fill_card(&self, context: u64) {
        if let Some((p, base)) = self.card.lock().unwrap().as_ref() {
            let used = base + context * *self.per_token.lock().unwrap();
            std::fs::write(p, format!("{used}\n")).unwrap();
        }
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
        // Its memory comes back.
        self.fill_card(0);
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
    fn calibration(&self) -> crate::engines::Calib {
        crate::engines::Calib::Loads {
            placement: true,
            probe: false,
        }
    }
    /// The card fills over the load's time; a stop ends it at once.
    fn test_load(
        &self,
        _sys: &Sys,
        _st: &EngineState,
        _m: &Model,
        context: Option<u64>,
        place: &Place,
    ) -> Result<crate::engines::TestLoad, crate::engines::TestFail> {
        let c = context.unwrap_or(32_768);
        self.aborted.store(false, Ordering::SeqCst);
        self.testing.store(true, Ordering::SeqCst);
        self.log
            .lock()
            .unwrap()
            .push(format!("test {} {c}", place.name));
        let delay = *self.test_delay.lock().unwrap();
        let start = Instant::now();
        let stopped = loop {
            let part = (start.elapsed().as_secs_f64() / delay.as_secs_f64().max(0.001)).min(1.0);
            self.fill_card((c as f64 * part) as u64);
            if self.aborted.load(Ordering::SeqCst) {
                break true;
            }
            if start.elapsed() >= delay {
                break false;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        self.testing.store(false, Ordering::SeqCst);
        let (cards, all) = *self.sizes.lock().unwrap();
        if stopped || c > all {
            self.fill_card(0);
            return Err(crate::engines::TestFail {
                too_big: true,
                why: if stopped {
                    "stopped while loading".into()
                } else {
                    "out of memory".into()
                },
            });
        }
        self.live
            .lock()
            .unwrap()
            .push((place.name.clone(), place.unit.clone()));
        Ok(crate::engines::TestLoad {
            loaded: Loaded {
                address: format!("http://127.0.0.1:{}", self.engine.port),
                engine_name: format!("engine-{}", place.name),
                unit: Some(place.unit.clone()),
                key: None,
            },
            outcome: if c <= cards {
                crate::calibration::Outcome::OnCards
            } else {
                crate::calibration::Outcome::PartInRam
            },
            context: c,
            guess: None,
            engine: Vec::new(),
        })
    }
    fn abort_load(&self, _sys: &Sys, _place: &Place) {
        self.aborted.store(true, Ordering::SeqCst);
    }
    fn tokenize_url(&self, l: &Loaded) -> Option<String> {
        Some(format!("{}/tokenize", l.address))
    }
}

/// A fake Project Maya (AI4b): a load at a size saves it as Maya's own
/// (Maya does, through `/api/context`); its numbers are `/api/context`'s.
struct FakeMaya {
    engine: Arc<Engine>,
    ctx: Mutex<u64>,
    loads: Mutex<Vec<u64>>,
}

impl Adapter for FakeMaya {
    fn id(&self) -> EngineId {
        EngineId::Maya
    }
    fn find(&self, _sys: &Sys) -> EngineState {
        let mut s = EngineState::missing(EngineId::Maya);
        s.installed = true;
        s
    }
    fn calibration(&self) -> crate::engines::Calib {
        crate::engines::Calib::Estimate
    }
    fn load(
        &self,
        _sys: &Sys,
        _st: &EngineState,
        _m: &Model,
        context: u64,
        _place: &Place,
    ) -> Result<Loaded, String> {
        *self.ctx.lock().unwrap() = context;
        self.loads.lock().unwrap().push(context);
        Ok(Loaded {
            address: format!("http://127.0.0.1:{}", self.engine.port),
            engine_name: "maya-mu".into(),
            unit: Some("gimbal-maya.service".into()),
            key: None,
        })
    }
    fn unload_loaded(&self, _: &Sys, _: &EngineState, _: &Model, _: &Loaded) -> Result<(), String> {
        Ok(())
    }
    /// 1 GB of cache at its size now (8 KiB a token at 128K).
    fn numbers(&self, _sys: &Sys, _l: &Loaded) -> Option<serde_json::Value> {
        let c = *self.ctx.lock().unwrap();
        Some(serde_json::json!({
            "context": c, "min": 4096, "max": 1_048_576, "trained": 1_048_576,
            "tested": 262_144, "kv_gb": c as f64 / 131_072.0, "kv_ctx": c,
        }))
    }
    fn tokenize_url(&self, l: &Loaded) -> Option<String> {
        Some(format!("{}/tokenize", l.address))
    }
}

/// A fake Ollama (AI4b T6): its models keep their own size; `set_context`
/// records what it was asked (and how many answers had finished then).
struct FakeOllama {
    engine: Arc<Engine>,
    running: std::sync::atomic::AtomicBool,
    calls: Mutex<Vec<(Option<u64>, usize)>>,
}

impl Adapter for FakeOllama {
    fn id(&self) -> EngineId {
        EngineId::Ollama
    }
    fn find(&self, _sys: &Sys) -> EngineState {
        let mut s = EngineState::missing(EngineId::Ollama);
        s.installed = true;
        s.running = self.running.load(Ordering::SeqCst);
        s
    }
    fn load(
        &self,
        _sys: &Sys,
        _st: &EngineState,
        m: &Model,
        _context: u64,
        _place: &Place,
    ) -> Result<Loaded, String> {
        Ok(Loaded {
            address: format!("http://127.0.0.1:{}", self.engine.port),
            engine_name: m.name.clone(),
            unit: None,
            key: None,
        })
    }
    fn unload_loaded(&self, _: &Sys, _: &EngineState, _: &Model, _: &Loaded) -> Result<(), String> {
        Ok(())
    }
    fn set_context(
        &self,
        _sys: &Sys,
        _st: &EngineState,
        _m: &Model,
        context: Option<u64>,
    ) -> Result<(), String> {
        if !self.running.load(Ordering::SeqCst) {
            return Err(crate::engines::ollama::NOT_RUNNING.into());
        }
        self.calls
            .lock()
            .unwrap()
            .push((context, self.engine.done.load(Ordering::SeqCst)));
        Ok(())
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
    ollama: Arc<FakeOllama>,
    own: Arc<Mutex<Option<u64>>>,
    maya: Arc<FakeMaya>,
}

/// A port bound now and kept: handed to `serve_on`, so no other test can
/// take it between choosing it and the director listening on it.
fn bound_port() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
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
    start_with(name, settings, cfg, &[]).await
}

/// `start`, and with `"ollama"` a fake Ollama with one model, omega
/// (`omega-q4`), whose own size the test can change (AI4b T6); with
/// `"maya"` a fake Project Maya with one model, mu (`mu-q4`, 128K).
async fn start_with(
    name: &str,
    settings: Settings,
    cfg: impl FnOnce(&mut Config),
    extras: &[&str],
) -> T {
    start_with_setup(name, settings, cfg, extras, |_, _| {}).await
}

async fn start_with_setup(
    name: &str,
    settings: Settings,
    cfg: impl FnOnce(&mut Config),
    extras: &[&str],
    setup: impl FnOnce(&Path, &crate::sys::Recorded),
) -> T {
    let ollama = extras.contains(&"ollama");
    let maya = extras.contains(&"maya");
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
    setup(&root, &rec);
    let world = World {
        run: rec.clone(),
        http: rec,
        dirs,
        apps_json: root.join("apps.json"),
        root: root.join("sys-root"),
        ai_tools: root.join("ai-tools.json"),
        secret_tool: None,
        endpoints: crate::director::Endpoints::default(),
        agent_bin_dir: None,
        hf_program: None,
    };
    let engine = Engine::start();
    let fake = Fake::new(engine.clone());
    let (listener, port) = bound_port();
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
        quiet: Duration::from_secs(60),
        calib_poll: Duration::from_millis(20),
        approve_wait: Duration::from_secs(10),
        assistant_limit: Duration::from_secs(60),
        peer_check: PeerCheck::default(),
        tailnet_retry: Duration::from_secs(30),
        stall_after: Duration::from_millis(600),
        download_poll: Duration::from_millis(50),
    };
    cfg(&mut c);
    let own: Arc<Mutex<Option<u64>>> = Arc::new(Mutex::new(Some(8192)));
    let fake_ollama = Arc::new(FakeOllama {
        engine: engine.clone(),
        running: std::sync::atomic::AtomicBool::new(true),
        calls: Mutex::new(Vec::new()),
    });
    let fake_maya = Arc::new(FakeMaya {
        engine: engine.clone(),
        ctx: Mutex::new(131_072),
        loads: Mutex::new(Vec::new()),
    });
    let scanner: Scanner = {
        let (own, fo, fm) = (own.clone(), fake_ollama.clone(), fake_maya.clone());
        Box::new(move |_, _| {
            let mut e = EngineState::missing(EngineId::LlamaCpp);
            e.installed = true;
            let mut engines = vec![e];
            let mut models = vec![
                model("Alpha", false),
                model("Beta", false),
                model("Delta", false),
                model("Gamma", true),
            ];
            if ollama {
                let mut o = EngineState::missing(EngineId::Ollama);
                o.installed = true;
                o.running = fo.running.load(Ordering::SeqCst);
                engines.push(o);
                let mut m = Model::stub("ollama:omega:latest");
                m.name = "omega".into();
                m.format = Format::Ollama;
                m.bits = Some(4);
                m.context = *own.lock().unwrap();
                m.trained_context = Some(131_072);
                m.engines = vec![EngineId::Ollama];
                m.registered = vec![crate::model::Registration {
                    engine: EngineId::Ollama,
                    name: "omega:latest".into(),
                }];
                models.push(m);
            }
            if maya {
                let mut e = EngineState::missing(EngineId::Maya);
                e.installed = true;
                engines.push(e);
                let mut m = Model::stub("maya:maya-mu");
                m.name = "Mu".into();
                m.format = Format::Maya;
                m.bits = Some(4);
                // Maya's config: the size it saved last.
                m.context = Some(*fm.ctx.lock().unwrap());
                m.trained_context = Some(1_048_576);
                m.engines = vec![EngineId::Maya];
                m.registered = vec![crate::model::Registration {
                    engine: EngineId::Maya,
                    name: "maya-mu".into(),
                }];
                models.push(m);
            }
            Found {
                engines,
                models,
                done: true,
                ..Found::default()
            }
        })
    };
    let mut adapters = vec![fake.clone() as Arc<dyn Adapter>];
    if ollama {
        adapters.push(fake_ollama.clone() as Arc<dyn Adapter>);
    }
    if maya {
        adapters.push(fake_maya.clone() as Arc<dyn Adapter>);
    }
    let dir = Director::with(c, world, adapters, scanner);
    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
    let serving = tokio::spawn(super::serve_on(dir.clone(), listener));
    // Up when the socket answers; a director that stopped while starting
    // says why, here, rather than as a refused connection later.
    let sock = dir.world.dirs.socket();
    let begun = Instant::now();
    while std::os::unix::net::UnixStream::connect(&sock).is_err() {
        if serving.is_finished() {
            let why = serving.await;
            panic!("the director stopped while starting: {why:?}");
        }
        assert!(
            begun.elapsed() < Duration::from_secs(10),
            "the director didn't start in 10 s"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The socket is bound before the first scan and answers only after it:
    // one call, so the tests start with the models found.
    let sock2 = sock.clone();
    tokio::task::spawn_blocking(move || {
        crate::client::Client::connect(&sock2, Some(Duration::from_secs(20)))
            .and_then(|mut c| c.call_value("status", serde_json::json!({})))
            .expect("the director answers once it has scanned")
    })
    .await
    .unwrap();
    T {
        root,
        dir,
        fake,
        engine,
        port,
        serving,
        ollama: fake_ollama,
        own,
        maya: fake_maya,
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
    // AI8e F3: the status says what the load waits for.
    until("the queued step", || {
        t.dir.status_blocking().load_step
            == Some(crate::protocol::LoadStep {
                model: "beta-q4".into(),
                step: "queued".into(),
                other: Some("alpha-q4".into()),
            })
    })
    .await;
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
    *t.fake.load_delay.lock().unwrap() = Duration::from_millis(1000);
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
    assert_eq!(e.message, "calibrate needs a name.");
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
    let listening = t.dir.events.receiver_count();
    let sock3 = sock.clone();
    let events = tokio::task::spawn_blocking(move || {
        let c = crate::client::Client::connect(&sock3, Some(Duration::from_secs(10))).unwrap();
        let mut got = Vec::new();
        let _ = c.events(|e| {
            let mut kind = e["event"].as_str().unwrap_or("").to_string();
            let done = kind == "loaded";
            // AI8e F3: each loading event says its step.
            if let Some(step) = e["step"].as_str() {
                kind = format!("{kind} {step}");
            }
            got.push(kind);
            !done
        });
        got
    });
    until("the events connection to listen", || {
        t.dir.events.receiver_count() > listening
    })
    .await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    let got = events.await.unwrap();
    let kinds: Vec<&str> = got
        .iter()
        .map(String::as_str)
        .filter(|k| *k != "queue")
        .collect();
    assert_eq!(kinds, ["loading memory", "loading starting", "loaded"]);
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
    // Held through the test: had `serve` tried to bind it, it would say
    // "taken" rather than Ok, so Ok means it bound nothing.
    let (held, port) = bound_port();
    let dirs = crate::dirs::Dirs::under(&root.join("home"));
    let world = World {
        run: rec.clone(),
        http: rec,
        dirs,
        apps_json: root.join("apps.json"),
        root: root.clone(),
        ai_tools: root.join("ai-tools.json"),
        secret_tool: None,
        endpoints: crate::director::Endpoints::default(),
        agent_bin_dir: None,
        hf_program: None,
    };
    let cfg = Config {
        port,
        ..Config::default()
    };
    let dir = Director::with(cfg, world, Vec::new(), Box::new(|_, _| Found::default()));
    let r = tokio::time::timeout(Duration::from_secs(2), serve(dir.clone())).await;
    assert_eq!(r, Ok(Ok(())), "it exits without binding");
    drop(held);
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
    // The address is let go as the listener's task ends, just after.
    until("the port to be free", || {
        TcpListener::bind(("127.0.0.1", port)).is_ok()
    })
    .await;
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

// ------------------------------------------------------------ AI4b: calibration

/// A screens' card in the scratch tree (20 GiB, `used` in use) that the
/// fake engine fills as it loads.
fn add_card(t: &T, used: u64) -> PathBuf {
    let root = &t.dir.world.root;
    let d = "sys/class/drm/card1/device";
    put(root, &format!("{d}/uevent"), "PCI_SLOT_NAME=0000:03:00.0\n");
    put(
        root,
        &format!("{d}/mem_info_vram_total"),
        &format!("{}\n", 20u64 << 30),
    );
    put(
        root,
        &format!("{d}/mem_info_vram_used"),
        &format!("{used}\n"),
    );
    put(root, "sys/class/drm/card1-DP-2/status", "connected\n");
    let p = root.join(d).join("mem_info_vram_used");
    *t.fake.card.lock().unwrap() = Some((p.clone(), used));
    p
}

/// The next event that `ok` says is the one, within 20 s.
async fn wait_for(
    rx: &mut tokio::sync::broadcast::Receiver<serde_json::Value>,
    ok: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, rx.recv()).await {
            Ok(Ok(v)) if ok(&v) => return v,
            Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
            other => panic!("no such event: {other:?}"),
        }
    }
}

fn result_of(v: &serde_json::Value) -> crate::calibration::Calibration {
    serde_json::from_value(v["result"].clone()).unwrap()
}

fn log_text(t: &T) -> String {
    std::fs::read_to_string(t.dir.world.dirs.log()).unwrap_or_default()
}

/// Quick: doubling, one halfway step, both answers; nothing left loaded;
/// settings.json untouched; the log has sizes and memory; the result is
/// old once the reserve changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quick_finds_both_sizes_and_changes_nothing() {
    let t = start("cal-quick", Settings::default(), |_| {}).await;
    add_card(&t, 1 << 30);
    *t.fake.sizes.lock().unwrap() = (20_000, 30_000);
    let settings_before = std::fs::read(t.dir.world.dirs.settings()).unwrap();
    let mut rx = t.dir.subscribe();
    let v = t
        .call(
            "calibrate",
            serde_json::json!({ "name": "alpha-q4", "mode": "quick" }),
        )
        .await
        .unwrap();
    assert!(v["id"].as_u64().is_some(), "{v}");
    let p = wait_for(&mut rx, |e| {
        e["event"] == "calibrating" && e["paused"] == false
    })
    .await;
    assert_eq!(p["name"], "alpha-q4");
    let done = wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    let r = result_of(&done);
    assert!(r.finished);
    let sizes: Vec<u64> = r.tries.iter().map(|t| t.context).collect();
    assert_eq!(sizes, [8192, 16_384, 32_768, 24_576]);
    assert_eq!(r.on_cards.as_ref().unwrap().context, 16_384);
    assert_eq!(r.at_all.as_ref().unwrap().context, 24_576);
    assert_eq!(
        r.at_all.unwrap().screens_free_mib,
        Some(19 * 1024),
        "the screens' card's free memory is kept with each answer"
    );
    assert!(
        t.fake.live.lock().unwrap().is_empty(),
        "nothing left loaded"
    );
    assert!(t.loaded().is_empty());
    assert_eq!(
        std::fs::read(t.dir.world.dirs.settings()).unwrap(),
        settings_before,
        "nothing changes until Use this size"
    );
    let info = t
        .call("calibration", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    assert_eq!(info["result"]["on_cards"]["context"], 16_384);
    assert!(info["old"].is_null());
    assert!(info["quick_s"].as_f64().unwrap() > 0.0);
    let log = log_text(&t);
    assert!(
        log.contains("calibrate\tmodel=alpha-q4\tphase=quick\tsize=8192\toutcome=OnCards"),
        "{log}"
    );
    assert!(
        log.contains("free_mib=0000:03:00.0:19456(screens)"),
        "{log}"
    );
    // The reserve changed: the result is old and says why.
    t.call("settings.set", serde_json::json!({ "reserve_mib": 4096 }))
        .await
        .unwrap();
    let info = t
        .call("calibration", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    assert_eq!(
        info["old"],
        "Measured before the memory kept for the screens changed; run it again."
    );
    t.stop().await;
}

/// The screens' card is read every poll while a load runs: under the
/// reserve, that size doesn't fit and the load is stopped at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_load_that_eats_the_reserve_is_stopped() {
    let t = start("cal-reserve", Settings::default(), |_| {}).await;
    add_card(&t, 1 << 30);
    // 1.5 MiB a token: 8K tokens leave 7 GiB free; 16K would need 24 GiB
    // and cross the 3.5 GiB reserve two thirds of the way through.
    *t.fake.per_token.lock().unwrap() = 3 << 19;
    *t.fake.test_delay.lock().unwrap() = Duration::from_millis(400);
    let mut rx = t.dir.subscribe();
    t.call("calibrate", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    let done = wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    let r = result_of(&done);
    let at16 = r.tries.iter().find(|t| t.context == 16_384).unwrap();
    assert_eq!(at16.outcome, crate::calibration::Outcome::TooBig);
    assert!(
        at16.note
            .as_deref()
            .unwrap()
            .contains("under the 3.5 GB kept for them"),
        "{:?}",
        at16.note
    );
    assert!(
        at16.seconds < 0.35,
        "stopped before it finished: {}",
        at16.seconds
    );
    assert_eq!(r.on_cards.unwrap().context, 8192);
    assert_eq!(
        r.tries.iter().map(|t| t.context).collect::<Vec<_>>(),
        [8192, 16_384, 12_288],
        "the halfway step doesn't fit either"
    );
    t.stop().await;
}

/// A real request in the middle of a test load: the load stops, the request
/// is served first, and the same step is done again after a quiet minute
/// (the test clock).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_real_request_mid_load_comes_first() {
    let t = start("cal-midload", Settings::default(), |_| {}).await;
    add_card(&t, 1 << 30);
    *t.fake.test_delay.lock().unwrap() = Duration::from_secs(20);
    t.call("calibrate", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    until("a test load runs", || t.fake.testing.load(Ordering::SeqCst)).await;
    let asked = Instant::now();
    let (status, _) = t.post(r#"{"model":"beta-q4","messages":[]}"#).await;
    assert_eq!(status, 200);
    assert!(
        asked.elapsed() < Duration::from_secs(10),
        "served first, not after the test load: {:?}",
        asked.elapsed()
    );
    assert!(
        t.fake.aborted.load(Ordering::SeqCst),
        "the test load was stopped"
    );
    let s = t.dir.status_blocking();
    let c = s.calibration.unwrap();
    assert!(c.paused, "{c:?}");
    assert_eq!(c.why.as_deref(), Some("a request came in"));
    assert_eq!(t.loaded(), ["beta-q4"]);
    // Not before a quiet minute.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        t.fake
            .log()
            .iter()
            .filter(|l| l.starts_with("test"))
            .count(),
        1
    );
    *t.fake.test_delay.lock().unwrap() = Duration::from_millis(20);
    let mut rx = t.dir.subscribe();
    t.dir.clock.advance(Duration::from_secs(61));
    wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    let log = t.fake.log();
    let tests: Vec<&String> = log.iter().filter(|l| l.starts_with("test")).collect();
    assert_eq!(
        tests[0], tests[1],
        "the step is redone, not skipped: {log:?}"
    );
    assert!(
        log.contains(&"unload beta-q4".to_string()),
        "a swap first: {log:?}"
    );
    let text = log_text(&t);
    assert!(text.contains("calibrate-pause\tmodel=alpha-q4\twhy=a request came in"));
    assert!(t.loaded().is_empty());
    t.stop().await;
}

/// Thorough: a quarter, half and nearly all of the context; a request in
/// the middle of a fill closes it; the length is filled again after the
/// quiet minute; the answers' speeds are recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thorough_fills_three_lengths_and_gives_way_mid_fill() {
    let t = start("cal-thorough", Settings::default(), |_| {}).await;
    add_card(&t, 1 << 30);
    let mut rx = t.dir.subscribe();
    t.call(
        "calibrate",
        serde_json::json!({ "name": "alpha-q4", "mode": "thorough" }),
    )
    .await
    .unwrap();
    // No Quick result yet: Quick runs first.
    wait_for(&mut rx, |e| {
        e["event"] == "calibrating" && e["phase"] == "thorough"
    })
    .await;
    *t.engine.fill_delay.lock().unwrap() = Duration::from_secs(5);
    until("a fill runs", || t.engine.fills.load(Ordering::SeqCst) >= 1).await;
    let (status, _) = t.post(r#"{"model":"beta-q4","messages":[]}"#).await;
    assert_eq!(status, 200);
    until("the fill was closed", || {
        t.engine.cancelled.load(Ordering::SeqCst) >= 1
    })
    .await;
    *t.engine.fill_delay.lock().unwrap() = Duration::from_millis(10);
    t.dir.clock.advance(Duration::from_secs(61));
    let done = wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    let r = result_of(&done);
    assert!(r.finished && r.mode == crate::calibration::Mode::Thorough);
    assert_eq!(r.thorough_context, Some(32_768));
    let lengths: Vec<u64> = r.rows.iter().map(|x| x.length).collect();
    assert_eq!(lengths, [8192, 16_384, 31_744]);
    for row in &r.rows {
        assert!(row.answered && row.found, "{row:?}");
        assert_eq!(row.generate_tps, Some(50.0));
        assert!(row.prompt_tokens <= row.length && row.prompt_tokens > row.length * 9 / 10);
    }
    assert!(r.notes.iter().any(|n| n.contains("Quick ran first")));
    assert_eq!(
        t.engine.fills.load(Ordering::SeqCst),
        4,
        "the closed fill was done again"
    );
    // Never the text in the log: only lengths.
    let text = log_text(&t);
    assert!(!text.contains("code for today"));
    assert!(text.contains("phase=thorough\tsize=32768\tlength=8192"));
    t.stop().await;
}

/// A crash at the full length: one try halfway, and the result is the
/// largest that worked. A wrong answer isn't a failure.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_crash_at_full_length_tries_halfway_once() {
    let t = start("cal-crash", Settings::default(), |_| {}).await;
    add_card(&t, 1 << 30);
    t.engine.crash_at.store(28_000, Ordering::SeqCst);
    t.engine.right.store(false, Ordering::SeqCst);
    let mut rx = t.dir.subscribe();
    t.call(
        "calibrate",
        serde_json::json!({ "name": "alpha-q4", "mode": "thorough" }),
    )
    .await
    .unwrap();
    let done = wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    let r = result_of(&done);
    let rows: Vec<(u64, bool)> = r.rows.iter().map(|x| (x.length, x.answered)).collect();
    assert_eq!(
        rows,
        [
            (8192, true),
            (16_384, true),
            (31_744, false),
            (23_552, true)
        ]
    );
    assert!(r.rows[2].error.is_some());
    assert!(
        r.rows.iter().all(|x| !x.found),
        "answered, but missed the detail"
    );
    // The model loaded again after the crash.
    let loads = t
        .fake
        .log()
        .iter()
        .filter(|l| l.as_str() == "test alpha-q4 32768")
        .count();
    assert!(loads >= 3, "quick's, the fill's, and again after the crash");
    t.stop().await;
}

/// On battery it doesn't start ("waiting for mains power"); plugged in, it
/// runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn on_battery_it_waits_for_mains_power() {
    let t = start("cal-battery", Settings::default(), |_| {}).await;
    let root = t.dir.world.root.clone();
    put(&root, "sys/class/power_supply/BAT1/type", "Battery\n");
    put(&root, "sys/class/power_supply/ACAD/type", "Mains\n");
    put(&root, "sys/class/power_supply/ACAD/online", "0\n");
    let mut rx = t.dir.subscribe();
    t.call("calibrate", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    let p = wait_for(&mut rx, |e| e["event"] == "calibrating").await;
    assert_eq!(p["why"], "waiting for mains power");
    assert_eq!(p["paused"], true);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(t.fake.log().is_empty(), "nothing loaded on battery");
    let info = t
        .call("calibration", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    assert_eq!(info["on_battery"], true);
    put(&root, "sys/class/power_supply/ACAD/online", "1\n");
    wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    t.stop().await;
}

/// AI turned off in the middle of a test load: it stops, nothing loaded.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ai_off_mid_calibration_stops_with_nothing_loaded() {
    let t = start("cal-aioff", Settings::default(), |_| {}).await;
    add_card(&t, 1 << 30);
    *t.fake.test_delay.lock().unwrap() = Duration::from_secs(10);
    t.call("calibrate", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    until("a test load runs", || t.fake.testing.load(Ordering::SeqCst)).await;
    put(
        &t.root,
        "home/.config/gimbal/agents.json",
        r#"{"enabled": false}"#,
    );
    let ended = tokio::time::timeout(Duration::from_secs(5), t.dir.stopped()).await;
    assert!(ended.is_ok(), "the director stopped");
    assert!(t.fake.aborted.load(Ordering::SeqCst));
    assert!(t.fake.live.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&t.dir.world.dirs.runtime);
    let _ = std::fs::remove_dir_all(&t.root);
}

/// calibrate.cancel keeps what was measured, unfinished; a second request
/// for the same model replaces the first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_keeps_what_was_measured() {
    let t = start("cal-cancel", Settings::default(), |_| {}).await;
    add_card(&t, 1 << 30);
    *t.fake.test_delay.lock().unwrap() = Duration::from_millis(150);
    let mut rx = t.dir.subscribe();
    t.call("calibrate", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    // Two loads done, then stop.
    until("two tries", || {
        t.fake
            .log()
            .iter()
            .filter(|l| l.starts_with("test"))
            .count()
            >= 3
    })
    .await;
    let v = t
        .call(
            "calibrate.cancel",
            serde_json::json!({ "name": "alpha-q4" }),
        )
        .await
        .unwrap();
    assert_eq!(v["stopped"], true);
    let done = wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    let r = result_of(&done);
    assert!(!r.finished);
    assert!(r.tries.len() >= 2, "{:?}", r.tries);
    assert!(t.fake.live.lock().unwrap().is_empty());
    let s = t.dir.status_blocking();
    assert!(s.calibration.is_none() && s.calibration_waiting.is_empty());
    let info = t
        .call("calibration", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    assert_eq!(info["result"]["finished"], false);
    t.stop().await;
}

/// One model at a time: others wait in order.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_model_at_a_time_others_wait() {
    let t = start("cal-order", Settings::default(), |_| {}).await;
    add_card(&t, 1 << 30);
    *t.fake.test_delay.lock().unwrap() = Duration::from_millis(100);
    let mut rx = t.dir.subscribe();
    t.call("calibrate", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    t.call("calibrate", serde_json::json!({ "name": "beta-q4" }))
        .await
        .unwrap();
    let s = t.dir.status_blocking();
    assert_eq!(s.calibration_waiting, ["beta-q4"]);
    let first = wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    assert_eq!(first["name"], "alpha-q4");
    let second = wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    assert_eq!(second["name"], "beta-q4");
    t.stop().await;
}

// ------------------------------------------------------- AI4b T6: Ollama's size

fn file_model(t: &T, name: &str) -> crate::settings::ModelSettings {
    Settings::load(&t.dir.world.dirs.settings()).model(name)
}

/// The size is set on the model in Ollama; the size it replaced is kept
/// once (a number, or "none"); Use Ollama's own size puts it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ollamas_size_is_set_on_the_model_and_put_back() {
    let t = start_with("ol-size", Settings::default(), |_| {}, &["ollama"]).await;
    let calls = || t.ollama.calls.lock().unwrap().clone();
    let info = t.dir.models();
    let omega = info.iter().find(|m| m.name == "omega-q4").unwrap();
    assert_eq!(omega.context, 8192, "Ollama's own size");
    assert_eq!(omega.context_fixed, None, "it can be set now");
    t.call(
        "settings.set",
        serde_json::json!({ "models": { "omega-q4": { "context": 16384 } } }),
    )
    .await
    .unwrap();
    until("set in Ollama", || calls().len() == 1).await;
    assert_eq!(calls()[0].0, Some(16_384));
    let f = file_model(&t, "omega-q4");
    assert_eq!(f.ollama_own_ctx, Some(Some(8192)));
    assert_eq!(f.context, Some(16_384));
    t.call(
        "settings.set",
        serde_json::json!({ "models": { "omega-q4": { "context": 32768 } } }),
    )
    .await
    .unwrap();
    until("set again", || calls().len() == 2).await;
    assert_eq!(
        file_model(&t, "omega-q4").ollama_own_ctx,
        Some(Some(8192)),
        "recorded once"
    );
    // Use Ollama's own size.
    t.call(
        "settings.set",
        serde_json::json!({ "models": { "omega-q4": { "context": null } } }),
    )
    .await
    .unwrap();
    until("put back", || calls().len() == 3).await;
    assert_eq!(calls()[2].0, Some(8192));
    assert_eq!(file_model(&t, "omega-q4"), Default::default());
    // A model with no size of its own: "none" is recorded, and putting it
    // back clears the parameter.
    *t.own.lock().unwrap() = None;
    t.call("rescan", serde_json::json!({})).await.unwrap();
    t.call(
        "settings.set",
        serde_json::json!({ "models": { "omega-q4": { "context": 4096 } } }),
    )
    .await
    .unwrap();
    until("set", || calls().len() == 4).await;
    assert_eq!(file_model(&t, "omega-q4").ollama_own_ctx, Some(None));
    let text = std::fs::read_to_string(t.dir.world.dirs.settings()).unwrap();
    assert!(text.contains("\"ollama_own_ctx\": null"), "{text}");
    t.call(
        "settings.set",
        serde_json::json!({ "models": { "omega-q4": { "context": null } } }),
    )
    .await
    .unwrap();
    until("cleared", || calls().len() == 5).await;
    assert_eq!(calls()[4].0, None);
    // Changed outside Gimbal: the row shows Ollama's size as it is now.
    *t.own.lock().unwrap() = Some(2048);
    t.call("rescan", serde_json::json!({})).await.unwrap();
    let omega = t
        .dir
        .models()
        .into_iter()
        .find(|m| m.name == "omega-q4")
        .unwrap();
    assert_eq!(omega.context, 2048);
    t.stop().await;
}

/// Ollama not running: the size is set when it answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ollama_not_running_sets_it_when_it_answers() {
    let t = start_with("ol-down", Settings::default(), |_| {}, &["ollama"]).await;
    t.ollama.running.store(false, Ordering::SeqCst);
    let mut rx = t.dir.subscribe();
    t.call(
        "settings.set",
        serde_json::json!({ "models": { "omega-q4": { "context": 16384 } } }),
    )
    .await
    .unwrap();
    let e = wait_for(&mut rx, |e| e["event"] == "error").await;
    assert_eq!(
        e["message"],
        "Ollama isn't running; the size is set when it is."
    );
    assert!(t.ollama.calls.lock().unwrap().is_empty());
    t.ollama.running.store(true, Ordering::SeqCst);
    let e = wait_for(&mut rx, |e| e["event"] == "context").await;
    assert_eq!(e["context"], 16_384);
    t.stop().await;
}

/// A size set while the model answers waits for the answer, like a swap.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ollamas_size_waits_for_the_answer_in_progress() {
    let t = start_with("ol-wait", Settings::default(), |_| {}, &["ollama"]).await;
    *t.engine.delay.lock().unwrap() = Duration::from_millis(60);
    let port = t.port;
    let answer = tokio::task::spawn_blocking(move || {
        raw(
            port,
            "POST",
            "/v1/chat/completions",
            &[],
            r#"{"model":"omega-q4","stream":true,"max_tokens":10}"#,
        )
    });
    until("answering", || t.engine.active.load(Ordering::SeqCst) == 1).await;
    let done_before = t.engine.done.load(Ordering::SeqCst);
    t.call(
        "settings.set",
        serde_json::json!({ "models": { "omega-q4": { "context": 16384 } } }),
    )
    .await
    .unwrap();
    let (status, _) = answer.await.unwrap();
    assert_eq!(status, 200);
    until("set", || !t.ollama.calls.lock().unwrap().is_empty()).await;
    let (ctx, done_then) = t.ollama.calls.lock().unwrap()[0];
    assert_eq!(ctx, Some(16_384));
    assert_eq!(done_then, done_before + 1, "after the answer finished");
    t.stop().await;
}

/// Maya: Quick is one load and its own numbers (an estimate, capped by
/// what Maya has tested); Thorough at another size puts Maya's own size
/// back at the end (Maya saves a size that loads into its config).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn maya_is_estimated_and_its_own_size_comes_back() {
    let t = start_with("cal-maya", Settings::default(), |_| {}, &["maya"]).await;
    add_card(&t, 1 << 30);
    let mut rx = t.dir.subscribe();
    t.call(
        "calibrate",
        serde_json::json!({ "name": "mu-q4", "mode": "thorough" }),
    )
    .await
    .unwrap();
    let done = wait_for(&mut rx, |e| e["event"] == "calibrated").await;
    let r = result_of(&done);
    assert!(r.finished, "{r:?}");
    let fit = r.at_all.clone().unwrap();
    assert!(fit.estimated);
    assert_eq!(fit.context, 262_144, "capped at what Maya has tested");
    assert!(fit.notes[0].contains("Estimated from Project Maya's own numbers"));
    assert!(r.on_cards.is_none(), "Maya places its own layers");
    assert_eq!(r.thorough_context, Some(262_144));
    assert_eq!(r.rows.len(), 3);
    assert_eq!(
        *t.maya.loads.lock().unwrap(),
        [131_072, 262_144, 131_072],
        "its own size, the size tested, its own size again"
    );
    assert_eq!(
        *t.maya.ctx.lock().unwrap(),
        131_072,
        "Maya's config ends where it was"
    );
    assert!(log_text(&t).contains("calibrate-put-back\tmodel=mu-q4\tcontext=131072"));
    t.stop().await;
}

/// AI8e F4: a scan that saw a model loaded doesn't keep it "loaded" after
/// Unload (the page kept saying Loaded until it was shown again).
#[tokio::test(flavor = "multi_thread")]
async fn unload_clears_what_the_scan_saw() {
    let t = start("scanloaded", Settings::default(), |_| {}).await;
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    {
        // As if the last scan had found it loaded by its engine.
        let mut i = t.dir.inner.lock().unwrap();
        let names = i.names.clone();
        for m in i.models.iter_mut() {
            if names.of(m) == Some("alpha-q4") {
                m.loaded = true;
            }
        }
    }
    let loaded = |t: &T| {
        t.dir
            .models()
            .iter()
            .find(|m| m.name == "alpha-q4")
            .map(|m| m.loaded)
    };
    assert_eq!(loaded(&t), Some(true));
    t.call("unload", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    assert_eq!(loaded(&t), Some(false), "unloaded: the scan's flag is gone");
    t.call("load", serde_json::json!({ "name": "alpha-q4" }))
        .await
        .unwrap();
    assert_eq!(loaded(&t), Some(true));
    t.stop().await;
}

// --------------------------------------------------------------- AI5 tailnet

/// The tailnet door listens on one fixed loopback port (13304), so the
/// tailnet tests take turns; everything else in the suite runs in parallel.
static TAIL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn tail_wait_closed() {
    until("the tailnet door to close", || {
        TcpStream::connect(("127.0.0.1", crate::tailnet::PORT)).is_err()
    })
    .await;
}

fn tail_status_json(login: &str, dns: &str, certs: bool, running: bool) -> String {
    tail_status_state(
        login,
        dns,
        certs,
        if running { "Running" } else { "NeedsLogin" },
    )
}

fn tail_status_state(login: &str, dns: &str, certs: bool, state: &str) -> String {
    let certs = if certs {
        format!("[\"{dns}\"]")
    } else {
        "[]".into()
    };
    format!(
        r#"{{"BackendState":"{state}","CertDomains":{certs},"Self":{{"UserID":42,"DNSName":"{dns}.","HostName":"desktop"}},"User":{{"42":{{"LoginName":"{login}"}}}}}}"#
    )
}

fn tail_serve_ours() -> String {
    r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"desktop.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:13304"}}}}}"#.into()
}

fn tail_answer(rec: &crate::sys::Recorded, serve_status: &str) {
    rec.install("tailscale");
    rec.answer(
        "tailscale status --json",
        &tail_status_json("alice@example.com", "desktop.example.ts.net", true, true),
    );
    rec.answer("tailscale serve status --json", serve_status);
    rec.answer(
        "tailscale serve --bg --https=443 http://127.0.0.1:13304",
        "",
    );
    rec.answer("tailscale serve --https=443 --set-path=/ off", "");
}

async fn tail_http(
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String) {
    let (method, path, headers, body) = (
        method.to_string(),
        path.to_string(),
        headers
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect::<Vec<_>>(),
        body.to_string(),
    );
    tokio::task::spawn_blocking(move || tail_http_blocking(&method, &path, &headers, &body))
        .await
        .unwrap()
}

fn tail_http_blocking(
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: &str,
) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", crate::tailnet::PORT)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut host = "desktop.example.ts.net".to_string();
    let mut extra = String::new();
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

fn tail_rec(root: &Path) -> crate::sys::Recorded {
    crate::sys::Recorded::new(&root.join("rec"))
}

fn tail_log(t: &T) -> String {
    std::fs::read_to_string(t.dir.world.dirs.log()).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn tailnet_door_auth_routes_host_origin_and_log() {
    let _tail = TAIL_LOCK.lock().await;
    let t = start_with_setup(
        "tail-auth",
        Settings::default(),
        |c| c.peer_check = PeerCheck::fixed(0),
        &[],
        |root, rec| {
            tail_answer(rec, "{}");
            let _ = root;
        },
    )
    .await;
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], true, "{r}");
    assert_eq!(r["address"], "https://desktop.example.ts.net/v1");
    assert_eq!(r["key"], false);
    assert!(r["problem"].is_null(), "{r}");
    let owner = [("Tailscale-User-Login", "alice@example.com")];
    // Serves the model routes, the Ollama-style routes, health and /mcp.
    let (s, b) = tail_http("GET", "/v1/models", &owner, "").await;
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("alpha-q4"), "{b}");
    let (s, b) = tail_http(
        "POST",
        "/v1/chat/completions",
        &owner,
        r#"{"model":"alpha-q4","messages":[]}"#,
    )
    .await;
    assert_eq!(s, 200, "{b}");
    let (s, _) = tail_http("GET", "/api/tags", &owner, "").await;
    assert_eq!(s, 200);
    let (s, _) = tail_http("GET", "/health", &owner, "").await;
    assert_eq!(s, 200);
    let (s, b) = tail_http(
        "POST",
        "/mcp",
        &owner,
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
    )
    .await;
    assert_eq!(s, 200, "{b}");
    // Never /mcp/<app> or /mcp/gimbal.
    for p in ["/mcp/opencode", "/mcp/gimbal"] {
        let (s, b) = tail_http(
            "POST",
            p,
            &owner,
            r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        )
        .await;
        assert_eq!(s, 403, "{p}: {b}");
    }
    // Host and Origin.
    let (s, _) = tail_http(
        "GET",
        "/v1/models",
        &[
            ("Tailscale-User-Login", "alice@example.com"),
            ("Host", "desktop.example.ts.net:443"),
        ],
        "",
    )
    .await;
    assert_eq!(s, 200);
    let (s, b) = tail_http(
        "GET",
        "/v1/models",
        &[
            ("Tailscale-User-Login", "alice@example.com"),
            ("Host", "evil.example"),
        ],
        "",
    )
    .await;
    assert_eq!(s, 403, "{b}");
    let (s, _) = tail_http(
        "GET",
        "/v1/models",
        &[
            ("Tailscale-User-Login", "alice@example.com"),
            ("Origin", "https://desktop.example.ts.net"),
        ],
        "",
    )
    .await;
    assert_eq!(s, 200);
    let (s, b) = tail_http(
        "GET",
        "/v1/models",
        &[
            ("Tailscale-User-Login", "alice@example.com"),
            ("Origin", "https://evil.example"),
        ],
        "",
    )
    .await;
    assert_eq!(s, 403, "{b}");
    let (s, _) = tail_http(
        "GET",
        "/v1/models",
        &[
            ("Tailscale-User-Login", "alice@example.com"),
            ("Origin", "http://desktop.example.ts.net"),
        ],
        "",
    )
    .await;
    assert_eq!(s, 403);
    // Another account, none, and a key while the key is off.
    let (s, b) = tail_http(
        "GET",
        "/v1/models",
        &[("Tailscale-User-Login", "bob@example.com")],
        "",
    )
    .await;
    assert_eq!(s, 403, "{b}");
    assert!(
        b.contains("Only your own devices can use this computer's AI."),
        "{b}"
    );
    let (s, b) = tail_http("GET", "/v1/models", &[], "").await;
    assert_eq!(s, 403, "{b}");
    let (s, b) = tail_http(
        "GET",
        "/v1/models",
        &[
            ("Tailscale-User-Login", "bob@example.com"),
            ("Authorization", "Bearer anything"),
        ],
        "",
    )
    .await;
    assert_eq!(s, 403, "{b}");
    // A request on 127.0.0.1:13300 carrying the tailnet header is still a
    // local request: the header means nothing there.
    let (s, b) = t
        .req(
            "GET",
            "/v1/models",
            &[("Tailscale-User-Login", "bob@example.com")],
            "",
        )
        .await;
    assert_eq!(s, 200, "{b}");
    // The log: via=tailnet, login=owner or refused=...; never a login.
    let log = tail_log(&t);
    assert!(log.contains("via=tailnet\tlogin=owner"), "{log}");
    assert!(log.contains("refused=login"), "{log}");
    assert!(log.contains("refused=host"), "{log}");
    assert!(log.contains("refused=origin"), "{log}");
    assert!(!log.contains("alice@example.com"), "{log}");
    assert!(!log.contains("bob@example.com"), "{log}");
    t.stop().await;
    tail_wait_closed().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tailnet_key_holders_and_peer_uid() {
    let _tail = TAIL_LOCK.lock().await;
    let t = start_with_setup(
        "tail-key",
        Settings::default(),
        |c| c.peer_check = PeerCheck::fixed(0),
        &[],
        |_root, rec| tail_answer(rec, "{}"),
    )
    .await;
    let key = "gai-example-key";
    let sha = crate::tailnet::sha256_hex(key);
    let r = t
        .call("tailnet.set", serde_json::json!({"on": true, "key": sha}))
        .await
        .unwrap();
    assert_eq!(r["key"], true, "{r}");
    let owner = [("Tailscale-User-Login", "alice@example.com")];
    // Owner still gets in without the key.
    let (s, _) = tail_http("GET", "/v1/models", &owner, "").await;
    assert_eq!(s, 200);
    // Another account with the right key is answered.
    let (s, _) = tail_http(
        "GET",
        "/v1/models",
        &[
            ("Tailscale-User-Login", "bob@example.com"),
            ("Authorization", "Bearer gai-example-key"),
        ],
        "",
    )
    .await;
    assert_eq!(s, 200);
    // A tagged device (no login) with the right key too.
    let (s, _) = tail_http(
        "GET",
        "/v1/models",
        &[("Authorization", "Bearer gai-example-key")],
        "",
    )
    .await;
    assert_eq!(s, 200);
    // Anyone with a wrong key, the owner included.
    for login in [Some("alice@example.com"), Some("bob@example.com"), None] {
        let mut h = vec![("Authorization", "Bearer gai-wrong")];
        if let Some(l) = login {
            h.push(("Tailscale-User-Login", l));
        }
        let (s, b) = tail_http("GET", "/v1/models", &h, "").await;
        assert_eq!(s, 403, "{b}");
        assert!(b.contains("The key is wrong."), "{b}");
    }
    // Another account without a key: the longer line.
    let (s, b) = tail_http(
        "GET",
        "/v1/models",
        &[("Tailscale-User-Login", "bob@example.com")],
        "",
    )
    .await;
    assert_eq!(s, 403, "{b}");
    assert!(b.contains("or use the key."), "{b}");
    let log = tail_log(&t);
    assert!(log.contains("via=tailnet\tkey=yes"), "{log}");
    assert!(log.contains("refused=key"), "{log}");
    t.stop().await;

    // A uid other than 0 is refused before anything else.
    let t = start_with_setup(
        "tail-peer",
        Settings::default(),
        |c| c.peer_check = PeerCheck::fixed(1000),
        &[],
        |_root, rec| tail_answer(rec, "{}"),
    )
    .await;
    t.call(
        "tailnet.set",
        serde_json::json!({"on": true, "key": "keep"}),
    )
    .await
    .unwrap();
    let (s, b) = tail_http(
        "GET",
        "/v1/models",
        &[("Tailscale-User-Login", "alice@example.com")],
        "",
    )
    .await;
    assert_eq!(s, 403, "{b}");
    assert!(b.contains("This door is only for Tailscale."), "{b}");
    assert!(tail_log(&t).contains("refused=peer"));
    t.stop().await;
    tail_wait_closed().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tailnet_guard_and_problems_and_rule_life() {
    let _tail = TAIL_LOCK.lock().await;
    let t = start_with_setup(
        "tail-guard",
        Settings::default(),
        |c| c.peer_check = PeerCheck::fixed(0),
        &[],
        |root, rec| {
            tail_answer(rec, "{}");
            // Camofox ready so read_page exists, and the administrator's
            // local-pages switch on.
            put(
                root,
                "home/.config/gimbal-ai/tools.json",
                r#"{"schema":1,"ready":{"camofox":{"on":true}}}"#,
            );
            std::fs::write(root.join("ai-tools.json"), r#"{"local_pages":true}"#).unwrap();
        },
    )
    .await;
    // Not signed in.
    let rec = tail_rec(&t.root);
    rec.answer(
        "tailscale status --json",
        &tail_status_json("alice@example.com", "desktop.example.ts.net", true, false),
    );
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], false);
    assert_eq!(
        r["problem"],
        "Sign in to Tailscale first (Settings → Network → Tailscale)."
    );
    // HTTPS certificates off.
    rec.answer(
        "tailscale status --json",
        &tail_status_json("alice@example.com", "desktop.example.ts.net", false, true),
    );
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep"}),
        )
        .await
        .unwrap();
    assert_eq!(
        r["problem"],
        "Turn on HTTPS certificates for your tailnet in Tailscale's admin console (DNS page)."
    );
    // Something else already at 443 "/": nothing run, conflict line.
    rec.answer(
        "tailscale status --json",
        &tail_status_json("alice@example.com", "desktop.example.ts.net", true, true),
    );
    rec.answer(
        "tailscale serve status --json",
        r#"{"Web":{"desktop.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#,
    );
    let before = rec.calls().len();
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], false);
    let p = r["problem"].as_str().unwrap();
    assert!(
        p.starts_with(
            "Tailscale already shares something else at https://desktop.example.ts.net/."
        ),
        "{p}"
    );
    assert!(p.contains("http://127.0.0.1:3000"), "{p}");
    assert!(
        !rec.calls()[before..]
            .iter()
            .any(|c| c.contains("serve --bg")),
        "nothing was run: {:?}",
        &rec.calls()[before..]
    );
    // Empty status: it turns on and records the serve command.
    rec.answer("tailscale serve status --json", "{}");
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], true, "{r}");
    assert!(
        rec.calls()
            .iter()
            .any(|c| c == "run tailscale serve --bg --https=443 http://127.0.0.1:13304"),
        "{:?}",
        rec.calls()
    );
    // A tool call through the door refuses a home address even with the
    // local-pages switch on.
    let (s, b) = tail_http(
        "POST",
        "/mcp",
        &[("Tailscale-User-Login", "alice@example.com")],
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"read_page","arguments":{"url":"http://192.168.1.1/"}}}"#,
    )
    .await;
    assert_eq!(s, 200, "{b}");
    assert!(
        b.contains("Gimbal's tools don't open pages on this computer or your home network."),
        "{b}"
    );
    // Off: only our rule is removed, status is checked afterwards.
    rec.answer("tailscale serve status --json", &tail_serve_ours());
    let before = rec.calls().len();
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": false, "key": "off"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], false);
    let calls = rec.calls();
    assert!(
        calls[before..]
            .iter()
            .any(|c| c == "run tailscale serve --https=443 --set-path=/ off"),
        "{:?}",
        &calls[before..]
    );
    assert!(
        !calls[before..]
            .iter()
            .any(|c| c == "run tailscale serve --https=443 off"),
        "never removes every handler: {:?}",
        &calls[before..]
    );
    assert!(
        calls[before..]
            .iter()
            .filter(|c| c.contains("serve status --json"))
            .count()
            >= 2,
        "status checked after: {:?}",
        &calls[before..]
    );
    until("the tailnet door to close", || {
        TcpStream::connect(("127.0.0.1", crate::tailnet::PORT)).is_err()
    })
    .await;
    // AI going off takes the rule out too.
    rec.answer("tailscale serve status --json", "{}");
    t.call(
        "tailnet.set",
        serde_json::json!({"on": true, "key": "keep"}),
    )
    .await
    .unwrap();
    rec.answer("tailscale serve status --json", &tail_serve_ours());
    let before = rec.calls().len();
    t.dir.shutdown().await;
    let calls = rec.calls();
    assert!(
        calls[before..]
            .iter()
            .any(|c| c == "run tailscale serve --https=443 --set-path=/ off"),
        "{:?}",
        &calls[before..]
    );
    assert!(
        !calls[before..]
            .iter()
            .any(|c| c == "run tailscale serve --https=443 off"),
        "{:?}",
        &calls[before..]
    );
    tail_wait_closed().await;
    let _ = std::fs::remove_dir_all(&t.dir.world.dirs.runtime);
    let _ = std::fs::remove_dir_all(&t.root);
}

/// At a start with `on` and no rule, the socket and the serve rule are put
/// back.
#[tokio::test(flavor = "multi_thread")]
async fn tailnet_start_puts_the_rule_back() {
    let _tail = TAIL_LOCK.lock().await;
    let mut s = Settings::default();
    s.tailnet.on = true;
    let t = start_with_setup(
        "tail-start",
        s,
        |c| c.peer_check = PeerCheck::fixed(0),
        &[],
        |_root, rec| tail_answer(rec, "{}"),
    )
    .await;
    let r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
    assert_eq!(r["on"], true, "{r}");
    assert_eq!(r["address"], "https://desktop.example.ts.net/v1");
    let rec = tail_rec(&t.root);
    assert!(
        rec.calls()
            .iter()
            .any(|c| c == "run tailscale serve --bg --https=443 http://127.0.0.1:13304"),
        "{:?}",
        rec.calls()
    );
    t.stop().await;
    tail_wait_closed().await;
}

/// AI5 r1 F1: at start, Tailscale still starting is a problem that leaves
/// the saved settings and key hash alone, keeps the door closed, and retries
/// quietly until it works.
#[tokio::test(flavor = "multi_thread")]
async fn tailnet_start_failure_keeps_settings_and_retries_until_ready() {
    let _tail = TAIL_LOCK.lock().await;
    let key_sha = "a".repeat(64);
    let mut s = Settings::default();
    s.tailnet.on = true;
    s.tailnet.key_sha256 = Some(key_sha.clone());
    let t = start_with_setup(
        "tail-retry",
        s,
        |c| {
            c.peer_check = PeerCheck::fixed(0);
            c.tailnet_retry = Duration::from_millis(50);
        },
        &[],
        |_root, rec| {
            tail_answer(rec, "{}");
            rec.answer(
                "tailscale status --json",
                &tail_status_state(
                    "alice@example.com",
                    "desktop.example.ts.net",
                    true,
                    "Starting",
                ),
            );
        },
    )
    .await;
    let mut r = serde_json::Value::Null;
    for _ in 0..150 {
        r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
        if r["problem"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(r["on"], true, "{r}");
    assert_eq!(r["key"], true, "{r}");
    assert!(r["problem"].is_string(), "{r}");
    let saved = Settings::load(&t.dir.world.dirs.settings());
    assert!(saved.tailnet.on);
    assert_eq!(saved.tailnet.key_sha256.as_deref(), Some(key_sha.as_str()));
    let rec = tail_rec(&t.root);
    assert!(
        !rec.calls().iter().any(|c| c.contains("serve --bg")),
        "nothing was shared while starting: {:?}",
        rec.calls()
    );
    until("the tailnet door to be closed", || {
        TcpStream::connect(("127.0.0.1", crate::tailnet::PORT)).is_err()
    })
    .await;

    // Tailscale is ready: the next retry puts the rule in, clears the
    // problem and sends a settings event.
    let mut rx = t.dir.subscribe();
    rec.answer(
        "tailscale status --json",
        &tail_status_json("alice@example.com", "desktop.example.ts.net", true, true),
    );
    let mut got = serde_json::Value::Null;
    for _ in 0..150 {
        got = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
        if got["on"] == true && got["problem"].is_null() && got["address"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(got["on"], true, "{got}");
    assert!(got["problem"].is_null(), "{got}");
    assert_eq!(got["address"], "https://desktop.example.ts.net/v1");
    assert!(
        rec.calls()
            .iter()
            .any(|c| c == "run tailscale serve --bg --https=443 http://127.0.0.1:13304"),
        "{:?}",
        rec.calls()
    );
    let ev = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match rx.recv().await {
                Ok(v) if v["event"] == "settings" => break v,
                Ok(_) => continue,
                Err(_) => break serde_json::Value::Null,
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(ev["event"], "settings");
    t.stop().await;
    tail_wait_closed().await;
}

/// AI5 r1 F1: turning the switch off while a retry waits cancels it; no
/// serve command follows even when Tailscale becomes ready.
#[tokio::test(flavor = "multi_thread")]
async fn tailnet_off_cancels_a_waiting_retry() {
    let _tail = TAIL_LOCK.lock().await;
    let mut s = Settings::default();
    s.tailnet.on = true;
    s.tailnet.key_sha256 = Some("b".repeat(64));
    let t = start_with_setup(
        "tail-cancel",
        s,
        |c| {
            c.peer_check = PeerCheck::fixed(0);
            c.tailnet_retry = Duration::from_millis(50);
        },
        &[],
        |_root, rec| {
            tail_answer(rec, "{}");
            rec.answer(
                "tailscale status --json",
                &tail_status_state(
                    "alice@example.com",
                    "desktop.example.ts.net",
                    true,
                    "Starting",
                ),
            );
        },
    )
    .await;
    for _ in 0..150 {
        let r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
        if r["problem"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let rec = tail_rec(&t.root);
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": false, "key": "off"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], false, "{r}");
    rec.answer(
        "tailscale status --json",
        &tail_status_json("alice@example.com", "desktop.example.ts.net", true, true),
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !rec.calls().iter().any(|c| c.contains("serve --bg")),
        "no retry after off: {:?}",
        rec.calls()
    );
    let r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
    assert_eq!(r["on"], false, "{r}");
    assert!(r["problem"].is_null(), "{r}");
    t.stop().await;
    tail_wait_closed().await;
}

/// AI5 r1 F1: a conflict at start is a problem like the others: report it,
/// keep the settings, never touch the other rule, and retry.
#[tokio::test(flavor = "multi_thread")]
async fn tailnet_start_conflict_keeps_settings_and_retries() {
    let _tail = TAIL_LOCK.lock().await;
    let key_sha = "c".repeat(64);
    let mut s = Settings::default();
    s.tailnet.on = true;
    s.tailnet.key_sha256 = Some(key_sha.clone());
    let other = r#"{"Web":{"desktop.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#;
    let t = start_with_setup(
        "tail-conflict",
        s,
        |c| {
            c.peer_check = PeerCheck::fixed(0);
            c.tailnet_retry = Duration::from_millis(50);
        },
        &[],
        |_root, rec| {
            tail_answer(rec, other);
        },
    )
    .await;
    let mut r = serde_json::Value::Null;
    for _ in 0..150 {
        r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
        if r["problem"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(r["on"], true, "{r}");
    let p = r["problem"].as_str().unwrap_or("");
    assert!(p.contains("already shares something else"), "{p}");
    let rec = tail_rec(&t.root);
    assert!(
        !rec.calls().iter().any(|c| c.contains("serve --bg"))
            && !rec.calls().iter().any(|c| c.contains("serve --https=443")),
        "never touched the other rule: {:?}",
        rec.calls()
    );
    let saved = Settings::load(&t.dir.world.dirs.settings());
    assert!(saved.tailnet.on);
    assert_eq!(saved.tailnet.key_sha256.as_deref(), Some(key_sha.as_str()));
    // The conflict goes away: the retry shares ours.
    rec.answer("tailscale serve status --json", "{}");
    for _ in 0..150 {
        r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
        if r["problem"].is_null() && r["address"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(r["problem"].is_null(), "{r}");
    assert!(
        rec.calls()
            .iter()
            .any(|c| c == "run tailscale serve --bg --https=443 http://127.0.0.1:13304"),
        "{:?}",
        rec.calls()
    );
    t.stop().await;
    tail_wait_closed().await;
}

/// AI5 r1 F3: off removes only our `/` rule, and says so and logs it when
/// Tailscale leaves our rule behind.
#[tokio::test(flavor = "multi_thread")]
async fn tailnet_off_removes_only_our_path_and_reports_a_leftover() {
    let _tail = TAIL_LOCK.lock().await;
    let ours_and_other = r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"desktop.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:13304"},"/other":{"Proxy":"http://127.0.0.1:4000"}}}}}"#;
    let t = start_with_setup(
        "tail-left",
        Settings::default(),
        |c| c.peer_check = PeerCheck::fixed(0),
        &[],
        |_root, rec| {
            tail_answer(rec, ours_and_other);
        },
    )
    .await;
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], true, "{r}");
    let rec = tail_rec(&t.root);
    let before = rec.calls().len();
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": false, "key": "off"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], false, "{r}");
    assert_eq!(r["problem"], crate::tailnet::RULE_LEFT);
    let calls = rec.calls();
    assert!(
        calls[before..]
            .iter()
            .any(|c| c == "run tailscale serve --https=443 --set-path=/ off"),
        "{:?}",
        &calls[before..]
    );
    assert!(
        !calls[before..]
            .iter()
            .any(|c| c == "run tailscale serve --https=443 off"),
        "never removes every handler on 443: {:?}",
        &calls[before..]
    );
    let log = tail_log(&t);
    assert!(log.contains("event\ttailnet\trule_left=yes"), "{log}");
    t.stop().await;
    tail_wait_closed().await;
}

/// AI5 r1 F4: found_tools is optional in tailnet.set, persists, and changing
/// it while on touches neither the serve rule nor the key.
#[tokio::test(flavor = "multi_thread")]
async fn tailnet_found_tools_switch_keeps_the_rule_and_key() {
    let _tail = TAIL_LOCK.lock().await;
    let t = start_with_setup(
        "tail-found",
        Settings::default(),
        |c| c.peer_check = PeerCheck::fixed(0),
        &[],
        |_root, rec| tail_answer(rec, "{}"),
    )
    .await;
    let r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
    assert_eq!(r["found_tools"], true, "{r}");
    let key = "gai-example-key";
    let sha = crate::tailnet::sha256_hex(key);
    let r = t
        .call("tailnet.set", serde_json::json!({"on": true, "key": sha}))
        .await
        .unwrap();
    assert_eq!(r["found_tools"], true, "{r}");
    assert_eq!(r["key"], true, "{r}");
    let rec = tail_rec(&t.root);
    let before = rec.calls();
    let before_len = before.len();
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep", "found_tools": false}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], true, "{r}");
    assert_eq!(r["key"], true, "{r}");
    assert_eq!(r["found_tools"], false, "{r}");
    assert_eq!(
        rec.calls().len(),
        before_len,
        "no serve command or bind: {:?}",
        &rec.calls()[before_len..]
    );
    let saved = Settings::load(&t.dir.world.dirs.settings());
    assert!(saved.tailnet.on);
    assert_eq!(saved.tailnet.key_sha256.as_deref(), Some(sha.as_str()));
    assert!(!saved.tailnet.found_tools);
    // Absent leaves it unchanged.
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep"}),
        )
        .await
        .unwrap();
    assert_eq!(r["found_tools"], false, "{r}");
    t.stop().await;

    // A start with found_tools off in the settings reports it.
    let mut s = Settings::default();
    s.tailnet.on = false;
    s.tailnet.found_tools = false;
    let t = start_with_setup(
        "tail-found-start",
        s,
        |c| c.peer_check = PeerCheck::fixed(0),
        &[],
        |_root, rec| tail_answer(rec, "{}"),
    )
    .await;
    let r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
    assert_eq!(r["found_tools"], false, "{r}");
    t.stop().await;
    tail_wait_closed().await;
}

/// AI5 r2: the real /proc/net/tcp lookup on a live loopback connection from
/// this test process (not uid 0) refuses it with the 403.
#[tokio::test(flavor = "multi_thread")]
async fn tailnet_real_loopback_peer_finds_this_users_uid_and_refuses() {
    let _tail = TAIL_LOCK.lock().await;
    let t = start_with_setup(
        "tail-real-peer",
        Settings::default(),
        |_c| {},
        &[],
        |_root, rec| tail_answer(rec, "{}"),
    )
    .await;
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], true, "{r}");
    // The real /proc/net lookup finds this user's uid for a loopback
    // connection to the door (not uid 0), so the door refuses it.
    let self_status = std::fs::read_to_string("/proc/self/status").unwrap();
    let uid: u32 = self_status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .and_then(|l| l.split_whitespace().next())
        .and_then(|s| s.parse().ok())
        .unwrap();
    assert_ne!(uid, 0, "this test runs as the user, not root");
    let conn = TcpStream::connect(("127.0.0.1", crate::tailnet::PORT)).unwrap();
    let client_addr = conn.local_addr().unwrap();
    assert_eq!(
        crate::tailnet::peer_uid_from_proc(client_addr, crate::tailnet::PORT),
        Some(uid)
    );
    drop(conn);
    let (s, b) = tail_http(
        "GET",
        "/v1/models",
        &[("Tailscale-User-Login", "alice@example.com")],
        "",
    )
    .await;
    assert_eq!(s, 403, "{b}");
    assert!(b.contains("This door is only for Tailscale."), "{b}");
    let log = tail_log(&t);
    assert!(log.contains("via=tailnet\trefused=peer"), "{log}");
    assert!(!log.contains("via=tailnet\tlogin=owner"), "{log}");
    t.stop().await;
    tail_wait_closed().await;
}

/// AI5 r2: port 13304 taken by another program: a person's turn-on goes
/// back off with the problem line, and no serve rule is added.
#[tokio::test(flavor = "multi_thread")]
async fn tailnet_port_taken_person_turn_on_goes_back_off() {
    let _tail = TAIL_LOCK.lock().await;
    let held = TcpListener::bind(("127.0.0.1", crate::tailnet::PORT)).unwrap();
    let t = start_with_setup(
        "tail-port-taken",
        Settings::default(),
        |c| c.peer_check = PeerCheck::fixed(0),
        &[],
        |_root, rec| tail_answer(rec, "{}"),
    )
    .await;
    let r = t
        .call(
            "tailnet.set",
            serde_json::json!({"on": true, "key": "keep"}),
        )
        .await
        .unwrap();
    assert_eq!(r["on"], false, "{r}");
    assert_eq!(r["address"], serde_json::Value::Null, "{r}");
    assert_eq!(
        r["problem"],
        "Port 13304 on this computer is in use by another program, so other devices can't be let in."
    );
    let rec = tail_rec(&t.root);
    assert!(
        !rec.calls().iter().any(|c| c.contains("serve --bg")),
        "nothing was shared: {:?}",
        rec.calls()
    );
    drop(held);
    t.stop().await;
    tail_wait_closed().await;
}

/// AI5 r2 and F1: port 13304 taken at a start with `on` keeps the saved
/// settings, reports the problem, and the retry opens the door once it is
/// free.
#[tokio::test(flavor = "multi_thread")]
async fn tailnet_port_taken_start_retries_until_free() {
    let _tail = TAIL_LOCK.lock().await;
    let held = TcpListener::bind(("127.0.0.1", crate::tailnet::PORT)).unwrap();
    let key_sha = "d".repeat(64);
    let mut s = Settings::default();
    s.tailnet.on = true;
    s.tailnet.key_sha256 = Some(key_sha.clone());
    let t = start_with_setup(
        "tail-port-retry",
        s,
        |c| {
            c.peer_check = PeerCheck::fixed(0);
            c.tailnet_retry = Duration::from_millis(50);
        },
        &[],
        |_root, rec| tail_answer(rec, "{}"),
    )
    .await;
    let mut r = serde_json::Value::Null;
    for _ in 0..150 {
        r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
        if r["problem"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(r["on"], true, "{r}");
    assert_eq!(
        r["problem"],
        "Port 13304 on this computer is in use by another program, so other devices can't be let in."
    );
    let rec = tail_rec(&t.root);
    assert!(
        !rec.calls().iter().any(|c| c.contains("serve --bg")),
        "nothing was shared while the port was taken: {:?}",
        rec.calls()
    );
    let saved = Settings::load(&t.dir.world.dirs.settings());
    assert!(saved.tailnet.on);
    assert_eq!(saved.tailnet.key_sha256.as_deref(), Some(key_sha.as_str()));
    drop(held);
    for _ in 0..150 {
        r = t.call("tailnet.get", serde_json::json!({})).await.unwrap();
        if r["problem"].is_null() && r["address"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(r["problem"].is_null(), "{r}");
    assert_eq!(r["address"], "https://desktop.example.ts.net/v1");
    assert!(
        rec.calls()
            .iter()
            .any(|c| c == "run tailscale serve --bg --https=443 http://127.0.0.1:13304"),
        "{:?}",
        rec.calls()
    );
    t.stop().await;
    tail_wait_closed().await;
}
