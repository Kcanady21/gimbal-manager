// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding models in folders (AI2, T2): GGUF files (one file, or a split
//! set as one model), safetensors folders, and the Hugging Face cache's
//! repos. Walked to a fixed depth, hidden folders skipped, symlinked
//! folders never followed, nothing hashed, only GGUF headers read.

use std::collections::{BTreeMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::gguf;
use crate::model::{Format, Model, Problem};
use crate::quant;

/// How deep a folder is walked.
pub const DEPTH: usize = 6;

/// A file's identity: device and inode, so hard links and symlinks to one
/// file are one model.
pub type Ident = (u64, u64);

pub fn ident(path: &Path) -> Option<Ident> {
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

/// A projector or a drafter: it counts with the model beside it.
pub fn companion(file_name: &str) -> bool {
    let n = file_name.to_lowercase();
    n.contains("mmproj") || n.contains("draft") || n.contains("dflash")
}

fn hidden(name: &str) -> bool {
    name.starts_with('.')
}

struct Entry {
    name: String,
    path: PathBuf,
    size: u64,
}

/// A folder's files (symlinks followed for files only) and subfolders (real
/// folders only).
fn read_dir(dir: &Path) -> (Vec<Entry>, Vec<PathBuf>) {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (files, dirs);
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        if ft.is_dir() {
            if !hidden(&name) {
                dirs.push(path);
            }
        } else if let Ok(m) = std::fs::metadata(&path)
            && m.is_file()
        {
            files.push(Entry {
                name,
                path,
                size: m.len(),
            });
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    dirs.sort();
    (files, dirs)
}

/// The total size of a folder's files, each file once.
pub fn folder_size(dir: &Path) -> u64 {
    let mut seen = HashSet::new();
    let mut total = 0;
    fn walk(d: &Path, seen: &mut HashSet<Ident>, total: &mut u64, depth: usize) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth > 0 {
                    walk(&e.path(), seen, total, depth - 1);
                }
            } else if let Ok(m) = std::fs::metadata(e.path())
                && m.is_file()
                && seen.insert((m.dev(), m.ino()))
            {
                *total += m.len();
            }
        }
    }
    walk(dir, &mut seen, &mut total, 12);
    total
}

fn base_model(folder: &Path, found_in: &Path, main: &Path, format: Format) -> Model {
    Model {
        key: format!(
            "path:{}",
            std::fs::canonicalize(main)
                .unwrap_or_else(|_| main.to_path_buf())
                .display()
        ),
        name: String::new(),
        format,
        folder: folder.to_path_buf(),
        main: main.to_path_buf(),
        files: vec![main.to_path_buf()],
        size: 0,
        bits: None,
        quant: None,
        context: None,
        trained_context: None,
        engines: Vec::new(),
        registered: Vec::new(),
        loaded: false,
        problem: None,
        drive: None,
        found_in: found_in.to_path_buf(),
        hf_repo: None,
        offline: false,
        aliases: Vec::new(),
    }
}

/// Fills a GGUF model's name, bits and context from its header and file
/// name.
fn describe_gguf(m: &mut Model, file_name: &str) {
    let tag = quant::tag_in(file_name);
    match gguf::read(&m.main) {
        Ok(h) => {
            m.name = h
                .name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| quant::clean_name(file_name));
            m.bits = h
                .file_type
                .and_then(quant::bits_of_file_type)
                .or(tag.as_ref().map(|t| t.1));
            m.trained_context = h.context_length;
        }
        Err(_) => {
            m.name = quant::clean_name(file_name);
            m.bits = tag.as_ref().map(|t| t.1);
            m.problem = Some(Problem::Unreadable);
        }
    }
    m.quant = tag.map(|t| t.0);
}

/// The GGUF models among one folder's files.
fn gguf_models(dir: &Path, found_in: &Path, files: &[Entry]) -> Vec<Model> {
    let ggufs: Vec<&Entry> = files
        .iter()
        .filter(|f| f.name.to_lowercase().ends_with(".gguf"))
        .collect();
    let (companions, mains): (Vec<&Entry>, Vec<&Entry>) =
        ggufs.into_iter().partition(|f| companion(&f.name));
    let mut out = Vec::new();
    // A split set: its part count and the parts found.
    type Set<'a> = (u32, Vec<(u32, &'a Entry)>);
    let mut sets: BTreeMap<String, Set<'_>> = BTreeMap::new();
    for f in mains {
        if let Some((stem, part, count)) = quant::split_part(&f.name) {
            sets.entry(stem)
                .or_insert((count, Vec::new()))
                .1
                .push((part, f));
        } else {
            let mut m = base_model(dir, found_in, &f.path, Format::Gguf);
            m.size = f.size;
            describe_gguf(&mut m, &f.name);
            out.push(m);
        }
    }
    for (_, (count, mut parts)) in sets {
        parts.sort_by_key(|(n, _)| *n);
        let first = parts[0].1;
        let mut m = base_model(dir, found_in, &first.path, Format::Gguf);
        m.files = parts.iter().map(|(_, f)| f.path.clone()).collect();
        m.size = parts.iter().map(|(_, f)| f.size).sum();
        describe_gguf(&mut m, &first.name);
        let have: HashSet<u32> = parts.iter().map(|(n, _)| *n).collect();
        if parts[0].0 != 1 || (1..=count).any(|n| !have.contains(&n)) {
            m.problem = Some(Problem::PartMissing);
        }
        out.push(m);
    }
    // Projectors and drafters count with the models beside them.
    for m in &mut out {
        for c in &companions {
            m.files.push(c.path.clone());
            m.size += c.size;
        }
    }
    out
}

fn safetensors_model(dir: &Path, found_in: &Path, files: &[Entry]) -> Option<Model> {
    let has_config = files.iter().any(|f| f.name == "config.json");
    let has_weights = files.iter().any(|f| f.name.ends_with(".safetensors"));
    if !(has_config && has_weights) {
        return None;
    }
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut m = base_model(
        dir.parent().unwrap_or(dir),
        found_in,
        dir,
        Format::Safetensors,
    );
    m.folder = dir.to_path_buf();
    m.name = quant::clean_name(&name);
    m.bits = quant::tag_in(&name).map(|t| t.1);
    m.quant = quant::tag_in(&name).map(|t| t.0);
    m.size = folder_size(dir);
    // The trained maximum, when config.json says it.
    m.trained_context = std::fs::read_to_string(dir.join("config.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| {
            v.get("max_position_embeddings")
                .or_else(|| v.pointer("/text_config/max_position_embeddings"))
                .and_then(serde_json::Value::as_u64)
        });
    Some(m)
}

/// whisper.cpp's file magic (`ggml` as a little-endian u32).
pub const WHISPER_MAGIC: [u8; 4] = *b"lmgg";

fn whisper_file(f: &Entry) -> bool {
    let n = f.name.to_lowercase();
    if !(n.starts_with("ggml-") && n.ends_with(".bin")) {
        return false;
    }
    let mut head = [0u8; 4];
    std::fs::File::open(&f.path)
        .and_then(|mut h| std::io::Read::read_exact(&mut h, &mut head))
        .is_ok()
        && head == WHISPER_MAGIC
}

/// AI9: Whisper models among a folder's files (`ggml-large-v3-turbo.bin`
/// → "whisper-large-v3-turbo"; `-q5_0` → 5 bits).
fn whisper_models(dir: &Path, found_in: &Path, files: &[Entry]) -> Vec<Model> {
    files
        .iter()
        .filter(|f| whisper_file(f))
        .map(|f| {
            let mut m = base_model(dir, found_in, &f.path, Format::Whisper);
            let stem = f.name[..f.name.len() - 4].trim_start_matches("ggml-");
            let tag = quant::tag_in(stem);
            let plain = match &tag {
                Some((q, _)) => stem
                    .trim_end_matches(&q.to_lowercase())
                    .trim_end_matches(q.as_str())
                    .trim_end_matches(['-', '_', '.'])
                    .to_string(),
                None => stem.to_string(),
            };
            m.name = format!("whisper-{plain}");
            m.bits = tag.as_ref().map(|t| t.1);
            m.quant = tag.map(|t| t.0);
            m.size = f.size;
            m
        })
        .collect()
}

/// AI9: a sherpa-onnx voice folder: Kokoro (`voices.bin`, `tokens.txt`, a
/// `.onnx` model) or Piper (`X.onnx`, `X.onnx.json`, `tokens.txt`). The
/// whole folder is the model.
fn voice_model(dir: &Path, found_in: &Path, files: &[Entry]) -> Option<Model> {
    let has = |n: &str| files.iter().any(|f| f.name == n);
    if !has("tokens.txt") {
        return None;
    }
    let onnx: Vec<&Entry> = files.iter().filter(|f| f.name.ends_with(".onnx")).collect();
    let format = if has("voices.bin") && !onnx.is_empty() {
        Format::Kokoro
    } else if onnx.iter().any(|f| has(&format!("{}.json", f.name))) {
        Format::Piper
    } else {
        return None;
    };
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut m = base_model(dir.parent().unwrap_or(dir), found_in, dir, format);
    m.folder = dir.to_path_buf();
    m.name = name.trim_start_matches("vits-").to_string();
    m.size = folder_size(dir);
    Some(m)
}

/// The Kokoro or Piper model file in a voice folder (the biggest `.onnx`).
pub fn voice_onnx(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".onnx"))
        .filter_map(|e| e.metadata().ok().map(|m| (m.len(), e.path())))
        .max()
        .map(|(_, p)| p)
}

fn walk(dir: &Path, found_in: &Path, depth: usize, out: &mut Vec<Model>) {
    let (files, dirs) = read_dir(dir);
    if let Some(m) = safetensors_model(dir, found_in, &files) {
        out.push(m);
        return;
    }
    if let Some(m) = voice_model(dir, found_in, &files) {
        out.push(m);
        return;
    }
    out.extend(gguf_models(dir, found_in, &files));
    out.extend(whisper_models(dir, found_in, &files));
    if depth == 0 {
        return;
    }
    for d in dirs {
        walk(&d, found_in, depth - 1, out);
    }
}

/// The models in a folder (a models folder or an engine's store).
pub fn folder(root: &Path) -> Vec<Model> {
    let mut out = Vec::new();
    if root.is_dir() {
        walk(root, root, DEPTH, &mut out);
    }
    dedupe(out)
}

/// The Hugging Face cache: each `models--owner--repo` read through its
/// snapshots like a folder; its blobs (the snapshots' symlink targets) are
/// counted once.
pub fn hf_cache(hub: &Path) -> Vec<Model> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(hub) else {
        return out;
    };
    let mut repos: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("models--"))
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    repos.sort();
    for repo in repos {
        let mut found = Vec::new();
        let Ok(snaps) = std::fs::read_dir(repo.join("snapshots")) else {
            continue;
        };
        for s in snaps.flatten() {
            if s.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&s.path(), hub, DEPTH, &mut found);
            }
        }
        let repo_name = repo
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let shown = repo_name
            .trim_start_matches("models--")
            .replacen("--", "/", 1);
        for mut m in dedupe(found) {
            if m.format == Format::Safetensors {
                m.name = shown.rsplit('/').next().unwrap_or(&shown).to_string();
                m.name = quant::clean_name(&m.name);
            }
            m.hf_repo = Some(repo.clone());
            out.push(m);
        }
    }
    out
}

/// One model per file: the same file found twice (a hard link, a symlink,
/// two snapshots) is one model.
pub fn dedupe(models: Vec<Model>) -> Vec<Model> {
    let mut seen: HashSet<Ident> = HashSet::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for m in models {
        let id = ident(&m.main);
        let new = match id {
            Some(i) => seen.insert(i),
            None => seen_keys.insert(m.key.clone()),
        };
        if new {
            out.push(m);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gguf::test_file;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gimbal-ai-scan-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn names(ms: &[Model]) -> Vec<String> {
        let mut v: Vec<String> = ms.iter().map(|m| m.name.clone()).collect();
        v.sort();
        v
    }

    /// T2's fixture: a split model, a projector beside its model, a hard
    /// link and a symlink to one file, a safetensors folder, a hidden
    /// folder.
    #[test]
    fn a_models_folder_is_one_row_per_model() {
        let root = scratch("folder");
        let qwen = root.join("Qwen3-8B");
        put(
            &qwen.join("Qwen3-8B-Q4_K_M.gguf"),
            &test_file::model("Qwen3 8B", "qwen3", 15, 40960, 4000),
        );
        put(
            &qwen.join("mmproj-F16.gguf"),
            &test_file::model("proj", "clip", 1, 0, 1000),
        );
        // A split set of two, 3000 bytes of tail each.
        for i in 1..=2 {
            put(
                &root.join(format!("big/Big-UD-Q6_K_XL-0000{i}-of-00002.gguf")),
                &test_file::model("Big Model", "qwen4moe", 18, 262_144, 3000),
            );
        }
        // A hard link and a symlink to the Qwen file elsewhere in the folder.
        std::fs::create_dir_all(root.join("links")).unwrap();
        std::fs::hard_link(
            qwen.join("Qwen3-8B-Q4_K_M.gguf"),
            root.join("links/hard.gguf"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            qwen.join("Qwen3-8B-Q4_K_M.gguf"),
            root.join("links/soft.gguf"),
        )
        .unwrap();
        // A safetensors folder.
        put(
            &root.join("Mistral-7B-AWQ/config.json"),
            br#"{"max_position_embeddings": 32768}"#,
        );
        put(&root.join("Mistral-7B-AWQ/model.safetensors"), &[0u8; 500]);
        // A hidden folder: skipped.
        put(
            &root.join(".trash/Old-Q4_K_M.gguf"),
            &test_file::model("Old", "llama", 15, 4096, 10),
        );
        let ms = folder(&root);
        assert_eq!(names(&ms), ["Big Model", "Mistral-7B-AWQ", "Qwen3 8B"]);
        let qwen_m = ms.iter().find(|m| m.name == "Qwen3 8B").unwrap();
        assert_eq!(qwen_m.files.len(), 2, "the projector counts with it");
        assert_eq!(qwen_m.bits, Some(4));
        assert_eq!(qwen_m.trained_context, Some(40960));
        assert_eq!(qwen_m.quant.as_deref(), Some("Q4_K_M"));
        let big = ms.iter().find(|m| m.name == "Big Model").unwrap();
        assert_eq!(big.files.len(), 2);
        let part = std::fs::metadata(&big.files[0]).unwrap().len();
        assert_eq!(big.size, part * 2, "one model, the total size");
        assert_eq!(big.bits, Some(6));
        assert!(big.problem.is_none());
        let st = ms.iter().find(|m| m.format == Format::Safetensors).unwrap();
        assert_eq!(st.size, 500 + 34);
        assert_eq!(st.trained_context, Some(32768));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_part_or_a_broken_header_says_so() {
        let root = scratch("broken");
        put(
            &root.join("Gap-Q4_K_M-00001-of-00003.gguf"),
            &test_file::model("Gap", "llama", 15, 4096, 10),
        );
        put(
            &root.join("Gap-Q4_K_M-00003-of-00003.gguf"),
            &test_file::model("Gap", "llama", 15, 4096, 10),
        );
        put(&root.join("Broken-Q8_0.gguf"), b"GGUF\x03\x00\x00\x00junk");
        let ms = folder(&root);
        let gap = ms.iter().find(|m| m.name == "Gap").unwrap();
        assert_eq!(gap.problem, Some(Problem::PartMissing));
        let broken = ms.iter().find(|m| m.name == "Broken").unwrap();
        assert_eq!(broken.problem, Some(Problem::Unreadable));
        assert_eq!(broken.bits, Some(8), "from the file name");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_hugging_face_cache_counts_blobs_once() {
        let hub = scratch("hf");
        let repo = hub.join("models--unsloth--Qwen3-8B-GGUF");
        let blob = repo.join("blobs/abc123");
        put(
            &blob,
            &test_file::model("Qwen3-8B", "qwen3", 15, 40960, 2000),
        );
        for rev in ["rev1", "rev2"] {
            let snap = repo.join("snapshots").join(rev);
            std::fs::create_dir_all(&snap).unwrap();
            std::os::unix::fs::symlink("../../blobs/abc123", snap.join("Qwen3-8B-Q4_K_M.gguf"))
                .unwrap();
        }
        let st = hub.join("models--mistralai--Mistral-7B");
        put(
            &st.join("blobs/c1"),
            br#"{"max_position_embeddings": 32768}"#,
        );
        put(&st.join("blobs/w1"), &[0u8; 100]);
        let snap = st.join("snapshots/r");
        std::fs::create_dir_all(&snap).unwrap();
        std::os::unix::fs::symlink("../../blobs/c1", snap.join("config.json")).unwrap();
        std::os::unix::fs::symlink("../../blobs/w1", snap.join("model.safetensors")).unwrap();
        let ms = hf_cache(&hub);
        assert_eq!(ms.len(), 2);
        let q = ms.iter().find(|m| m.format == Format::Gguf).unwrap();
        assert_eq!(q.hf_repo.as_deref(), Some(repo.as_path()));
        assert_eq!(q.size, std::fs::metadata(&blob).unwrap().len());
        let m = ms.iter().find(|m| m.format == Format::Safetensors).unwrap();
        assert_eq!(m.name, "Mistral-7B");
        assert_eq!(m.size, 100 + 34);
        let _ = std::fs::remove_dir_all(&hub);
    }

    #[test]
    fn companions_alone_are_not_models() {
        let root = scratch("alone");
        put(
            &root.join("dflash2/qwen-dflash2-q4_0.gguf"),
            &test_file::model("d", "llama", 2, 0, 10),
        );
        put(
            &root.join("x/mmproj-F16.gguf"),
            &test_file::model("p", "clip", 1, 0, 10),
        );
        assert!(folder(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn whisper_files_and_voice_folders_are_speech_models() {
        let root = scratch("speech");
        let mut w = WHISPER_MAGIC.to_vec();
        w.extend_from_slice(&[0u8; 100]);
        put(&root.join("ggml-large-v3-turbo-q5_0.bin"), &w);
        put(&root.join("ggml-base.bin"), &w);
        // Not Whisper: wrong magic, or not named ggml-*.bin.
        put(&root.join("ggml-other.bin"), b"nope and more bytes");
        put(&root.join("weights.bin"), &w);
        put(&root.join("kokoro-multi-lang-v1_0/model.onnx"), b"m");
        put(&root.join("kokoro-multi-lang-v1_0/voices.bin"), b"v");
        put(&root.join("kokoro-multi-lang-v1_0/tokens.txt"), b"t");
        put(&root.join("kokoro-multi-lang-v1_0/espeak-ng-data/x"), b"e");
        put(
            &root.join("vits-piper-en_US-lessac-medium/en_US-lessac-medium.onnx"),
            b"p",
        );
        put(
            &root.join("vits-piper-en_US-lessac-medium/en_US-lessac-medium.onnx.json"),
            b"{}",
        );
        put(
            &root.join("vits-piper-en_US-lessac-medium/tokens.txt"),
            b"t",
        );
        // A stray .onnx folder is neither.
        put(&root.join("stray/model.onnx"), b"s");
        let ms = folder(&root);
        let mut got: Vec<(String, Format, Option<u8>)> = ms
            .iter()
            .map(|m| (m.name.clone(), m.format, m.bits))
            .collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            got,
            vec![
                ("kokoro-multi-lang-v1_0".into(), Format::Kokoro, None),
                ("piper-en_US-lessac-medium".into(), Format::Piper, None),
                ("whisper-base".into(), Format::Whisper, None),
                ("whisper-large-v3-turbo".into(), Format::Whisper, Some(5)),
            ]
        );
        let k = ms.iter().find(|m| m.format == Format::Kokoro).unwrap();
        assert_eq!(k.main, root.join("kokoro-multi-lang-v1_0"));
        assert_eq!(k.files, vec![k.main.clone()]);
        assert!(k.size >= 4);
        assert!(k.format.speech() && !Format::Gguf.speech());
        let _ = std::fs::remove_dir_all(&root);
    }
}
