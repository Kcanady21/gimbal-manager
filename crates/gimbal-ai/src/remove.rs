// SPDX-License-Identifier: GPL-3.0-or-later
//! Removing a model (AI-D9): the plan the dialog shows (every file or
//! folder that goes, the total, what stays and why), the checks before, the
//! delete itself and the log.
//!
//! Plain files (llama.cpp, vLLM, LM Studio, models folders, the Hugging
//! Face cache): exactly the files listed go, never a folder the person
//! chose, never through a symlink out of the model's folder. A Hugging Face
//! cache repo goes as its whole `models--owner--repo` folder.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::engines::Removed;
use crate::model::{EngineId, Format, Model};
use crate::quant::size_words;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub path: PathBuf,
    pub bytes: u64,
}

/// A part of a folder a plan deletes, in words (AI8e F5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The plan's item it's in.
    pub under: PathBuf,
    pub words: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Gimbal deletes the files listed.
    Files,
    /// The engine removes it (its registration too).
    Engine(EngineId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub name: String,
    pub items: Vec<Item>,
    pub total: u64,
    /// What stays and why, in words.
    pub keeps: Vec<String>,
    pub how: How,
    /// The files are in the home folder's hourly snapshots: the space comes
    /// back as those expire.
    pub later: bool,
    /// What each folder holds, in words (AI8e F5; Maya's plans).
    pub parts: Vec<Part>,
    /// An item's own words ("its log"), by its path.
    pub item_words: Vec<(PathBuf, String)>,
    /// What else goes, in words, with no path of its own.
    pub also: Vec<String>,
    /// Everything downloaded with the model goes: the heading says so.
    pub whole: bool,
}

impl Plan {
    /// "3 files and folders, 19 GB".
    pub fn count_line(&self) -> String {
        let n = self.items.len();
        let what = if n == 1 {
            "1 file or folder".to_string()
        } else {
            format!("{n} files and folders")
        };
        format!("{what}, {}", size_words(self.total))
    }
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

/// The size of a file (a link counts nothing) or a folder.
fn bytes_of(p: &Path) -> u64 {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => crate::scan::folder_size(p),
        Ok(m) if m.file_type().is_symlink() => 0,
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

/// What a model's folder holds, one level down, in words with sizes (AI8e
/// F5): the model's weights, Maya's prepared copy, the picture reader;
/// everything else together as "other files". Largest first; parts of
/// no size are left out.
pub fn folder_parts(dir: &Path) -> Vec<Part> {
    const WEIGHTS: [&str; 5] = ["fitq", "gguf", "safetensors", "bin", "exl3"];
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let ext_of = |p: &Path| {
        p.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let has_weights = |d: &Path| {
        std::fs::read_dir(d).is_ok_and(|rd| {
            rd.flatten()
                .any(|e| WEIGHTS.contains(&ext_of(&e.path()).as_str()))
        })
    };
    let mut named: Vec<Part> = Vec::new();
    let mut other = 0u64;
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let bytes = bytes_of(&path);
        let is_dir = path.is_dir();
        let lower = name.to_ascii_lowercase();
        let words = if name.starts_with('.') {
            None
        } else if !is_dir && lower.contains("mmproj") {
            Some("its picture reader".to_string())
        } else if is_dir && lower.starts_with("maya-") {
            Some("Maya's prepared copy of it".to_string())
        } else if (is_dir && has_weights(&path))
            || (!is_dir && WEIGHTS.contains(&ext_of(&path).as_str()))
        {
            Some(format!("the model ({name})"))
        } else {
            None
        };
        match words {
            Some(words) => named.push(Part {
                under: dir.to_path_buf(),
                words,
                bytes,
            }),
            None => other += bytes,
        }
    }
    named.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.words.cmp(&b.words)));
    if other > 0 {
        named.push(Part {
            under: dir.to_path_buf(),
            words: "other files".into(),
            bytes: other,
        });
    }
    named.retain(|p| p.bytes > 0);
    named
}

/// The plan for a model that's plain files. `all` is every model listed
/// (a projector another model uses stays); `chosen` the folders the person
/// chose or added, and the engines' stores (never deleted themselves).
pub fn files_plan(model: &Model, all: &[Model], chosen: &[PathBuf]) -> Result<Plan, String> {
    if model.offline {
        return Err("It's on a drive that isn't connected.".into());
    }
    let root = real(&model.found_in);
    let chosen: Vec<PathBuf> = chosen.iter().map(|c| real(c)).collect();
    let mut items: Vec<Item> = Vec::new();
    let mut keeps: Vec<String> = Vec::new();
    let others: Vec<&Model> = all.iter().filter(|m| m.key != model.key).collect();

    if let Some(repo) = &model.hf_repo {
        let shared = others.iter().any(|m| m.hf_repo.as_ref() == Some(repo));
        if !shared {
            items.push(Item {
                path: repo.clone(),
                bytes: crate::scan::folder_size(repo),
            });
        } else {
            // Another model is in the same repo: only this one's links and
            // the blobs no other link uses.
            let theirs: Vec<PathBuf> = others
                .iter()
                .filter(|m| m.hf_repo.as_ref() == Some(repo))
                .flat_map(|m| m.files.iter().map(|f| real(f)))
                .collect();
            for f in &model.files {
                let blob = real(f);
                items.push(Item {
                    path: f.clone(),
                    bytes: 0,
                });
                if theirs.contains(&blob) {
                    keeps.push(format!(
                        "{} stays: another model in the same download uses it.",
                        file_name(f)
                    ));
                } else if blob.starts_with(real(repo)) {
                    items.push(Item {
                        bytes: bytes_of(&blob),
                        path: blob,
                    });
                }
            }
        }
    } else if model.format == Format::Safetensors {
        let dir = real(&model.main);
        if chosen.contains(&dir) || dir == root {
            return Err("Its files are directly in a folder you chose, so Gimbal won't delete that folder. Delete the files by hand if you no longer want them.".into());
        }
        items.push(Item {
            path: model.main.clone(),
            bytes: model.size,
        });
    } else {
        let folder = real(&model.folder);
        let theirs: Vec<PathBuf> = others
            .iter()
            .flat_map(|m| m.files.iter().map(|f| real(f)))
            .collect();
        for f in &model.files {
            let meta = std::fs::symlink_metadata(f).map_err(|e| format!("{}: {e}", f.display()))?;
            if meta.file_type().is_symlink() {
                let target = real(f);
                let inside = target.starts_with(&folder);
                items.push(Item {
                    path: f.clone(),
                    bytes: 0,
                });
                if !inside {
                    keeps.push(format!(
                        "{} is a link to {}. Only the link goes; the file it points to stays.",
                        file_name(f),
                        target.display()
                    ));
                }
                continue;
            }
            if theirs.contains(&real(f)) {
                keeps.push(format!(
                    "{} stays: another model beside it uses it too.",
                    file_name(f)
                ));
                continue;
            }
            if meta.nlink() > 1 {
                keeps.push(format!(
                    "{} has another link elsewhere, so its space comes back only when that goes too.",
                    file_name(f)
                ));
            }
            items.push(Item {
                path: f.clone(),
                bytes: meta.len(),
            });
        }
    }
    // Never a chosen folder, never the folder it was found in, never
    // anything outside it.
    for it in &items {
        let parent = it.path.parent().map(real).unwrap_or_default();
        let p = parent.join(it.path.file_name().unwrap_or_default());
        if p == root || chosen.contains(&p) || !p.starts_with(&root) {
            return Err(format!(
                "{} is outside the model's own files, so Gimbal won't delete it.",
                it.path.display()
            ));
        }
    }
    let total = items.iter().map(|i| i.bytes).sum();
    Ok(Plan {
        name: model.name.clone(),
        items,
        total,
        keeps,
        how: How::Files,
        later: false,
        parts: Vec::new(),
        item_words: Vec::new(),
        also: Vec::new(),
        whole: false,
    })
}

/// A Btrfs subvolume's root has inode 256.
fn own_subvolume(dir: &Path) -> bool {
    const BTRFS: i64 = 0x9123_683e;
    let Ok(m) = std::fs::metadata(dir) else {
        return false;
    };
    m.is_dir() && m.ino() == 256 && rustix::fs::statfs(dir).is_ok_and(|s| s.f_type == BTRFS)
}

/// Whether `path` is in the home folder's hourly snapshots: in `home`, and
/// not in a subvolume of its own (the snapshots skip those).
pub fn in_home_snapshots(path: &Path, home: &Path) -> bool {
    let path = real(path);
    let home = real(home);
    if !path.starts_with(&home) || path == home {
        return false;
    }
    let mut cur = Some(path.as_path());
    while let Some(c) = cur {
        if c == home {
            return true;
        }
        if own_subvolume(c) {
            return false;
        }
        cur = c.parent();
    }
    true
}

/// Sets the plan's snapshot line: only when the home folder has hourly
/// snapshots (Storage's facts) and something listed is in them.
pub fn mark_later(plan: &mut Plan, home: &Path, home_snapshots: bool) {
    plan.later = home_snapshots && plan.items.iter().any(|i| in_home_snapshots(&i.path, home));
}

/// Why the files can't be deleted, in plain words, or Ok.
pub fn check(plan: &Plan) -> Result<(), String> {
    for it in &plan.items {
        let parent = it.path.parent().unwrap_or(Path::new("/"));
        if let Ok(s) = rustix::fs::statvfs(parent)
            && s.f_flag.contains(rustix::fs::StatVfsMountFlags::RDONLY)
        {
            return Err("It's on a drive that's read-only, so it can't be deleted.".into());
        }
        if rustix::fs::access(parent, rustix::fs::Access::WRITE_OK).is_err() {
            return Err(format!("You can't delete files in {}.", parent.display()));
        }
    }
    Ok(())
}

/// Deletes exactly the plan's items: a folder with what's in it, a link as
/// a link. What failed comes back with the reason; nothing else is tried
/// on its behalf.
pub fn delete(plan: &Plan) -> (Removed, Vec<(PathBuf, String)>) {
    let mut done = Removed::default();
    let mut failed = Vec::new();
    for it in &plan.items {
        let r = match std::fs::symlink_metadata(&it.path) {
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(&it.path),
            Ok(_) => std::fs::remove_file(&it.path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        match r {
            Ok(()) => {
                done.gone.push((it.path.clone(), it.bytes));
                done.freed += it.bytes;
            }
            Err(e) => failed.push((it.path.clone(), e.to_string())),
        }
    }
    (done, failed)
}

/// "2026-12-12T21:40:05Z" for a time in seconds since 1970.
pub fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// One line per thing removed in `~/.local/state/gimbal-ai/log`: when,
/// what, where, how big. Nothing else.
pub fn log(log_path: &Path, model: &str, removed: &Removed) {
    use std::io::Write;
    if let Some(d) = log_path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        for (path, bytes) in &removed.gone {
            let _ = writeln!(
                f,
                "{}\tremoved\t{model}\t{}\t{bytes}",
                utc(now),
                path.display()
            );
        }
        if removed.gone.is_empty() {
            let _ = writeln!(f, "{}\tremoved\t{model}\t-\t{}", utc(now), removed.freed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gguf::test_file;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gimbal-ai-rm-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn exactly_the_listed_files_go_and_the_chosen_folder_stays() {
        let root = scratch("exact");
        let dir = root.join("Qwen");
        put(
            &dir.join("Qwen-Q4_K_M.gguf"),
            &test_file::model("Q4", "qwen3", 15, 4096, 100),
        );
        put(
            &dir.join("Qwen-Q8_0.gguf"),
            &test_file::model("Q8", "qwen3", 7, 4096, 100),
        );
        put(
            &dir.join("mmproj-F16.gguf"),
            &test_file::model("p", "clip", 1, 0, 50),
        );
        put(&dir.join("notes.txt"), b"mine");
        let all = crate::scan::folder(&root);
        assert_eq!(all.len(), 2);
        let q4 = all.iter().find(|m| m.name == "Q4").unwrap();
        let plan = files_plan(q4, &all, std::slice::from_ref(&root)).unwrap();
        let listed: Vec<String> = plan.items.iter().map(|i| file_name(&i.path)).collect();
        assert_eq!(listed, ["Qwen-Q4_K_M.gguf"], "the projector is Q8's too");
        assert!(plan.keeps[0].contains("mmproj-F16.gguf stays"));
        let (done, failed) = delete(&plan);
        assert!(failed.is_empty());
        assert_eq!(done.gone.len(), 1);
        assert!(!dir.join("Qwen-Q4_K_M.gguf").exists());
        for stays in ["Qwen-Q8_0.gguf", "mmproj-F16.gguf", "notes.txt"] {
            assert!(dir.join(stays).exists(), "{stays}");
        }
        assert!(root.is_dir());
        // Alone now, Q8 takes the projector with it.
        let all = crate::scan::folder(&root);
        let plan = files_plan(&all[0], &all, std::slice::from_ref(&root)).unwrap();
        assert_eq!(plan.items.len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_symlink_out_of_the_folder_is_never_followed() {
        let root = scratch("link");
        let outside = scratch("link-target");
        put(
            &outside.join("Real-Q4_K_M.gguf"),
            &test_file::model("Real", "llama", 15, 4096, 100),
        );
        std::fs::create_dir_all(root.join("m")).unwrap();
        std::os::unix::fs::symlink(
            outside.join("Real-Q4_K_M.gguf"),
            root.join("m/Real-Q4_K_M.gguf"),
        )
        .unwrap();
        let all = crate::scan::folder(&root);
        let plan = files_plan(&all[0], &all, std::slice::from_ref(&root)).unwrap();
        assert_eq!(plan.total, 0);
        assert!(plan.keeps[0].contains("Only the link goes"));
        let _ = delete(&plan);
        assert!(!root.join("m/Real-Q4_K_M.gguf").exists());
        assert!(outside.join("Real-Q4_K_M.gguf").exists(), "the file stays");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn a_hugging_face_repo_goes_whole_and_a_chosen_safetensors_folder_never() {
        let hub = scratch("hub");
        let repo = hub.join("models--o--r");
        put(
            &repo.join("blobs/b1"),
            &test_file::model("R", "llama", 15, 4096, 100),
        );
        std::fs::create_dir_all(repo.join("snapshots/s")).unwrap();
        std::os::unix::fs::symlink("../../blobs/b1", repo.join("snapshots/s/R-Q4_K_M.gguf"))
            .unwrap();
        let all = crate::scan::hf_cache(&hub);
        let plan = files_plan(&all[0], &all, &[]).unwrap();
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].path, repo);
        let _ = delete(&plan);
        assert!(!repo.exists() && hub.exists());

        let chosen = scratch("st");
        put(&chosen.join("config.json"), b"{}");
        put(&chosen.join("model.safetensors"), &[0; 10]);
        let all = crate::scan::folder(&chosen);
        assert!(files_plan(&all[0], &all, std::slice::from_ref(&chosen)).is_err());
        let _ = std::fs::remove_dir_all(&hub);
        let _ = std::fs::remove_dir_all(&chosen);
    }

    #[test]
    fn a_maya_folders_parts_in_words() {
        let home = scratch("parts");
        let d = home.join("Maya-models/Qwen4-35B-A3B");
        put(&d.join("Qwen4-35B-A3B-FITQ-4.0bpw/model.fitq"), &[0; 64]);
        put(&d.join("Qwen4-35B-A3B-FITQ-4.0bpw/tokenizer.json"), &[0; 4]);
        put(&d.join("maya-qwen4moe/tokenizer/t"), &[0; 16]);
        put(&d.join("mmproj-F16.gguf"), &[0; 32]);
        put(&d.join(".maya-verified.json"), &[0; 2]);
        put(&d.join("README.md"), &[0; 3]);
        let parts = folder_parts(&d);
        let words: Vec<(&str, u64)> = parts.iter().map(|p| (p.words.as_str(), p.bytes)).collect();
        assert_eq!(
            words,
            [
                ("the model (Qwen4-35B-A3B-FITQ-4.0bpw)", 68),
                ("its picture reader", 32),
                ("Maya's prepared copy of it", 16),
                ("other files", 5),
            ]
        );
        assert!(parts.iter().all(|p| p.under == d));
        assert!(folder_parts(&home.join("nope")).is_empty());
    }

    #[test]
    fn the_snapshot_line_only_for_files_in_the_home_folders_snapshots() {
        let home = scratch("home");
        put(&home.join("Models/a.gguf"), b"x");
        let mut plan = Plan {
            name: "a".into(),
            items: vec![Item {
                path: home.join("Models/a.gguf"),
                bytes: 1,
            }],
            total: 1,
            keeps: vec![],
            how: How::Files,
            later: false,
            parts: Vec::new(),
            item_words: Vec::new(),
            also: Vec::new(),
            whole: false,
        };
        mark_later(&mut plan, &home, true);
        assert!(plan.later, "a plain folder in the home folder");
        mark_later(&mut plan, &home, false);
        assert!(!plan.later, "no snapshots: no line");
        let elsewhere = scratch("elsewhere");
        put(&elsewhere.join("b.gguf"), b"x");
        plan.items[0].path = elsewhere.join("b.gguf");
        mark_later(&mut plan, &home, true);
        assert!(!plan.later, "outside the home folder");
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&elsewhere);
    }

    #[test]
    fn times_and_the_log() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(1_797_111_724), "2026-12-12T21:42:04Z");
        let root = scratch("log");
        let log_path = root.join("gimbal-ai/log");
        log(
            &log_path,
            "Qwen3 8B",
            &Removed {
                gone: vec![(PathBuf::from("/m/q.gguf"), 5)],
                freed: 5,
            },
        );
        let text = std::fs::read_to_string(&log_path).unwrap();
        assert!(
            text.ends_with("\tremoved\tQwen3 8B\t/m/q.gguf\t5\n"),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
