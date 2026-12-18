// SPDX-License-Identifier: GPL-3.0-or-later
//! Recommendations and installs (SCOPE-AI.md AI6 + AI7): `recommend`,
//! `hf.repo` and the download jobs (`models.download`, `.pause`,
//! `.resume`, `.cancel`, `models.downloads`).
//!
//! **A download** runs `hf download <repo> <file> --revision <commit>
//! --local-dir <models folder>/<repo name>` as the person, one file at a
//! time, with `HF_XET_HIGH_PERFORMANCE=1` and `HF_TOKEN` from the keyring
//! (never on the command line). Progress is the bytes on disk (the file,
//! or `hf`'s `.incomplete` copy under the folder's `.cache/huggingface`),
//! read every second.
//!
//! Step 0 (Dec 17, huggingface_hub 2.4.0 with hf-xet 1.8.0): `hf` doesn't
//! continue a half-downloaded file, with Xet or without: a stopped file
//! starts over, and its old `.incomplete` copy stays behind. So **Pause**
//! keeps finished files and starts the file in progress again on
//! **Resume**, and every leftover `.incomplete` is deleted at the end.
//!
//! **A stall** (no growth for `Config::stall_after`, 2 minutes) stops
//! `hf` and tries that file again with `HF_HUB_DISABLE_XET=1` (AI-D8);
//! a second stall fails the job. Unfinished jobs are kept in
//! `~/.local/state/gimbal-ai/downloads.json` and come back as Paused after
//! the director restarts; nothing resumes by itself.
//!
//! **AI7b:** a job can also be Project Maya's own setup (`kind: "maya"`,
//! `models.download.maya`), run in a transient unit of its own: see
//! `maya_job.rs`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Director, Fail};
use crate::hf::{self, File};
use crate::recommend::{self, Computer, Table};

pub(super) const RUN: u8 = 0;
pub(super) const PAUSE: u8 = 1;
pub(super) const CANCEL: u8 = 2;

/// Room kept free on the drive beyond the download itself.
pub const SPARE_BYTES: u64 = 2_000_000_000;

/// A finished job stays in `models.downloads` this long ("Installed").
const SHOWN_AFTER: Duration = Duration::from_secs(60);

/// The marker in a download's folder: which repo it holds (hidden, so the
/// scan skips it).
pub const MARKER: &str = ".gimbal-download.json";

/// What happens after the download (a recommendation's Install).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Then {
    /// The starting context size (the tier's); then a quick calibration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// AI9: the Speech switch this download is the model for (`to_text`
    /// or `aloud`): it's set as that switch's model when it's done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech: Option<String>,
    /// AI9: reading aloud's voice out of the box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
}

fn kind_hf() -> String {
    "hf".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub job: u64,
    /// "hf": files from Hugging Face; "maya": Project Maya's own setup
    /// (AI7b). Jobs saved before AI7b have none: "hf".
    #[serde(default = "kind_hf")]
    pub kind: String,
    /// Maya's setup: the model it sets up (`qwen4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maya_model: Option<String>,
    /// Maya's setup: its transient unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Maya's setup: how `gimbal-maya setup` ended (3: no model in place).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    pub repo: String,
    pub revision: String,
    /// "Gemma 4 E4B · 4-bit".
    pub title: String,
    pub files: Vec<File>,
    /// The models folder chosen (AI-D12).
    pub folder: PathBuf,
    /// The repo's own folder in it.
    pub target: PathBuf,
    pub total: u64,
    #[serde(default)]
    pub bytes: u64,
    /// Bytes a second, over the last few seconds.
    #[serde(default)]
    pub speed: u64,
    /// Seconds left, when the speed says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta: Option<u64>,
    /// The file in progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// "running", "paused", "done", "failed", "cancelled".
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default)]
    pub then: Then,
    /// The models the finished download added (stable names).
    #[serde(default)]
    pub models: Vec<String>,
    /// Plain HTTP for the rest of this job (after a stall).
    #[serde(default)]
    pub xet_off: bool,
    /// AI9: the whole repo in one `hf download` (sherpa-onnx's voice
    /// folders are hundreds of small files); `files` lists them for the
    /// size, the progress and Cancel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
}

#[derive(Default)]
pub struct State {
    pub(super) jobs: Mutex<Vec<(Job, Option<Instant>)>>,
    flags: Mutex<BTreeMap<u64, Arc<AtomicU8>>>,
    pub(super) next: AtomicU64,
}

fn fail(m: impl Into<String>) -> Fail {
    Fail::new(400, "bad", m)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ------------------------------------------------------------- recommend

/// `recommend`: this computer, its tier and pick, and whether the pick is
/// in Models already.
pub fn recommend(dir: &Arc<Director>) -> Value {
    let table = Table::shipped();
    let pc = Computer::read(&dir.world.root);
    let mut r = recommend::choose(&table, &pc, recommend::today_days());
    r.installed = installed(dir, &r.pick);
    let hidden = dir.settings_now().hide_recommendation;
    // AI9: the Speech switches' models for this computer.
    let (to_text, aloud) = table.speech.choose(&pc);
    json!({"recommendation": r, "computer": pc, "hidden": hidden,
           "speech": {"to_text": to_text, "aloud": aloud}})
}

/// The stable name of the pick when Models has it: a llama.cpp pick by its
/// first file's name, a Maya pick by Maya's model name.
fn installed(dir: &Director, pick: &recommend::Pick) -> Option<String> {
    let models = dir.models();
    match pick.engine.as_str() {
        "maya" => {
            let want = pick.maya_model.clone().unwrap_or_default().to_lowercase();
            models
                .iter()
                .find(|m| m.engine.as_deref() == Some("maya") && m.name.contains(&want))
                .map(|m| m.name.clone())
        }
        _ => {
            let first = pick.files.first()?.path.rsplit('/').next()?.to_string();
            models
                .iter()
                .find(|m| !m.offline && m.key.ends_with(&format!("/{first}")))
                .map(|m| m.name.clone())
        }
    }
}

// ------------------------------------------------------------- hf.repo

fn hub(dir: &Director) -> String {
    dir.world.endpoints.hf.trim_end_matches('/').to_string()
}

fn auth(token: Option<&str>) -> BTreeMap<String, String> {
    let mut h = BTreeMap::new();
    if let Some(t) = token {
        h.insert("Authorization".to_string(), format!("Bearer {t}"));
    }
    h
}

const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Every file of `repo` at `revision`, from the Hub's tree (AI9's whole-repo
/// downloads).
fn tree_files(dir: &Director, repo: &str, revision: &str) -> Result<Vec<File>, Fail> {
    let token = dir.tool_key("huggingface", "HF_TOKEN");
    let h = auth(token.as_deref());
    let base = hub(dir);
    let unreachable = || {
        Fail::new(
            502,
            "hub",
            "Hugging Face didn't answer. Check the internet connection and try again.",
        )
    };
    let mut files = Vec::new();
    let mut url = Some(format!(
        "{base}/api/models/{repo}/tree/{revision}?recursive=true"
    ));
    let mut pages = 0;
    while let Some(u) = url.take() {
        let r =
            super::net::request("GET", &u, &h, None, READ_TIMEOUT).map_err(|_| unreachable())?;
        if r.status != 200 {
            return Err(unreachable());
        }
        let v: Value = serde_json::from_str(&r.body).unwrap_or_default();
        files.extend(hf::entries(&v).into_iter().map(|e| File {
            path: e.path,
            bytes: e.bytes,
        }));
        pages += 1;
        if pages < 50 {
            url = r.headers.get("link").and_then(|l| hf::next_link(l));
        }
    }
    files.retain(|f| path_ok(&f.path) && !f.path.starts_with(".git"));
    if files.is_empty() {
        return Err(fail(format!("{repo} has no files at that version.")));
    }
    Ok(files)
}

/// `hf.repo {text | repo, revision?}`: the repo's rows, with the fit on
/// this computer and whether its files can be fetched.
pub fn repo(dir: &Arc<Director>, p: &Value) -> Result<Value, Fail> {
    let text = p
        .get("text")
        .or_else(|| p.get("repo"))
        .and_then(Value::as_str)
        .ok_or_else(|| fail("hf.repo needs the link or owner/name."))?;
    let (repo, link_rev) = hf::parse_ref(text).map_err(fail)?;
    let rev = p
        .get("revision")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(link_rev);
    if p.get("fresh").and_then(Value::as_bool) == Some(true) {
        dir.forget_tool_key("huggingface");
    }
    let token = dir.tool_key("huggingface", "HF_TOKEN");
    let h = auth(token.as_deref());
    let base = hub(dir);
    let info_url = match &rev {
        Some(r) => format!("{base}/api/models/{repo}/revision/{r}"),
        None => format!("{base}/api/models/{repo}"),
    };
    let unreachable = || {
        Fail::new(
            502,
            "hub",
            "Hugging Face didn't answer. Check the internet connection and try again.",
        )
    };
    let (status, info) =
        super::net::json("GET", &info_url, &h, None, READ_TIMEOUT).map_err(|_| unreachable())?;
    if matches!(status, 401 | 404) {
        let words = if rev.is_some() && status == 404 {
            format!(
                "{repo} on Hugging Face has no version {}.",
                rev.unwrap_or_default()
            )
        } else {
            format!("There's no model called {repo} on Hugging Face, or it's private.")
        };
        return Ok(
            json!({"repo": repo, "revision": "", "gated": false, "rows": [],
                          "problem": words}),
        );
    }
    if status != 200 {
        return Err(unreachable());
    }
    let revision = info
        .get("sha")
        .and_then(Value::as_str)
        .ok_or_else(unreachable)?
        .to_string();
    let gated = info
        .get("gated")
        .is_some_and(|g| g.as_bool().unwrap_or(g.is_string()));
    let mut files = Vec::new();
    let mut url = Some(format!(
        "{base}/api/models/{repo}/tree/{revision}?recursive=true"
    ));
    let mut pages = 0;
    while let Some(u) = url.take() {
        let r =
            super::net::request("GET", &u, &h, None, READ_TIMEOUT).map_err(|_| unreachable())?;
        if r.status != 200 {
            return Err(unreachable());
        }
        let v: Value = serde_json::from_str(&r.body).unwrap_or_default();
        files.extend(hf::entries(&v));
        pages += 1;
        if pages < 50 {
            url = r.headers.get("link").and_then(|l| hf::next_link(l));
        }
    }
    let mut rows = hf::rows(&files);
    let table = Table::shipped();
    let pc = Computer::read(&dir.world.root);
    let gpu = pc.vram_gb() >= 6;
    let vllm = dir.engine_installed(crate::EngineId::Vllm);
    for r in &mut rows {
        r.fit = recommend::fit(r.bytes, &pc, &table).to_string();
        r.fit_words = recommend::fit_words(&r.fit, gpu).to_string();
        if r.kind == "safetensors" && !vllm {
            r.blocked = Some(
                "This repo has no GGUF files, so it needs vLLM, which isn't installed. Look for a GGUF version of this model."
                    .into(),
            );
        }
    }
    let problem = rows.is_empty().then(|| hf::nothing_usable(&files));
    // A gated repo's licence and README are public: ask about the model
    // file itself (the row's largest).
    let access = match (
        gated,
        rows.first()
            .and_then(|r| r.files.iter().max_by_key(|f| f.bytes)),
    ) {
        (true, Some(f)) => access(dir, &repo, &revision, &f.path, token.as_deref()),
        _ => None,
    };
    let engine_hint = rows.first().map(|r| {
        if r.kind == "gguf" {
            "llama-cpp".to_string()
        } else {
            "vllm".to_string()
        }
    });
    let out = hf::Repo {
        repo,
        revision,
        gated,
        access,
        rows,
        problem,
        engine_hint,
    };
    Ok(serde_json::to_value(out).unwrap_or_default())
}

/// Whether a gated repo's file can be fetched: None (yes), "needs_token",
/// "token_rejected" or "no_access".
fn access(
    dir: &Director,
    repo: &str,
    rev: &str,
    path: &str,
    token: Option<&str>,
) -> Option<String> {
    let mut h = auth(token);
    h.insert("Range".to_string(), "bytes=0-0".to_string());
    let url = format!("{}/{repo}/resolve/{rev}/{path}", hub(dir));
    let r = super::net::request("GET", &url, &h, None, READ_TIMEOUT).ok()?;
    match r.status {
        401 if token.is_some() => Some("token_rejected".into()),
        401 => Some("needs_token".into()),
        403 => Some("no_access".into()),
        _ => None,
    }
}

// ------------------------------------------------------------- jobs

fn path_ok(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.split('/').any(|s| s.is_empty() || s == "." || s == "..")
}

/// Free bytes on the drive `path` is on (the nearest folder that exists).
pub fn free_bytes(path: &Path) -> Option<u64> {
    let mut p = path.to_path_buf();
    while !p.exists() {
        p = p.parent()?.to_path_buf();
    }
    let s = rustix::fs::statvfs(&p).ok()?;
    Some(s.f_bavail.saturating_mul(s.f_frsize))
}

fn marker_repo(target: &Path) -> Option<String> {
    let t = std::fs::read_to_string(target.join(MARKER)).ok()?;
    let v: Value = serde_json::from_str(&t).ok()?;
    v.get("repo")?.as_str().map(str::to_string)
}

/// The repo's folder in `folder`: its name, unless that holds something
/// else (another repo's download, or files Gimbal didn't put there).
pub fn target_for(folder: &Path, repo: &str) -> PathBuf {
    let plain = folder.join(hf::folder_name(repo, false));
    let taken = match marker_repo(&plain) {
        Some(r) => r != repo,
        None => std::fs::read_dir(&plain).is_ok_and(|mut d| d.next().is_some()),
    };
    if taken {
        folder.join(hf::folder_name(repo, true))
    } else {
        plain
    }
}

fn already(target: &Path, f: &File) -> bool {
    std::fs::metadata(target.join(&f.path))
        .is_ok_and(|m| m.is_file() && (f.bytes == 0 || m.len() == f.bytes))
}

impl State {
    pub(super) fn flag(&self, id: u64) -> Arc<AtomicU8> {
        self.flags
            .lock()
            .unwrap()
            .entry(id)
            .or_insert_with(|| Arc::new(AtomicU8::new(RUN)))
            .clone()
    }

    pub(super) fn get(&self, id: u64) -> Option<Job> {
        self.jobs
            .lock()
            .unwrap()
            .iter()
            .find(|(j, _)| j.job == id)
            .map(|(j, _)| j.clone())
    }

    pub(super) fn update(&self, id: u64, f: impl FnOnce(&mut Job)) -> Option<Job> {
        let mut jobs = self.jobs.lock().unwrap();
        let (j, at) = jobs.iter_mut().find(|(j, _)| j.job == id)?;
        f(j);
        if matches!(j.state.as_str(), "done" | "failed" | "cancelled") && at.is_none() {
            *at = Some(Instant::now());
        }
        Some(j.clone())
    }

    /// What `models.downloads` lists: unfinished ones, and finished ones
    /// for a minute.
    pub fn list(&self) -> Vec<Job> {
        let mut jobs = self.jobs.lock().unwrap();
        jobs.retain(|(_, at)| at.is_none_or(|t| t.elapsed() < SHOWN_AFTER));
        jobs.iter().map(|(j, _)| j.clone()).collect()
    }

    pub(super) fn unfinished(&self) -> Vec<Job> {
        self.jobs
            .lock()
            .unwrap()
            .iter()
            .filter(|(j, _)| matches!(j.state.as_str(), "running" | "paused"))
            .map(|(j, _)| j.clone())
            .collect()
    }
}

pub(super) fn save(dir: &Director) {
    let jobs = dir.downloads.unfinished();
    let text =
        serde_json::to_string_pretty(&json!({"schema": 1, "jobs": jobs})).unwrap_or_default();
    let path = dir.world.dirs.downloads();
    if jobs.is_empty() {
        let _ = std::fs::remove_file(&path);
    } else {
        let _ = crate::dirs::write_whole(&path, &(text + "\n"));
    }
}

/// After a restart: the jobs that weren't finished, as Paused. Maya's
/// setup runs in a unit of its own, so one that was running is followed
/// again (it may have ended meanwhile).
pub fn restore(dir: &Arc<Director>) {
    let Ok(text) = std::fs::read_to_string(dir.world.dirs.downloads()) else {
        return;
    };
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let jobs: Vec<Job> = v
        .get("jobs")
        .cloned()
        .and_then(|j| serde_json::from_value(j).ok())
        .unwrap_or_default();
    let mut max = 0;
    let mut follow = Vec::new();
    {
        let mut list = dir.downloads.jobs.lock().unwrap();
        for mut j in jobs {
            if j.kind == "maya" && j.state == "running" {
                follow.push(j.job);
            } else {
                j.state = "paused".into();
            }
            j.speed = 0;
            j.eta = None;
            max = max.max(j.job);
            list.push((j, None));
        }
    }
    dir.downloads.next.fetch_max(max, Ordering::SeqCst);
    for id in follow {
        super::maya_job::follow(dir, id);
    }
}

pub(super) fn emit_job(dir: &Director, event: &str, j: &Job) {
    let mut v = serde_json::to_value(j).unwrap_or_default();
    v["event"] = json!(event);
    dir.emit(v);
}

/// `models.download {repo, revision, files, folder, title?, then?}` →
/// `{job}` at once; progress comes as events.
pub fn start(dir: &Arc<Director>, p: &Value) -> Result<Value, Fail> {
    let repo_text = p
        .get("repo")
        .and_then(Value::as_str)
        .ok_or_else(|| fail("models.download needs a repo."))?;
    let (repo, _) = hf::parse_ref(repo_text).map_err(fail)?;
    let revision = p
        .get("revision")
        .and_then(Value::as_str)
        .filter(|r| {
            !r.is_empty()
                && r.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        .ok_or_else(|| fail("models.download needs the revision hf.repo gave."))?
        .to_string();
    let whole = p.get("all").and_then(Value::as_bool) == Some(true);
    let files: Vec<File> = if whole {
        tree_files(dir, &repo, &revision)?
    } else {
        p.get("files")
            .cloned()
            .and_then(|f| serde_json::from_value(f).ok())
            .filter(|f: &Vec<File>| !f.is_empty())
            .ok_or_else(|| fail("models.download needs the files to fetch."))?
    };
    if let Some(bad) = files.iter().find(|f| !path_ok(&f.path)) {
        return Err(fail(format!("{} isn't a file in the repo.", bad.path)));
    }
    let folder = p
        .get("folder")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|f| f.is_absolute())
        .ok_or_else(|| fail("models.download needs the models folder (a full path)."))?;
    let then: Then = p
        .get("then")
        .cloned()
        .and_then(|t| serde_json::from_value(t).ok())
        .unwrap_or_default();
    let title = p
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| repo.rsplit('/').next().unwrap_or(&repo).to_string());
    if dir
        .downloads
        .unfinished()
        .iter()
        .any(|j| j.kind == "hf" && j.repo == repo && j.files == files)
    {
        return Err(Fail::new(409, "busy", "That model is downloading already."));
    }
    std::fs::create_dir_all(&folder)
        .map_err(|e| fail(format!("{} can't be made ({e}).", folder.display())))?;
    let target = target_for(&folder, &repo);
    let total: u64 = files.iter().map(|f| f.bytes).sum();
    let have: u64 = files
        .iter()
        .filter(|f| already(&target, f))
        .map(|f| f.bytes)
        .sum();
    let need = total.saturating_sub(have) + SPARE_BYTES;
    if let Some(free) = free_bytes(&folder)
        && free < need
    {
        return Err(Fail::new(
            507,
            "space",
            format!(
                "There isn't room on that drive: the download needs {} and {} is free.",
                crate::quant::size_words(need),
                crate::quant::size_words(free)
            ),
        ));
    }
    std::fs::create_dir_all(&target)
        .map_err(|e| fail(format!("{} can't be made ({e}).", target.display())))?;
    let _ = std::fs::write(
        target.join(MARKER),
        json!({"repo": repo, "revision": revision}).to_string() + "\n",
    );
    let _ = crate::settings::update(&dir.world.dirs.settings(), |s| {
        s.add_folder(&folder, false);
    });
    let id = dir.downloads.next.fetch_add(1, Ordering::SeqCst) + 1;
    let job = Job {
        job: id,
        kind: kind_hf(),
        maya_model: None,
        unit: None,
        exit: None,
        repo: repo.clone(),
        revision: revision.clone(),
        title,
        files: files.clone(),
        folder: folder.clone(),
        target: target.clone(),
        total,
        bytes: have,
        speed: 0,
        eta: None,
        file: None,
        state: "running".into(),
        message: None,
        then,
        models: Vec::new(),
        xet_off: false,
        whole,
    };
    dir.downloads.jobs.lock().unwrap().push((job.clone(), None));
    save(dir);
    dir.log(
        "download-started",
        &[
            ("job", id.to_string()),
            ("repo", repo),
            ("revision", revision),
            (
                "files",
                if whole {
                    format!("all ({})", files.len())
                } else {
                    files
                        .iter()
                        .map(|f| f.path.clone())
                        .collect::<Vec<_>>()
                        .join(",")
                },
            ),
            ("folder", target.display().to_string()),
        ],
    );
    emit_job(dir, "models.download.progress", &job);
    spawn(dir, id);
    Ok(json!({"job": id, "target": target}))
}

fn job_id(p: &Value) -> Result<u64, Fail> {
    p.get("job")
        .and_then(Value::as_u64)
        .ok_or_else(|| fail("Which download? (job)"))
}

/// `models.download.pause {job}`.
pub fn pause(dir: &Arc<Director>, p: &Value) -> Result<Value, Fail> {
    let id = job_id(p)?;
    let j = dir
        .downloads
        .get(id)
        .ok_or_else(|| fail("There's no such download."))?;
    if j.kind == "maya" {
        return super::maya_job::pause(dir, &j);
    }
    if j.state != "running" {
        return Ok(json!({"state": j.state}));
    }
    dir.downloads.flag(id).store(PAUSE, Ordering::SeqCst);
    Ok(json!({"state": "pausing"}))
}

/// `models.download.resume {job}`.
pub fn resume(dir: &Arc<Director>, p: &Value) -> Result<Value, Fail> {
    let id = job_id(p)?;
    let j = dir
        .downloads
        .get(id)
        .ok_or_else(|| fail("There's no such download."))?;
    if !matches!(j.state.as_str(), "paused" | "failed") {
        return Ok(json!({"state": j.state}));
    }
    if j.kind == "maya" {
        return super::maya_job::resume(dir, &j);
    }
    let remaining: u64 = j
        .files
        .iter()
        .filter(|f| !already(&j.target, f))
        .map(|f| f.bytes)
        .sum();
    if let Some(free) = free_bytes(&j.folder)
        && free < remaining + SPARE_BYTES
    {
        return Err(Fail::new(
            507,
            "space",
            format!(
                "There isn't room on that drive: the rest needs {} and {} is free.",
                crate::quant::size_words(remaining + SPARE_BYTES),
                crate::quant::size_words(free)
            ),
        ));
    }
    dir.downloads.flag(id).store(RUN, Ordering::SeqCst);
    let j = dir
        .downloads
        .update(id, |j| {
            j.state = "running".into();
            j.message = None;
        })
        .unwrap_or(j);
    save(dir);
    emit_job(dir, "models.download.progress", &j);
    spawn(dir, id);
    Ok(json!({"state": "running"}))
}

/// `models.download.cancel {job}`: stops it and deletes what it fetched.
pub fn cancel(dir: &Arc<Director>, p: &Value) -> Result<Value, Fail> {
    let id = job_id(p)?;
    let j = dir
        .downloads
        .get(id)
        .ok_or_else(|| fail("There's no such download."))?;
    if j.kind == "maya" {
        return super::maya_job::cancel(dir, &j);
    }
    match j.state.as_str() {
        "running" => {
            dir.downloads.flag(id).store(CANCEL, Ordering::SeqCst);
            Ok(json!({"state": "cancelling"}))
        }
        "paused" | "failed" => {
            finish_cancel(dir, &j);
            Ok(json!({"state": "cancelled"}))
        }
        s => Ok(json!({"state": s})),
    }
}

/// Deletes the job's files (only those, and `hf`'s leftovers), then its
/// folder if nothing else is in it.
fn finish_cancel(dir: &Director, j: &Job) {
    if marker_repo(&j.target).as_deref() == Some(j.repo.as_str()) {
        for f in &j.files {
            let _ = std::fs::remove_file(j.target.join(&f.path));
            // Empty sub-folders the repo's paths made (unsloth's UD-Q4_K_M/).
            let mut d = j.target.join(&f.path);
            while let Some(parent) = d.parent().map(Path::to_path_buf) {
                if parent == j.target || std::fs::remove_dir(&parent).is_err() {
                    break;
                }
                d = parent;
            }
        }
        let _ = std::fs::remove_dir_all(j.target.join(".cache"));
        let only_marker = std::fs::read_dir(&j.target)
            .map(|d| {
                d.flatten()
                    .all(|e| e.file_name().to_string_lossy() == MARKER)
            })
            .unwrap_or(false);
        if only_marker {
            let _ = std::fs::remove_dir_all(&j.target);
        }
    }
    let j = dir
        .downloads
        .update(j.job, |j| {
            j.state = "cancelled".into();
            j.speed = 0;
            j.eta = None;
        })
        .unwrap_or_else(|| j.clone());
    save(dir);
    dir.log(
        "download-cancelled",
        &[("job", j.job.to_string()), ("repo", j.repo.clone())],
    );
    emit_job(dir, "models.download.cancelled", &j);
}

/// Stops every running download (the director is stopping): they come
/// back as Paused. Maya's setup carries on in its own unit (AI7b).
pub fn stop_all(dir: &Director) {
    for j in dir.downloads.unfinished() {
        if j.state == "running" && j.kind != "maya" {
            dir.downloads.flag(j.job).store(PAUSE, Ordering::SeqCst);
        }
    }
}

fn spawn(dir: &Arc<Director>, id: u64) {
    let d = dir.clone();
    std::thread::spawn(move || work(&d, id));
}

/// Deletes `hf`'s leftover `.incomplete` copies in the job's folder.
fn clean_partials(target: &Path) {
    let d = target.join(".cache/huggingface/download");
    for e in walk(&d) {
        if e.extension().is_some_and(|x| x == "incomplete") {
            let _ = std::fs::remove_file(&e);
        }
    }
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(p),
                Ok(t) if t.is_file() => out.push(p),
                _ => {}
            }
        }
    }
    out
}

/// The bytes of the file in progress: the file itself once `hf` has put
/// it in place, else the largest `.incomplete` copy written since `since`.
fn partial_bytes(target: &Path, f: &File, since: std::time::SystemTime) -> u64 {
    if !f.path.is_empty()
        && let Ok(m) = std::fs::metadata(target.join(&f.path))
    {
        return m.len();
    }
    walk(&target.join(".cache/huggingface/download"))
        .into_iter()
        .filter(|p| p.extension().is_some_and(|x| x == "incomplete"))
        .filter_map(|p| std::fs::metadata(&p).ok())
        .filter(|m| m.modified().is_ok_and(|t| t >= since))
        .map(|m| m.len())
        .max()
        .unwrap_or(0)
        .min(if f.bytes > 0 { f.bytes } else { u64::MAX })
}

enum Ended {
    Done,
    Paused,
    Cancelled,
    Stalled,
    Failed(String),
}

fn hf_program(dir: &Director) -> PathBuf {
    dir.world
        .hf_program
        .clone()
        .unwrap_or_else(|| PathBuf::from("hf"))
}

/// The last lines `hf` wrote, in plain words.
fn failure_words(log: &str) -> String {
    let lower = log.to_lowercase();
    if lower.contains("gatedrepo") || lower.contains("401") || lower.contains("403") {
        return "Hugging Face refused the download: this model needs a sign-in, or your account hasn't been given access yet.".into();
    }
    if lower.contains("no space left") {
        return "The drive is full.".into();
    }
    if lower.contains("404") || lower.contains("entry not found") {
        return "That file isn't in the repo any more.".into();
    }
    let last = log
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("Hint:") && !l.starts_with("Warning:"))
        .unwrap_or("");
    if last.is_empty() {
        "The download stopped.".into()
    } else {
        let short: String = last.chars().take(200).collect();
        format!("The download stopped: {short}")
    }
}

/// One `hf download` of one file (or, `None`, the whole repo), watched
/// until it ends.
fn fetch(dir: &Director, id: u64, f: Option<&File>, xet_off: bool) -> Ended {
    let Some(j) = dir.downloads.get(id) else {
        return Ended::Cancelled;
    };
    let log_path = dir
        .world
        .dirs
        .state_home
        .join(format!("gimbal-ai/downloads/{id}.log"));
    if let Some(p) = log_path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let Ok(log) = std::fs::File::create(&log_path) else {
        return Ended::Failed("The download couldn't start (no log file).".into());
    };
    let mut cmd = Command::new(hf_program(dir));
    cmd.arg("download").arg(&j.repo);
    if let Some(f) = f {
        cmd.arg(&f.path);
    }
    cmd.arg("--revision")
        .arg(&j.revision)
        .arg("--local-dir")
        .arg(&j.target)
        .env("HF_HUB_DISABLE_TELEMETRY", "1")
        .env("HF_HUB_DISABLE_UPDATE_CHECK", "1")
        .env("HF_HUB_DISABLE_PROGRESS_BARS", "1")
        .env("HF_XET_HIGH_PERFORMANCE", "1")
        .env_remove("HF_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);
    if let Some(t) = dir.tool_key("huggingface", "HF_TOKEN") {
        cmd.env("HF_TOKEN", t);
    }
    if xet_off {
        cmd.env("HF_HUB_DISABLE_XET", "1");
    }
    let hub_url = hub(dir);
    if hub_url != hf::HUB {
        cmd.env("HF_ENDPOINT", &hub_url);
    }
    let since = std::time::SystemTime::now() - Duration::from_secs(2);
    let mut child: Child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            return Ended::Failed(
                "The download program (hf) isn't installed. Update Gimbal OS, then try again."
                    .into(),
            );
        }
    };
    let flag = dir.downloads.flag(id);
    let done_before: u64 = match f {
        Some(f) => j
            .files
            .iter()
            .filter(|x| x.path != f.path && already(&j.target, x))
            .map(|x| x.bytes)
            .sum(),
        None => 0,
    };
    let mut last_bytes = 0u64;
    let mut last_growth = Instant::now();
    let mut samples: std::collections::VecDeque<(Instant, u64)> = Default::default();
    loop {
        std::thread::sleep(dir.cfg.download_poll);
        match flag.load(Ordering::SeqCst) {
            PAUSE => {
                let _ = child.kill();
                let _ = child.wait();
                return Ended::Paused;
            }
            CANCEL => {
                let _ = child.kill();
                let _ = child.wait();
                return Ended::Cancelled;
            }
            _ => {}
        }
        let now_bytes = match f {
            Some(f) => partial_bytes(&j.target, f, since),
            // The whole repo: what's in place, plus the file in progress.
            None => {
                let placed: u64 = j
                    .files
                    .iter()
                    .filter(|x| already(&j.target, x))
                    .map(|x| x.bytes)
                    .sum();
                placed
                    + partial_bytes(
                        &j.target,
                        &File {
                            path: String::new(),
                            bytes: 0,
                        },
                        since,
                    )
            }
        };
        let now = Instant::now();
        if now_bytes > last_bytes {
            last_bytes = now_bytes;
            last_growth = now;
        }
        samples.push_back((now, now_bytes));
        while samples.len() > 5 {
            samples.pop_front();
        }
        let speed = match (samples.front(), samples.back()) {
            (Some((t0, b0)), Some((t1, b1))) if t1 > t0 => {
                ((b1.saturating_sub(*b0)) as f64 / (*t1 - *t0).as_secs_f64()) as u64
            }
            _ => 0,
        };
        let bytes = done_before + now_bytes;
        if let Some(j) = dir.downloads.update(id, |j| {
            j.bytes = bytes.min(j.total.max(bytes));
            j.speed = speed;
            j.eta = (speed > 0).then(|| j.total.saturating_sub(bytes) / speed);
            j.file = f.map(|f| f.path.clone());
        }) {
            emit_job(dir, "models.download.progress", &j);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let placed = match f {
                    Some(f) => already(&j.target, f),
                    None => j.files.iter().all(|x| already(&j.target, x)),
                };
                if status.success() && placed {
                    return Ended::Done;
                }
                let text = std::fs::read_to_string(&log_path).unwrap_or_default();
                return Ended::Failed(failure_words(&text));
            }
            Ok(None) => {}
            Err(_) => return Ended::Failed("The download stopped.".into()),
        }
        if now.duration_since(last_growth) > dir.cfg.stall_after {
            let _ = child.kill();
            let _ = child.wait();
            return Ended::Stalled;
        }
    }
}

fn work(dir: &Arc<Director>, id: u64) {
    let Some(j) = dir.downloads.get(id) else {
        return;
    };
    let mut xet_off = j.xet_off;
    let mut i = 0;
    // A whole-repo job is one step: `hf` fetches every file in one go.
    let steps = if j.whole { 1 } else { j.files.len() };
    let mut done_whole = j.whole && j.files.iter().all(|x| already(&j.target, x));
    while i < steps && !done_whole {
        let f = if j.whole { None } else { Some(&j.files[i]) };
        if let Some(f) = f
            && already(&j.target, f)
        {
            i += 1;
            continue;
        }
        let file_name = f.map_or_else(|| "all".to_string(), |f| f.path.clone());
        match fetch(dir, id, f, xet_off) {
            Ended::Done => {
                i += 1;
                done_whole = j.whole;
            }
            Ended::Paused => {
                let j = dir
                    .downloads
                    .update(id, |j| {
                        j.state = "paused".into();
                        j.speed = 0;
                        j.eta = None;
                        j.xet_off = xet_off;
                    })
                    .unwrap_or(j.clone());
                save(dir);
                emit_job(dir, "models.download.paused", &j);
                return;
            }
            Ended::Cancelled => {
                if let Some(j) = dir.downloads.get(id) {
                    finish_cancel(dir, &j);
                }
                return;
            }
            Ended::Stalled if !xet_off => {
                xet_off = true;
                dir.log(
                    "download-retry",
                    &[
                        ("job", id.to_string()),
                        ("file", file_name.clone()),
                        ("why", "stalled".into()),
                    ],
                );
            }
            Ended::Failed(_) if !xet_off => {
                xet_off = true;
                dir.log(
                    "download-retry",
                    &[
                        ("job", id.to_string()),
                        ("file", file_name.clone()),
                        ("why", "failed".into()),
                    ],
                );
            }
            Ended::Stalled => {
                return failed(
                    dir,
                    id,
                    "The download stopped making progress. Try again later.".into(),
                );
            }
            Ended::Failed(words) => return failed(dir, id, words),
        }
    }
    clean_partials(&j.target);
    finished(dir, id);
}

fn failed(dir: &Arc<Director>, id: u64, words: String) {
    let j = dir.downloads.update(id, |j| {
        j.state = "failed".into();
        j.message = Some(words.clone());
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

/// The download is complete: the scan finds the model, the tier's
/// starting context is set, and a quick calibration settles it (AI4b's
/// `apply`, decision 8).
fn finished(dir: &Arc<Director>, id: u64) {
    let Some(j) = dir.downloads.get(id) else {
        return;
    };
    dir.scan_blocking();
    let real = std::fs::canonicalize(&j.target).unwrap_or_else(|_| j.target.clone());
    let prefix = format!("path:{}/", real.display());
    let exact = format!("path:{}", real.display());
    let found: Vec<crate::protocol::ModelInfo> = dir
        .models()
        .into_iter()
        .filter(|m| m.key.starts_with(&prefix) || m.key == exact)
        .collect();
    let names: Vec<String> = found.iter().map(|m| m.name.clone()).collect();
    // AI9: a speech model becomes its switch's model; it has no context
    // and no calibration.
    if let Some(which) = j
        .then
        .speech
        .as_deref()
        .and_then(crate::speech::Which::parse)
    {
        let want = match which {
            crate::speech::Which::ToText => crate::model::Kind::SpeechToText,
            crate::speech::Which::Aloud => crate::model::Kind::ReadAloud,
        };
        if let Some(m) = found.iter().find(|m| m.kind == want) {
            let mut sw = json!({"model": m.name});
            if let Some(v) = &j.then.voice {
                sw["voice"] = json!(v);
            }
            let _ = dir.set_settings(&json!({"speech": {which.id(): sw}}));
        }
    }
    let chat: Vec<&String> = found
        .iter()
        .filter(|m| m.kind == crate::model::Kind::Chat)
        .map(|m| &m.name)
        .collect();
    for n in chat {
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
            j.bytes = j.total;
            j.speed = 0;
            j.eta = None;
            j.file = None;
            j.models = names.clone();
        })
        .unwrap_or(j);
    save(dir);
    dir.log(
        "download-done",
        &[
            ("job", id.to_string()),
            ("repo", j.repo.clone()),
            ("revision", j.revision.clone()),
            ("models", names.join(",")),
            ("at", now_secs().to_string()),
        ],
    );
    emit_job(dir, "models.download.done", &j);
}

/// `models.downloads`.
pub fn list(dir: &Director) -> Value {
    serde_json::to_value(dir.downloads.list()).unwrap_or_default()
}
