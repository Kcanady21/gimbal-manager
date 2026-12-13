// SPDX-License-Identifier: GPL-3.0-or-later
//! A GGUF file's header, read through the key–value section only (AI2).
//! Arrays are skipped by their lengths and nothing past the key–value
//! section is read, so a 30 GB model costs a few kilobytes plus seeks over
//! its tokenizer. A broken header is an error, never a panic.
//!
//! Layout (GGUF v2 and v3, little-endian): "GGUF", version u32, tensor count
//! u64, key–value count u64, then each pair: key (u64 length + bytes), value
//! type u32, value. Strings are a u64 length and bytes; arrays an element
//! type u32, a u64 count and the elements.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// What Gimbal reads from a header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    pub version: u32,
    pub tensors: u64,
    /// `general.name`.
    pub name: Option<String>,
    /// `general.architecture` ("llama", "qwen3moe", "clip").
    pub arch: Option<String>,
    /// `general.type` ("model", "mmproj", "adapter"), when written.
    pub kind: Option<String>,
    /// `general.file_type`: llama.cpp's quantization of the file.
    pub file_type: Option<u32>,
    /// `<arch>.context_length`: the trained maximum.
    pub context_length: Option<u64>,
    /// `split.count` and `split.no` for a part of a split set.
    pub split_count: Option<u16>,
    pub split_no: Option<u16>,
    /// What the memory estimate needs (AI4, T5), all `<arch>.…`: the layer
    /// count, the embedding width, the attention heads, the key–value heads
    /// and each head's key and value width. A per-layer array (some models
    /// vary heads by layer) reads as None.
    pub block_count: Option<u64>,
    pub embedding_length: Option<u64>,
    pub head_count: Option<u64>,
    pub head_count_kv: Option<u64>,
    pub key_length: Option<u64>,
    pub value_length: Option<u64>,
}

impl Header {
    /// Bytes of key–value cache per token of context, at 16 bits:
    /// `n_layer × n_kv_heads × (key_length + value_length) × 2`. The key and
    /// value widths default to `embedding_length / head_count`; the
    /// key–value heads to the attention heads. None when the header doesn't
    /// say enough. Hybrid and sliding-window models need less than this: the
    /// estimate errs high.
    pub fn kv_bytes_per_token(&self) -> Option<u64> {
        let layers = self.block_count.filter(|n| *n > 0)?;
        let heads = self.head_count.filter(|n| *n > 0);
        let kv_heads = self.head_count_kv.filter(|n| *n > 0).or(heads)?;
        let per_head = match (self.embedding_length, heads) {
            (Some(e), Some(h)) => Some(e / h),
            _ => None,
        };
        let k = self.key_length.or(per_head)?;
        let v = self.value_length.or(per_head)?;
        layers
            .checked_mul(kv_heads)?
            .checked_mul(k.checked_add(v)?)?
            .checked_mul(2)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Not a GGUF file at all (no magic).
    NotGguf,
    /// GGUF, but a version Gimbal can't read (v1's lengths are u32).
    Version(u32),
    /// The header ends early or says something impossible.
    Broken(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotGguf => write!(f, "not a GGUF file"),
            Error::Version(v) => write!(f, "GGUF version {v}"),
            Error::Broken(why) => write!(f, "broken header: {why}"),
        }
    }
}

/// The most key–value pairs a sane header has (real ones have under 100).
const MAX_PAIRS: u64 = 1 << 20;
/// The longest key.
const MAX_KEY: u64 = 1 << 16;
/// The longest string value read into memory (longer ones are skipped).
const MAX_KEPT: u64 = 1 << 16;
/// Skips up to this long are read, not sought.
const SMALL_SKIP: u64 = 4096;
/// The `<arch>.…` numbers Gimbal reads.
const ARCH_FIELDS: [&str; 7] = [
    ".context_length",
    ".block_count",
    ".embedding_length",
    ".attention.head_count",
    ".attention.head_count_kv",
    ".attention.key_length",
    ".attention.value_length",
];

pub fn read(path: &Path) -> Result<Header, Error> {
    let file = File::open(path).map_err(|e| Error::Broken(e.to_string()))?;
    let len = file
        .metadata()
        .map_err(|e| Error::Broken(e.to_string()))?
        .len();
    read_from(BufReader::with_capacity(64 * 1024, file), len)
}

struct Reader<R> {
    r: R,
    /// Where we are, and how long the file is: nothing may point past it.
    at: u64,
    len: u64,
}

impl<R: Read + Seek> Reader<R> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut b = [0u8; N];
        self.r
            .read_exact(&mut b)
            .map_err(|_| Error::Broken("the file ends inside the header".into()))?;
        self.at += N as u64;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }
    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.bytes()?))
    }
    fn skip(&mut self, n: u64) -> Result<(), Error> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.len)
            .ok_or_else(|| Error::Broken("a length runs past the end of the file".into()))?;
        if n <= SMALL_SKIP {
            // A short skip (a vocabulary's word) reads through the buffer:
            // a seek would throw the buffer away, and a 150,000-word
            // vocabulary took 150,000 system calls (AI4).
            let got = std::io::copy(&mut (&mut self.r).take(n), &mut std::io::sink())
                .map_err(|e| Error::Broken(e.to_string()))?;
            if got != n {
                return Err(Error::Broken("the file ends inside the header".into()));
            }
        } else {
            let step = i64::try_from(n).map_err(|_| Error::Broken("a length is too big".into()))?;
            self.r
                .seek(SeekFrom::Current(step))
                .map_err(|e| Error::Broken(e.to_string()))?;
        }
        self.at = end;
        Ok(())
    }
    /// A string: kept when short, else skipped (None).
    fn string(&mut self, max: u64) -> Result<Option<String>, Error> {
        let n = self.u64()?;
        if n > self.len.saturating_sub(self.at) {
            return Err(Error::Broken(
                "a string runs past the end of the file".into(),
            ));
        }
        if n > max {
            self.skip(n)?;
            return Ok(None);
        }
        let mut buf = vec![0u8; usize::try_from(n).unwrap_or(0)];
        self.r
            .read_exact(&mut buf)
            .map_err(|_| Error::Broken("the file ends inside a string".into()))?;
        self.at += n;
        Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
    }
}

/// A value, as much as Gimbal needs of it.
enum Value {
    Uint(u64),
    Text(String),
    Other,
}

/// The size of a fixed-size value type, or None for strings and arrays.
fn fixed_size(t: u32) -> Option<u64> {
    match t {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    }
}

fn value<R: Read + Seek>(r: &mut Reader<R>, t: u32, depth: u8) -> Result<Value, Error> {
    match t {
        0 => Ok(Value::Uint(u64::from(r.bytes::<1>()?[0]))),
        2 => Ok(Value::Uint(u64::from(u16::from_le_bytes(r.bytes()?)))),
        4 => Ok(Value::Uint(u64::from(r.u32()?))),
        10 => Ok(Value::Uint(r.u64()?)),
        // Signed integers: only non-negative ones mean anything here.
        5 => {
            let v = i32::from_le_bytes(r.bytes()?);
            Ok(u64::try_from(v).map_or(Value::Other, Value::Uint))
        }
        11 => {
            let v = i64::from_le_bytes(r.bytes()?);
            Ok(u64::try_from(v).map_or(Value::Other, Value::Uint))
        }
        8 => Ok(r.string(MAX_KEPT)?.map_or(Value::Other, Value::Text)),
        9 => {
            if depth > 4 {
                return Err(Error::Broken("arrays nested too deep".into()));
            }
            let et = r.u32()?;
            let count = r.u64()?;
            if let Some(size) = fixed_size(et) {
                let total = count
                    .checked_mul(size)
                    .ok_or_else(|| Error::Broken("an array is too big".into()))?;
                r.skip(total)?;
            } else {
                // Strings (a tokenizer's vocabulary) or arrays: one by one,
                // never more than the file could hold.
                if count > r.len.saturating_sub(r.at) / 8 {
                    return Err(Error::Broken(
                        "an array runs past the end of the file".into(),
                    ));
                }
                for _ in 0..count {
                    if et == 8 {
                        let n = r.u64()?;
                        r.skip(n)?;
                    } else {
                        value(r, et, depth + 1)?;
                    }
                }
            }
            Ok(Value::Other)
        }
        t => match fixed_size(t) {
            Some(n) => {
                r.skip(n)?;
                Ok(Value::Other)
            }
            None => Err(Error::Broken(format!("unknown value type {t}"))),
        },
    }
}

/// Reads a header from `r`, a file `len` bytes long.
pub fn read_from<R: Read + Seek>(r: R, len: u64) -> Result<Header, Error> {
    let mut r = Reader { r, at: 0, len };
    let magic: [u8; 4] = r.bytes().map_err(|_| Error::NotGguf)?;
    if &magic != b"GGUF" {
        return Err(Error::NotGguf);
    }
    let version = r.u32()?;
    if !(2..=3).contains(&version) {
        return Err(Error::Version(version));
    }
    let tensors = r.u64()?;
    let pairs = r.u64()?;
    if pairs > MAX_PAIRS {
        return Err(Error::Broken(format!("{pairs} key–value pairs")));
    }
    let mut h = Header {
        version,
        tensors,
        ..Header::default()
    };
    // `<prefix>.<field>` numbers, kept until the architecture is known.
    let mut numbers: BTreeMap<String, u64> = BTreeMap::new();
    for _ in 0..pairs {
        let Some(key) = r.string(MAX_KEY)? else {
            return Err(Error::Broken("a key is too long".into()));
        };
        let t = r.u32()?;
        let v = value(&mut r, t, 0)?;
        match (key.as_str(), v) {
            ("general.name", Value::Text(s)) => h.name = Some(s),
            ("general.architecture", Value::Text(s)) => h.arch = Some(s),
            ("general.type", Value::Text(s)) => h.kind = Some(s),
            ("general.file_type", Value::Uint(n)) => h.file_type = u32::try_from(n).ok(),
            ("split.count", Value::Uint(n)) => h.split_count = u16::try_from(n).ok(),
            ("split.no", Value::Uint(n)) => h.split_no = u16::try_from(n).ok(),
            (k, Value::Uint(n)) if ARCH_FIELDS.iter().any(|f| k.ends_with(f)) => {
                numbers.insert(k.to_string(), n);
            }
            _ => {}
        }
    }
    // The architecture may come after its numbers.
    let field = |f: &str| {
        h.arch
            .as_ref()
            .and_then(|a| numbers.get(&format!("{a}{f}")).copied())
    };
    h.context_length = field(".context_length").filter(|n| *n > 0);
    h.block_count = field(".block_count");
    h.embedding_length = field(".embedding_length");
    h.head_count = field(".attention.head_count");
    h.head_count_kv = field(".attention.head_count_kv");
    h.key_length = field(".attention.key_length");
    h.value_length = field(".attention.value_length");
    Ok(h)
}

/// Writing small GGUF files, for tests here and in Gimbal Manager.
pub mod test_file {
    /// One key–value pair to write.
    pub enum Kv<'a> {
        Str(&'a str, &'a str),
        U32(&'a str, u32),
        U64(&'a str, u64),
        U16(&'a str, u16),
        /// A string array of `n` entries (a tokenizer's vocabulary).
        Strings(&'a str, usize),
        /// An f32 array of `n` entries.
        Floats(&'a str, usize),
    }

    fn string(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }

    /// A GGUF v3 header with these pairs, then `tail` bytes standing in for
    /// the tensors.
    pub fn bytes(kvs: &[Kv<'_>], tail: usize) -> Vec<u8> {
        let mut out = b"GGUF".to_vec();
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&1u64.to_le_bytes());
        out.extend_from_slice(&(kvs.len() as u64).to_le_bytes());
        for kv in kvs {
            match kv {
                Kv::Str(k, v) => {
                    string(&mut out, k);
                    out.extend_from_slice(&8u32.to_le_bytes());
                    string(&mut out, v);
                }
                Kv::U32(k, v) => {
                    string(&mut out, k);
                    out.extend_from_slice(&4u32.to_le_bytes());
                    out.extend_from_slice(&v.to_le_bytes());
                }
                Kv::U64(k, v) => {
                    string(&mut out, k);
                    out.extend_from_slice(&10u32.to_le_bytes());
                    out.extend_from_slice(&v.to_le_bytes());
                }
                Kv::U16(k, v) => {
                    string(&mut out, k);
                    out.extend_from_slice(&2u32.to_le_bytes());
                    out.extend_from_slice(&v.to_le_bytes());
                }
                Kv::Strings(k, n) => {
                    string(&mut out, k);
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&8u32.to_le_bytes());
                    out.extend_from_slice(&(*n as u64).to_le_bytes());
                    for i in 0..*n {
                        string(&mut out, &format!("tok{i}"));
                    }
                }
                Kv::Floats(k, n) => {
                    string(&mut out, k);
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&6u32.to_le_bytes());
                    out.extend_from_slice(&(*n as u64).to_le_bytes());
                    out.extend(std::iter::repeat_n(0u8, n * 4));
                }
            }
        }
        out.extend(std::iter::repeat_n(0u8, tail));
        out
    }

    /// A model's header: name, architecture, file type and context length.
    pub fn model(name: &str, arch: &str, file_type: u32, context: u64, tail: usize) -> Vec<u8> {
        let ctx = format!("{arch}.context_length");
        bytes(
            &[
                Kv::Str("general.architecture", arch),
                Kv::Str("general.name", name),
                Kv::U32("general.file_type", file_type),
                Kv::U64(&ctx, context),
                Kv::Strings("tokenizer.ggml.tokens", 50),
            ],
            tail,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::test_file::{self, Kv};

    /// AI4 T5: the attention numbers are read, after the architecture or
    /// before it, and the cache per token follows from them.
    #[test]
    fn the_estimates_numbers_are_read() {
        let b = test_file::bytes(
            &[
                Kv::U32("qwen2.block_count", 24),
                Kv::Str("general.architecture", "qwen2"),
                Kv::U32("qwen2.embedding_length", 896),
                Kv::U32("qwen2.attention.head_count", 14),
                Kv::U32("qwen2.attention.head_count_kv", 2),
                Kv::Strings("tokenizer.ggml.tokens", 100),
                Kv::U32("llama.block_count", 99),
            ],
            500,
        );
        let h = parse(&b).unwrap();
        assert_eq!(h.block_count, Some(24));
        assert_eq!((h.head_count, h.head_count_kv), (Some(14), Some(2)));
        assert_eq!((h.key_length, h.value_length), (None, None));
        // 24 layers × 2 heads × (64 + 64) × 2 bytes = 12 KiB a token.
        assert_eq!(h.kv_bytes_per_token(), Some(12_288));
        // Explicit key and value widths win over embedding / heads.
        let b = test_file::bytes(
            &[
                Kv::Str("general.architecture", "gemma3"),
                Kv::U32("gemma3.block_count", 10),
                Kv::U32("gemma3.attention.head_count", 8),
                Kv::U32("gemma3.attention.key_length", 256),
                Kv::U32("gemma3.attention.value_length", 128),
            ],
            0,
        );
        // No head_count_kv: every head is a key–value head.
        assert_eq!(
            parse(&b).unwrap().kv_bytes_per_token(),
            Some(10 * 8 * 384 * 2)
        );
        // Too little said: no number.
        let b = test_file::model("No heads", "llama", 15, 4096, 0);
        assert_eq!(parse(&b).unwrap().kv_bytes_per_token(), None);
    }
    use super::*;
    use std::io::Cursor;

    fn parse(b: &[u8]) -> Result<Header, Error> {
        read_from(Cursor::new(b.to_vec()), b.len() as u64)
    }

    #[test]
    fn name_type_and_context_are_read() {
        let b = test_file::model("Qwen3 8B", "qwen3", 15, 40960, 1000);
        let h = parse(&b).unwrap();
        assert_eq!(h.name.as_deref(), Some("Qwen3 8B"));
        assert_eq!(h.arch.as_deref(), Some("qwen3"));
        assert_eq!(h.file_type, Some(15));
        assert_eq!(h.context_length, Some(40960));
        assert_eq!(h.version, 3);
    }

    #[test]
    fn the_context_length_is_found_when_the_architecture_comes_later() {
        let b = test_file::bytes(
            &[
                Kv::U32("llama.context_length", 8192),
                Kv::Str("general.architecture", "llama"),
            ],
            0,
        );
        assert_eq!(parse(&b).unwrap().context_length, Some(8192));
    }

    #[test]
    fn split_parts_say_which_part_they_are() {
        let b = test_file::bytes(&[Kv::U16("split.no", 1), Kv::U16("split.count", 3)], 10);
        let h = parse(&b).unwrap();
        assert_eq!((h.split_no, h.split_count), (Some(1), Some(3)));
    }

    /// A big vocabulary is skipped by its lengths: the reader never holds
    /// it, and the header after it is still read.
    #[test]
    fn a_big_tokenizer_array_is_skipped() {
        let b = test_file::bytes(
            &[
                Kv::Strings("tokenizer.ggml.tokens", 200_000),
                Kv::Floats("tokenizer.ggml.scores", 200_000),
                Kv::Str("general.name", "After the vocabulary"),
            ],
            0,
        );
        assert!(b.len() > 2_000_000);
        assert_eq!(
            parse(&b).unwrap().name.as_deref(),
            Some("After the vocabulary")
        );
    }

    /// Never past the key–value section: the tensors aren't read. A reader
    /// that counts every byte read proves it.
    #[test]
    fn nothing_past_the_header_is_read() {
        struct Counting {
            inner: Cursor<Vec<u8>>,
            read: usize,
        }
        impl Read for Counting {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.inner.read(buf)?;
                self.read += n;
                Ok(n)
            }
        }
        impl Seek for Counting {
            fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
                self.inner.seek(pos)
            }
        }
        let b = test_file::model("Big", "llama", 7, 4096, 50_000_000);
        let len = b.len() as u64;
        let mut c = Counting {
            inner: Cursor::new(b),
            read: 0,
        };
        let h = read_from(&mut c, len).unwrap();
        assert_eq!(h.name.as_deref(), Some("Big"));
        assert!(c.read < 10_000, "read {} bytes", c.read);
    }

    #[test]
    fn broken_headers_are_errors_not_panics() {
        assert_eq!(parse(b"nope"), Err(Error::NotGguf));
        assert_eq!(parse(b""), Err(Error::NotGguf));
        let mut v1 = b"GGUF".to_vec();
        v1.extend_from_slice(&1u32.to_le_bytes());
        assert_eq!(parse(&v1), Err(Error::Version(1)));
        // Cut short inside the pairs.
        let b = test_file::model("Cut", "llama", 15, 4096, 0);
        assert!(matches!(parse(&b[..b.len() - 30]), Err(Error::Broken(_))));
        // A string length far past the end.
        let mut lie = b"GGUF".to_vec();
        lie.extend_from_slice(&3u32.to_le_bytes());
        lie.extend_from_slice(&0u64.to_le_bytes());
        lie.extend_from_slice(&1u64.to_le_bytes());
        lie.extend_from_slice(&u64::MAX.to_le_bytes());
        assert!(matches!(parse(&lie), Err(Error::Broken(_))));
        // An absurd number of pairs.
        let mut many = b"GGUF".to_vec();
        many.extend_from_slice(&3u32.to_le_bytes());
        many.extend_from_slice(&0u64.to_le_bytes());
        many.extend_from_slice(&u64::MAX.to_le_bytes());
        assert!(matches!(parse(&many), Err(Error::Broken(_))));
        // Every cut of a real header fails cleanly.
        let b = test_file::model("Every cut", "llama", 15, 4096, 0);
        for n in 0..b.len() {
            let _ = parse(&b[..n]);
        }
    }
}
