// SPDX-License-Identifier: GPL-3.0-or-later
//! AI9's director parts with stand-ins: a Host that starts a small fake
//! whisper-server in a thread instead of systemd-run, and "reads aloud" by
//! writing a fixture WAV. The real scanner finds a fake Whisper file and a
//! fake Kokoro folder; requests go through the real HTTP address.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::speech::{Host, UnitSpec};
use super::{Config, Director, Endpoints, World};

/// What the fake whisper-server answers.
#[derive(Clone)]
struct Answer {
    status: u16,
    ctype: String,
    body: String,
}

#[derive(Default)]
struct FakeHost {
    servers: Mutex<BTreeMap<String, (u16, Arc<AtomicBool>)>>,
    starts: Mutex<Vec<UnitSpec>>,
    reads: Mutex<Vec<UnitSpec>>,
    bodies: Arc<Mutex<Vec<Vec<u8>>>>,
    answer: Arc<Mutex<Option<Answer>>>,
    wav: Vec<u8>,
    read_delay: Mutex<Duration>,
}

fn serve_fake(
    l: TcpListener,
    stop: Arc<AtomicBool>,
    bodies: Arc<Mutex<Vec<Vec<u8>>>>,
    answer: Arc<Mutex<Option<Answer>>>,
) {
    l.set_nonblocking(true).unwrap();
    while !stop.load(Ordering::SeqCst) {
        let Ok((s, _)) = l.accept() else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        s.set_nonblocking(false).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut first = String::new();
        r.read_line(&mut first).unwrap_or(0);
        if first.trim().is_empty() {
            // The health check's bare connection.
            continue;
        }
        let mut len = 0usize;
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0u8; len];
        let _ = r.read_exact(&mut body);
        let a = if first.starts_with("GET /health") {
            Answer {
                status: 200,
                ctype: "application/json".into(),
                body: r#"{"status":"ok"}"#.into(),
            }
        } else {
            bodies.lock().unwrap().push(body);
            answer.lock().unwrap().clone().unwrap_or(Answer {
                status: 200,
                ctype: "application/json".into(),
                body: r#"{"text":" Hello there.\n Second line.\n"}"#.into(),
            })
        };
        let mut w = s;
        let _ = write!(
            w,
            "HTTP/1.1 {} X\r\nContent-Type: {}\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            a.status,
            a.ctype,
            a.body.len(),
            a.body
        );
    }
}

impl Host for FakeHost {
    fn start(&self, spec: &UnitSpec) -> Result<(), String> {
        let port: u16 = spec
            .args
            .iter()
            .skip_while(|a| *a != "--port")
            .nth(1)
            .and_then(|p| p.parse().ok())
            .ok_or("no port")?;
        let l = TcpListener::bind(("127.0.0.1", port)).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let (s, b, a) = (stop.clone(), self.bodies.clone(), self.answer.clone());
        std::thread::spawn(move || serve_fake(l, s, b, a));
        self.servers
            .lock()
            .unwrap()
            .insert(spec.unit.clone(), (port, stop));
        self.starts.lock().unwrap().push(spec.clone());
        Ok(())
    }
    fn active(&self, unit: &str) -> bool {
        self.servers.lock().unwrap().contains_key(unit)
    }
    fn stop(&self, unit: &str) {
        if let Some((_, s)) = self.servers.lock().unwrap().remove(unit) {
            s.store(true, Ordering::SeqCst);
        }
    }
    fn journal(&self, _unit: &str) -> String {
        String::new()
    }
    fn healthy(&self, port: u16) -> bool {
        TcpStream::connect(("127.0.0.1", port)).is_ok()
    }
    fn run_wait(&self, spec: &UnitSpec, _limit: Duration) -> Result<String, String> {
        self.reads.lock().unwrap().push(spec.clone());
        std::thread::sleep(*self.read_delay.lock().unwrap());
        let out = spec
            .args
            .iter()
            .find_map(|a| a.strip_prefix("--output-filename="))
            .ok_or("no output")?;
        std::fs::write(out, &self.wav).map_err(|e| e.to_string())?;
        Ok("Elapsed seconds: 0.1".into())
    }
    fn units(&self) -> Vec<String> {
        Vec::new()
    }
}

fn wav(rate: u32, samples: &[i16]) -> Vec<u8> {
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut b = b"RIFF".to_vec();
    b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&data);
    b
}

/// A Kokoro model file with `speaker_names` in its metadata.
fn kokoro_onnx(names: &str) -> Vec<u8> {
    let mut b = b"\x08\x07onnx-ish speaker_names".to_vec();
    b.push(0x12);
    b.push(names.len() as u8);
    b.extend_from_slice(names.as_bytes());
    b.extend_from_slice(&[0u8; 64]);
    b
}

struct H {
    root: PathBuf,
    dir: Arc<Director>,
    host: Arc<FakeHost>,
    port: u16,
    rec: Arc<crate::sys::Recorded>,
    serving: tokio::task::JoinHandle<Result<(), String>>,
}

async fn harness(name: &str) -> H {
    let root = std::env::temp_dir().join(format!("gimbal-ai9-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("sys-root/proc")).unwrap();
    std::fs::write(
        root.join("sys-root/proc/meminfo"),
        "MemTotal: 33554432 kB\nMemAvailable: 30000000 kB\n",
    )
    .unwrap();
    std::fs::write(
        root.join("sys-root/proc/cpuinfo"),
        "processor : 0\nmodel name : Test\nflags : avx2\nprocessor : 1\nprocessor : 2\nprocessor : 3\n",
    )
    .unwrap();
    let models = root.join("Models");
    let mut g = b"lmgg".to_vec();
    g.extend_from_slice(&[0u8; 4000]);
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(models.join("ggml-base.bin"), &g).unwrap();
    let k = models.join("kokoro-multi-lang-v1_0");
    std::fs::create_dir_all(k.join("espeak-ng-data")).unwrap();
    std::fs::write(
        k.join("model.onnx"),
        kokoro_onnx("af_alloy,af_heart,bf_emma"),
    )
    .unwrap();
    std::fs::write(k.join("voices.bin"), b"v").unwrap();
    std::fs::write(k.join("tokens.txt"), b"t").unwrap();
    std::fs::write(k.join("lexicon-us-en.txt"), b"l").unwrap();
    let mut dirs = crate::dirs::Dirs::under(&root.join("home"));
    dirs.runtime = PathBuf::from(format!("/tmp/gai9-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dirs.runtime);
    std::fs::create_dir_all(dirs.config_home.join("gimbal")).unwrap();
    std::fs::write(dirs.agents(), r#"{"enabled": true}"#).unwrap();
    let mut s = crate::settings::Settings::default();
    s.add_folder(&models, true);
    s.save(&dirs.settings()).unwrap();
    let rec = Arc::new(crate::sys::Recorded::new(&root.join("rec")));
    std::fs::create_dir_all(&rec.root).unwrap();
    rec.install("whisper-server");
    rec.install("sherpa-onnx-offline-tts");
    let world = World {
        run: rec.clone(),
        http: rec.clone(),
        dirs,
        apps_json: root.join("apps.json"),
        root: root.join("sys-root"),
        ai_tools: root.join("ai-tools.json"),
        secret_tool: None,
        endpoints: Endpoints::default(),
        agent_bin_dir: None,
        hf_program: None,
    };
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    let cfg = Config {
        port,
        engine_ports: (42310, 42399),
        load_poll: Duration::from_millis(5),
        load_timeout: Duration::from_secs(10),
        tick: Duration::from_millis(10),
        ai_check: Duration::from_millis(50),
        bind_to: None,
        ..Config::default()
    };
    let dir = Director::with(cfg, world, Vec::new(), super::real_scanner());
    let host = Arc::new(FakeHost {
        wav: wav(24_000, &[1, 2, 3, 4]),
        ..FakeHost::default()
    });
    dir.speech.set_host(host.clone());
    dir.speech.set_ffmpeg(None);
    let serving = tokio::spawn(super::serve_on(
        dir.clone(),
        tokio::net::TcpListener::from_std(l).unwrap(),
    ));
    let sock = dir.world.dirs.socket();
    let begun = Instant::now();
    while std::os::unix::net::UnixStream::connect(&sock).is_err() {
        assert!(begun.elapsed() < Duration::from_secs(10), "no director");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let h = H {
        root,
        dir,
        host,
        port,
        rec,
        serving,
    };
    h.call("status", json!({})).await.unwrap();
    h
}

impl H {
    async fn stop(self) {
        self.dir.shutdown().await;
        let _ = tokio::time::timeout(Duration::from_secs(5), self.serving).await;
        let _ = std::fs::remove_dir_all(&self.dir.world.dirs.runtime);
        let _ = std::fs::remove_dir_all(&self.root);
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, crate::client::Failed> {
        let sock = self.dir.world.dirs.socket();
        let m = method.to_string();
        tokio::task::spawn_blocking(move || {
            let mut c = crate::client::Client::connect(&sock, Some(Duration::from_secs(20)))?;
            c.call_value(&m, params)
        })
        .await
        .unwrap()
    }

    fn name_of(&self, kind: &str) -> String {
        self.dir
            .models()
            .into_iter()
            .find(|m| m.kind.id() == kind)
            .map(|m| m.name)
            .expect("the scan found it")
    }

    async fn turn_on(&self) {
        let (w, k) = (self.name_of("speech-to-text"), self.name_of("read-aloud"));
        self.call(
            "settings.set",
            json!({"speech": {"to_text": {"on": true, "model": w}, "aloud": {"on": true, "model": k}}}),
        )
        .await
        .unwrap();
    }

    async fn send(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> (u16, String, Vec<u8>) {
        let port = self.port;
        let (p, h) = (
            path.to_string(),
            headers
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<Vec<_>>(),
        );
        tokio::task::spawn_blocking(move || raw(port, &p, &h, &body))
            .await
            .unwrap()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.world.dirs.log()).unwrap_or_default()
    }
}

/// One POST (Connection: close): status, Content-Type, body.
fn raw(port: u16, path: &str, headers: &[(String, String)], body: &[u8]) -> (u16, String, Vec<u8>) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut all = Vec::new();
    let _ = s.read_to_end(&mut all);
    let split = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("an answer");
    let head = String::from_utf8_lossy(&all[..split]).to_string();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let ctype = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-type:")
                .map(|v| v.trim().to_string())
        })
        .unwrap_or_default();
    (status, ctype, all[split + 4..].to_vec())
}

const BOUNDARY: &str = "XyZgimbal";

fn form(audio: &[u8]) -> Vec<u8> {
    let mut b = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-1\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
    )
    .into_bytes();
    b.extend_from_slice(audio);
    b.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    b
}

fn form_type() -> (&'static str, String) {
    (
        "Content-Type",
        format!("multipart/form-data; boundary={BOUNDARY}"),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn off_then_not_ready_then_transcribed_through_whisper() {
    let h = harness("stt").await;
    let (ct, cv) = form_type();
    // Off out of the box.
    let (st, _, b) = h
        .send("/v1/audio/transcriptions", &[(ct, &cv)], form(b"RIFF"))
        .await;
    assert_eq!(st, 409);
    assert!(String::from_utf8_lossy(&b).contains("speech_off"));
    // On, but no model chosen yet.
    h.call("settings.set", json!({"speech": {"to_text": {"on": true}}}))
        .await
        .unwrap();
    let (st, _, b) = h
        .send("/v1/audio/transcriptions", &[(ct, &cv)], form(b"RIFF"))
        .await;
    assert_eq!(st, 409);
    assert!(
        String::from_utf8_lossy(&b).contains("speech_not_ready"),
        "{}",
        String::from_utf8_lossy(&b)
    );
    h.turn_on().await;
    let sent = form(b"RIFF....fake audio bytes");
    let (st, ctype, b) = h
        .send("/v1/audio/transcriptions", &[(ct, &cv)], sent.clone())
        .await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    assert_eq!(ctype, "application/json");
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["text"], "Hello there. Second line.");
    // The form went to whisper-server byte for byte.
    assert_eq!(h.host.bodies.lock().unwrap().as_slice(), &[sent]);
    // It started once, with the language left to Whisper, on the
    // processor (this scratch computer has no cards).
    let starts = h.host.starts.lock().unwrap().clone();
    assert_eq!(starts.len(), 1);
    let args = starts[0].args.join(" ");
    assert!(
        args.contains("-l auto")
            && args.contains("--inference-path /v1/audio/transcriptions")
            && args.ends_with("-ng"),
        "{args}"
    );
    assert_eq!(starts[0].unit, "gimbal-ai-speech-to-text");
    // A second request reuses it.
    let _ = h
        .send("/v1/audio/transcriptions", &[(ct, &cv)], form(b"RIFF"))
        .await;
    assert_eq!(h.host.starts.lock().unwrap().len(), 1);
    // Status says where it runs.
    let s = h.call("status", json!({})).await.unwrap();
    assert_eq!(s["speech"]["to_text"]["ready"], true);
    assert_eq!(s["speech"]["to_text"]["running"], true);
    assert_eq!(s["speech"]["to_text"]["device"], "processor");
    // whisper-server's CORS header isn't passed on; the log has no words.
    let log = h.log();
    assert!(
        log.contains("speech-start") && log.contains("speech-request"),
        "{log}"
    );
    assert!(!log.contains("Hello there") && !log.contains("fake audio"));
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whispers_errors_in_words_and_text_answers_tidied() {
    let h = harness("stt-err").await;
    h.turn_on().await;
    let (ct, cv) = form_type();
    *h.host.answer.lock().unwrap() = Some(Answer {
        status: 500,
        ctype: "application/json".into(),
        body: r#"{"error":"FFmpeg conversion failed."}"#.into(),
    });
    let (st, _, b) = h
        .send("/v1/audio/transcriptions", &[(ct, &cv)], form(b""))
        .await;
    assert_eq!(st, 400);
    assert!(String::from_utf8_lossy(&b).contains("couldn't be read"));
    *h.host.answer.lock().unwrap() = Some(Answer {
        status: 200,
        ctype: "text/html; charset=utf-8".into(),
        body: " One.\n Two.\n".into(),
    });
    let (st, ctype, b) = h
        .send("/v1/audio/transcriptions", &[(ct, &cv)], form(b"x"))
        .await;
    assert_eq!((st, ctype.as_str()), (200, "text/plain; charset=utf-8"));
    assert_eq!(b, b"One. Two.");
    // Translations aren't offered.
    let (st, _, _) = h
        .send("/v1/audio/translations", &[(ct, &cv)], form(b"x"))
        .await;
    assert_eq!(st, 404);
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whisper_stops_when_idle_and_when_turned_off() {
    let h = harness("idle").await;
    h.turn_on().await;
    h.dir.speech.set_idle(Duration::from_millis(150));
    let (ct, cv) = form_type();
    let (st, ..) = h
        .send("/v1/audio/transcriptions", &[(ct, &cv)], form(b"x"))
        .await;
    assert_eq!(st, 200);
    assert!(h.host.active("gimbal-ai-speech-to-text"));
    let begun = Instant::now();
    while h.host.active("gimbal-ai-speech-to-text") {
        assert!(begun.elapsed() < Duration::from_secs(5), "never stopped");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(h.log().contains("why=idle"), "{}", h.log());
    // Started again, then turned off: it stops.
    h.dir.speech.set_idle(Duration::from_secs(3600));
    let (st, ..) = h
        .send("/v1/audio/transcriptions", &[(ct, &cv)], form(b"x"))
        .await;
    assert_eq!(st, 200);
    h.call(
        "settings.set",
        json!({"speech": {"to_text": {"on": false}}}),
    )
    .await
    .unwrap();
    let begun = Instant::now();
    while h.host.active("gimbal-ai-speech-to-text") {
        assert!(begun.elapsed() < Duration::from_secs(5), "never stopped");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(h.log().contains("why=off"));
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reading_aloud_with_kokoros_voices_and_formats() {
    let h = harness("tts").await;
    h.turn_on().await;
    let json_type = ("Content-Type", "application/json".to_string());
    let (st, ctype, b) = h
        .send(
            "/v1/audio/speech",
            &[(json_type.0, &json_type.1)],
            br#"{"model":"tts-1","input":"--Hello","voice":"bf_emma","response_format":"wav","speed":2}"#.to_vec(),
        )
        .await;
    assert_eq!(
        (st, ctype.as_str()),
        (200, "audio/wav"),
        "{}",
        String::from_utf8_lossy(&b)
    );
    assert_eq!(b, h.host.wav);
    let reads = h.host.reads.lock().unwrap().clone();
    let a = &reads[0].args;
    assert!(a.contains(&"--sid=2".to_string()), "{a:?}");
    assert!(a.contains(&"--kokoro-length-scale=0.500".to_string()));
    assert_eq!(a[a.len() - 2..], ["--".to_string(), "--Hello".to_string()]);
    assert!(reads[0].unit.starts_with("gimbal-ai-read-aloud-"));
    // OpenAI's voice names get the default voice (af_heart, 1 here).
    let (st, ctype, b) = h
        .send(
            "/v1/audio/speech",
            &[(json_type.0, &json_type.1)],
            br#"{"input":"Hi","voice":"nova","response_format":"pcm"}"#.to_vec(),
        )
        .await;
    assert_eq!((st, ctype.as_str()), (200, "audio/pcm"));
    assert_eq!(b, vec![1, 0, 2, 0, 3, 0, 4, 0]);
    assert!(
        h.host.reads.lock().unwrap()[1]
            .args
            .contains(&"--sid=1".to_string())
    );
    // mp3 (OpenAI's default) needs ffmpeg: none here.
    let (st, _, b) = h
        .send(
            "/v1/audio/speech",
            &[(json_type.0, &json_type.1)],
            br#"{"input":"Hi"}"#.to_vec(),
        )
        .await;
    assert_eq!(st, 400);
    assert!(String::from_utf8_lossy(&b).contains("ffmpeg"));
    // A stand-in ffmpeg: whatever it prints is the answer.
    let ff = h.root.join("ffmpeg");
    std::fs::write(
        &ff,
        "#!/usr/bin/env bash\ncat > /dev/null; printf 'ID3fake'\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&ff, std::fs::Permissions::from_mode(0o755)).unwrap();
    h.dir.speech.set_ffmpeg(Some(ff));
    let (st, ctype, b) = h
        .send(
            "/v1/audio/speech",
            &[(json_type.0, &json_type.1)],
            br#"{"input":"Hi"}"#.to_vec(),
        )
        .await;
    assert_eq!(
        (st, ctype.as_str(), b.as_slice()),
        (200, "audio/mpeg", &b"ID3fake"[..])
    );
    // Bad requests.
    let (st, ..) = h
        .send(
            "/v1/audio/speech",
            &[(json_type.0, &json_type.1)],
            br#"{"input":"x","speed":9}"#.to_vec(),
        )
        .await;
    assert_eq!(st, 400);
    // A web page may not use it.
    let (st, ..) = h
        .send(
            "/v1/audio/speech",
            &[
                (json_type.0, &json_type.1),
                ("Origin", "http://example.com"),
            ],
            br#"{"input":"x","response_format":"wav"}"#.to_vec(),
        )
        .await;
    assert_eq!(st, 403);
    // Never the text in the log.
    assert!(!h.log().contains("Hello"));
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn reading_aloud_runs_one_at_a_time_with_eight_waiting() {
    let h = harness("queue").await;
    h.turn_on().await;
    *h.host.read_delay.lock().unwrap() = Duration::from_millis(150);
    let mut all = Vec::new();
    for _ in 0..11 {
        let port = h.port;
        all.push(tokio::task::spawn_blocking(move || {
            raw(
                port,
                "/v1/audio/speech",
                &[("Content-Type".into(), "application/json".into())],
                br#"{"input":"Hi","response_format":"wav"}"#,
            )
            .0
        }));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let mut codes = Vec::new();
    for t in all {
        codes.push(t.await.unwrap());
    }
    let ok = codes.iter().filter(|c| **c == 200).count();
    let busy = codes.iter().filter(|c| **c == 503).count();
    assert_eq!((ok, busy), (9, 2), "{codes:?}");
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn speech_models_are_listed_by_kind_but_never_as_chat_models() {
    let h = harness("list").await;
    let models = h.call("models", json!({})).await.unwrap();
    let kinds: Vec<(String, String)> = models
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["name"].as_str().unwrap().to_string(),
                m["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert!(
        kinds.contains(&("whisper-base".into(), "speech-to-text".into())),
        "{kinds:?}"
    );
    assert!(kinds.iter().any(|(_, k)| k == "read-aloud"));
    let port = h.port;
    let v1 = tokio::task::spawn_blocking(move || {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut t = String::new();
        let _ = s.read_to_string(&mut t);
        t
    })
    .await
    .unwrap();
    assert!(
        !v1.contains("whisper-base") && !v1.contains("kokoro"),
        "{v1}"
    );
    // settings.set checks the kind and the voice.
    let k = h.name_of("read-aloud");
    let e = h
        .call("settings.set", json!({"speech": {"to_text": {"model": k}}}))
        .await
        .unwrap_err();
    assert!(e.message.contains("isn't a model for"), "{}", e.message);
    let e = h
        .call(
            "settings.set",
            json!({"speech": {"aloud": {"model": k, "voice": "zz_nobody"}}}),
        )
        .await
        .unwrap_err();
    assert!(e.message.contains("voices"));
    h.call(
        "settings.set",
        json!({"speech": {"aloud": {"model": k, "voice": "bf_emma"}}}),
    )
    .await
    .unwrap();
    let s = crate::settings::Settings::load(&h.dir.world.dirs.settings());
    assert_eq!(s.speech.aloud.voice.as_deref(), Some("bf_emma"));
    // No program: not ready, in words.
    let _ = std::fs::remove_file(h.rec.root.join("bin/sherpa-onnx-offline-tts"));
    h.call("settings.set", json!({"speech": {"aloud": {"on": true}}}))
        .await
        .unwrap();
    let st = h.call("status", json!({})).await.unwrap();
    assert_eq!(st["speech"]["aloud"]["ready"], false);
    assert!(
        st["speech"]["aloud"]["why"]
            .as_str()
            .unwrap()
            .contains("sherpa-onnx isn't installed"),
        "{st}"
    );
    let _ = Path::new("");
    h.stop().await;
}
