// SPDX-License-Identifier: GPL-3.0-or-later
//! A model's quantization in words ("4-bit"), from a GGUF's
//! `general.file_type` or from the file name's tag (`Q4_K_M`), and model
//! names cleaned of the tag (AI2). Sizes in words, as Gimbal says them.

/// Bits per weight for llama.cpp's file types (`llama_ftype`), rounded to
/// the family: Q4_K_M is 4-bit, IQ3_XXS 3-bit.
pub fn bits_of_file_type(t: u32) -> Option<u8> {
    Some(match t {
        0 => 32,
        1 | 32 => 16,
        7 => 8,
        2 | 3 | 14 | 15 | 25 | 30 | 38 => 4,
        8 | 9 | 16 | 17 => 5,
        18 => 6,
        10 | 19 | 20 | 21 | 28 | 29 | 37 => 2,
        11..=13 | 22 | 23 | 26 | 27 => 3,
        24 | 31 | 36 => 1,
        _ => return None,
    })
}

/// A quantization tag in a name: `Q4_K_M`, `IQ3_XXS`, `Q8_0`, `F16`, `BF16`,
/// `MXFP4`, with its bits. Unsloth's `UD-` before it belongs to it.
pub fn tag_in(name: &str) -> Option<(String, u8)> {
    let stem = strip_ext(name);
    let tokens: Vec<&str> = stem.split(['-', '.', ' ']).collect();
    for (i, t) in tokens.iter().enumerate() {
        if let Some(bits) = bits_of_tag(t) {
            let ud = i > 0 && tokens[i - 1].eq_ignore_ascii_case("ud");
            let tag = if ud {
                format!("UD-{}", t.to_ascii_uppercase())
            } else {
                t.to_ascii_uppercase()
            };
            return Some((tag, bits));
        }
    }
    None
}

fn bits_of_tag(t: &str) -> Option<u8> {
    let u = t.to_ascii_uppercase();
    match u.as_str() {
        "F32" | "FP32" => return Some(32),
        "F16" | "FP16" | "BF16" => return Some(16),
        "FP8" | "F8" => return Some(8),
        "MXFP4" | "NVFP4" => return Some(4),
        _ => {}
    }
    let rest = u
        .strip_prefix("IQ")
        .or_else(|| u.strip_prefix("TQ"))
        .or_else(|| u.strip_prefix('Q'))?;
    let mut chars = rest.chars();
    let d = chars.next()?.to_digit(10)?;
    // "Q4" alone, or "Q4_K_M", "Q8_0": a digit, then nothing or "_…".
    let after: String = chars.collect();
    if !(after.is_empty() || after.starts_with('_')) || !(1..=8).contains(&d) {
        return None;
    }
    u8::try_from(d).ok()
}

fn strip_ext(name: &str) -> &str {
    for ext in [".gguf", ".GGUF", ".safetensors"] {
        if let Some(s) = name.strip_suffix(ext) {
            return s;
        }
    }
    name
}

/// A split set's part in a name: `-00001-of-00003`, as (stem, part, count).
pub fn split_part(file_name: &str) -> Option<(String, u32, u32)> {
    let stem = strip_ext(file_name);
    let (head, count) = stem.rsplit_once("-of-")?;
    let (base, part) = head.rsplit_once('-')?;
    let ok = |s: &str| s.len() == 5 && s.chars().all(|c| c.is_ascii_digit());
    if !ok(part) || !ok(count) {
        return None;
    }
    Some((base.to_string(), part.parse().ok()?, count.parse().ok()?))
}

/// A name from a file or folder: without the extension, the split part, the
/// quantization tag, "GGUF" and stray separators ("Qwen3-8B-Q4_K_M.gguf" →
/// "Qwen3-8B").
pub fn clean_name(file_name: &str) -> String {
    let stem = strip_ext(file_name);
    let stem = split_part(file_name).map_or(stem.to_string(), |(base, _, _)| base);
    let tokens: Vec<&str> = stem.split('-').collect();
    let mut keep: Vec<&str> = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let next_is_tag = tokens.get(i + 1).is_some_and(|n| bits_of_tag(n).is_some());
        if bits_of_tag(t).is_some()
            || t.eq_ignore_ascii_case("gguf")
            || (t.eq_ignore_ascii_case("ud") && next_is_tag)
        {
            continue;
        }
        // "7b.Q4_K_M": the tag after a dot.
        match t.rsplit_once('.') {
            Some((head, tail))
                if bits_of_tag(tail).is_some() || tail.eq_ignore_ascii_case("gguf") =>
            {
                keep.push(head)
            }
            _ => keep.push(t),
        }
    }
    let out = keep
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if out.is_empty() {
        stem.trim_matches(['-', '.', '_']).to_string()
    } else {
        out
    }
}

/// Bits in words: "4-bit"; nothing when unknown.
pub fn bits_words(bits: Option<u8>) -> Option<String> {
    bits.map(|b| format!("{b}-bit"))
}

/// A size as Gimbal says it: "19 GB", "2.4 GB", "850 MB" (powers of ten, as
/// the drive question and Storage do).
pub fn size_words(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1000.0 {
        format!("{:.1} TB", gb / 1000.0)
    } else if gb >= 10.0 {
        format!("{} GB", gb.round() as u64)
    } else if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{} MB", (bytes as f64 / 1e6).round() as u64)
    }
}

/// A context size in words: "262K", "1M", "8K".
pub fn context_words(tokens: u64) -> String {
    if tokens >= 1 << 20 && tokens.is_multiple_of(1 << 20) {
        format!("{}M", tokens >> 20)
    } else if tokens >= 1_000_000 && tokens.is_multiple_of(1_000_000) {
        format!("{}M", tokens / 1_000_000)
    } else if tokens >= 1024 && tokens.is_multiple_of(1024) {
        format!("{}K", tokens / 1024)
    } else if tokens >= 1000 {
        format!("{}K", (tokens as f64 / 1000.0).round() as u64)
    } else {
        tokens.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_types_become_bits() {
        assert_eq!(bits_of_file_type(15), Some(4)); // Q4_K_M
        assert_eq!(bits_of_file_type(18), Some(6)); // Q6_K
        assert_eq!(bits_of_file_type(7), Some(8)); // Q8_0
        assert_eq!(bits_of_file_type(23), Some(3)); // IQ3_XXS
        assert_eq!(bits_of_file_type(1), Some(16));
        assert_eq!(bits_of_file_type(9999), None);
    }

    #[test]
    fn tags_are_found_in_names() {
        assert_eq!(tag_in("Qwen3-8B-Q4_K_M.gguf"), Some(("Q4_K_M".into(), 4)));
        assert_eq!(
            tag_in("gemma-4-12b-it-UD-Q6_K_XL.gguf"),
            Some(("UD-Q6_K_XL".into(), 6))
        );
        assert_eq!(
            tag_in("x-IQ3_XXS-00001-of-00002.gguf"),
            Some(("IQ3_XXS".into(), 3))
        );
        assert_eq!(tag_in("mmproj-F16.gguf"), Some(("F16".into(), 16)));
        assert_eq!(tag_in("gpt-oss-20b-MXFP4.gguf"), Some(("MXFP4".into(), 4)));
        assert_eq!(tag_in("Qwen3-8B.gguf"), None);
        // Not a tag: "Qwen3", "q4ish".
        assert_eq!(tag_in("q4ish-Model.gguf"), None);
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("Qwen3-8B-Q4_K_M.gguf"), "Qwen3-8B");
        assert_eq!(
            clean_name("Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf"),
            "Qwen4-35B-A3B"
        );
        assert_eq!(clean_name("gemma-4-e4b-it-GGUF"), "gemma-4-e4b-it");
        assert_eq!(clean_name("Q8_0.gguf"), "Q8_0");
        assert_eq!(clean_name("Qwen3.6-35B-A3B-Q4_K_M.gguf"), "Qwen3.6-35B-A3B");
        assert_eq!(clean_name("llama-2-7b.Q4_K_M.gguf"), "llama-2-7b");
        assert_eq!(clean_name("qwen3.6-q4"), "qwen3.6");
    }

    #[test]
    fn split_parts_are_read() {
        assert_eq!(
            split_part("big-Q4_K_M-00002-of-00003.gguf"),
            Some(("big-Q4_K_M".into(), 2, 3))
        );
        assert_eq!(split_part("big-Q4_K_M.gguf"), None);
        assert_eq!(split_part("big-2-of-3.gguf"), None);
    }

    #[test]
    fn words() {
        assert_eq!(size_words(19_400_000_000), "19 GB");
        assert_eq!(size_words(2_440_000_000), "2.4 GB");
        assert_eq!(size_words(850_000_000), "850 MB");
        assert_eq!(context_words(262_144), "256K");
        assert_eq!(context_words(1_048_576), "1M");
        assert_eq!(context_words(40_960), "40K");
        assert_eq!(bits_words(Some(4)).as_deref(), Some("4-bit"));
        assert_eq!(bits_words(None), None);
    }
}
