// SPDX-License-Identifier: GPL-3.0-or-later
//! Install a model (SCOPE-AI.md AI7, AI-D8): a pasted Hugging Face link or
//! `owner/repo`, and a repo's file list as rows, one per quantization.
//! No I/O here; the director fetches (`director/download.rs`).
//!
//! What the Hub says (step 0, Dec 17, 2026):
//! - `GET /api/models/<repo>` → `{id, sha, gated, private, …}`. `gated` is
//!   `false`, `"auto"` or `"manual"`; a gated repo's list is readable
//!   without a sign-in, only its files aren't.
//! - `GET /api/models/<repo>/tree/<rev>?recursive=true` → `[{type, path,
//!   size, lfs?, xetHash?}]`; a big repo's list continues at the `Link:
//!   <…>; rel="next"` header.
//! - A repo that doesn't exist (or is private) answers 401 "Invalid
//!   username or password." without a sign-in.
//! - A file of a gated repo without access: `/<repo>/resolve/<rev>/<file>`
//!   answers 401 with `X-Error-Code: GatedRepo` (also for a token the Hub
//!   doesn't accept); 403 is a signed-in account without access yet; a 302
//!   to the file is access.

use serde::{Deserialize, Serialize};

use crate::quant;

/// The address of the Hub; tests point `GIMBAL_AI_HF_URL` at a fake.
pub const HUB: &str = "https://huggingface.co";

/// `owner/repo` and the revision a link named, from what was pasted:
/// `https://huggingface.co/owner/repo`, `…/tree/<rev>`, `…/blob/<rev>/…`,
/// `…/resolve/<rev>/…`, `hf.co/…`, or `owner/repo`.
pub fn parse_ref(text: &str) -> Result<(String, Option<String>), String> {
    let bad = || {
        "Paste a Hugging Face link, such as https://huggingface.co/google/gemma-4-E4B-it-qat-q4_0-gguf, or owner/name.".to_string()
    };
    let t = text.trim().trim_end_matches('/');
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|p| t.strip_prefix(p))
        .unwrap_or(t);
    let rest = ["huggingface.co/", "www.huggingface.co/", "hf.co/"]
        .iter()
        .find_map(|h| rest.strip_prefix(h))
        .map(|r| r.to_string())
        .or_else(|| (!t.contains("://") && !t.contains('.')).then(|| rest.to_string()))
        .or_else(|| {
            // "owner/name.with.dots" typed without the address.
            (!t.contains("://") && t.matches('/').count() == 1).then(|| t.to_string())
        })
        .ok_or_else(bad)?;
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 || ["datasets", "spaces"].contains(&parts[0]) {
        return Err(bad());
    }
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && !s.starts_with('.')
    };
    if !ok(parts[0]) || !ok(parts[1]) {
        return Err(bad());
    }
    let repo = format!("{}/{}", parts[0], parts[1]);
    let rev = match parts.get(2) {
        Some(&("tree" | "blob" | "resolve")) => parts.get(3).map(|r| r.to_string()),
        _ => None,
    };
    Ok((repo, rev))
}

/// One file of the repo's list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub bytes: u64,
}

/// The files from a tree answer (folders left out).
pub fn entries(tree: &serde_json::Value) -> Vec<Entry> {
    tree.as_array()
        .into_iter()
        .flatten()
        .filter(|e| e.get("type").and_then(|t| t.as_str()) == Some("file"))
        .filter_map(|e| {
            let path = e.get("path")?.as_str()?.to_string();
            let bytes = e
                .pointer("/lfs/size")
                .and_then(|s| s.as_u64())
                .or_else(|| e.get("size").and_then(|s| s.as_u64()))
                .unwrap_or(0);
            Some(Entry { path, bytes })
        })
        .collect()
}

/// The next page of a tree answer, from its `Link` header.
pub fn next_link(link: &str) -> Option<String> {
    link.split(',').find_map(|part| {
        let part = part.trim();
        if !part.contains("rel=\"next\"") {
            return None;
        }
        let start = part.find('<')? + 1;
        let end = part.find('>')?;
        (end > start).then(|| part[start..end].to_string())
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub path: String,
    pub bytes: u64,
}

/// One quantization (or the full model) as Install a model shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    /// "gguf" or "safetensors".
    pub kind: String,
    /// "Q4_K_M", "UD-Q4_K_XL", "16-bit" (safetensors).
    pub quant: String,
    pub bits: Option<u8>,
    /// Every file to download, the picture reader included.
    pub files: Vec<File>,
    pub bytes: u64,
    /// "with the picture reader": an `mmproj` file comes along.
    pub mmproj: bool,
    /// "gpu", "partly" or "no" (filled by the director).
    #[serde(default)]
    pub fit: String,
    #[serde(default)]
    pub fit_words: String,
    /// Why it can't be picked here ("needs vLLM, which isn't installed").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
}

impl Row {
    /// "4-bit (Q4_K_M), 20 GB".
    pub fn words(&self) -> String {
        let bits = quant::bits_words(self.bits);
        let what = match (&bits, self.kind.as_str()) {
            (_, "safetensors") => format!(
                "Full model, {}",
                bits.unwrap_or_else(|| "16-bit".to_string())
            ),
            (Some(b), _) if !self.quant.is_empty() => format!("{b} ({})", self.quant),
            (Some(b), _) => b.clone(),
            (None, _) => self.quant.clone(),
        };
        format!("{what}, {}", quant::size_words(self.bytes))
    }
}

fn is_helper(path: &str) -> bool {
    let n = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    n.contains("mmproj")
        || n.contains("draft")
        || n.contains("dflash")
        || n.starts_with("mtp-")
        || n.contains("-mtp-")
        || path.to_lowercase().starts_with("mtp/")
        || n.contains("imatrix")
}

/// A quantization tag in a GGUF file name, also Google's "E2B_q4_0".
fn tag_of(name: &str) -> Option<(String, u8)> {
    quant::tag_in(name).or_else(|| {
        let mut s = name.to_string();
        for (a, b) in [("_iq", "-iq"), ("_IQ", "-IQ"), ("_q", "-q"), ("_Q", "-Q")] {
            s = s.replace(a, b);
        }
        quant::tag_in(&s)
    })
}

/// The picture reader that comes along: F16 when there are several.
fn mmproj_of(files: &[Entry]) -> Option<&Entry> {
    let mut found: Vec<&Entry> = files
        .iter()
        .filter(|e| e.path.ends_with(".gguf") && e.path.to_lowercase().contains("mmproj"))
        .collect();
    // F16 first, then BF16, then the rest; the smallest of a kind.
    found.sort_by_key(|e| {
        let n = e.path.to_lowercase();
        let rank = if n.contains("bf16") {
            1
        } else if n.contains("f16") {
            0
        } else {
            2
        };
        (rank, e.bytes)
    });
    found.first().copied()
}

const NOT_SAFETENSORS: [&str; 8] = [
    ".gguf", ".bin", ".pth", ".pt", ".onnx", ".h5", ".msgpack", ".tflite",
];

/// The rows: one per GGUF quantization (split parts joined), else one
/// "Full model" row for a safetensors repo; none for anything else.
pub fn rows(files: &[Entry]) -> Vec<Row> {
    let mmproj = mmproj_of(files);
    let mut out: Vec<Row> = Vec::new();
    for e in files {
        if !e.path.to_lowercase().ends_with(".gguf") || is_helper(&e.path) {
            continue;
        }
        let name = e.path.rsplit('/').next().unwrap_or(&e.path);
        let folder = e.path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let base = quant::split_part(name)
            .map_or_else(|| name.trim_end_matches(".gguf").to_string(), |(b, _, _)| b);
        let id = if folder.is_empty() {
            base.clone()
        } else {
            format!("{folder}/{base}")
        };
        let (quant, bits) = tag_of(name).map_or((base.clone(), None), |(t, b)| (t, Some(b)));
        match out.iter_mut().find(|r| r.id == id) {
            Some(r) => {
                r.files.push(File {
                    path: e.path.clone(),
                    bytes: e.bytes,
                });
                r.bytes += e.bytes;
            }
            None => out.push(Row {
                id,
                kind: "gguf".into(),
                quant,
                bits,
                files: vec![File {
                    path: e.path.clone(),
                    bytes: e.bytes,
                }],
                bytes: e.bytes,
                mmproj: false,
                fit: String::new(),
                fit_words: String::new(),
                blocked: None,
            }),
        }
    }
    if let Some(m) = mmproj {
        for r in &mut out {
            r.files.push(File {
                path: m.path.clone(),
                bytes: m.bytes,
            });
            r.bytes += m.bytes;
            r.mmproj = true;
        }
    }
    for r in &mut out {
        r.files.sort_by(|a, b| a.path.cmp(&b.path));
    }
    out.sort_by(|a, b| a.bits.cmp(&b.bits).then(a.bytes.cmp(&b.bytes)));
    if out.is_empty()
        && files
            .iter()
            .any(|e| e.path.to_lowercase().ends_with(".safetensors"))
    {
        let keep: Vec<File> = files
            .iter()
            .filter(|e| !e.path.starts_with("original/") && e.path != ".gitattributes")
            .filter(|e| {
                let n = e.path.to_lowercase();
                !NOT_SAFETENSORS.iter().any(|x| n.ends_with(x))
            })
            .map(|e| File {
                path: e.path.clone(),
                bytes: e.bytes,
            })
            .collect();
        let bytes = keep.iter().map(|f| f.bytes).sum();
        out.push(Row {
            id: "safetensors".into(),
            kind: "safetensors".into(),
            quant: String::new(),
            bits: None,
            files: keep,
            bytes,
            mmproj: false,
            fit: String::new(),
            fit_words: String::new(),
            blocked: None,
        });
    }
    out
}

/// The folder a repo goes in under the models folder: its name, or
/// `owner-name` when that's taken by another repo.
pub fn folder_name(repo: &str, taken: bool) -> String {
    let (owner, name) = repo.split_once('/').unwrap_or(("", repo));
    let clean = |s: &str| {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '-'
                }
            })
            .collect::<String>()
            .trim_start_matches('.')
            .to_string()
    };
    if taken && !owner.is_empty() {
        format!("{}-{}", clean(owner), clean(name))
    } else {
        clean(name)
    }
}

/// What the person sees about the repo as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repo {
    pub repo: String,
    /// The commit the files are fetched at.
    pub revision: String,
    pub gated: bool,
    /// None, "needs_token", "token_rejected", "no_access".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    pub rows: Vec<Row>,
    /// When there's nothing to pick: why, in plain words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// "llama-cpp" for GGUF, "vllm" for safetensors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_hint: Option<String>,
}

/// The plain words for a repo with nothing Gimbal can use.
pub fn nothing_usable(files: &[Entry]) -> String {
    if files.is_empty() {
        "This repo has no files.".into()
    } else {
        let mut kinds: Vec<String> = files
            .iter()
            .filter_map(|e| e.path.rsplit_once('.').map(|(_, x)| x.to_lowercase()))
            .filter(|x| x.len() <= 12)
            .collect();
        kinds.sort();
        kinds.dedup();
        format!(
            "Gimbal can't use this repo: it has no GGUF or safetensors model files ({}).",
            kinds
                .iter()
                .take(6)
                .map(|k| format!(".{k}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(path: &str, gb: f64) -> Entry {
        Entry {
            path: path.into(),
            bytes: (gb * 1e9) as u64,
        }
    }

    #[test]
    fn links_and_names() {
        let r = |t: &str| parse_ref(t).map(|(a, b)| (a, b.unwrap_or_default()));
        assert_eq!(
            r("https://huggingface.co/google/gemma-4-E4B-it-qat-q4_0-gguf").unwrap(),
            ("google/gemma-4-E4B-it-qat-q4_0-gguf".into(), String::new())
        );
        assert_eq!(
            r("huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/tree/3260a77/UD-Q4_K_M").unwrap(),
            ("unsloth/Qwen4-35B-A3B-GGUF".into(), "3260a77".into())
        );
        assert_eq!(
            r("https://hf.co/a/b/blob/main/x.gguf?download=true").unwrap(),
            ("a/b".into(), "main".into())
        );
        assert_eq!(
            r("  ggml-org/Qwen4-35B-A3B-GGUF  ").unwrap().0,
            "ggml-org/Qwen4-35B-A3B-GGUF"
        );
        assert_eq!(
            r("Qwen/Qwen2.5-0.5B-Instruct").unwrap().0,
            "Qwen/Qwen2.5-0.5B-Instruct"
        );
        assert!(r("https://example.com/a/b").is_err());
        assert!(r("https://huggingface.co/datasets/a/b").is_err());
        assert!(r("just-a-name").is_err());
        assert!(r("a/b c").is_err());
        assert!(r("../etc").is_err());
    }

    #[test]
    fn split_files_are_one_row_and_helpers_are_not_rows() {
        let files = vec![
            e(
                "UD-Q4_K_M/Qwen4-35B-A3B-UD-Q4_K_M-00001-of-00002.gguf",
                23.66,
            ),
            e(
                "UD-Q4_K_M/Qwen4-35B-A3B-UD-Q4_K_M-00002-of-00002.gguf",
                11.52,
            ),
            e("Q8_0/Qwen4-35B-A3B-Q8_0-00001-of-00002.gguf", 38.23),
            e("Q8_0/Qwen4-35B-A3B-Q8_0-00002-of-00002.gguf", 21.76),
            e("MTP/mtp-Qwen4-35B-A3B-Q8_0.gguf", 2.0),
            e("MTP/dflash-Qwen4-35B-A3B-Q8_0.gguf", 0.4),
            e("mmproj-BF16.gguf", 0.9),
            e("mmproj-F16.gguf", 0.9),
            e("mmproj-F32.gguf", 1.8),
            e("README.md", 0.00001),
        ];
        let rows = rows(&entries_json(&files));
        assert_eq!(rows.len(), 2);
        let q4 = &rows[0];
        assert_eq!(q4.quant, "UD-Q4_K_M");
        assert_eq!(q4.bits, Some(4));
        assert!(q4.mmproj);
        assert_eq!(q4.files.len(), 3);
        assert!(q4.files.iter().any(|f| f.path == "mmproj-F16.gguf"));
        assert_eq!(q4.bytes, q4.files.iter().map(|f| f.bytes).sum::<u64>());
        assert_eq!(q4.words(), "4-bit (UD-Q4_K_M), 36 GB");
        assert_eq!(rows[1].quant, "Q8_0");
    }

    /// Round-trips through the tree's JSON shape, as the Hub sends it.
    fn entries_json(files: &[Entry]) -> Vec<Entry> {
        let v: Vec<serde_json::Value> = files
            .iter()
            .map(|f| serde_json::json!({"type": "file", "path": f.path, "size": 1, "lfs": {"size": f.bytes}}))
            .chain([serde_json::json!({"type": "directory", "path": "MTP", "size": 0})])
            .collect();
        entries(&serde_json::Value::Array(v))
    }

    #[test]
    fn googles_names_and_a_safetensors_repo() {
        let rows = rows(&[
            e("gemma-4-E2B_q4_0-it.gguf", 3.35),
            e("gemma-4-E2B-it-mmproj.gguf", 0.99),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].quant, "Q4_0");
        assert_eq!(rows[0].words(), "4-bit (Q4_0), 4.3 GB");
        let st = rows_of_names(&[
            "config.json",
            "model.safetensors",
            "tokenizer.json",
            ".gitattributes",
            "original/consolidated.00.pth",
            "pytorch_model.bin",
        ]);
        assert_eq!(st.len(), 1);
        assert_eq!(st[0].kind, "safetensors");
        let paths: Vec<&str> = st[0].files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["config.json", "model.safetensors", "tokenizer.json"]
        );
        assert!(st[0].words().starts_with("Full model, 16-bit"));
        assert!(rows_of_names(&["README.md", "model.onnx"]).is_empty());
        assert!(nothing_usable(&[e("model.onnx", 1.0), e("README.md", 0.0)]).contains(".onnx"));
    }

    fn rows_of_names(names: &[&str]) -> Vec<Row> {
        rows(&names.iter().map(|n| e(n, 0.5)).collect::<Vec<_>>())
    }

    #[test]
    fn the_next_page_and_the_folder() {
        assert_eq!(
            next_link("<https://huggingface.co/api/models/a/b/tree/main?cursor=xyz>; rel=\"next\"")
                .as_deref(),
            Some("https://huggingface.co/api/models/a/b/tree/main?cursor=xyz")
        );
        assert_eq!(next_link("<x>; rel=\"prev\""), None);
        assert_eq!(folder_name("google/gemma-4-E4B", false), "gemma-4-E4B");
        assert_eq!(
            folder_name("google/gemma-4-E4B", true),
            "google-gemma-4-E4B"
        );
        assert_eq!(folder_name("a/.hidden", false), "hidden");
    }
}
