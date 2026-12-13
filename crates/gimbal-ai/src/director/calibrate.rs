// SPDX-License-Identifier: GPL-3.0-or-later
//! Calibration in the director (AI4b, decision 1): the lowest-priority
//! entry in the swap queue, never a program of its own, so "a real request
//! comes first" (AI-D4) is the queue's own rule.
//!
//! - A step starts only while the queue is empty, nothing is answering,
//!   no request came for a quiet minute (`Config::quiet`), and the
//!   computer isn't on its battery (decision 6). Whatever is loaded is
//!   unloaded first, as a swap (never mid-answer).
//! - **Paused means stopped** (decision 3): a request that comes in sets
//!   the run's stop flag; the load in progress is stopped (its unit) or the
//!   fill's connection closed, the test model unloads, and the request is
//!   served. The step is redone after the next quiet minute.
//! - The screens' reserve (AI-D13) and RAM are read every
//!   `Config::calib_poll` (1 s) while a load or a fill runs: under the
//!   reserve, or under 2 GiB of RAM, that size doesn't fit and the step
//!   stops at once.
//! - When it ends, is stopped or gives way, nothing is left loaded; Maya's
//!   own size is put back if Thorough changed it.
//! - Results go to `calibration.json` after every step; nothing here
//!   changes `settings.json` unless the job says `apply` (AI7's, decision
//!   7; nothing passes it yet).

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{Director, Fail, Slot, engine_for};
use crate::calibration::{self as cal, Calibration, Mode, Outcome, Row, Sent, Store, Try};
use crate::engines::{Adapter, Calib, EngineState, FillShape, Loaded, Place};
use crate::memory;
use crate::model::{EngineId, Model};
use crate::protocol::{CalibInfo, CalibProgress};

pub const WHY_REQUEST: &str = "a request came in";
pub const WHY_QUIET: &str = "waiting for a quiet minute";
pub const WHY_MAINS: &str = "waiting for mains power";

/// One model to calibrate.
#[derive(Debug, Clone)]
pub struct Job {
    pub name: String,
    pub mode: Mode,
    /// Set the context size from the result when it's done (AI7's; nothing
    /// in AI4b passes it).
    pub apply: bool,
    /// Thorough fills the "at all" size instead of the "on the cards" one.
    pub at_all: bool,
}

/// The calibration being worked on (paused or running).
pub struct Run {
    pub job: Job,
    pub result: Calibration,
    pub phase: Mode,
    /// llama.cpp's probe (no `-c`) was done.
    probed: bool,
    guess: Option<u64>,
    pub paused: bool,
    pub why: Option<&'static str>,
    pub step: usize,
    pub of: usize,
    pub size: u64,
    /// Thorough: the lengths still to fill, and whether its one halfway
    /// retry after a crash was used.
    lengths: Vec<u64>,
    retried: bool,
    /// Characters a token, measured once.
    chars_per_token: Option<f64>,
    seed: u64,
    /// The size Maya had before Thorough changed it.
    maya_own: Option<u64>,
}

#[derive(Default)]
pub struct CalState {
    pub queue: VecDeque<Job>,
    pub run: Option<Run>,
    /// A worker runs a step now.
    pub active: bool,
    pub stop: Arc<AtomicBool>,
    /// `calibrate.cancel` asked for it: the worker ends the run.
    pub cancelled: bool,
}

/// How a worker's go ended.
enum End {
    /// The run is done.
    Done,
    /// It gave way (a request, mains power, AI off): the step is redone.
    Paused,
    /// It can't go on.
    Failed(String),
}

/// A loaded test model, kept between Thorough's steps in one go.
struct Held {
    loaded: Loaded,
    context: u64,
}

impl Run {
    fn new(job: Job, result: Calibration) -> Run {
        Run {
            phase: job.mode,
            job,
            result,
            probed: false,
            guess: None,
            paused: true,
            why: Some(WHY_QUIET),
            step: 0,
            of: 0,
            size: 0,
            lengths: Vec::new(),
            retried: false,
            chars_per_token: None,
            seed: cal::now(),
            maya_own: None,
        }
    }

    pub fn progress(&self) -> CalibProgress {
        CalibProgress {
            name: self.job.name.clone(),
            mode: self.job.mode.id().into(),
            phase: self.phase.id().into(),
            step: self.step,
            of: self.of,
            size: self.size,
            paused: self.paused,
            why: self.why.map(str::to_string),
            on_cards: self.result.on_cards.as_ref().map(|f| f.context),
            at_all: self.result.at_all.as_ref().map(|f| f.context),
            left_s: self.left_s(),
        }
    }

    /// About how long is left, from what this run has measured so far:
    /// Quick's steps at their average time; Thorough's lengths at the last
    /// reading speed (it only falls as the text grows).
    fn left_s(&self) -> Option<f64> {
        match self.phase {
            Mode::Quick => {
                let t = &self.result.tries;
                if t.is_empty() {
                    return None;
                }
                let avg = t.iter().map(|x| x.seconds).sum::<f64>() / t.len() as f64 + 3.0;
                Some(self.of.saturating_sub(t.len()) as f64 * avg)
            }
            Mode::Thorough => {
                let rate = self.result.rows.iter().rev().find_map(|r| r.prefill_tps)?;
                let tokens: u64 = self.lengths.iter().sum();
                Some(tokens as f64 / rate.max(1.0) * 1.3 + 30.0 * self.lengths.len() as f64)
            }
        }
    }
}

fn card_line(f: &memory::Free) -> String {
    f.cards
        .iter()
        .map(|c| {
            format!(
                "{}:{}{}",
                c.pci,
                c.free_mib,
                if c.display { "(screens)" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

impl Director {
    /// After an unload, waits (up to 20 s) until the cards have their
    /// memory back: to within 512 MiB of `baseline`, or, with no baseline,
    /// until two readings half a second apart agree. A process that ended
    /// gives its VRAM back a moment later, and llama.cpp's `--fit` would
    /// otherwise see the cards nearly full and put everything in RAM (seen
    /// live, Dec 13).
    fn memory_back(&self, baseline: Option<&memory::Free>) {
        let start = Instant::now();
        let step = self.cfg.calib_poll.min(Duration::from_millis(250));
        let mut last: Option<memory::Free> = None;
        while start.elapsed() < Duration::from_secs(20) {
            let now = memory::free(&self.world.root, None);
            let back = match baseline {
                Some(b) => b.cards.iter().all(|c| {
                    now.cards
                        .iter()
                        .find(|n| n.pci == c.pci)
                        .is_none_or(|n| n.free_mib + 512 >= c.free_mib)
                }),
                None => last.as_ref().is_some_and(|l| {
                    l.cards.len() == now.cards.len()
                        && l.cards
                            .iter()
                            .zip(&now.cards)
                            .all(|(a, b)| a.free_mib.abs_diff(b.free_mib) <= 64)
                }),
            };
            if back {
                return;
            }
            last = Some(now);
            std::thread::sleep(step * 2);
        }
    }

    fn cal_store(&self) -> Store {
        Store::load(&self.world.dirs.calibration())
    }

    fn cal_save(&self, c: &Calibration) {
        let path = self.world.dirs.calibration();
        let mut s = Store::load(&path);
        s.put(c.clone());
        let _ = s.save(&path);
    }

    fn emit_progress(&self) {
        let p = self
            .inner
            .lock()
            .unwrap()
            .cal
            .run
            .as_ref()
            .map(Run::progress);
        if let Some(p) = p
            && let Ok(mut v) = serde_json::to_value(&p)
        {
            v["event"] = "calibrating".into();
            self.emit(v);
        }
    }

    /// How a model's engine is calibrated, its adapter and state.
    fn cal_parts(&self, name: &str) -> Result<(Model, Arc<dyn Adapter>, EngineState), Fail> {
        let i = self.inner.lock().unwrap();
        let m = Self::model_named(&i, name)
            .cloned()
            .ok_or_else(|| Fail::new(404, "unknown", format!("No model named {name}.")))?;
        let e = engine_for(&m).ok_or_else(|| {
            Fail::new(
                409,
                "no_engine",
                format!("No installed engine runs {name}."),
            )
        })?;
        let a = self
            .adapter(e)
            .ok_or_else(|| Fail::new(409, "no_engine", "No adapter for this engine."))?;
        let st = i
            .engines
            .iter()
            .find(|x| x.id == e)
            .cloned()
            .unwrap_or_else(|| EngineState::missing(e));
        Ok((m, a, st))
    }

    // ------------------------------------------------------------ the socket

    /// `calibrate {name, mode, apply, at_all}`: queued; a second request for
    /// the same model replaces the first. Returns its id.
    pub fn calibrate(self: &Arc<Self>, job: Job) -> Result<u64, Fail> {
        let (_, a, _) = self.cal_parts(&job.name)?;
        if let Calib::NotOffered(why) = a.calibration() {
            return Err(Fail::new(409, "not_offered", format!("{why}.")));
        }
        let (restart, id) = {
            let mut i = self.inner.lock().unwrap();
            let id = i.next_id;
            i.next_id += 1;
            i.cal.queue.retain(|j| j.name != job.name);
            let same = i.cal.run.as_ref().is_some_and(|r| r.job.name == job.name);
            if same {
                // The run in progress is replaced: stopped, then started
                // again with the new request.
                i.cal.cancelled = true;
                i.cal.stop.store(true, Ordering::SeqCst);
                i.cal.queue.push_front(job.clone());
            } else {
                i.cal.queue.push_back(job.clone());
            }
            (same, id)
        };
        self.log(
            "calibrate-queued",
            &[
                ("model", job.name.clone()),
                ("mode", job.mode.id().into()),
                ("replaces", restart.to_string()),
            ],
        );
        self.wake.notify_one();
        Ok(id)
    }

    /// `calibrate.cancel {name}`: stops it and keeps what was measured, as
    /// unfinished. Returns once nothing of it runs.
    pub async fn calibrate_cancel(self: &Arc<Self>, name: &str) -> Result<bool, Fail> {
        let was = {
            let mut i = self.inner.lock().unwrap();
            let queued = i.cal.queue.len();
            i.cal.queue.retain(|j| j.name != name);
            let running = i.cal.run.as_ref().is_some_and(|r| r.job.name == name);
            if running {
                i.cal.cancelled = true;
                i.cal.stop.store(true, Ordering::SeqCst);
            }
            running || queued != i.cal.queue.len()
        };
        self.wake.notify_one();
        // Wait for the worker to let go (it unloads its test model).
        for _ in 0..6000 {
            let done = {
                let i = self.inner.lock().unwrap();
                !i.cal.active && i.cal.run.as_ref().is_none_or(|r| r.job.name != name)
            };
            if done {
                break;
            }
            if !self.inner.lock().unwrap().cal.active {
                // Paused: end it here.
                self.end_run(None);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(was)
    }

    /// `calibration {name}`: the stored result, whether it's old, and the
    /// dialog's times.
    pub fn calibration_info(&self, name: &str) -> Result<CalibInfo, Fail> {
        let (m, a, st) = self.cal_parts(name)?;
        let engine = st.id;
        let reserve = self.inner.lock().unwrap().settings.reserve_mib;
        let result = self.cal_store().get(&m.key, engine).cloned();
        let now = cal::against_now(&m, st.version.as_deref(), &self.world.root, reserve);
        let old = result
            .as_ref()
            .filter(|r| r.finished)
            .and_then(|r| cal::old(r, &now, engine.name()));
        let load_s = self
            .inner
            .lock()
            .unwrap()
            .measured
            .get(name)
            .map_or(0.0, |x| x.load_s);
        let rows = result.as_ref().map(|r| r.rows.as_slice()).unwrap_or(&[]);
        // The slowest speeds seen (long prompts read slower), else plain
        // guesses for a first run.
        let prefill = rows
            .iter()
            .filter_map(|r| r.prefill_tps)
            .reduce(f64::min)
            .unwrap_or(1000.0);
        let generate = rows
            .iter()
            .filter_map(|r| r.generate_tps)
            .reduce(f64::min)
            .unwrap_or(30.0);
        let estimated = a.calibration() == Calib::Estimate;
        let size = result
            .as_ref()
            .and_then(|r| r.on_cards.as_ref().or(r.at_all.as_ref()))
            .map(|f| f.context)
            .unwrap_or_else(|| m.trained_context.unwrap_or(32_768));
        let load_s = if load_s > 0.0 {
            load_s
        } else if estimated {
            120.0
        } else {
            10.0
        };
        // The last run's own times when there was one (Dec 13: the
        // formula said 130 s and 64 minutes for what took 31 s and 32).
        let probe = matches!(a.calibration(), Calib::Loads { probe: true, .. });
        let last = result.as_ref().filter(|_| old.is_none());
        let quick_s = match last.map(|r| r.quick_s).filter(|q| *q > 0.0) {
            Some(q) => q * 1.2,
            None => cal::quick_seconds(load_s, m.trained_context, estimated, probe),
        };
        let mut thorough_s =
            match last.filter(|r| r.thorough_s > 0.0 && r.thorough_context == Some(size)) {
                Some(r) => r.thorough_s * 1.1,
                None => cal::thorough_seconds(load_s, size, prefill, generate),
            };
        if result.as_ref().is_none_or(|r| !r.finished || old.is_some()) {
            thorough_s += quick_s;
        }
        let i = self.inner.lock().unwrap();
        let running = i
            .cal
            .run
            .as_ref()
            .filter(|r| r.job.name == name)
            .map(Run::progress);
        Ok(CalibInfo {
            name: name.to_string(),
            result,
            old,
            not_offered: match a.calibration() {
                Calib::NotOffered(w) => Some(w.to_string()),
                _ => None,
            },
            estimated,
            quick_s,
            thorough_s,
            waiting: i.cal.queue.iter().any(|j| j.name == name),
            running,
            on_battery: memory::on_battery(&self.world.root) == Some(true),
        })
    }

    pub fn calibration_status(&self) -> (Option<CalibProgress>, Vec<String>) {
        let i = self.inner.lock().unwrap();
        (
            i.cal.run.as_ref().map(Run::progress),
            i.cal.queue.iter().map(|j| j.name.clone()).collect(),
        )
    }

    /// A real request came: calibration gives way at once.
    pub(super) fn calibration_yield(&self, i: &mut super::Inner) {
        i.last_request = Some(self.clock.now());
        if i.cal.active {
            i.cal.stop.store(true, Ordering::SeqCst);
        }
        if let Some(r) = i.cal.run.as_mut() {
            r.why = Some(WHY_REQUEST);
        }
    }

    // ------------------------------------------------------------ scheduling

    /// Each tick: start (or resume) a step when it's quiet; say why not.
    pub(super) fn calibration_tick(self: &Arc<Self>) {
        let battery = memory::on_battery(&self.world.root) == Some(true);
        let mut changed = false;
        let start = {
            let mut i = self.inner.lock().unwrap();
            if i.closing {
                return;
            }
            if i.cal.active {
                if battery && !i.cal.stop.load(Ordering::SeqCst) {
                    i.cal.stop.store(true, Ordering::SeqCst);
                    if let Some(r) = i.cal.run.as_mut() {
                        r.why = Some(WHY_MAINS);
                    }
                }
                return;
            }
            if i.cal.cancelled && i.cal.run.is_some() {
                // Stopped (or replaced) while paused: it ends here.
                drop(i);
                self.end_run(None);
                self.wake.notify_one();
                return;
            }
            if i.cal.run.is_none() {
                let Some(job) = i.cal.queue.pop_front() else {
                    return;
                };
                drop(i);
                let Ok((m, _, st)) = self.cal_parts(&job.name) else {
                    self.emit(serde_json::json!({
                        "event": "calibration_failed", "name": job.name,
                        "reason": "That model isn't here any more.",
                    }));
                    return;
                };
                let reserve = self.inner.lock().unwrap().settings.reserve_mib;
                let against =
                    cal::against_now(&m, st.version.as_deref(), &self.world.root, reserve);
                let mut result = Calibration::new(&m, &job.name, st.id, job.mode, against.clone());
                let mut phase = job.mode;
                if job.mode == Mode::Thorough {
                    // Thorough builds on a Quick result that isn't old, or
                    // runs Quick first.
                    match self.cal_store().get(&m.key, st.id) {
                        Some(q)
                            if q.finished
                                && (q.on_cards.is_some() || q.at_all.is_some())
                                && cal::old(q, &against, st.id.name()).is_none() =>
                        {
                            result.on_cards = q.on_cards.clone();
                            result.at_all = q.at_all.clone();
                            result.tries = q.tries.clone();
                            result.quick_s = q.quick_s;
                            result.notes = q.notes.clone();
                        }
                        _ => {
                            phase = Mode::Quick;
                            result.notes.push(
                                "Quick ran first: there was no Quick result to build on.".into(),
                            );
                        }
                    }
                }
                i = self.inner.lock().unwrap();
                let mut run = Run::new(job, result);
                run.phase = phase;
                i.cal.run = Some(run);
                i.cal.cancelled = false;
                changed = true;
            }
            let busy = i.busy || !i.queue.is_empty() || i.slots.iter().any(|s| s.in_flight > 0);
            let quiet = i
                .last_request
                .is_none_or(|t| self.clock.now().duration_since(t) >= self.cfg.quiet);
            let why = if battery {
                Some(WHY_MAINS)
            } else if busy {
                Some(WHY_REQUEST)
            } else if !quiet {
                // Within the minute after a request: still "while you use
                // it"; before any request, just the wait.
                let after_request = i.cal.run.as_ref().and_then(|r| r.why) == Some(WHY_REQUEST);
                Some(if after_request {
                    WHY_REQUEST
                } else {
                    WHY_QUIET
                })
            } else {
                None
            };
            let r = i.cal.run.as_mut().expect("set above");
            if let Some(w) = why {
                if !r.paused || r.why != Some(w) {
                    r.paused = true;
                    r.why = Some(w);
                    changed = true;
                }
                false
            } else {
                r.paused = false;
                r.why = None;
                i.cal.active = true;
                i.cal.stop = Arc::new(AtomicBool::new(false));
                // Nothing new gets a ticket to a loaded model: it unloads.
                for s in i.slots.iter_mut() {
                    s.doors_closed = true;
                }
                true
            }
        };
        if changed || start {
            self.emit_progress();
        }
        if start {
            let dir = self.clone();
            tokio::task::spawn_blocking(move || dir.work());
        }
    }

    // ------------------------------------------------------------ the worker

    /// One go: unload what's loaded, then steps until done, stopped or
    /// failed. Runs on a blocking thread.
    fn work(self: Arc<Self>) {
        let stop = self.inner.lock().unwrap().cal.stop.clone();
        let started = Instant::now();
        let name = self
            .inner
            .lock()
            .unwrap()
            .cal
            .run
            .as_ref()
            .map(|r| r.job.name.clone())
            .unwrap_or_default();
        self.log("calibrate-start", &[("model", name.clone())]);
        // What's loaded goes, as a swap: nothing is answering (the tick
        // checked) and its doors are closed.
        let slots: Vec<Slot> = {
            let i = self.inner.lock().unwrap();
            i.slots
                .iter()
                .filter(|s| s.engine != EngineId::Strata)
                .cloned()
                .collect()
        };
        let mut end = None;
        for s in &slots {
            if s.in_flight > 0 || stop.load(Ordering::SeqCst) {
                end = Some(End::Paused);
                break;
            }
            if let Err(f) = self.unload_slot_blocking(s) {
                end = Some(End::Failed(format!(
                    "{} couldn't be unloaded first: {}",
                    s.name, f.message
                )));
                break;
            }
        }
        if !slots.is_empty() {
            self.memory_back(None);
        }
        let mut held: Option<Held> = None;
        let end = match end {
            Some(e) => e,
            None => loop {
                if stop.load(Ordering::SeqCst) {
                    break End::Paused;
                }
                match self.cal_step(&stop, &mut held) {
                    Ok(true) => continue,
                    Ok(false) => break End::Done,
                    Err(e) => break e,
                }
            },
        };
        // Nothing stays loaded.
        if let Some(h) = held.take() {
            self.let_go(h);
        }
        self.maya_put_back();
        let secs = started.elapsed().as_secs_f64();
        {
            let mut i = self.inner.lock().unwrap();
            if let Some(r) = i.cal.run.as_mut() {
                match r.phase {
                    Mode::Quick => r.result.quick_s += secs,
                    Mode::Thorough => r.result.thorough_s += secs,
                }
            }
            for s in i.slots.iter_mut() {
                s.doors_closed = false;
            }
        }
        let cancelled = self.inner.lock().unwrap().cal.cancelled;
        match end {
            End::Done => {
                self.log(
                    "calibrate-done",
                    &[("model", name), ("seconds", format!("{secs:.1}"))],
                );
                self.finish();
            }
            End::Failed(why) => {
                self.log(
                    "calibrate-failed",
                    &[("model", name.clone()), ("why", why.clone())],
                );
                self.end_run(Some(why));
            }
            End::Paused if cancelled => {
                self.log("calibrate-stopped", &[("model", name)]);
                self.end_run(None);
            }
            End::Paused => {
                let why = {
                    let mut i = self.inner.lock().unwrap();
                    let r = i.cal.run.as_mut();
                    let why = r.as_ref().and_then(|r| r.why).unwrap_or(WHY_REQUEST);
                    if let Some(r) = r {
                        r.paused = true;
                        r.why = Some(why);
                    }
                    why
                };
                self.log("calibrate-pause", &[("model", name), ("why", why.into())]);
                if let Some(r) = &self.inner.lock().unwrap().cal.run {
                    self.cal_save(&r.result);
                }
            }
        }
        self.inner.lock().unwrap().cal.active = false;
        self.emit_progress();
        self.wake.notify_one();
    }

    /// The run is over (stopped, or failed): what was measured is kept,
    /// unfinished.
    fn end_run(&self, failed: Option<String>) {
        let run = self.inner.lock().unwrap().cal.run.take();
        let Some(mut run) = run else { return };
        run.result.finished = false;
        self.cal_save(&run.result);
        match failed {
            Some(reason) => self.emit(serde_json::json!({
                "event": "calibration_failed", "name": run.job.name, "reason": reason,
            })),
            None => self.emit(serde_json::json!({
                "event": "calibrated", "name": run.job.name, "result": run.result,
            })),
        }
        self.inner.lock().unwrap().cal.cancelled = false;
    }

    /// The run is done: saved finished, `calibrated` sent, and (only with
    /// `apply`) the size set.
    fn finish(&self) {
        let run = self.inner.lock().unwrap().cal.run.take();
        let Some(mut run) = run else { return };
        run.result.finished = true;
        run.result.date = cal::now();
        self.cal_save(&run.result);
        if run.job.apply {
            let size = run
                .result
                .on_cards
                .as_ref()
                .or(run.result.at_all.as_ref())
                .map(|f| f.context);
            if let Some(c) = size {
                let _ = self.set_settings(&serde_json::json!({
                    "models": { run.job.name.clone(): { "context": c } }
                }));
            }
        }
        self.emit(serde_json::json!({
            "event": "calibrated", "name": run.job.name, "result": run.result,
        }));
    }

    /// One step. Ok(true): another follows; Ok(false): the run is done.
    fn cal_step(
        self: &Arc<Self>,
        stop: &Arc<AtomicBool>,
        held: &mut Option<Held>,
    ) -> Result<bool, End> {
        let (name, phase) = {
            let i = self.inner.lock().unwrap();
            let r = i.cal.run.as_ref().ok_or(End::Done)?;
            (r.job.name.clone(), r.phase)
        };
        let (m, a, st) = self.cal_parts(&name).map_err(|f| End::Failed(f.message))?;
        match (phase, a.calibration()) {
            (_, Calib::NotOffered(why)) => Err(End::Failed(format!("{why}."))),
            (Mode::Quick, Calib::Estimate) => self.maya_quick(&name, &m, &a, &st, stop),
            (Mode::Quick, Calib::Loads { placement, probe }) => {
                self.quick_step(&name, &m, &a, &st, stop, placement, probe)
            }
            (Mode::Thorough, kind) => self.thorough_step(&name, &m, &a, &st, stop, held, kind),
        }
    }

    /// Where calibration's own engine goes (a load's place, a free port).
    fn cal_place(&self, name: &str, engine: EngineId) -> Place {
        let reserve = self.inner.lock().unwrap().settings.reserve_mib;
        self.place(name, engine, reserve, &[])
    }

    /// Runs `f` (a load or a fill) while the cards and RAM are read every
    /// `calib_poll`: under the reserve on the screens' card, or under the
    /// RAM floor, `abort` is called and the reason returned; a stop does
    /// the same.
    fn watched<T>(
        self: &Arc<Self>,
        stop: &Arc<AtomicBool>,
        abort: impl Fn() + Send + Sync + 'static,
        f: impl FnOnce() -> T,
    ) -> (T, Option<String>) {
        let done = Arc::new(AtomicBool::new(false));
        let over: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
        let watcher = {
            let (dir, done, over, stop) = (self.clone(), done.clone(), over.clone(), stop.clone());
            std::thread::spawn(move || {
                let reserve = dir.inner.lock().unwrap().settings.reserve_mib;
                let mut aborted = false;
                while !done.load(Ordering::SeqCst) {
                    let free = memory::free(&dir.world.root, None);
                    let screens = free.cards.iter().find(|c| c.display).map(|c| c.free_mib);
                    let why = if let Some(s) = screens.filter(|s| *s < reserve) {
                        Some(format!(
                            "It left {} free on the screens' card, under the {} kept for them.",
                            memory::mem_words(s),
                            memory::mem_words(reserve)
                        ))
                    } else if free.ram_mib > 0 && free.ram_mib < cal::RAM_FLOOR_MIB {
                        Some(format!(
                            "It left only {} of RAM free.",
                            memory::mem_words(free.ram_mib)
                        ))
                    } else {
                        None
                    };
                    if let Some(w) = why {
                        let mut o = over.lock().unwrap();
                        if o.is_none() {
                            *o = Some(w);
                        }
                    }
                    if !aborted && (over.lock().unwrap().is_some() || stop.load(Ordering::SeqCst)) {
                        aborted = true;
                        abort();
                    }
                    std::thread::sleep(dir.cfg.calib_poll);
                }
            })
        };
        let out = f();
        done.store(true, Ordering::SeqCst);
        let _ = watcher.join();
        let o = over.lock().unwrap().take();
        (out, o)
    }

    /// One of Quick's loads, measured.
    #[allow(clippy::too_many_arguments)]
    fn quick_step(
        self: &Arc<Self>,
        name: &str,
        m: &Model,
        a: &Arc<dyn Adapter>,
        st: &EngineState,
        stop: &Arc<AtomicBool>,
        placement: bool,
        probe: bool,
    ) -> Result<bool, End> {
        let (size, probing) = {
            let mut i = self.inner.lock().unwrap();
            let r = i.cal.run.as_mut().ok_or(End::Done)?;
            if probe && !r.probed && r.result.tries.is_empty() {
                (None, true)
            } else {
                match cal::next_size(m.trained_context, r.guess, &r.result.tries, placement) {
                    Some(s) => (Some(s), false),
                    None => {
                        drop(i);
                        return self.quick_done(name);
                    }
                }
            }
        };
        {
            let mut i = self.inner.lock().unwrap();
            let r = i.cal.run.as_mut().ok_or(End::Done)?;
            r.step = r.result.tries.len() + 1;
            r.of = (cal::candidates(m.trained_context).len() + 2)
                .min(cal::MAX_LOADS)
                .max(r.step);
            // The probe has no size of its own: the engine picks one.
            r.size = size.unwrap_or(0);
        }
        self.emit_progress();
        let place = self.cal_place(name, st.id);
        let reserve = self.inner.lock().unwrap().settings.reserve_mib;
        let before = memory::free(&self.world.root, Some(&self.world.sys()));
        let t = Instant::now();
        let (loaded, over) = {
            let (dir, a2, place2) = (self.clone(), a.clone(), place.clone());
            self.watched(
                stop,
                move || a2.abort_load(&dir.world.sys(), &place2),
                || a.test_load(&self.world.sys(), st, m, size, &place),
            )
        };
        let secs = t.elapsed().as_secs_f64();
        let after = memory::free(&self.world.root, Some(&self.world.sys()));
        if stop.load(Ordering::SeqCst) {
            if let Ok(tl) = loaded {
                let _ = a.unload_loaded(&self.world.sys(), st, m, &tl.loaded);
            }
            self.memory_back(Some(&before));
            return Err(End::Paused);
        }
        let screens = after.cards.iter().find(|c| c.display).map(|c| c.free_mib);
        let cards: Vec<cal::CardUse> = after
            .cards
            .iter()
            .map(|c| cal::CardUse {
                pci: c.pci.clone(),
                used_mib: before
                    .cards
                    .iter()
                    .find(|b| b.pci == c.pci)
                    .map_or(0, |b| b.free_mib.saturating_sub(c.free_mib)),
                free_mib: c.free_mib,
                display: c.display,
            })
            .collect();
        let ram_used = before.ram_mib.saturating_sub(after.ram_mib);
        let (outcome, context, engine, note, guess, test) = match loaded {
            Ok(tl) => {
                let mut outcome = tl.outcome;
                let mut note = None;
                if let Some(w) = over.clone() {
                    outcome = Outcome::TooBig;
                    note = Some(w);
                } else if screens.is_some_and(|s| s < reserve) && outcome.loaded() {
                    outcome = Outcome::TooBig;
                    note = Some(format!(
                        "It left {} free on the screens' card, under the {} kept for them.",
                        memory::mem_words(screens.unwrap_or(0)),
                        memory::mem_words(reserve)
                    ));
                }
                let ctx = if tl.context > 0 {
                    tl.context
                } else {
                    size.unwrap_or(0)
                };
                (outcome, ctx, tl.engine.clone(), note, tl.guess, Some(tl))
            }
            Err(f) if f.too_big => (
                Outcome::TooBig,
                size.unwrap_or(0),
                Vec::new(),
                Some(over.unwrap_or(f.why)),
                None,
                None,
            ),
            Err(f) => {
                return Err(End::Failed(format!(
                    "{} couldn't load it: {}",
                    st.id.name(),
                    f.why
                )));
            }
        };
        if let Some(tl) = test {
            a.unload_loaded(&self.world.sys(), st, m, &tl.loaded)
                .map_err(|e| End::Failed(format!("{} couldn't unload it: {e}", st.id.name())))?;
        }
        self.memory_back(Some(&before));
        let tr = Try {
            context,
            outcome,
            seconds: (secs * 10.0).round() / 10.0,
            cards,
            ram_used_mib: ram_used,
            engine,
            screens_free_mib: screens,
            note,
        };
        self.log(
            "calibrate",
            &[
                ("model", name.to_string()),
                ("phase", "quick".into()),
                (
                    "size",
                    if probing {
                        format!("probe:{context}")
                    } else {
                        context.to_string()
                    },
                ),
                ("outcome", format!("{outcome:?}")),
                ("seconds", format!("{secs:.1}")),
                ("free_mib", card_line(&after)),
                ("ram_free_mib", after.ram_mib.to_string()),
            ],
        );
        {
            let mut i = self.inner.lock().unwrap();
            let r = i.cal.run.as_mut().ok_or(End::Done)?;
            if probing {
                r.probed = true;
                // The size the probe loaded at is the first guess, already
                // tried (llama.cpp's own choice, rounded its way).
                let _ = guess;
                r.guess = outcome.loaded().then_some(context);
            }
            // A probe that didn't load counts for nothing: Quick walks the
            // presets instead.
            if !(probing && outcome == Outcome::TooBig) {
                r.result.tries.push(tr);
            }
            r.result.settle(reserve);
            self.cal_save(&r.result);
        }
        Ok(true)
    }

    /// Quick's end: on to Thorough when that was asked, else done.
    fn quick_done(&self, name: &str) -> Result<bool, End> {
        let mut i = self.inner.lock().unwrap();
        let r = i.cal.run.as_mut().ok_or(End::Done)?;
        if r.result.at_all.is_none() {
            return Err(End::Failed(format!(
                "{name} didn't load even at the smallest size."
            )));
        }
        if r.job.mode == Mode::Thorough && r.phase == Mode::Quick {
            r.phase = Mode::Thorough;
            return Ok(true);
        }
        Ok(false)
    }

    /// Maya's Quick: one load at its set size and its own numbers
    /// (`/api/context`), never a dozen reloads.
    fn maya_quick(
        self: &Arc<Self>,
        name: &str,
        m: &Model,
        a: &Arc<dyn Adapter>,
        st: &EngineState,
        stop: &Arc<AtomicBool>,
    ) -> Result<bool, End> {
        let context = {
            let i = self.inner.lock().unwrap();
            let usable = i.usable_mib;
            self.context_for(&i, m, name, usable)
        };
        {
            let mut i = self.inner.lock().unwrap();
            let r = i.cal.run.as_mut().ok_or(End::Done)?;
            r.step = 1;
            r.of = 1;
            r.size = context;
        }
        self.emit_progress();
        let place = self.cal_place(name, st.id);
        let reserve = self.inner.lock().unwrap().settings.reserve_mib;
        let (loaded, over) = {
            let (dir, a2, place2) = (self.clone(), a.clone(), place.clone());
            self.watched(
                stop,
                move || a2.abort_load(&dir.world.sys(), &place2),
                || a.load(&self.world.sys(), st, m, context, &place),
            )
        };
        let loaded = match loaded {
            Ok(l) => l,
            Err(_) if stop.load(Ordering::SeqCst) => return Err(End::Paused),
            Err(e) => return Err(End::Failed(format!("Project Maya couldn't load it: {e}"))),
        };
        let numbers = a.numbers(&self.world.sys(), &loaded);
        let after = memory::free(&self.world.root, Some(&self.world.sys()));
        let _ = a.unload_loaded(&self.world.sys(), st, m, &loaded);
        self.memory_back(None);
        if stop.load(Ordering::SeqCst) {
            return Err(End::Paused);
        }
        let c: cal::MayaContext = numbers
            .and_then(|v| serde_json::from_value(v).ok())
            .ok_or_else(|| End::Failed("Project Maya didn't say what its cache costs.".into()))?;
        let screens = after.cards.iter().find(|x| x.display).map(|x| x.free_mib);
        // VRAM above the reserve on the screens' card and 1 GiB elsewhere.
        let room: u64 = after
            .cards
            .iter()
            .map(|x| {
                x.free_mib
                    .saturating_sub(if x.display { reserve } else { 1024 })
            })
            .sum();
        let (size, mut notes) = cal::maya_estimate(&c, room, 0, after.ram_mib)
            .ok_or_else(|| End::Failed("Project Maya didn't say what its cache costs.".into()))?;
        notes.insert(0, "Estimated from Project Maya's own numbers.".into());
        if let Some(w) = over {
            notes.push(w);
        }
        let under = screens.is_some_and(|s| s < reserve);
        if under {
            notes.push(format!(
                "At {} Project Maya left {} free on the screens' card, under the {} kept for them.",
                crate::quant::context_words(c.context),
                memory::mem_words(screens.unwrap_or(0)),
                memory::mem_words(reserve)
            ));
        }
        self.log(
            "calibrate",
            &[
                ("model", name.to_string()),
                ("phase", "quick".into()),
                ("size", c.context.to_string()),
                ("estimate", size.to_string()),
                ("free_mib", card_line(&after)),
                ("ram_free_mib", after.ram_mib.to_string()),
            ],
        );
        {
            let mut i = self.inner.lock().unwrap();
            let r = i.cal.run.as_mut().ok_or(End::Done)?;
            r.result.at_all = Some(cal::Fit {
                context: size,
                estimated: true,
                cards: after
                    .cards
                    .iter()
                    .map(|x| cal::CardUse {
                        pci: x.pci.clone(),
                        used_mib: 0,
                        free_mib: x.free_mib,
                        display: x.display,
                    })
                    .collect(),
                ram_used_mib: 0,
                engine: Vec::new(),
                screens_free_mib: screens,
                under_reserve: under,
                notes,
            });
            self.cal_save(&r.result);
        }
        self.quick_done(name)
    }

    /// Unloads a held test model.
    fn let_go(&self, h: Held) {
        let name = self
            .inner
            .lock()
            .unwrap()
            .cal
            .run
            .as_ref()
            .map(|r| r.job.name.clone());
        if let Some(name) = name
            && let Ok((m, a, st)) = self.cal_parts(&name)
        {
            let _ = a.unload_loaded(&self.world.sys(), &st, &m, &h.loaded);
        }
        self.memory_back(None);
    }

    /// Maya's own size back after Thorough changed it (Maya saves a size
    /// that loads into its config), then unloaded.
    fn maya_put_back(&self) {
        let (name, own) = {
            let mut i = self.inner.lock().unwrap();
            let Some(r) = i.cal.run.as_mut() else { return };
            let Some(own) = r.maya_own.take() else { return };
            (r.job.name.clone(), own)
        };
        let Ok((m, a, st)) = self.cal_parts(&name) else {
            return;
        };
        let place = self.cal_place(&name, st.id);
        match a.load(&self.world.sys(), &st, &m, own, &place) {
            Ok(l) => {
                let _ = a.unload_loaded(&self.world.sys(), &st, &m, &l);
                self.log(
                    "calibrate-put-back",
                    &[("model", name), ("context", own.to_string())],
                );
            }
            Err(e) => {
                self.log(
                    "calibrate-put-back-failed",
                    &[("model", name.clone()), ("why", e)],
                );
                // Tried again after the next go.
                if let Some(r) = self.inner.lock().unwrap().cal.run.as_mut() {
                    r.maya_own = Some(own);
                }
            }
        }
    }

    /// One of Thorough's lengths: load at the size (unless held), fill,
    /// record.
    #[allow(clippy::too_many_arguments)]
    fn thorough_step(
        self: &Arc<Self>,
        name: &str,
        m: &Model,
        a: &Arc<dyn Adapter>,
        st: &EngineState,
        stop: &Arc<AtomicBool>,
        held: &mut Option<Held>,
        kind: Calib,
    ) -> Result<bool, End> {
        // The size and the next length.
        let (size, length) = {
            let mut i = self.inner.lock().unwrap();
            let r = i.cal.run.as_mut().ok_or(End::Done)?;
            let pick = if r.job.at_all {
                r.result.at_all.as_ref().or(r.result.on_cards.as_ref())
            } else {
                r.result.on_cards.as_ref().or(r.result.at_all.as_ref())
            };
            let size = match r.result.thorough_context {
                Some(s) => s,
                None => {
                    let s = pick
                        .map(|f| f.context)
                        .ok_or_else(|| End::Failed("Quick found no size that fits.".into()))?;
                    r.result.thorough_context = Some(s);
                    r.lengths = cal::lengths(s).to_vec();
                    s
                }
            };
            if r.lengths.is_empty() {
                r.lengths = cal::lengths(size)
                    .into_iter()
                    .filter(|l| !r.result.rows.iter().any(|x| x.length == *l))
                    .collect();
            }
            let Some(length) = r.lengths.first().copied() else {
                return Ok(false);
            };
            r.step = r.result.rows.len() + 1;
            r.of = r.result.rows.len() + r.lengths.len();
            r.size = length;
            if kind == Calib::Estimate && r.maya_own.is_none() && m.context != Some(size) {
                r.maya_own = m.context;
            }
            (size, length)
        };
        self.emit_progress();
        // Load at the size, unless it's held from the last step.
        if held.as_ref().is_none_or(|h| h.context != size) {
            if let Some(h) = held.take() {
                self.let_go(h);
            }
            let place = self.cal_place(name, st.id);
            let (r, over) = {
                let (dir, a2, place2) = (self.clone(), a.clone(), place.clone());
                self.watched(
                    stop,
                    move || a2.abort_load(&dir.world.sys(), &place2),
                    || match kind {
                        Calib::Estimate => {
                            a.load(&self.world.sys(), st, m, size, &place)
                                .map_err(|why| crate::engines::TestFail {
                                    too_big: false,
                                    why,
                                })
                        }
                        _ => a
                            .test_load(&self.world.sys(), st, m, Some(size), &place)
                            .map(|t| t.loaded),
                    },
                )
            };
            if stop.load(Ordering::SeqCst) {
                if let Ok(l) = r {
                    let _ = a.unload_loaded(&self.world.sys(), st, m, &l);
                }
                return Err(End::Paused);
            }
            match (r, over) {
                (Ok(l), None) => {
                    *held = Some(Held {
                        loaded: l,
                        context: size,
                    })
                }
                (Ok(l), Some(w)) => {
                    let _ = a.unload_loaded(&self.world.sys(), st, m, &l);
                    return Err(End::Failed(format!("It no longer fits at this size. {w}")));
                }
                (Err(f), over) => {
                    return Err(End::Failed(format!(
                        "{} couldn't load it at this size: {}",
                        st.id.name(),
                        over.unwrap_or(f.why)
                    )));
                }
            }
        }
        let loaded = held.as_ref().map(|h| h.loaded.clone()).ok_or(End::Paused)?;
        // The filler, sized with the engine's own tokenizer (or a short
        // probe's count).
        let prompt = self.filler(a, &loaded, size, length, stop)?;
        let seed = self
            .inner
            .lock()
            .unwrap()
            .cal
            .run
            .as_ref()
            .map_or(0, |r| r.seed);
        let (url, body) = fill_request(a.fill_shape(), &loaded, size, &prompt);
        let t = Instant::now();
        let (sent, over) = {
            let (dir, a2, place2) = (self.clone(), a.clone(), self.cal_place(name, st.id));
            let key = loaded.key.clone();
            self.watched(
                stop,
                move || a2.abort_load(&dir.world.sys(), &place2),
                || {
                    cal::post(
                        &url,
                        &body,
                        key.as_deref(),
                        stop,
                        Duration::from_secs(4 * 3600),
                    )
                },
            )
        };
        let secs = t.elapsed().as_secs_f64();
        if stop.load(Ordering::SeqCst) && over.is_none() {
            return Err(End::Paused);
        }
        let mut row = Row {
            length,
            prompt_tokens: 0,
            prefill_tps: None,
            generate_tps: None,
            answered: false,
            found: false,
            seconds: (secs * 10.0).round() / 10.0,
            error: None,
        };
        let parsed = match &sent {
            Ok((200, text)) => match a.fill_shape() {
                FillShape::Chat => cal::parse_chat_answer(text, secs),
                FillShape::Ollama => cal::parse_ollama_answer(text),
            },
            _ => None,
        };
        match (parsed, sent, over) {
            (Some(p), _, None) => {
                row.answered = true;
                row.found = cal::found(&p.text, cal::secret(seed ^ length));
                row.prompt_tokens = p.prompt_tokens;
                row.prefill_tps = p.prefill_tps.map(|x| (x * 10.0).round() / 10.0);
                row.generate_tps = p.generate_tps.map(|x| (x * 10.0).round() / 10.0);
            }
            (_, _, Some(w)) => row.error = Some(w),
            (None, Ok((s, text)), None) => {
                row.error = Some(engine_error(s, &text));
            }
            (None, Err(Sent::Failed(w)), None) => row.error = Some(w),
            (None, Err(Sent::Stopped), None) => return Err(End::Paused),
        }
        self.log(
            "calibrate",
            &[
                ("model", name.to_string()),
                ("phase", "thorough".into()),
                ("size", size.to_string()),
                ("length", length.to_string()),
                ("prompt_tokens", row.prompt_tokens.to_string()),
                ("answered", row.answered.to_string()),
                ("found", row.found.to_string()),
                (
                    "prefill_tps",
                    row.prefill_tps.map_or("-".into(), |x| format!("{x:.1}")),
                ),
                (
                    "generate_tps",
                    row.generate_tps.map_or("-".into(), |x| format!("{x:.1}")),
                ),
                ("seconds", format!("{secs:.1}")),
            ],
        );
        let failed = row.error.is_some();
        if failed {
            // A crash or out-of-memory error: that length doesn't fit. The
            // engine may be gone; it's loaded again for the next step.
            if let Some(h) = held.take() {
                self.let_go(h);
            }
        }
        {
            let mut i = self.inner.lock().unwrap();
            let r = i.cal.run.as_mut().ok_or(End::Done)?;
            r.lengths.retain(|l| *l != length);
            r.result.rows.push(row);
            if failed {
                // Once: halfway between the last length that worked and
                // this one, and nothing longer.
                r.lengths.retain(|l| *l < length);
                if !r.retried {
                    r.retried = true;
                    let good = r
                        .result
                        .rows
                        .iter()
                        .filter(|x| x.answered)
                        .map(|x| x.length)
                        .max()
                        .unwrap_or(0);
                    let mid = (good + (length - good) / 2) / 1024 * 1024;
                    if mid > good && mid < length {
                        r.lengths.insert(0, mid);
                    }
                }
            }
            self.cal_save(&r.result);
        }
        self.emit_progress();
        Ok(true)
    }

    /// Thorough's text for `length` tokens: plain generated sentences with
    /// a number near the start and the question at the end, sized with the
    /// engine's tokenizer route or a short probe's count.
    fn filler(
        &self,
        a: &Arc<dyn Adapter>,
        loaded: &Loaded,
        size: u64,
        length: u64,
        stop: &Arc<AtomicBool>,
    ) -> Result<String, End> {
        let (seed, cpt) = {
            let i = self.inner.lock().unwrap();
            let r = i.cal.run.as_ref().ok_or(End::Done)?;
            (r.seed ^ length, r.chars_per_token)
        };
        let tokenize = a.tokenize_url(loaded);
        let count = |text: &str| -> Option<u64> {
            let url = tokenize.as_ref()?;
            let body = serde_json::json!({ "content": text }).to_string();
            match cal::post(
                url,
                &body,
                loaded.key.as_deref(),
                stop,
                Duration::from_secs(600),
            ) {
                Ok((200, t)) => serde_json::from_str::<serde_json::Value>(&t)
                    .ok()?
                    .get("tokens")?
                    .as_array()
                    .map(|a| a.len() as u64),
                _ => None,
            }
        };
        let cpt = match cpt {
            Some(c) => c,
            None => {
                let sample = cal::prompt(seed, 20_000);
                let tokens = match count(&sample) {
                    Some(n) => n,
                    None => {
                        // No tokenizer route: one short request's count.
                        let (url, body) = fill_request(a.fill_shape(), loaded, size, &sample);
                        let (url, body) = (
                            url,
                            body.replace("\"max_tokens\":128", "\"max_tokens\":1")
                                .replace("\"num_predict\":128", "\"num_predict\":1"),
                        );
                        match cal::post(
                            &url,
                            &body,
                            loaded.key.as_deref(),
                            stop,
                            Duration::from_secs(600),
                        ) {
                            Ok((200, t)) => match a.fill_shape() {
                                FillShape::Chat => cal::parse_chat_answer(&t, 0.0),
                                FillShape::Ollama => cal::parse_ollama_answer(&t),
                            }
                            .map(|p| p.prompt_tokens.saturating_sub(30))
                            .unwrap_or(0),
                            Err(Sent::Stopped) => return Err(End::Paused),
                            _ => 0,
                        }
                    }
                };
                if stop.load(Ordering::SeqCst) {
                    return Err(End::Paused);
                }
                let c = if tokens > 0 {
                    sample.len() as f64 / tokens as f64
                } else {
                    4.0
                };
                if let Some(r) = self.inner.lock().unwrap().cal.run.as_mut() {
                    r.chars_per_token = Some(c);
                }
                c
            }
        };
        // Room for the chat template's own tokens.
        let target = length.saturating_sub(64).max(64);
        let mut text = cal::prompt(seed, (target as f64 * cpt) as usize);
        if let Some(n) = count(&text)
            && n > target
        {
            let scale = target as f64 / n as f64 * 0.995;
            text = cal::prompt(seed, (text.len() as f64 * scale) as usize);
        }
        if stop.load(Ordering::SeqCst) {
            return Err(End::Paused);
        }
        Ok(text)
    }
}

/// The fill's request: its address and body. The text is never logged.
pub fn fill_request(
    shape: FillShape,
    loaded: &Loaded,
    size: u64,
    prompt: &str,
) -> (String, String) {
    match shape {
        FillShape::Chat => (
            format!("{}/v1/chat/completions", loaded.address),
            serde_json::json!({
                "model": loaded.engine_name,
                "messages": [{ "role": "user", "content": prompt }],
                "max_tokens": cal::GENERATE,
                "temperature": 0,
                "stream": false,
            })
            .to_string(),
        ),
        FillShape::Ollama => (
            format!("{}/api/generate", loaded.address),
            serde_json::json!({
                "model": loaded.engine_name,
                "prompt": prompt,
                "stream": false,
                "keep_alive": -1,
                "options": { "num_ctx": size, "num_predict": cal::GENERATE, "temperature": 0 },
            })
            .to_string(),
        ),
    }
}

/// An engine's error answer in words.
fn engine_error(status: u16, body: &str) -> String {
    let v: Option<serde_json::Value> = serde_json::from_str(body).ok();
    let msg = v
        .as_ref()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("error"))
                .and_then(|m| m.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| body.trim().chars().take(200).collect());
    format!("The engine answered with an error (HTTP {status}): {msg}")
}
