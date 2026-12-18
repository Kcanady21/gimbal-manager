// SPDX-License-Identifier: GPL-3.0-or-later
//! Speech (SCOPE-AI.md AI9, AI-D24): what the director needs to run
//! whisper.cpp and sherpa-onnx, as plain functions: Kokoro's voice names
//! from its model file, the programs' arguments, OpenAI's fields, WAV and
//! PCM, the card Whisper runs on, and whisper-server's answers tidied.
//! No I/O beyond reading a model file; the director (`director/speech.rs`)
//! runs them.
//!
//! Checked in AI9's step 0 (Dec 18, whisper.cpp 1.9.5, sherpa-onnx
//! 1.13.8): whisper-server's language is English unless `-l auto`; its
//! Vulkan card follows Mesa's `DRI_PRIME=pci-…` with `-dev 0`; sherpa-onnx
//! reads text starting with `--` as an option unless `--` comes first, and
//! writes 16-bit mono WAV (Kokoro 24 kHz, Piper 22.05 kHz).

use std::path::{Path, PathBuf};

use crate::memory::Card;
use crate::model::{Format, Model};

/// The most text one request may read aloud (OpenAI's own limit).
pub const MAX_CHARS: usize = 4096;

/// Kokoro's voice out of the box.
pub const DEFAULT_VOICE: &str = "af_heart";

/// OpenAI's `pcm` is 16-bit mono at 24 kHz.
pub const PCM_RATE: u32 = 24_000;

/// Which switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    ToText,
    Aloud,
}

impl Which {
    pub fn id(self) -> &'static str {
        match self {
            Which::ToText => "to_text",
            Which::Aloud => "aloud",
        }
    }

    pub fn parse(s: &str) -> Option<Which> {
        match s {
            "to_text" => Some(Which::ToText),
            "aloud" => Some(Which::Aloud),
            _ => None,
        }
    }

    /// "Speech to text", "Reading aloud".
    pub fn words(self) -> &'static str {
        match self {
            Which::ToText => "Speech to text",
            Which::Aloud => "Reading aloud",
        }
    }

    /// The program the switch runs.
    pub fn program(self) -> &'static str {
        match self {
            Which::ToText => "whisper-server",
            Which::Aloud => "sherpa-onnx-offline-tts",
        }
    }

    /// The program's name in words.
    pub fn program_words(self) -> &'static str {
        match self {
            Which::ToText => "whisper.cpp",
            Which::Aloud => "sherpa-onnx",
        }
    }

    pub fn takes(self, format: Format) -> bool {
        match self {
            Which::ToText => format == Format::Whisper,
            Which::Aloud => matches!(format, Format::Kokoro | Format::Piper),
        }
    }
}

// ------------------------------------------------------------- voices

/// Kokoro's voice names, in speaker-id order, from the model's own
/// metadata (`speaker_names`, an ONNX metadata entry: the key, then field 2
/// with a varint length and the comma-separated names). None when the file
/// has none (an older Kokoro, or not Kokoro).
pub fn kokoro_voices(onnx: &Path) -> Option<Vec<String>> {
    let data = std::fs::read(onnx).ok()?;
    voices_in(&data)
}

fn voices_in(data: &[u8]) -> Option<Vec<String>> {
    let key = b"speaker_names";
    let mut from = 0;
    while let Some(off) = find(&data[from..], key) {
        let at = from + off + key.len();
        // field 2 (value), wire type 2: 0x12, then the length.
        if data.get(at) == Some(&0x12) {
            let (len, used) = varint(&data[at + 1..])?;
            let start = at + 1 + used;
            let end = start.checked_add(len as usize)?;
            let text = std::str::from_utf8(data.get(start..end)?).ok()?;
            let names: Vec<String> = text
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !names.is_empty() {
                return Some(names);
            }
        }
        from = at;
    }
    None
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn varint(b: &[u8]) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for (i, byte) in b.iter().take(10).enumerate() {
        v |= u64::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

/// The speaker id for `voice` (a Kokoro name), else the saved voice, else
/// `af_heart`, else the first.
pub fn speaker_id(names: &[String], asked: Option<&str>, saved: Option<&str>) -> usize {
    let at = |n: &str| names.iter().position(|x| x.eq_ignore_ascii_case(n));
    asked
        .and_then(at)
        .or_else(|| saved.and_then(at))
        .or_else(|| at(DEFAULT_VOICE))
        .unwrap_or(0)
}

// ---------------------------------------------------------- arguments

/// The model file inside a Kokoro or Piper folder (the biggest `.onnx`).
pub fn onnx_of(m: &Model) -> Option<PathBuf> {
    crate::scan::voice_onnx(&m.main)
}

/// Kokoro's language for a voice, by its first letter (Kokoro's own
/// naming: `af_`/`am_` American English, `bf_` British, `ef_` Spanish …).
/// English and Chinese use the lexicons; the rest name a language.
fn kokoro_lang(voice: &str) -> Option<&'static str> {
    match voice.chars().next() {
        Some('e') => Some("es"),
        Some('f') => Some("fr"),
        Some('h') => Some("hi"),
        Some('i') => Some("it"),
        Some('j') => Some("ja"),
        Some('p') => Some("pt-br"),
        _ => None,
    }
}

/// sherpa-onnx-offline-tts's arguments for one request: the voice model,
/// speaker, speed, threads, output, then `--` and the text.
pub fn tts_args(
    m: &Model,
    voice: Option<&str>,
    sid: usize,
    speed: f64,
    threads: u32,
    out: &Path,
    text: &str,
) -> Option<Vec<String>> {
    let dir = &m.main;
    let onnx = onnx_of(m)?;
    let p = |name: &str| dir.join(name).display().to_string();
    let scale = format!("{:.3}", 1.0 / speed);
    let mut a = Vec::new();
    match m.format {
        Format::Kokoro => {
            a.push(format!("--kokoro-model={}", onnx.display()));
            a.push(format!("--kokoro-voices={}", p("voices.bin")));
            a.push(format!("--kokoro-tokens={}", p("tokens.txt")));
            a.push(format!("--kokoro-data-dir={}", p("espeak-ng-data")));
            let v = voice.unwrap_or(DEFAULT_VOICE);
            match kokoro_lang(v) {
                Some(lang) => a.push(format!("--kokoro-lang={lang}")),
                None => {
                    let english = if v.starts_with('b') {
                        "lexicon-gb-en.txt"
                    } else {
                        "lexicon-us-en.txt"
                    };
                    let lex: Vec<String> = [english, "lexicon-zh.txt"]
                        .iter()
                        .filter(|n| dir.join(n).is_file())
                        .map(|n| p(n))
                        .collect();
                    if !lex.is_empty() {
                        a.push(format!("--kokoro-lexicon={}", lex.join(",")));
                    }
                }
            }
            a.push(format!("--kokoro-length-scale={scale}"));
        }
        Format::Piper => {
            a.push(format!("--vits-model={}", onnx.display()));
            a.push(format!("--vits-tokens={}", p("tokens.txt")));
            a.push(format!("--vits-data-dir={}", p("espeak-ng-data")));
            a.push(format!("--vits-length-scale={scale}"));
        }
        _ => return None,
    }
    a.push(format!("--num-threads={threads}"));
    a.push(format!("--sid={sid}"));
    a.push(format!("--output-filename={}", out.display()));
    // Text that starts with "--" would be read as an option.
    a.push("--".into());
    a.push(text.to_string());
    Some(a)
}

/// Where Whisper runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Device {
    /// A card, by its PCI address.
    Card(String),
    Processor,
}

impl Device {
    pub fn id(&self) -> String {
        match self {
            Device::Card(pci) => pci.clone(),
            Device::Processor => "processor".into(),
        }
    }
}

/// whisper-server's arguments and environment.
pub fn whisper_args(
    model: &Path,
    port: u16,
    threads: u32,
    device: &Device,
    tmp: &Path,
) -> (Vec<String>, Vec<(String, String)>) {
    let mut a: Vec<String> = vec![
        "-m".into(),
        model.display().to_string(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--inference-path".into(),
        "/v1/audio/transcriptions".into(),
        "--convert".into(),
        "--tmp-dir".into(),
        tmp.display().to_string(),
        "-l".into(),
        "auto".into(),
        "-t".into(),
        threads.to_string(),
    ];
    let mut env = Vec::new();
    match device {
        Device::Processor => a.push("-ng".into()),
        Device::Card(pci) => {
            // Mesa's device selection puts this card first (step 0).
            env.push(("DRI_PRIME".into(), dri_prime(pci)));
            a.extend(["-dev".into(), "0".into()]);
        }
    }
    (a, env)
}

/// `0000:11:00.0` → `pci-0000_11_00_0`.
pub fn dri_prime(pci: &str) -> String {
    format!("pci-{}", pci.replace([':', '.'], "_"))
}

/// The card Whisper runs on: the card with the most free memory that
/// doesn't drive the screens (1 GB kept), else the screens' card (the
/// reserve kept), else the processor when RAM has room (2 GB kept). Err
/// with the memory check's sentence when nothing has room.
pub fn choose_device(
    cards: &[Card],
    need_mib: u64,
    reserve_mib: u64,
    ram_free_mib: u64,
) -> Result<Device, String> {
    let other = cards
        .iter()
        .filter(|c| !c.display && c.free_mib >= need_mib + 1024)
        .max_by_key(|c| c.free_mib);
    if let Some(c) = other {
        return Ok(Device::Card(c.pci.clone()));
    }
    let screens = cards
        .iter()
        .filter(|c| c.display && c.free_mib >= need_mib + reserve_mib)
        .max_by_key(|c| c.free_mib);
    if let Some(c) = screens {
        return Ok(Device::Card(c.pci.clone()));
    }
    if ram_free_mib >= need_mib + 2048 {
        return Ok(Device::Processor);
    }
    Err(format!(
        "Speech to text needs about {} and only {} of memory is free.",
        crate::quant::size_words(need_mib << 20),
        crate::quant::size_words(ram_free_mib << 20)
    ))
}

// -------------------------------------------------------- OpenAI fields

/// `/v1/audio/speech`'s formats and their Content-Type.
pub fn content_type(format: &str) -> Option<&'static str> {
    Some(match format {
        "mp3" => "audio/mpeg",
        "opus" => "audio/ogg",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "pcm" => "audio/pcm",
        _ => return None,
    })
}

/// ffmpeg's output arguments for a format the director doesn't write
/// itself.
pub fn ffmpeg_out(format: &str) -> Option<&'static [&'static str]> {
    Some(match format {
        "mp3" => &["-c:a", "libmp3lame", "-b:a", "128k", "-f", "mp3"],
        "opus" => &["-c:a", "libopus", "-b:a", "48k", "-f", "ogg"],
        "aac" => &["-c:a", "aac", "-b:a", "128k", "-f", "adts"],
        "flac" => &["-c:a", "flac", "-f", "flac"],
        _ => return None,
    })
}

/// One `/v1/audio/speech` request, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeakRequest {
    pub input: String,
    pub voice: Option<String>,
    pub format: String,
    pub speed: f64,
}

/// Reads OpenAI's JSON (`model` is ignored: there is one voice model).
pub fn speak_request(body: &[u8]) -> Result<SpeakRequest, String> {
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "The request's body isn't JSON.".to_string())?;
    let input = v
        .get("input")
        .and_then(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or("Send the text to read in \"input\".")?;
    if input.chars().count() > MAX_CHARS {
        return Err(format!(
            "The text is too long: at most {MAX_CHARS} characters at a time."
        ));
    }
    let format = v
        .get("response_format")
        .and_then(|s| s.as_str())
        .unwrap_or("mp3")
        .to_ascii_lowercase();
    if content_type(&format).is_none() {
        return Err(format!(
            "{format} isn't a format this can make: mp3, opus, aac, flac, wav or pcm."
        ));
    }
    let speed = match v.get("speed") {
        None | Some(serde_json::Value::Null) => 1.0,
        Some(s) => s.as_f64().ok_or("speed is a number from 0.25 to 4.")?,
    };
    if !(0.25..=4.0).contains(&speed) {
        return Err("speed is a number from 0.25 to 4.".into());
    }
    Ok(SpeakRequest {
        input: input.to_string(),
        voice: v
            .get("voice")
            .and_then(|s| s.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        format,
        speed,
    })
}

// --------------------------------------------------------------- audio

/// A WAV file's PCM samples (16-bit mono) and rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wav {
    pub rate: u32,
    pub samples: Vec<i16>,
}

/// Reads a 16-bit PCM WAV (mono; other channels are dropped).
pub fn read_wav(b: &[u8]) -> Option<Wav> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let mut at = 12;
    let mut rate = 0u32;
    let mut channels = 1u16;
    let mut bits = 16u16;
    while at + 8 <= b.len() {
        let id = &b[at..at + 4];
        let len = u32::from_le_bytes(b[at + 4..at + 8].try_into().ok()?) as usize;
        let body = b.get(at + 8..(at + 8).saturating_add(len).min(b.len()))?;
        if id == b"fmt " && body.len() >= 16 {
            let format = u16::from_le_bytes([body[0], body[1]]);
            channels = u16::from_le_bytes([body[2], body[3]]).max(1);
            rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            bits = u16::from_le_bytes([body[14], body[15]]);
            if format != 1 || bits != 16 {
                return None;
            }
        } else if id == b"data" {
            if rate == 0 {
                return None;
            }
            let step = 2 * channels as usize;
            let samples = body
                .chunks_exact(step)
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect();
            let _ = bits;
            return Some(Wav { rate, samples });
        }
        at += 8 + len + (len & 1);
    }
    None
}

/// The samples at `to` Hz (linear: speech only, and only Piper's 22.05 kHz
/// needs it).
pub fn resample(w: &Wav, to: u32) -> Vec<i16> {
    if w.rate == to || w.samples.is_empty() {
        return w.samples.clone();
    }
    let n = (w.samples.len() as u64 * u64::from(to) / u64::from(w.rate)) as usize;
    let ratio = f64::from(w.rate) / f64::from(to);
    (0..n)
        .map(|i| {
            let x = i as f64 * ratio;
            let j = x.floor() as usize;
            let f = x - j as f64;
            let a = f64::from(w.samples[j.min(w.samples.len() - 1)]);
            let b = f64::from(w.samples[(j + 1).min(w.samples.len() - 1)]);
            (a + (b - a) * f).round() as i16
        })
        .collect()
}

/// OpenAI's `pcm`: raw 16-bit little-endian mono at 24 kHz.
pub fn pcm(w: &Wav) -> Vec<u8> {
    resample(w, PCM_RATE)
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect()
}

// ------------------------------------------------------ whisper's answer

/// whisper-server's text tidied as OpenAI's: its segments come with a
/// leading space and a line break between them.
pub fn tidy_text(t: &str) -> String {
    t.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A `json` answer (`{"text": …}`) tidied; other JSON (verbose_json, an
/// error) as it was.
pub fn tidy_json(body: &[u8]) -> Option<Vec<u8>> {
    let mut v: serde_json::Value = serde_json::from_slice(body).ok()?;
    let o = v.as_object_mut()?;
    if o.contains_key("segments") || o.len() != 1 {
        return None;
    }
    let t = o.get("text")?.as_str()?.to_string();
    o.insert("text".into(), tidy_text(&t).into());
    serde_json::to_vec(&v).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(pci: &str, free: u64, display: bool) -> Card {
        Card {
            name: "card".into(),
            pci: pci.into(),
            total_mib: 20464,
            free_mib: free,
            display,
        }
    }

    #[test]
    fn voices_come_from_the_metadata_entry() {
        let names = "af_alloy,af_aoede,af_bella,af_heart,em_santa";
        let mut blob = b"junk speaker_names".to_vec();
        blob.push(0x12);
        blob.push(names.len() as u8);
        blob.extend_from_slice(names.as_bytes());
        blob.extend_from_slice(b"rQ more");
        let v = voices_in(&blob).unwrap();
        assert_eq!(v.len(), 5);
        assert_eq!(v[4], "em_santa");
        assert_eq!(speaker_id(&v, None, None), 3);
        assert_eq!(speaker_id(&v, Some("AF_BELLA"), None), 2);
        assert_eq!(speaker_id(&v, Some("alloy-ish"), Some("af_aoede")), 1);
        assert_eq!(speaker_id(&v, Some("nova"), None), 3);
        assert!(voices_in(b"no names here").is_none());
    }

    #[test]
    fn the_card_with_room_that_isnt_the_screens_first() {
        let cards = [
            card("0000:03:00.0", 9000, true),
            card("0000:11:00.0", 18000, false),
        ];
        assert_eq!(
            choose_device(&cards, 2000, 3584, 60000),
            Ok(Device::Card("0000:11:00.0".into()))
        );
        // The other card is full: the screens' card, keeping the reserve.
        let cards = [
            card("0000:03:00.0", 9000, true),
            card("0000:11:00.0", 1500, false),
        ];
        assert_eq!(
            choose_device(&cards, 2000, 3584, 60000),
            Ok(Device::Card("0000:03:00.0".into()))
        );
        // Both full: the processor.
        let cards = [
            card("0000:03:00.0", 4000, true),
            card("0000:11:00.0", 1500, false),
        ];
        assert_eq!(
            choose_device(&cards, 2000, 3584, 60000),
            Ok(Device::Processor)
        );
        assert_eq!(choose_device(&[], 2000, 3584, 60000), Ok(Device::Processor));
        assert!(choose_device(&[], 2000, 3584, 3000).is_err());
    }

    #[test]
    fn whisper_runs_on_its_card_through_dri_prime() {
        let (a, env) = whisper_args(
            Path::new("/m/ggml-base.bin"),
            13311,
            10,
            &Device::Card("0000:11:00.0".into()),
            Path::new("/run/x"),
        );
        assert_eq!(
            a.join(" "),
            "-m /m/ggml-base.bin --host 127.0.0.1 --port 13311 --inference-path /v1/audio/transcriptions --convert --tmp-dir /run/x -l auto -t 10 -dev 0"
        );
        assert_eq!(env, vec![("DRI_PRIME".into(), "pci-0000_11_00_0".into())]);
        let (a, env) = whisper_args(
            Path::new("/m.bin"),
            1,
            2,
            &Device::Processor,
            Path::new("/t"),
        );
        assert!(a.ends_with(&["-ng".to_string()]));
        assert!(env.is_empty());
    }

    fn voice_dir(name: &str, files: &[&str]) -> Model {
        let d =
            std::env::temp_dir().join(format!("gimbal-ai-speech-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for f in files {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let mut m = Model::stub(name);
        m.main = d;
        m
    }

    #[test]
    fn kokoro_and_piper_arguments() {
        let mut k = voice_dir(
            "kokoro",
            &[
                "model.onnx",
                "voices.bin",
                "tokens.txt",
                "lexicon-us-en.txt",
                "lexicon-gb-en.txt",
                "lexicon-zh.txt",
            ],
        );
        k.format = Format::Kokoro;
        let d = k.main.display().to_string();
        let a = tts_args(
            &k,
            Some("af_heart"),
            3,
            2.0,
            8,
            Path::new("/o.wav"),
            "--help me",
        )
        .unwrap();
        assert_eq!(
            a,
            vec![
                format!("--kokoro-model={d}/model.onnx"),
                format!("--kokoro-voices={d}/voices.bin"),
                format!("--kokoro-tokens={d}/tokens.txt"),
                format!("--kokoro-data-dir={d}/espeak-ng-data"),
                format!("--kokoro-lexicon={d}/lexicon-us-en.txt,{d}/lexicon-zh.txt"),
                "--kokoro-length-scale=0.500".into(),
                "--num-threads=8".into(),
                "--sid=3".into(),
                "--output-filename=/o.wav".into(),
                "--".into(),
                "--help me".into(),
            ]
        );
        let a = tts_args(&k, Some("bf_emma"), 21, 1.0, 4, Path::new("/o.wav"), "x").unwrap();
        assert!(a.contains(&format!(
            "--kokoro-lexicon={d}/lexicon-gb-en.txt,{d}/lexicon-zh.txt"
        )));
        let a = tts_args(&k, Some("ef_dora"), 28, 1.0, 4, Path::new("/o.wav"), "x").unwrap();
        assert!(a.contains(&"--kokoro-lang=es".to_string()));
        let mut p = voice_dir(
            "piper",
            &[
                "en_US-lessac-medium.onnx",
                "en_US-lessac-medium.onnx.json",
                "tokens.txt",
            ],
        );
        p.format = Format::Piper;
        let d = p.main.display().to_string();
        let a = tts_args(&p, None, 0, 0.5, 2, Path::new("/o.wav"), "Hi").unwrap();
        assert_eq!(a[0], format!("--vits-model={d}/en_US-lessac-medium.onnx"));
        assert!(a.contains(&"--vits-length-scale=2.000".to_string()));
        assert_eq!(a[a.len() - 2..], ["--".to_string(), "Hi".to_string()]);
    }

    #[test]
    fn openai_speech_fields() {
        let r = speak_request(br#"{"model":"tts-1","input":"Hello","voice":"alloy"}"#).unwrap();
        assert_eq!(r.format, "mp3");
        assert_eq!(r.speed, 1.0);
        assert_eq!(r.voice.as_deref(), Some("alloy"));
        let r = speak_request(br#"{"input":"Hi","response_format":"PCM","speed":1.5}"#).unwrap();
        assert_eq!((r.format.as_str(), r.speed), ("pcm", 1.5));
        assert!(speak_request(br#"{"input":""}"#).is_err());
        assert!(speak_request(br#"{"input":"x","speed":5}"#).is_err());
        assert!(speak_request(br#"{"input":"x","response_format":"ogg"}"#).is_err());
        let long = format!(r#"{{"input":"{}"}}"#, "a".repeat(MAX_CHARS + 1));
        assert!(speak_request(long.as_bytes()).is_err());
        assert!(speak_request(b"not json").is_err());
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

    #[test]
    fn wav_to_openai_pcm() {
        let w = read_wav(&wav(24_000, &[1, -2, 300])).unwrap();
        assert_eq!(w.rate, 24_000);
        assert_eq!(pcm(&w), vec![1, 0, 0xfe, 0xff, 0x2c, 0x01]);
        // Piper's 22.05 kHz comes out at 24 kHz.
        let w = read_wav(&wav(22_050, &vec![1000; 22_050])).unwrap();
        let out = resample(&w, 24_000);
        assert_eq!(out.len(), 24_000);
        assert!(out.iter().all(|s| *s == 1000));
        assert!(read_wav(b"RIFFxxxxWAVEnope").is_none());
    }

    #[test]
    fn whisper_text_tidied() {
        let raw = br#"{"text":" The lighthouse keeper climbed.\n He wound the clock.\n"}"#;
        let t: serde_json::Value = serde_json::from_slice(&tidy_json(raw).unwrap()).unwrap();
        assert_eq!(
            t["text"],
            "The lighthouse keeper climbed. He wound the clock."
        );
        assert!(tidy_json(br#"{"text":"x","segments":[]}"#).is_none());
        assert!(tidy_json(br#"{"error":"FFmpeg conversion failed."}"#).is_none());
    }
}
