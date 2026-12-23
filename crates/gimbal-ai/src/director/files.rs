// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8d (AI-D23): the assistant's file tools, served only on `/mcp/gimbal`
//! to a running question (decision 5): `files_list`, `files_search`,
//! `files_read`, `files_edit` and `files_write`. No delete, move or run.
//!
//! Every call checks, in order: AI is on; the path, made absolute with its
//! symlinks followed; the never-readable list; the never-writable list;
//! read-all or an allowed folder; for a change, the folder's answer, then
//! the person (decision 6); last, the person's own file permissions. A
//! change waits for the person's answer (`assistant.approve`), keeps a copy
//! of the old file first, and is written whole. The log names each file
//! read, changed or refused, never what's in it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::assistant::{self, Answer, Job, ToolDef};
use super::{Director, Fail};
use crate::assistant::{self as guard, Access, Files, Refusal, WriteGate};

pub const READ_CHARS: usize = 20_000;
const LIST_PAGE: usize = 500;
const SEARCH_MATCHES: usize = 200;
const SEARCH_FILE_BYTES: u64 = 1 << 20;
const SEARCH_TIME: Duration = Duration::from_secs(20);
/// Undo copies kept: at most this many, and none older than 30 days.
const UNDO_KEEP: usize = 200;
const UNDO_DAYS: u64 = 30;

pub const NAMES: [&str; 5] = [
    "files_list",
    "files_search",
    "files_read",
    "files_edit",
    "files_write",
];

pub fn is_file_tool(name: &str) -> bool {
    NAMES.contains(&name)
}

fn obj(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}

/// The five tools' definitions, offered only when the person gave any
/// access (read-all, or a folder to read or change).
pub fn tools(dir: &Director) -> Vec<ToolDef> {
    if !dir.world.dirs.ai_on() || !Files::load(&dir.world.dirs.assistant_files()).any_access() {
        return Vec::new();
    }
    let path = json!({"type":"string","description":"A path: absolute, or starting with ~ for the home folder."});
    let offset = json!({"type":"integer","minimum":0,"description":"Where to carry on from, as the last answer said."});
    vec![
        ToolDef {
            name: "files_list".into(),
            description: "Lists a folder: each entry's name, kind, size and when it changed. 500 a page.".into(),
            schema: obj(json!({ "path": path, "offset": offset }), &["path"]),
        },
        ToolDef {
            name: "files_search".into(),
            description: "Finds files under a folder (the home folder if none) by name, or by text inside them (text files under 1 MB). At most 200 matches.".into(),
            schema: obj(
                json!({ "query": {"type":"string"}, "path": path,
                        "names_only": {"type":"boolean","description":"Match file names only."},
                        "offset": offset }),
                &["query"],
            ),
        },
        ToolDef {
            name: "files_read".into(),
            description: "Reads a text file, 20,000 characters at a time.".into(),
            schema: obj(json!({ "path": path, "offset": offset }), &["path"]),
        },
        ToolDef {
            name: "files_edit".into(),
            description: "Changes one part of a text file: `old` must appear exactly once and becomes `new`. The person sees the exact change and decides.".into(),
            schema: obj(
                json!({ "path": path, "old": {"type":"string"}, "new": {"type":"string"} }),
                &["path", "old", "new"],
            ),
        },
        ToolDef {
            name: "files_write".into(),
            description: "Writes a whole text file (a new one, or replacing one). The person sees the exact change and decides.".into(),
            schema: obj(json!({ "path": path, "content": {"type":"string"} }), &["path", "content"]),
        },
    ]
}

/// One call's outcome: the model's text, whether it failed, and the step
/// line the Ask page shows.
pub struct Outcome {
    pub text: String,
    pub is_error: bool,
    pub step: String,
}

fn refused(dir: &Director, job: &Job, path: &Path, r: Refusal, step: &str) -> Outcome {
    dir.log(
        "file-refused",
        &[
            ("job", job.id.clone()),
            ("path", path.display().to_string()),
            ("reason", r.id().into()),
        ],
    );
    Outcome {
        text: r.message().into(),
        is_error: true,
        step: format!(
            "{step} {}: {}",
            path.display(),
            match r {
                Refusal::NotNow => "you said not now",
                Refusal::Never => "you said never for this folder",
                _ => "not allowed",
            }
        ),
    }
}

fn failed(text: impl Into<String>, step: String) -> Outcome {
    Outcome {
        text: text.into(),
        is_error: true,
        step,
    }
}

fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

/// Runs one file tool (blocking: a change waits for the person).
pub fn call(dir: &Arc<Director>, job: &Arc<Job>, name: &str, args: &Value) -> Outcome {
    if !dir.world.dirs.ai_on() {
        return failed("AI is off.", "AI is off".into());
    }
    let files = Files::load(&dir.world.dirs.assistant_files());
    let home = dir.world.dirs.home.clone();
    let given = arg(args, "path").unwrap_or(if name == "files_search" { "~" } else { "" });
    if given.trim().is_empty() {
        return failed(format!("{name} needs a path."), format!("Used {name}"));
    }
    let path = match guard::resolve(&home, given) {
        Ok(p) => p,
        Err(e) => return failed(e, format!("Looked for {given}: not there")),
    };
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    match name {
        "files_list" => list(dir, job, &files, &path, offset),
        "files_search" => search(dir, job, &files, &path, args, offset),
        "files_read" => read(dir, job, &files, &path, offset),
        "files_edit" | "files_write" => change(dir, job, &files, &path, name, args),
        _ => failed("That tool isn't available.", format!("Used {name}")),
    }
}

fn log_use(dir: &Director, kind: &str, job: &Job, path: &Path) {
    dir.log(
        kind,
        &[
            ("job", job.id.clone()),
            ("path", path.display().to_string()),
        ],
    );
}

fn list(dir: &Director, job: &Job, files: &Files, path: &Path, offset: usize) -> Outcome {
    if let Err(r) = guard::may_read(&dir.world.dirs.home, files, path) {
        return refused(dir, job, path, r, "Looked in");
    }
    let Ok(read) = std::fs::read_dir(path) else {
        return failed(
            format!("{} isn't a folder it can open.", path.display()),
            format!("Looked in {}", path.display()),
        );
    };
    let mut entries: Vec<(String, String, u64, u64)> = Vec::new();
    let mut hidden = 0usize;
    for e in read.flatten() {
        let p = e.path();
        if guard::never_readable(&dir.world.dirs.home, files, &p) {
            hidden += 1;
            continue;
        }
        let meta = std::fs::symlink_metadata(&p).ok();
        let kind = match &meta {
            Some(m) if m.file_type().is_symlink() => "link",
            Some(m) if m.is_dir() => "folder",
            Some(_) => "file",
            None => "unknown",
        };
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        entries.push((
            e.file_name().to_string_lossy().into_owned(),
            kind.into(),
            size,
            modified,
        ));
    }
    entries.sort_by_key(|a| a.0.to_lowercase());
    let total = entries.len();
    let mut text = format!("{} ({total} entries)\n", path.display());
    for (n, kind, size, modified) in entries.iter().skip(offset).take(LIST_PAGE) {
        let when = crate::remove::utc(*modified);
        match kind.as_str() {
            "folder" => text.push_str(&format!("{n}/\tfolder\t{when}\n")),
            _ => text.push_str(&format!("{n}\t{kind}\t{size} bytes\t{when}\n")),
        }
    }
    let end = offset + LIST_PAGE;
    if end < total {
        text.push_str(&format!("[More: call files_list with offset {end}.]\n"));
    }
    if hidden > 0 {
        text.push_str(&format!(
            "[{hidden} entr{} on the secrets list not shown.]\n",
            if hidden == 1 { "y" } else { "ies" }
        ));
    }
    log_use(dir, "file-list", job, path);
    Outcome {
        text,
        is_error: false,
        step: format!("Looked in {}", path.display()),
    }
}

/// Folders a content search skips (they're big and never the answer).
const SKIP_DIRS: &[&str] = &[".git", "node_modules", ".cache", "target", ".npm", ".cargo"];

fn search(
    dir: &Director,
    job: &Job,
    files: &Files,
    root: &Path,
    args: &Value,
    offset: usize,
) -> Outcome {
    let query = arg(args, "query").unwrap_or("").trim().to_string();
    if query.is_empty() {
        return failed(
            "files_search needs something to look for.",
            format!("Searched {}", root.display()),
        );
    }
    let names_only = args
        .get("names_only")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let home = &dir.world.dirs.home;
    if let Err(r) = guard::may_read(home, files, root) {
        // Without read-all, a search may start above an allowed folder only
        // if that's how the person gave it: start at each allowed folder.
        if !(r == Refusal::NoAccess && files.folders.iter().any(|f| f.path.starts_with(root))) {
            return refused(dir, job, root, r, "Searched");
        }
    }
    let q = query.to_lowercase();
    let started = std::time::Instant::now();
    let mut found: Vec<String> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut timed_out = false;
    'walk: while let Some(d) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut children: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
        children.sort();
        for p in children {
            if started.elapsed() > SEARCH_TIME {
                timed_out = true;
                break 'walk;
            }
            if found.len() >= offset + SEARCH_MATCHES {
                break 'walk;
            }
            if guard::may_read(home, files, &p).is_err() {
                // Secrets, and (without read-all) anything outside the
                // allowed folders; folders above an allowed one are walked.
                if p.is_dir()
                    && !guard::never_readable(home, files, &p)
                    && files.folders.iter().any(|f| f.path.starts_with(&p))
                {
                    stack.push(p);
                }
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            let fname = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if meta.is_dir() {
                if fname.to_lowercase().contains(&q) {
                    found.push(format!("{}/", p.display()));
                }
                if !(SKIP_DIRS.contains(&fname.as_str())
                    || p.starts_with("/nix/store") && !root.starts_with("/nix/store"))
                {
                    stack.push(p);
                }
                continue;
            }
            if fname.to_lowercase().contains(&q) {
                found.push(p.display().to_string());
                continue;
            }
            if names_only || !meta.is_file() || meta.len() > SEARCH_FILE_BYTES {
                continue;
            }
            let Ok(bytes) = std::fs::read(&p) else {
                continue;
            };
            if !guard::looks_like_text(&bytes) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            for (n, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(&q) {
                    let shown: String = line.trim().chars().take(200).collect();
                    found.push(format!("{}:{}: {shown}", p.display(), n + 1));
                    if found.len() >= offset + SEARCH_MATCHES {
                        break;
                    }
                }
            }
        }
    }
    let page: Vec<&String> = found.iter().skip(offset).take(SEARCH_MATCHES).collect();
    let mut text = if page.is_empty() {
        format!("Nothing under {} matches “{query}”.", root.display())
    } else {
        page.iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    if found.len() >= offset + SEARCH_MATCHES {
        text.push_str(&format!(
            "\n[More matches: call files_search with offset {}.]",
            offset + SEARCH_MATCHES
        ));
    }
    if timed_out {
        text.push_str("\n[The search stopped after 20 seconds: look in a smaller folder.]");
    }
    log_use(dir, "file-search", job, root);
    Outcome {
        text,
        is_error: false,
        step: format!("Searched {} for “{query}”", root.display()),
    }
}

fn read(dir: &Director, job: &Job, files: &Files, path: &Path, offset: usize) -> Outcome {
    if let Err(r) = guard::may_read(&dir.world.dirs.home, files, path) {
        return refused(dir, job, path, r, "Read");
    }
    if path.is_dir() {
        return failed(
            format!("{} is a folder: use files_list.", path.display()),
            format!("Read {}", path.display()),
        );
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            return refused(dir, job, path, Refusal::Permission, "Read");
        }
        Err(_) => {
            return failed(
                format!("{} can't be read.", path.display()),
                format!("Read {}", path.display()),
            );
        }
    };
    if !guard::looks_like_text(&bytes) {
        log_use(dir, "file-read", job, path);
        return failed(
            format!(
                "{} is {} ({} bytes), not text: it can't be read here.",
                path.display(),
                guard::kind_of(path, &bytes),
                bytes.len()
            ),
            format!("Read {}", path.display()),
        );
    }
    let text = String::from_utf8_lossy(&bytes);
    let total = text.chars().count();
    let chunk: String = text.chars().skip(offset).take(READ_CHARS).collect();
    let end = (offset + chunk.chars().count()).min(total);
    let mut out = chunk;
    if end < total {
        out.push_str(&format!(
            "\n\n[Stopped at character {end} of {total}. Call files_read with offset {end} to continue.]"
        ));
    }
    log_use(dir, "file-read", job, path);
    Outcome {
        text: out,
        is_error: false,
        step: format!("Read {}", path.display()),
    }
}

fn change(
    dir: &Arc<Director>,
    job: &Arc<Job>,
    files: &Files,
    path: &Path,
    name: &str,
    args: &Value,
) -> Outcome {
    let step_word = "Change";
    match guard::write_gate(&dir.world.dirs, files, path) {
        WriteGate::Refused(r) => return refused(dir, job, path, r, step_word),
        WriteGate::Allowed | WriteGate::Ask => {}
    }
    if let Some(r) = guard::permission_refusal(path) {
        return refused(dir, job, path, r, step_word);
    }
    if path.is_dir() {
        return failed(
            format!("{} is a folder.", path.display()),
            format!("Change {}", path.display()),
        );
    }
    let existed = path.exists();
    let old_bytes = if existed {
        match std::fs::read(path) {
            Ok(b) => b,
            Err(_) => return refused(dir, job, path, Refusal::Permission, step_word),
        }
    } else {
        Vec::new()
    };
    if existed && !guard::looks_like_text(&old_bytes) {
        return failed(
            format!(
                "{} isn't a text file, so it isn't changed here.",
                path.display()
            ),
            format!("Change {}", path.display()),
        );
    }
    let old = String::from_utf8_lossy(&old_bytes).into_owned();
    let new = if name == "files_edit" {
        if !existed {
            return failed(
                format!(
                    "{} doesn't exist: use files_write for a new file.",
                    path.display()
                ),
                format!("Change {}", path.display()),
            );
        }
        let (Some(o), Some(n)) = (arg(args, "old"), arg(args, "new")) else {
            return failed(
                "files_edit needs old and new.",
                format!("Change {}", path.display()),
            );
        };
        if o.is_empty() {
            return failed(
                "files_edit's old can't be empty.",
                format!("Change {}", path.display()),
            );
        }
        match old.matches(o).count() {
            1 => old.replacen(o, n, 1),
            0 => {
                return failed(
                    "That text isn't in the file. Read it again and copy the exact lines.",
                    format!("Change {}", path.display()),
                );
            }
            k => {
                return failed(
                    format!("That text is in the file {k} times: include more lines so it's once."),
                    format!("Change {}", path.display()),
                );
            }
        }
    } else {
        match arg(args, "content") {
            Some(c) => c.to_string(),
            None => {
                return failed(
                    "files_write needs the content.",
                    format!("Change {}", path.display()),
                );
            }
        }
    };
    if new == old && existed {
        return Outcome {
            text: "That's what the file already says: nothing to change.".into(),
            is_error: false,
            step: format!("Change {}: nothing to change", path.display()),
        };
    }
    let answer = match guard::write_gate(&dir.world.dirs, files, path) {
        WriteGate::Allowed => "ahead",
        _ => {
            let diff = guard::unified_diff(path, &old, &new);
            match ask(dir, job, path, &diff, !existed) {
                Answer::Once => "once",
                Answer::Always(folder) => {
                    let _ = Files::update(&dir.world.dirs.assistant_files(), |f| {
                        f.set_folder(&folder, Access::Write)
                    });
                    "always"
                }
                Answer::NotNow => return refused(dir, job, path, Refusal::NotNow, step_word),
                Answer::Never(folder) => {
                    let _ = Files::update(&dir.world.dirs.assistant_files(), |f| {
                        f.set_folder(&folder, Access::Never)
                    });
                    return refused(dir, job, path, Refusal::Never, step_word);
                }
            }
        }
    };
    // The question can wait for minutes, and the file may be open in an
    // editor: what the person said yes to was a change to that text.
    if !still_as_shown(path, existed.then_some(&old_bytes)) {
        return failed(
            format!(
                "{} changed after you read it (the person may have edited it), so nothing was written. Read it again, then make the change to what it says now.",
                path.display()
            ),
            format!(
                "Didn't change {}: it was changed by something else meanwhile",
                path.display()
            ),
        );
    }
    let undo = match keep_old(dir, path, existed, &old_bytes, &new) {
        Ok(id) => id,
        Err(e) => return failed(e, format!("Change {}", path.display())),
    };
    if let Err(e) = write_file(path, new.as_bytes()) {
        return failed(
            format!("{} couldn't be written: {e}", path.display()),
            format!("Change {}", path.display()),
        );
    }
    dir.log(
        "file-write",
        &[
            ("job", job.id.clone()),
            ("path", path.display().to_string()),
            ("answer", answer.into()),
            ("undo", undo.clone()),
        ],
    );
    Outcome {
        text: format!(
            "{} {}. The person can undo it from the assistant's log.",
            if existed { "Changed" } else { "Made" },
            path.display()
        ),
        is_error: false,
        step: format!("Changed {}", path.display()),
    }
}

/// The file still has these bytes (`None`: there's still no file), and the
/// path still leads to it rather than through a link put there since.
fn still_as_shown(path: &Path, shown: Option<&Vec<u8>>) -> bool {
    match shown {
        Some(b) => {
            std::fs::canonicalize(path).is_ok_and(|p| p == path)
                && std::fs::read(path).is_ok_and(|now| now == *b)
        }
        None => std::fs::symlink_metadata(path).is_err(),
    }
}

/// Holds the change until the person answers on the Ask page (decision 6):
/// at most `approve_wait`, then it's Not now. A stopped question is Not now.
fn ask(dir: &Arc<Director>, job: &Arc<Job>, path: &Path, diff: &str, new: bool) -> Answer {
    let (ask, rx) = dir.assistant.pending(&job.id, path);
    let folder = path.parent().unwrap_or(Path::new("/"));
    dir.emit(json!({
        "event": "assistant.approve", "id": job.id, "job": job.id, "ask": ask,
        "path": path.display().to_string(), "folder": folder.display().to_string(),
        "home": dir.world.dirs.home.display().to_string(),
        "diff": diff, "new": new,
    }));
    assistant::step(
        dir,
        job,
        &format!("Asked before changing {}", path.display()),
    );
    let wait = dir.cfg.approve_wait;
    let started = std::time::Instant::now();
    let answer = loop {
        if job.is_stopped() {
            break Answer::NotNow;
        }
        let left = wait.saturating_sub(started.elapsed());
        if left.is_zero() {
            break Answer::NotNow;
        }
        match rx.recv_timeout(left.min(Duration::from_millis(250))) {
            Ok(a) => break a,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break Answer::NotNow,
        }
    };
    dir.assistant.forget_ask(&ask);
    dir.emit(json!({ "event": "assistant.answered", "id": job.id, "job": job.id, "ask": ask }));
    answer
}

// ------------------------------------------------------------------ undo

/// FNV-1a: enough to tell whether a file changed since the assistant wrote
/// it.
fn fingerprint(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Keeps the old file before a change: `undo/<id>/old` and `meta.json`
/// (the path, its mode, whether it existed, the new content's fingerprint).
fn keep_old(
    dir: &Director,
    path: &Path,
    existed: bool,
    old: &[u8],
    new: &str,
) -> Result<String, String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let root = dir.world.dirs.assistant_undo();
    let id = format!("{}-{}", now_secs(), dir.assistant.next_id());
    let d = root.join(&id);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&d)
        .map_err(|_| "Couldn't keep a copy of the old file, so nothing was changed.".to_string())?;
    let mode = std::fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o7777)
        .unwrap_or(0o644);
    if existed {
        std::fs::write(d.join("old"), old).map_err(|_| {
            "Couldn't keep a copy of the old file, so nothing was changed.".to_string()
        })?;
        let _ = std::fs::set_permissions(d.join("old"), std::fs::Permissions::from_mode(0o600));
    }
    let meta = json!({ "path": path.display().to_string(), "existed": existed, "mode": mode,
                       "after": fingerprint(new.as_bytes()), "time": now_secs() });
    std::fs::write(d.join("meta.json"), meta.to_string())
        .map_err(|_| "Couldn't keep a copy of the old file, so nothing was changed.".to_string())?;
    prune_undo(&root);
    Ok(id)
}

fn prune_undo(root: &Path) {
    let Ok(read) = std::fs::read_dir(root) else {
        return;
    };
    let mut all: Vec<(u64, PathBuf)> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let t: u64 = name.split('-').next()?.parse().ok()?;
            Some((t, e.path()))
        })
        .collect();
    all.sort();
    let cutoff = now_secs().saturating_sub(UNDO_DAYS * 86_400);
    let extra = all.len().saturating_sub(UNDO_KEEP);
    for (i, (t, p)) in all.iter().enumerate() {
        if i < extra || *t < cutoff {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

/// Writes a file whole, keeping its mode: a temporary file beside it, then
/// a rename; in place if the folder doesn't allow a new file.
fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o7777)
        .ok();
    let dir = path.parent().unwrap_or(Path::new("/"));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.gimbal-{}.tmp", std::process::id()));
    match std::fs::write(&tmp, bytes) {
        Ok(()) => {
            if let Some(m) = mode {
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(m));
            }
            std::fs::rename(&tmp, path).inspect_err(|_| {
                let _ = std::fs::remove_file(&tmp);
            })
        }
        Err(_) => std::fs::write(path, bytes),
    }
}

/// `assistant.undo {undo, force}`: puts the old file back (or removes a
/// file the assistant made). A file changed since needs `force`, which the
/// page sends only after asking.
pub fn undo(dir: &Director, params: &Value) -> Result<Value, Fail> {
    use std::os::unix::fs::PermissionsExt;
    let bad = |m: &str| Fail::new(400, "assistant", m.to_string());
    let id = params
        .get("undo")
        .and_then(Value::as_str)
        .filter(|i| !i.is_empty() && !i.contains('/') && !i.contains(".."))
        .ok_or_else(|| bad("assistant.undo needs the change's undo id."))?;
    let force = params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let d = dir.world.dirs.assistant_undo().join(id);
    let meta: Value = std::fs::read_to_string(d.join("meta.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .ok_or_else(|| bad("That change can't be undone any more."))?;
    let path = PathBuf::from(meta.get("path").and_then(Value::as_str).unwrap_or(""));
    if !path.is_absolute() {
        return Err(bad("That change can't be undone any more."));
    }
    let existed = meta.get("existed").and_then(Value::as_bool).unwrap_or(true);
    let after = meta.get("after").and_then(Value::as_str).unwrap_or("");
    let now = std::fs::read(&path).ok();
    let changed_since = match &now {
        Some(b) => fingerprint(b) != after,
        None => true,
    };
    if changed_since && !force {
        return Ok(json!({ "undone": false, "changed_since": true,
                          "path": path.display().to_string() }));
    }
    if existed {
        let old = std::fs::read(d.join("old")).map_err(|_| bad("The old copy is gone."))?;
        write_file(&path, &old).map_err(|e| bad(&format!("Couldn't put it back: {e}")))?;
        if let Some(m) = meta.get("mode").and_then(Value::as_u64) {
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(m as u32));
        }
    } else if now.is_some() {
        std::fs::remove_file(&path).map_err(|e| bad(&format!("Couldn't remove it: {e}")))?;
    }
    let _ = std::fs::remove_dir_all(&d);
    dir.log(
        "file-undo",
        &[
            ("path", path.display().to_string()),
            ("undo", id.to_string()),
        ],
    );
    Ok(json!({ "undone": true, "path": path.display().to_string() }))
}

/// `assistant.log`: the last 200 file lines, newest first, as data for the
/// Files part (reads, searches, lists, changes with their undo id, refusals,
/// undos).
pub fn log_lines(dir: &Director) -> Value {
    let path = dir.world.dirs.log();
    let mut old = path.as_os_str().to_owned();
    old.push(".1");
    let mut lines: Vec<Value> = Vec::new();
    for p in [PathBuf::from(old), path] {
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        for line in text.lines() {
            let mut parts = line.split('\t');
            let (Some(time), Some("event"), Some(kind)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if !kind.starts_with("file-") {
                continue;
            }
            let mut v = json!({ "time": time, "kind": kind });
            for f in parts {
                if let Some((k, val)) = f.split_once('=') {
                    v[k] = json!(val);
                }
            }
            lines.push(v);
        }
    }
    let undone: std::collections::BTreeSet<String> = lines
        .iter()
        .filter(|l| l["kind"] == "file-undo")
        .filter_map(|l| l.get("undo").and_then(Value::as_str).map(str::to_string))
        .collect();
    for l in &mut lines {
        if l["kind"] == "file-write"
            && let Some(u) = l.get("undo").and_then(Value::as_str)
        {
            let can = !undone.contains(u) && dir.world.dirs.assistant_undo().join(u).is_dir();
            l["can_undo"] = json!(can);
        }
    }
    lines.reverse();
    lines.truncate(200);
    json!({ "lines": lines })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_tell_changes_apart() {
        assert_eq!(fingerprint(b"a"), fingerprint(b"a"));
        assert_ne!(fingerprint(b"a"), fingerprint(b"b"));
    }

    #[test]
    fn writing_keeps_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("gimbal-ai8d-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let f = root.join("run.sh");
        std::fs::write(&f, "old").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o750)).unwrap();
        write_file(&f, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o750
        );
        assert_eq!(
            std::fs::read_dir(&root).unwrap().count(),
            1,
            "no temporary left"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
