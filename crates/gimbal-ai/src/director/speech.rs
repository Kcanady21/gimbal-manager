// SPDX-License-Identifier: GPL-3.0-or-later
//! Speech (AI9, AI-D24) in the director: `POST /v1/audio/transcriptions`
//! through whisper.cpp's `whisper-server`, and `POST /v1/audio/speech`
//! through sherpa-onnx's `sherpa-onnx-offline-tts`, on the chat address.
//!
//! - **Speech to text** runs `whisper-server` in a transient user unit,
//!   `gimbal-ai-speech-to-text`, started on the first request on the card
//!   with room (or the processor) and stopped after the idle time
//!   (`idle_unload_min`, else 10 minutes), when the switch goes off, or
//!   when its model changes. It always loads beside others: it never
//!   unloads the chat model, and a chat load never stops it.
//! - **Reading aloud** runs `sherpa-onnx-offline-tts` once per request in
//!   its own unit (`systemd-run --wait`): sherpa-onnx has no speech server,
//!   and its start costs about a second (step 0). One at a time, at most
//!   8 waiting.
//! - Neither logs the words, the text or the audio.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::header::{self, HeaderValue};
use hyper::{Request, Response, StatusCode};
use serde_json::json;

use super::http::{Out, Upstream, error, full};
use super::{Director, Fail, Inner};
use crate::model::{Format, Model};
use crate::protocol::{SpeechLine, SpeechStatus};
use crate::speech::{self, Device, Which};

/// Speech to text's unit; reading aloud's are `gimbal-ai-read-aloud-N`.
pub const TO_TEXT_UNIT: &str = "gimbal-ai-speech-to-text";
pub const ALOUD_UNIT: &str = "gimbal-ai-read-aloud-";

/// Speech to text stops after this many idle minutes when Local AI's own
/// idle time isn't set (decision 8).
pub const IDLE_MIN: u64 = 10;

/// Reading aloud: at most this many waiting.
pub const MAX_WAITING: usize = 8;

/// The longest one reading may take.
const SPEAK_LIMIT: Duration = Duration::from_secs(10 * 60);

/// One transient unit to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitSpec {
    pub unit: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub bind_to: Option<String>,
    pub slow: bool,
}

impl UnitSpec {
    /// systemd-run's arguments (without `--wait`/`--pipe`).
    pub fn systemd_args(&self) -> Vec<String> {
        let mut a: Vec<String> = vec![
            "--user".into(),
            "--collect".into(),
            "--quiet".into(),
            "--unit".into(),
            self.unit.clone(),
        ];
        if let Some(b) = &self.bind_to {
            a.extend([
                "-p".into(),
                format!("BindsTo={b}"),
                "-p".into(),
                format!("After={b}"),
            ]);
        }
        if self.slow {
            a.extend(["--slice".into(), "background.slice".into()]);
        }
        for (k, v) in &self.env {
            a.push(format!("--setenv={k}={v}"));
        }
        a
    }
}

/// How speech's programs are run: systemd-run on the computer, a stand-in
/// in tests.
pub trait Host: Send + Sync {
    /// Starts a long-running unit (whisper-server).
    fn start(&self, spec: &UnitSpec) -> Result<(), String>;
    fn active(&self, unit: &str) -> bool;
    fn stop(&self, unit: &str);
    /// Its journal's last lines.
    fn journal(&self, unit: &str) -> String;
    /// Whether whisper-server on `port` answers its health route.
    fn healthy(&self, port: u16) -> bool;
    /// Runs a unit to its end (reading aloud): Ok(output) when it
    /// succeeded, Err(output) when not.
    fn run_wait(&self, spec: &UnitSpec, limit: Duration) -> Result<String, String>;
    /// Speech units running now (leftovers after a crash).
    fn units(&self) -> Vec<String>;
}

/// systemd-run, systemctl and journalctl as the person.
pub struct RealHost;

fn quiet(cmd: &mut Command) -> Option<std::process::Output> {
    cmd.stdin(Stdio::null()).output().ok()
}

impl Host for RealHost {
    fn start(&self, spec: &UnitSpec) -> Result<(), String> {
        let o = quiet(
            Command::new("systemd-run")
                .args(spec.systemd_args())
                .arg(&spec.program)
                .args(&spec.args),
        )
        .ok_or("systemd-run couldn't run.")?;
        if o.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
        }
    }

    fn active(&self, unit: &str) -> bool {
        quiet(Command::new("systemctl").args(["--user", "is-active", unit])).is_some_and(|o| {
            matches!(
                String::from_utf8_lossy(&o.stdout).trim(),
                "active" | "activating"
            )
        })
    }

    fn stop(&self, unit: &str) {
        let _ = quiet(Command::new("systemctl").args(["--user", "stop", unit]));
    }

    fn journal(&self, unit: &str) -> String {
        quiet(Command::new("journalctl").args([
            "--user",
            "-u",
            unit,
            "-n",
            "12",
            "--no-pager",
            "-o",
            "cat",
        ]))
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
    }

    fn healthy(&self, port: u16) -> bool {
        use crate::sys::Fetch;
        crate::sys::System
            .request(
                "GET",
                &format!("http://127.0.0.1:{port}/health"),
                None,
                Duration::from_secs(2),
            )
            .is_some_and(|(s, _)| s == 200)
    }

    fn run_wait(&self, spec: &UnitSpec, limit: Duration) -> Result<String, String> {
        let mut a = spec.systemd_args();
        a.extend([
            "--wait".into(),
            "--pipe".into(),
            "-p".into(),
            format!("RuntimeMaxSec={}", limit.as_secs()),
        ]);
        let o = quiet(
            Command::new("systemd-run")
                .args(a)
                .arg(&spec.program)
                .args(&spec.args),
        )
        .ok_or("systemd-run couldn't run.")?;
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        if o.status.success() {
            Ok(text)
        } else {
            Err(text)
        }
    }

    fn units(&self) -> Vec<String> {
        quiet(Command::new("systemctl").args([
            "--user",
            "list-units",
            "--plain",
            "--no-legend",
            "--state=active,activating",
            "gimbal-ai-speech-*",
            "gimbal-ai-read-aloud-*",
        ]))
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.split_whitespace().next())
                .map(|u| u.trim_end_matches(".service").to_string())
                .collect()
        })
        .unwrap_or_default()
    }
}

/// Whisper while it runs.
#[derive(Debug, Clone)]
struct Running {
    model: String,
    port: u16,
    device: Device,
    in_flight: u32,
    last: Instant,
}

pub struct State {
    host: Mutex<Arc<dyn Host>>,
    ffmpeg: Mutex<Option<PathBuf>>,
    whisper: Mutex<Option<Running>>,
    starting: tokio::sync::Mutex<()>,
    aloud: tokio::sync::Semaphore,
    waiting: AtomicUsize,
    next: AtomicU64,
    /// Tests: the idle time instead of minutes.
    idle: Mutex<Option<Duration>>,
    /// Kokoro's voice names by model file.
    voices: Mutex<std::collections::BTreeMap<PathBuf, Vec<String>>>,
}

impl Default for State {
    fn default() -> Self {
        State {
            host: Mutex::new(Arc::new(RealHost)),
            ffmpeg: Mutex::new(
                std::env::var_os("GIMBAL_FFMPEG")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from),
            ),
            whisper: Mutex::new(None),
            starting: tokio::sync::Mutex::new(()),
            aloud: tokio::sync::Semaphore::new(1),
            waiting: AtomicUsize::new(0),
            next: AtomicU64::new(1),
            idle: Mutex::new(None),
            voices: Mutex::new(Default::default()),
        }
    }
}

impl State {
    /// Tests: a stand-in for systemd-run.
    pub fn set_host(&self, host: Arc<dyn Host>) {
        *self.host.lock().unwrap() = host;
    }

    pub fn set_ffmpeg(&self, p: Option<PathBuf>) {
        *self.ffmpeg.lock().unwrap() = p;
    }

    pub fn set_idle(&self, d: Duration) {
        *self.idle.lock().unwrap() = Some(d);
    }

    fn host(&self) -> Arc<dyn Host> {
        self.host.lock().unwrap().clone()
    }

    /// Whisper's model and device while it runs.
    pub fn running(&self) -> Option<(String, String)> {
        self.whisper
            .lock()
            .unwrap()
            .as_ref()
            .map(|r| (r.model.clone(), r.device.id()))
    }
}

// --------------------------------------------------------------- status

/// What a switch's download is doing ("Downloading the model: 41%").
fn download_words(dir: &Director, which: Which) -> Option<String> {
    dir.downloads
        .list()
        .into_iter()
        .filter(|j| j.then.speech.as_deref() == Some(which.id()))
        .find(|j| matches!(j.state.as_str(), "running" | "paused" | "failed"))
        .map(|j| {
            let pct = (j.bytes * 100).checked_div(j.total).unwrap_or(0);
            match j.state.as_str() {
                "running" => format!("Downloading the model: {pct}%."),
                "paused" => format!("The model's download is paused at {pct}%."),
                _ => format!(
                    "The model's download stopped: {}",
                    j.message.unwrap_or_default()
                ),
            }
        })
}

/// The switch's model, or why it can't be used (code `speech_off` or
/// `speech_not_ready`).
fn model_for(dir: &Director, i: &Inner, which: Which) -> Result<(String, Model), Fail> {
    let sw = match which {
        Which::ToText => &i.settings.speech.to_text,
        Which::Aloud => &i.settings.speech.aloud,
    };
    if !sw.on {
        return Err(Fail::new(
            409,
            "speech_off",
            format!(
                "{} is off. Turn it on in Gimbal Manager → AI → Local AI → Speech.",
                which.words()
            ),
        ));
    }
    let not_ready = |why: String| {
        Fail::new(
            409,
            "speech_not_ready",
            format!("{} is still being set up: {why}", which.words()),
        )
    };
    if dir.world.run.find(which.program()).is_none() {
        return Err(not_ready(format!(
            "{} isn't installed.",
            which.program_words()
        )));
    }
    let Some(name) = sw.model.clone() else {
        return Err(not_ready(
            download_words(dir, which).unwrap_or_else(|| "it has no model yet.".into()),
        ));
    };
    let Some(m) = Director::model_named(i, &name) else {
        return Err(not_ready(
            download_words(dir, which).unwrap_or_else(|| format!("its model {name} is missing.")),
        ));
    };
    if !which.takes(m.format) {
        return Err(not_ready(format!("{name} isn't a model for this.")));
    }
    if m.offline {
        let drive = m
            .drive
            .as_ref()
            .map(|d| d.mount.display().to_string())
            .unwrap_or_default();
        return Err(not_ready(format!(
            "its model is on a drive that isn't connected: {drive}."
        )));
    }
    Ok((name, m.clone()))
}

fn line(dir: &Director, i: &Inner, which: Which) -> SpeechLine {
    let sw = match which {
        Which::ToText => &i.settings.speech.to_text,
        Which::Aloud => &i.settings.speech.aloud,
    };
    let r = model_for(dir, i, which);
    let running = match which {
        Which::ToText => dir.speech.running(),
        Which::Aloud => None,
    };
    SpeechLine {
        on: sw.on,
        ready: r.is_ok(),
        model: sw.model.clone(),
        running: running.is_some(),
        device: running.map(|(_, d)| d),
        voice: match which {
            Which::Aloud => Some(
                sw.voice
                    .clone()
                    .unwrap_or_else(|| speech::DEFAULT_VOICE.into()),
            ),
            Which::ToText => None,
        },
        why: r
            .err()
            .filter(|f| f.code != "speech_off")
            .map(|f| f.message),
    }
}

/// `status`'s `speech`.
pub(super) fn status(dir: &Director, i: &Inner) -> SpeechStatus {
    SpeechStatus {
        to_text: line(dir, i, Which::ToText),
        aloud: line(dir, i, Which::Aloud),
    }
}

fn emit(dir: &Director) {
    let s = {
        let i = dir.inner.lock().unwrap();
        status(dir, &i)
    };
    dir.emit(json!({"event": "speech", "speech": s}));
}

fn checked(dir: &Director, which: Which) -> Result<(String, Model), Fail> {
    let i = dir.inner.lock().unwrap();
    model_for(dir, &i, which)
}

// ------------------------------------------------------- speech to text

fn threads(root: &Path, keep: u32, most: u32) -> u32 {
    let cpuinfo = std::fs::read_to_string(root.join("proc/cpuinfo")).unwrap_or_default();
    let (_, cores, _) = crate::recommend::cpu_of(&cpuinfo);
    cores.saturating_sub(keep).clamp(2, most.max(2))
}

fn speech_tmp(dir: &Director) -> PathBuf {
    let d = dir.world.dirs.runtime.join("gimbal-ai/speech");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// whisper-server leaves its converted copy behind when a recording can't
/// be read (step 0): its files in the speech folder go when it stops.
fn clean_tmp(dir: &Director) {
    let d = dir.world.dirs.runtime.join("gimbal-ai/speech");
    for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
        if e.file_name()
            .to_string_lossy()
            .starts_with("whisper-server-")
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Starts whisper-server for `name` (blocking): the card, the port, the
/// unit, then its health route.
fn start_whisper(dir: &Director, name: &str, m: &Model) -> Result<Running, Fail> {
    let host = dir.speech.host();
    let need = crate::memory::estimate(m, 0).unwrap_or(m.size >> 20);
    let free = crate::memory::free(&dir.world.root, Some(&dir.world.sys()));
    let reserve = dir.inner.lock().unwrap().settings.reserve_mib;
    let device = speech::choose_device(&free.cards, need, reserve, free.ram_mib)
        .map_err(|why| Fail::new(507, "memory", why))?;
    let (lo, hi) = dir.cfg.engine_ports;
    let used: Vec<u16> = Vec::new();
    let port = (lo..=hi)
        .find(|p| !used.contains(p) && std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok())
        .ok_or_else(|| {
            Fail::new(
                502,
                "engine",
                "No port is free for whisper.cpp (13310–13399).",
            )
        })?;
    let program = dir
        .world
        .run
        .find("whisper-server")
        .ok_or_else(|| Fail::new(409, "speech_not_ready", "whisper.cpp isn't installed."))?;
    let (args, env) = speech::whisper_args(
        &m.main,
        port,
        threads(&dir.world.root, 2, 16),
        &device,
        &speech_tmp(dir),
    );
    let slow = dir.inner.lock().unwrap().settings.slow_when_busy;
    let spec = UnitSpec {
        unit: TO_TEXT_UNIT.into(),
        program,
        args,
        env,
        bind_to: dir.cfg.bind_to.clone(),
        slow,
    };
    let began = Instant::now();
    host.stop(TO_TEXT_UNIT);
    host.start(&spec).map_err(|e| {
        Fail::new(
            502,
            "engine",
            format!("whisper.cpp couldn't be started: {e}"),
        )
    })?;
    loop {
        if host.healthy(port) {
            break;
        }
        if !host.active(TO_TEXT_UNIT) {
            let tail = host.journal(TO_TEXT_UNIT);
            dir.log(
                "speech-failed",
                &[("reason", "stopped while loading".into())],
            );
            return Err(Fail::new(
                502,
                "engine",
                if tail.is_empty() {
                    "whisper.cpp stopped while loading.".to_string()
                } else {
                    format!("whisper.cpp stopped while loading. Its last lines:\n{tail}")
                },
            ));
        }
        if began.elapsed() > dir.cfg.load_timeout {
            host.stop(TO_TEXT_UNIT);
            return Err(Fail::new(
                502,
                "engine",
                "whisper.cpp didn't finish loading.",
            ));
        }
        std::thread::sleep(dir.cfg.load_poll);
    }
    dir.log(
        "speech-start",
        &[
            ("model", name.to_string()),
            ("device", device.id()),
            ("seconds", format!("{:.1}", began.elapsed().as_secs_f64())),
        ],
    );
    Ok(Running {
        model: name.to_string(),
        port,
        device,
        in_flight: 0,
        last: Instant::now(),
    })
}

/// Whisper running on `name`, started if need be: its port.
async fn whisper_port(dir: &Arc<Director>, name: &str, m: &Model) -> Result<u16, Fail> {
    let _g = dir.speech.starting.lock().await;
    {
        let mut w = dir.speech.whisper.lock().unwrap();
        if let Some(r) = w.as_mut()
            && r.model == name
        {
            r.in_flight += 1;
            return Ok(r.port);
        }
    }
    // Another model was running (the switch's model changed): it goes.
    stop_whisper(dir, "model").await;
    let d = dir.clone();
    let (n, m) = (name.to_string(), m.clone());
    let r = tokio::task::spawn_blocking(move || start_whisper(&d, &n, &m))
        .await
        .map_err(|_| Fail::new(502, "engine", "whisper.cpp couldn't be started."))??;
    let port = r.port;
    *dir.speech.whisper.lock().unwrap() = Some(Running { in_flight: 1, ..r });
    emit(dir);
    Ok(port)
}

fn done_with_whisper(dir: &Director) {
    if let Some(r) = dir.speech.whisper.lock().unwrap().as_mut() {
        r.in_flight = r.in_flight.saturating_sub(1);
        r.last = Instant::now();
    }
}

async fn stop_whisper(dir: &Arc<Director>, why: &str) {
    let had = dir.speech.whisper.lock().unwrap().take();
    if let Some(r) = had {
        let host = dir.speech.host();
        let _ = tokio::task::spawn_blocking(move || host.stop(TO_TEXT_UNIT)).await;
        clean_tmp(dir);
        dir.log(
            "speech-stop",
            &[("model", r.model), ("why", why.to_string())],
        );
        emit(dir);
    }
}

fn text_response(status: u16, ctype: &str, body: Vec<u8>) -> Response<Out> {
    let mut r = Response::new(full(body));
    *r.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    if let Ok(v) = HeaderValue::from_str(ctype) {
        r.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    r
}

fn log_request(dir: &Director, route: &str, status: u16, started: Instant, extra: (&str, String)) {
    dir.log(
        "speech-request",
        &[
            ("route", route.to_string()),
            ("status", status.to_string()),
            ("ms", started.elapsed().as_millis().to_string()),
            extra,
        ],
    );
}

/// `POST /v1/audio/transcriptions`: the form goes to whisper-server as it
/// came; its answer comes back tidied.
pub async fn transcribe(
    dir: Arc<Director>,
    client: Upstream,
    headers: &hyper::HeaderMap,
    body: Bytes,
) -> Response<Out> {
    let started = Instant::now();
    let route = "/v1/audio/transcriptions";
    let size = ("bytes", body.len().to_string());
    let (name, m) = match checked(&dir, Which::ToText) {
        Ok(x) => x,
        Err(f) => {
            log_request(&dir, route, f.status, started, size);
            return error(&f);
        }
    };
    let port = match whisper_port(&dir, &name, &m).await {
        Ok(p) => p,
        Err(f) => {
            log_request(&dir, route, f.status, started, size);
            return error(&f);
        }
    };
    let mut b = Request::post(format!("http://127.0.0.1:{port}{route}"));
    if let Some(v) = headers.get(header::CONTENT_TYPE) {
        b = b.header(header::CONTENT_TYPE, v);
    }
    let req = b.body(Full::new(body)).expect("a plain request");
    let answer = async {
        let resp = client.request(req).await.ok()?;
        let status = resp.status().as_u16();
        let ctype = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes = resp.into_body().collect().await.ok()?.to_bytes();
        Some((status, ctype, bytes))
    }
    .await;
    done_with_whisper(&dir);
    let r = match answer {
        None => error(&Fail::new(502, "engine", "whisper.cpp didn't answer.")),
        Some((200, ctype, b)) => {
            if ctype.starts_with("application/json") {
                let out = speech::tidy_json(&b).unwrap_or_else(|| b.to_vec());
                text_response(200, "application/json", out)
            } else if ctype.starts_with("text/html") || ctype.starts_with("text/plain") {
                // `text`: whisper-server calls it HTML.
                let t = speech::tidy_text(&String::from_utf8_lossy(&b));
                text_response(200, "text/plain; charset=utf-8", t.into_bytes())
            } else {
                text_response(200, &ctype, b.to_vec())
            }
        }
        Some((status, _, b)) => {
            let said = String::from_utf8_lossy(&b).to_string();
            let f = if said.contains("conversion failed") {
                Fail::new(
                    400,
                    "bad",
                    "The recording couldn't be read. Send WAV, MP3, M4A, WebM or another common sound file.",
                )
            } else if status == 400 {
                Fail::new(
                    400,
                    "bad",
                    "Send the recording as the form's \"file\" field.",
                )
            } else {
                let short: String = said.trim().chars().take(200).collect();
                Fail::new(502, "engine", format!("whisper.cpp said: {short}"))
            };
            error(&f)
        }
    };
    log_request(&dir, route, r.status().as_u16(), started, size);
    r
}

// --------------------------------------------------------- reading aloud

fn voices_of(dir: &Director, onnx: &Path) -> Vec<String> {
    let mut cache = dir.speech.voices.lock().unwrap();
    if let Some(v) = cache.get(onnx) {
        return v.clone();
    }
    let v = speech::kokoro_voices(onnx).unwrap_or_default();
    cache.insert(onnx.to_path_buf(), v.clone());
    v
}

/// The voice names a reading-aloud model has (Piper: none).
pub fn voices_for(dir: &Director, m: &Model) -> Vec<String> {
    if m.format != Format::Kokoro {
        return Vec::new();
    }
    speech::onnx_of(m)
        .map(|o| voices_of(dir, &o))
        .unwrap_or_default()
}

fn ffmpeg(dir: &Director) -> Option<PathBuf> {
    dir.speech
        .ffmpeg
        .lock()
        .unwrap()
        .clone()
        .or_else(|| dir.world.run.find("ffmpeg"))
}

/// Encodes a WAV with ffmpeg (stdin to stdout).
fn encode(ffmpeg: &Path, wav: &[u8], format: &str) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let out = speech::ffmpeg_out(format).ok_or("no such format")?;
    let mut child = Command::new(ffmpeg)
        .args(["-loglevel", "error", "-f", "wav", "-i", "pipe:0"])
        .args(out)
        .arg("pipe:1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let input = wav.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    if o.status.success() && !o.stdout.is_empty() {
        Ok(o.stdout)
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

/// Releases the reading-aloud queue's place when dropped.
struct Waiting<'a>(&'a AtomicUsize);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// `POST /v1/audio/speech`.
pub async fn speak(dir: Arc<Director>, body: Bytes) -> Response<Out> {
    let started = Instant::now();
    let route = "/v1/audio/speech";
    let fail = |f: Fail, chars: usize| {
        log_request(&dir, route, f.status, started, ("chars", chars.to_string()));
        error(&f)
    };
    let req = match speech::speak_request(&body) {
        Ok(r) => r,
        Err(e) => return fail(Fail::new(400, "bad", e), 0),
    };
    let chars = req.input.chars().count();
    let (_, m) = match checked(&dir, Which::Aloud) {
        Ok(x) => x,
        Err(f) => return fail(f, chars),
    };
    let ff = ffmpeg(&dir);
    if speech::ffmpeg_out(&req.format).is_some() && ff.is_none() {
        return fail(
            Fail::new(
                400,
                "bad",
                "Only wav and pcm can be made here: ffmpeg isn't available.",
            ),
            chars,
        );
    }
    let program = match dir.world.run.find("sherpa-onnx-offline-tts") {
        Some(p) => p,
        None => {
            return fail(
                Fail::new(
                    409,
                    "speech_not_ready",
                    "Reading aloud is still being set up: sherpa-onnx isn't installed.",
                ),
                chars,
            );
        }
    };
    // One at a time; at most MAX_WAITING behind it.
    if dir.speech.waiting.fetch_add(1, Ordering::SeqCst) > MAX_WAITING {
        dir.speech.waiting.fetch_sub(1, Ordering::SeqCst);
        return fail(
            Fail::new(
                503,
                "busy",
                "Too much is waiting to be read aloud; try again shortly.",
            ),
            chars,
        );
    }
    let _place = Waiting(&dir.speech.waiting);
    let Ok(_permit) = dir.speech.aloud.acquire().await else {
        return fail(Fail::new(503, "stopping", "Local AI is stopping."), chars);
    };
    let saved = dir
        .inner
        .lock()
        .unwrap()
        .settings
        .speech
        .aloud
        .voice
        .clone();
    let voices = voices_for(&dir, &m);
    let (sid, voice) = if voices.is_empty() {
        (0, None)
    } else {
        let sid = speech::speaker_id(&voices, req.voice.as_deref(), saved.as_deref());
        (sid, voices.get(sid).cloned())
    };
    let n = dir.speech.next.fetch_add(1, Ordering::SeqCst);
    let out = speech_tmp(&dir).join(format!("aloud-{}-{n}.wav", std::process::id()));
    let Some(args) = speech::tts_args(
        &m,
        voice.as_deref(),
        sid,
        req.speed,
        threads(&dir.world.root, 0, 8),
        &out,
        &req.input,
    ) else {
        return fail(
            Fail::new(
                409,
                "speech_not_ready",
                "The voice model's files are incomplete.",
            ),
            chars,
        );
    };
    let slow = dir.inner.lock().unwrap().settings.slow_when_busy;
    let spec = UnitSpec {
        unit: format!("{ALOUD_UNIT}{n}"),
        program,
        args,
        env: Vec::new(),
        bind_to: dir.cfg.bind_to.clone(),
        slow,
    };
    let host = dir.speech.host();
    let out2 = out.clone();
    let made = tokio::task::spawn_blocking(move || {
        let r = host.run_wait(&spec, SPEAK_LIMIT);
        let wav = std::fs::read(&out2).ok();
        let _ = std::fs::remove_file(&out2);
        (r, wav)
    })
    .await;
    let wav = match made {
        Ok((Ok(_), Some(w))) if !w.is_empty() => w,
        Ok((Ok(text) | Err(text), _)) => {
            let last = text
                .lines()
                .map(str::trim)
                .rfind(|l| !l.is_empty())
                .unwrap_or("it stopped without saying why")
                .chars()
                .take(200)
                .collect::<String>();
            dir.log("speech-failed", &[("reason", "read-aloud".into())]);
            return fail(
                Fail::new(
                    502,
                    "engine",
                    format!("sherpa-onnx couldn't read it: {last}"),
                ),
                chars,
            );
        }
        Err(_) => {
            return fail(
                Fail::new(502, "engine", "sherpa-onnx couldn't read it."),
                chars,
            );
        }
    };
    let ctype = speech::content_type(&req.format).unwrap_or("audio/wav");
    let audio = match req.format.as_str() {
        "wav" => Ok(wav),
        "pcm" => speech::read_wav(&wav)
            .map(|w| speech::pcm(&w))
            .ok_or_else(|| "the voice's WAV couldn't be read".to_string()),
        f => {
            let ff = ff.clone().unwrap_or_default();
            let f = f.to_string();
            tokio::task::spawn_blocking(move || encode(&ff, &wav, &f))
                .await
                .unwrap_or_else(|_| Err("ffmpeg stopped".into()))
        }
    };
    match audio {
        Ok(a) => {
            log_request(&dir, route, 200, started, ("chars", chars.to_string()));
            text_response(200, ctype, a)
        }
        Err(e) => fail(
            Fail::new(
                502,
                "engine",
                format!("The sound couldn't be made as {}: {e}", req.format),
            ),
            chars,
        ),
    }
}

// --------------------------------------------------------- housekeeping

fn idle_after(dir: &Director) -> Option<Duration> {
    if let Some(d) = *dir.speech.idle.lock().unwrap() {
        return Some(d);
    }
    match dir.inner.lock().unwrap().settings.idle_unload_min {
        Some(0) => None,
        Some(n) => Some(Duration::from_secs(u64::from(n) * 60)),
        None => Some(Duration::from_secs(IDLE_MIN * 60)),
    }
}

/// Every tick: Whisper stops when idle, when the switch went off, when its
/// model changed, or when it died.
pub async fn tick(dir: &Arc<Director>) {
    let Some(r) = dir.speech.running_state() else {
        return;
    };
    let (on, model) = {
        let i = dir.inner.lock().unwrap();
        let s = &i.settings.speech.to_text;
        (s.on, s.model.clone())
    };
    let host = dir.speech.host();
    let alive = tokio::task::spawn_blocking(move || host.active(TO_TEXT_UNIT))
        .await
        .unwrap_or(false);
    if !alive {
        dir.speech.whisper.lock().unwrap().take();
        dir.log(
            "speech-stop",
            &[("model", r.model), ("why", "stopped".into())],
        );
        emit(dir);
        return;
    }
    if r.in_flight > 0 {
        return;
    }
    let why = if !on {
        Some("off")
    } else if model.as_deref() != Some(r.model.as_str()) {
        Some("model")
    } else if idle_after(dir).is_some_and(|d| r.last.elapsed() >= d) {
        Some("idle")
    } else {
        None
    };
    if let Some(why) = why {
        let _g = dir.speech.starting.lock().await;
        stop_whisper(dir, why).await;
    }
}

impl State {
    fn running_state(&self) -> Option<Running> {
        self.whisper.lock().unwrap().clone()
    }
}

/// The director is stopping.
pub async fn shutdown(dir: &Arc<Director>) {
    stop_whisper(dir, "stopping").await;
}

/// Speech units left from a director that stopped without stopping them.
pub fn stop_leftovers(dir: &Director) {
    let host = dir.speech.host();
    for u in host.units() {
        host.stop(&u);
        dir.log("leftover-stopped", &[("unit", u)]);
    }
}

/// One switch's fields from `settings.set`.
pub type SwitchChange = (Which, serde_json::Map<String, serde_json::Value>);

/// `settings.set`'s `speech`: checked against the models, merged into
/// the saved settings.
pub fn check_settings(
    dir: &Director,
    v: &serde_json::Value,
    known: &[(String, Format, PathBuf)],
) -> Result<Vec<SwitchChange>, Fail> {
    let bad = |m: String| Fail::new(400, "bad", m);
    let o = v
        .as_object()
        .ok_or_else(|| bad("speech is an object: to_text and aloud.".into()))?;
    let mut out = Vec::new();
    for (k, sw) in o {
        let which = Which::parse(k).ok_or_else(|| bad(format!("{k} isn't a Speech switch.")))?;
        let sw = sw
            .as_object()
            .ok_or_else(|| bad(format!("speech.{k} is an object.")))?;
        for (field, x) in sw {
            match field.as_str() {
                "on" if x.is_boolean() => {}
                "model" if x.is_null() => {}
                "model" => {
                    let n = x.as_str().unwrap_or_default();
                    let ok = known
                        .iter()
                        .any(|(name, f, _)| name == n && which.takes(*f));
                    if !ok {
                        return Err(bad(format!(
                            "{n} isn't a model for {}.",
                            which.words().to_lowercase()
                        )));
                    }
                }
                "voice" if which == Which::Aloud && x.is_null() => {}
                "voice" if which == Which::Aloud => {
                    let voice = x.as_str().unwrap_or_default();
                    // Checked against the model given, else the saved one.
                    let model = sw
                        .get("model")
                        .and_then(|m| m.as_str())
                        .map(str::to_string)
                        .or_else(|| {
                            dir.inner
                                .lock()
                                .unwrap()
                                .settings
                                .speech
                                .aloud
                                .model
                                .clone()
                        });
                    let voices = model
                        .and_then(|n| known.iter().find(|(name, _, _)| *name == n))
                        .filter(|(_, f, _)| *f == Format::Kokoro)
                        .and_then(|(_, _, main)| crate::scan::voice_onnx(main))
                        .map(|o| voices_of(dir, &o))
                        .unwrap_or_default();
                    if !voices.iter().any(|n| n.eq_ignore_ascii_case(voice)) {
                        return Err(bad(format!("{voice} isn't one of this model's voices.")));
                    }
                }
                _ => return Err(bad(format!("speech.{k}.{field} isn't a setting."))),
            }
        }
        out.push((which, sw.clone()));
    }
    Ok(out)
}

/// The Speech event after settings change.
pub fn settings_changed(dir: &Director) {
    emit(dir);
}
