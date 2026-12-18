// SPDX-License-Identifier: GPL-3.0-or-later
//! Project Maya's own setup as a download job (AI7b):
//! `models.download.maya {folder, model, title?, then?}`.
//!
//! The job runs `gimbal-maya setup --models DIR --model NAME --yes`
//! (gimbal-nix HANDOFF-25: Maya's suggested answers, the download without
//! asking, no terminal, its lines one by one on stdout) in a transient
//! user unit of its own, `gimbal-ai-setup-maya-<job>`, not bound to the
//! director: a restart of gimbal-ai (after every update) doesn't stop a
//! 30 GB download or the engine's compile. Its stdout goes to
//! `~/.local/state/gimbal-ai/downloads/maya-<job>.log`, its exit code to
//! `maya-<job>.rc`; the director follows the log and lists Maya's newest
//! line. When a line has Maya's download form ("12.3 / 30.1 GB (41%) …"),
//! the job's bytes and total come from it; otherwise they're 0 (the row's
//! bar pulses).
//!
//! Exit codes (gimbal-maya's): 0 a model was set up, 3 Maya finished
//! without one, 1 stopped (Maya's reason is the last line), 5 another
//! setup is running. Pause stops the unit and Resume runs the same setup
//! again (Maya keeps finished files and carries on). Cancel stops it and
//! deletes nothing: which files are whose is Maya's to say (Remove's Files
//! no model uses, AI8e).
//!
//! Before it starts: `gimbal-maya status --json` must list `setup-yes` in
//! `features` (else 409 "old": Gimbal Manager opens Maya's terminal setup
//! as before) and Maya mustn't be running (409 "maya-running": its setup
//! rebuilds the engine a running Maya uses; Gimbal never stops Maya by
//! itself). `gimbal-maya check --models DIR` checks the folder.

use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};

use super::download::{CANCEL, Job, PAUSE, RUN, Then, emit_job, save};
use super::{Director, Fail};
use crate::engines;

/// The feature `gimbal-maya status --json` lists when its setup takes
/// `--model … --yes` (gimbal-nix HANDOFF-25).
pub const FEATURE: &str = "setup-yes";

/// How the unit is checked: every this many looks at the log.
const ALIVE_EVERY: u32 = 5;

pub const NO_MODEL: &str =
    "Maya finished without setting up a model. Try again, or open Maya's setup.";
pub const ALREADY: &str =
    "Maya's setup is already running (perhaps in a terminal). Try again when it's done.";
pub const GONE: &str = "Maya's setup stopped unexpectedly. Try again.";
pub const RUNNING: &str = "Project Maya is running. Stop it first, then install. (Its setup rebuilds the engine Maya runs on.)";
pub const OLD: &str = "This Gimbal OS can't set up Maya's model without its own setup window yet.";

fn fail(m: impl Into<String>) -> Fail {
    Fail::new(400, "bad", m)
}

/// The job's transient unit.
pub fn unit_name(id: u64) -> String {
    format!("gimbal-ai-setup-maya-{id}")
}

/// The job's files: stdout (the lines), stderr, and the exit code.
pub fn paths(dir: &Director, id: u64) -> (PathBuf, PathBuf, PathBuf) {
    let d = dir.world.dirs.state_home.join("gimbal-ai/downloads");
    (
        d.join(format!("maya-{id}.log")),
        d.join(format!("maya-{id}.err")),
        d.join(format!("maya-{id}.rc")),
    )
}

/// A name Maya takes for `--model`: letters, digits and `._/-`.
pub fn model_ok(m: &str) -> bool {
    !m.is_empty()
        && !m.starts_with('-')
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-'))
}

/// `systemd-run`'s arguments for the setup. The shell writes the exit code
/// once `gimbal-maya` ends (a stopped unit leaves none); every path goes
/// in as an argument of its own, never inside the script.
pub fn unit_args(
    unit: &str,
    program: &str,
    folder: &str,
    model: &str,
    log: &str,
    err: &str,
    rc: &str,
) -> Vec<String> {
    [
        "--user",
        "--collect",
        "--quiet",
        "--unit",
        unit,
        "--slice",
        "background.slice",
        "/bin/sh",
        "-c",
        "exec >\"$1\" 2>\"$2\"; \"$3\" setup --models \"$4\" --model \"$5\" --yes; rc=$?; printf '%s\\n' \"$rc\" >\"$6\"",
        "sh",
        log,
        err,
        program,
        folder,
        model,
        rc,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Maya's download line, "12.3 / 30.1 GB (41%) · 85 MB/s …" or
/// "file: 1.23 / 30.00 GB (4%)": (bytes so far, bytes in all).
pub fn progress_of(line: &str) -> Option<(u64, u64)> {
    let gb = line.find(" GB")?;
    let before = &line[..gb];
    let (left, right) = before.rsplit_once('/')?;
    let total: f64 = right.trim().parse().ok()?;
    let have: f64 = left.split_whitespace().last()?.parse().ok()?;
    if total.is_nan() || total <= 0.0 || have < 0.0 || have > total * 1.01 {
        return None;
    }
    Some(((have * 1e9) as u64, (total * 1e9) as u64))
}

/// The words for a setup that stopped with `code`, from its last line.
pub fn stopped_words(code: i32, last: Option<&str>) -> String {
    match code {
        3 => NO_MODEL.into(),
        5 => ALREADY.into(),
        _ => {
            let line = last.map(str::trim).unwrap_or("");
            if let Some(rest) = line.strip_prefix("gimbal-maya: ") {
                let mut c = rest.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => format!("Maya's setup stopped (exit {code})."),
                }
            } else if line.is_empty() {
                format!("Maya's setup stopped (exit {code}).")
            } else {
                line.to_string()
            }
        }
    }
}

/// What `gimbal-maya status --json` says about this gimbal-maya: whether
/// its setup takes `--yes`, and whether Maya runs.
fn status(dir: &Director, program: &std::path::Path) -> (bool, bool) {
    let sys = dir.world.sys();
    let v: Value = sys
        .run
        .run(program, &["status", "--json"], Duration::from_secs(30))
        .filter(|o| o.ok)
        .and_then(|o| serde_json::from_str(&o.stdout).ok())
        .unwrap_or_default();
    let yes = v["features"]
        .as_array()
        .is_some_and(|f| f.iter().any(|x| x.as_str() == Some(FEATURE)));
    (yes, v["running"].as_bool().unwrap_or(false))
}

/// `models.download.maya {folder, model, title?, then?}` → `{job}`.
pub fn start(dir: &Arc<Director>, p: &Value) -> Result<Value, Fail> {
    let model = p
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| model_ok(m))
        .ok_or_else(|| fail("models.download.maya needs Maya's name for the model."))?
        .to_string();
    let folder = p
        .get("folder")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|f| f.is_absolute())
        .ok_or_else(|| fail("models.download.maya needs the models folder (a full path)."))?;
    let then: Then = p
        .get("then")
        .cloned()
        .and_then(|t| serde_json::from_value(t).ok())
        .unwrap_or_default();
    let title = p
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("Project Maya · {model}"));
    if dir.downloads.unfinished().iter().any(|j| j.kind == "maya") {
        return Err(Fail::new(409, "busy", "Maya's setup is running already."));
    }
    let sys = dir.world.sys();
    let program = sys
        .run
        .find(engines::maya::PROGRAM)
        .ok_or_else(|| fail("Project Maya isn't installed."))?;
    let (yes, running) = status(dir, &program);
    if !yes {
        return Err(Fail::new(409, "old", OLD));
    }
    if running {
        return Err(Fail::new(409, "maya-running", RUNNING));
    }
    let folder_s = folder.display().to_string();
    let checked = sys
        .run
        .run(
            &program,
            &["check", "--models", &folder_s],
            engines::QUICK * 6,
        )
        .ok_or_else(|| fail("Project Maya's tools couldn't run."))?;
    if !checked.ok {
        let why = checked
            .stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("That folder can't hold Maya's models.")
            .trim()
            .trim_start_matches("gimbal-maya: ")
            .to_string();
        return Err(fail(why));
    }
    let id = dir.downloads.next.fetch_add(1, Ordering::SeqCst) + 1;
    let unit = unit_name(id);
    let job = Job {
        job: id,
        kind: "maya".into(),
        maya_model: Some(model.clone()),
        unit: Some(unit.clone()),
        exit: None,
        repo: format!("maya:{model}"),
        revision: String::new(),
        title,
        files: Vec::new(),
        folder: folder.clone(),
        target: folder.clone(),
        total: 0,
        bytes: 0,
        speed: 0,
        eta: None,
        file: None,
        state: "running".into(),
        message: None,
        then,
        models: Vec::new(),
        xet_off: false,
        whole: false,
    };
    launch(dir, &job, &program)?;
    dir.downloads.jobs.lock().unwrap().push((job.clone(), None));
    save(dir);
    dir.log(
        "download-started",
        &[
            ("job", id.to_string()),
            ("kind", "maya".into()),
            ("model", model),
            ("folder", folder_s),
        ],
    );
    emit_job(dir, "models.download.progress", &job);
    follow(dir, id);
    Ok(json!({"job": id, "unit": unit}))
}

/// Starts the job's unit (a fresh log; a resumed job's earlier one is kept
/// as `.log.1`).
fn launch(dir: &Director, j: &Job, program: &std::path::Path) -> Result<(), Fail> {
    let (log, err, rc) = paths(dir, j.job);
    if let Some(d) = log.parent() {
        std::fs::create_dir_all(d)
            .map_err(|e| fail(format!("{} can't be made ({e}).", d.display())))?;
    }
    if log.exists() {
        let mut old = log.clone().into_os_string();
        old.push(".1");
        let _ = std::fs::rename(&log, PathBuf::from(old));
    }
    let _ = std::fs::remove_file(&rc);
    let _ = std::fs::remove_file(&err);
    let sys = dir.world.sys();
    let run = sys
        .run
        .find("systemd-run")
        .ok_or_else(|| fail("systemd-run isn't installed."))?;
    let args = unit_args(
        j.unit.as_deref().unwrap_or(&unit_name(j.job)),
        &program.display().to_string(),
        &j.folder.display().to_string(),
        j.maya_model.as_deref().unwrap_or_default(),
        &log.display().to_string(),
        &err.display().to_string(),
        &rc.display().to_string(),
    );
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let o = sys
        .run
        .run(&run, &refs, engines::QUICK * 6)
        .ok_or_else(|| fail("Maya's setup couldn't be started."))?;
    if !o.ok {
        return Err(fail(format!(
            "Maya's setup couldn't be started: {}",
            o.reason()
        )));
    }
    dir.downloads.flag(j.job).store(RUN, Ordering::SeqCst);
    Ok(())
}

/// Follows the job's unit on a thread of its own.
pub fn follow(dir: &Arc<Director>, id: u64) {
    let d = dir.clone();
    std::thread::spawn(move || watch(&d, id));
}

fn read_rc(path: &std::path::Path) -> Option<i32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn alive(dir: &Director, unit: &str) -> bool {
    let sys = dir.world.sys();
    engines::systemctl(&sys, &["is-active", unit])
        .map(|o| matches!(o.stdout.trim(), "active" | "activating" | "reloading"))
        .unwrap_or(false)
}

/// The log's new whole lines since `offset` (a line still being written
/// waits for its end).
struct Tail {
    offset: u64,
    rest: Vec<u8>,
}

impl Tail {
    fn read(&mut self, path: &std::path::Path) -> Vec<String> {
        let Ok(mut f) = std::fs::File::open(path) else {
            return Vec::new();
        };
        if f.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            return Vec::new();
        }
        self.offset += buf.len() as u64;
        self.rest.extend_from_slice(&buf);
        let mut lines = Vec::new();
        while let Some(i) = self.rest.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.rest.drain(..=i).collect();
            let text = String::from_utf8_lossy(&line).trim_end().to_string();
            if !text.trim().is_empty() {
                lines.push(text);
            }
        }
        lines
    }
}

fn watch(dir: &Arc<Director>, id: u64) {
    let Some(j) = dir.downloads.get(id) else {
        return;
    };
    let unit = j.unit.clone().unwrap_or_else(|| unit_name(id));
    let (log, _, rc) = paths(dir, id);
    let flag = dir.downloads.flag(id);
    let mut tail = Tail {
        offset: 0,
        rest: Vec::new(),
    };
    let mut looks = 0u32;
    loop {
        match flag.load(Ordering::SeqCst) {
            PAUSE => return stop(dir, id, &unit, "paused"),
            CANCEL => return stop(dir, id, &unit, "cancelled"),
            _ => {}
        }
        take_lines(dir, id, tail.read(&log));
        if let Some(code) = read_rc(&rc) {
            take_lines(dir, id, tail.read(&log));
            return end(dir, id, code);
        }
        if looks.is_multiple_of(ALIVE_EVERY) && !alive(dir, &unit) {
            // It may have ended between the two looks.
            take_lines(dir, id, tail.read(&log));
            if let Some(code) = read_rc(&rc) {
                return end(dir, id, code);
            }
            return failed(dir, id, GONE.into(), None);
        }
        looks = looks.wrapping_add(1);
        std::thread::sleep(dir.cfg.download_poll);
    }
}

/// Maya's newest line becomes the job's message (and its download's bytes
/// when it has them).
fn take_lines(dir: &Director, id: u64, lines: Vec<String>) {
    let Some(last) = lines.last() else {
        return;
    };
    let got = progress_of(last);
    if let Some(j) = dir.downloads.update(id, |j| {
        j.message = Some(last.trim().to_string());
        match got {
            Some((have, total)) => {
                j.bytes = have;
                j.total = total;
            }
            None => {
                j.bytes = 0;
                j.total = 0;
            }
        }
    }) {
        emit_job(dir, "models.download.progress", &j);
    }
}

fn stop(dir: &Director, id: u64, unit: &str, state: &str) {
    let sys = dir.world.sys();
    let _ = engines::systemctl(&sys, &["stop", unit]);
    let Some(j) = dir.downloads.update(id, |j| {
        j.state = state.into();
        j.speed = 0;
        j.eta = None;
    }) else {
        return;
    };
    save(dir);
    if state == "cancelled" {
        dir.log(
            "download-cancelled",
            &[("job", id.to_string()), ("repo", j.repo.clone())],
        );
        emit_job(dir, "models.download.cancelled", &j);
    } else {
        emit_job(dir, "models.download.paused", &j);
    }
}

fn failed(dir: &Director, id: u64, words: String, code: Option<i32>) {
    let j = dir.downloads.update(id, |j| {
        j.state = "failed".into();
        j.message = Some(words.clone());
        j.exit = code;
        j.speed = 0;
        j.eta = None;
    });
    save(dir);
    dir.log(
        "download-failed",
        &[("job", id.to_string()), ("reason", words)],
    );
    if let Some(j) = j {
        emit_job(dir, "models.download.failed", &j);
    }
}

fn end(dir: &Arc<Director>, id: u64, code: i32) {
    if code != 0 {
        let last = dir.downloads.get(id).and_then(|j| j.message);
        return failed(dir, id, stopped_words(code, last.as_deref()), Some(code));
    }
    let Some(j) = dir.downloads.get(id) else {
        return;
    };
    // Done: the scan finds Maya's new model; the tier's starting context
    // and a quick calibration settle it, as for a Hugging Face pick.
    dir.scan_blocking();
    let want = j.maya_model.clone().unwrap_or_default().to_lowercase();
    let names: Vec<String> = dir
        .models()
        .into_iter()
        .filter(|m| m.engine.as_deref() == Some("maya") && m.name.to_lowercase().contains(&want))
        .map(|m| m.name)
        .take(1)
        .collect();
    for n in &names {
        if let Some(c) = j.then.context {
            let _ = dir.set_settings(&json!({"models": {n: {"context": c}}}));
        }
        let _ = dir.calibrate(super::calibrate::Job {
            name: n.clone(),
            mode: crate::calibration::Mode::Quick,
            apply: true,
            at_all: false,
        });
    }
    let j = dir
        .downloads
        .update(id, |j| {
            j.state = "done".into();
            j.exit = Some(0);
            j.speed = 0;
            j.eta = None;
            j.models = names.clone();
        })
        .unwrap_or(j);
    save(dir);
    dir.log(
        "download-done",
        &[
            ("job", id.to_string()),
            ("repo", j.repo.clone()),
            ("models", names.join(",")),
        ],
    );
    emit_job(dir, "models.download.done", &j);
}

/// `models.download.pause` for Maya's setup: its unit stops; Resume runs
/// the setup again.
pub fn pause(dir: &Arc<Director>, j: &Job) -> Result<Value, Fail> {
    if j.state != "running" {
        return Ok(json!({"state": j.state}));
    }
    dir.downloads.flag(j.job).store(PAUSE, Ordering::SeqCst);
    Ok(json!({"state": "pausing"}))
}

/// `models.download.resume`: the same setup again, in a new unit.
pub fn resume(dir: &Arc<Director>, j: &Job) -> Result<Value, Fail> {
    if dir
        .downloads
        .unfinished()
        .iter()
        .any(|o| o.kind == "maya" && o.job != j.job && o.state == "running")
    {
        return Err(Fail::new(409, "busy", "Maya's setup is running already."));
    }
    let sys = dir.world.sys();
    let program = sys
        .run
        .find(engines::maya::PROGRAM)
        .ok_or_else(|| fail("Project Maya isn't installed."))?;
    let (_, running) = status(dir, &program);
    if running {
        return Err(Fail::new(409, "maya-running", RUNNING));
    }
    launch(dir, j, &program)?;
    let j = dir
        .downloads
        .update(j.job, |j| {
            j.state = "running".into();
            j.message = None;
            j.exit = None;
            j.bytes = 0;
            j.total = 0;
        })
        .unwrap_or_else(|| j.clone());
    save(dir);
    emit_job(dir, "models.download.progress", &j);
    follow(dir, j.job);
    Ok(json!({"state": "running"}))
}

/// `models.download.cancel`: stops the setup; Maya's files stay.
pub fn cancel(dir: &Arc<Director>, j: &Job) -> Result<Value, Fail> {
    match j.state.as_str() {
        "running" => {
            dir.downloads.flag(j.job).store(CANCEL, Ordering::SeqCst);
            Ok(json!({"state": "cancelling"}))
        }
        "paused" | "failed" => {
            let j = dir
                .downloads
                .update(j.job, |j| j.state = "cancelled".into())
                .unwrap_or_else(|| j.clone());
            save(dir);
            dir.log(
                "download-cancelled",
                &[("job", j.job.to_string()), ("repo", j.repo.clone())],
            );
            emit_job(dir, "models.download.cancelled", &j);
            Ok(json!({"state": "cancelled"}))
        }
        s => Ok(json!({"state": s})),
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn mayas_download_lines_give_bytes() {
        assert_eq!(
            progress_of("  12.3 / 30.1 GB (41%) · 85 MB/s · 0 h 04 min left · 4 files at once"),
            Some((12_300_000_000, 30_100_000_000))
        );
        assert_eq!(
            progress_of("  Qwen4-35B-A3B-FITQ.gguf:   1.23 / 30.00 GB (4%)"),
            Some((1_230_000_000, 30_000_000_000))
        );
        assert_eq!(progress_of("=== Step 4: the engine ==="), None);
        assert_eq!(
            progress_of("  building maya-qwen4moe: 40 of 300 files (13%), 1:02"),
            None
        );
        assert_eq!(progress_of("the model needs 30 GB"), None);
        assert_eq!(progress_of("  copying a / b GB"), None);
    }

    #[test]
    fn stopped_words_say_why() {
        assert_eq!(stopped_words(3, Some("whatever")), NO_MODEL);
        assert_eq!(stopped_words(5, None), ALREADY);
        assert_eq!(
            stopped_words(1, Some("Maya's setup stopped: not enough free space here.")),
            "Maya's setup stopped: not enough free space here."
        );
        assert_eq!(
            stopped_words(
                1,
                Some("gimbal-maya: maya's latest release couldn't be found.")
            ),
            "Maya's latest release couldn't be found."
        );
        assert_eq!(stopped_words(2, None), "Maya's setup stopped (exit 2).");
    }

    #[test]
    fn model_names() {
        assert!(model_ok("qwen4"));
        assert!(model_ok("unsloth/Qwen4-35B-A3B-GGUF"));
        assert!(!model_ok(""));
        assert!(!model_ok("--yes"));
        assert!(!model_ok("qwen4;true"));
        assert!(!model_ok("a b"));
    }
}
