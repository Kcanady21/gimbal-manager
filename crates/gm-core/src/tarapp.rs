// SPDX-License-Identifier: GPL-3.0-or-later
//! Tar app archives (gimbal-manager-prompts/M52-apps-from-a-tar.md): format
//! detection by magic bytes, path/link safety, Electron ASAR reading,
//! refusal rules, program picking, identity, and icon choice. Pure logic:
//! `gm-system::tarapp` streams the archive and feeds entries here.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

/// Archive limits (M52 Part A).
pub const MAX_ARCHIVE_SIZE: u64 = 4 << 30;
pub const MAX_UNPACKED_SIZE: u64 = 10 << 30;
pub const MAX_ENTRIES: usize = 200_000;
pub const MAX_FILE_READ: u64 = 16 << 20;
/// Largest GNU long-name/link or PAX metadata header accepted (M52 r1 F7).
pub const MAX_META_HEADER: u64 = 1 << 20;
const TAR_BLOCK: usize = 512;
const EM_X86_64: u16 = 62;

/// Recognized tar filename extensions (longest first). Used only for menus,
/// CLI routing, and stripping the name to derive an app id/version; format
/// detection itself always goes by magic bytes.
pub const SUFFIXES: &[&str] = &[
    ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tbz2", ".tbz", ".tar.zst", ".tzst", ".tar",
];

const PLATFORM_TOKENS: &[&str] = &[
    "linux", "amd64", "x86", "x86_64", "x64", "64bit", "gnu", "musl", "glibc", "portable", "bin",
    "release", "stable", "static", "tar", "unknown",
];

const SOURCE_MARKERS: &[&str] = &[
    "configure",
    "CMakeLists.txt",
    "meson.build",
    "Makefile",
    "setup.py",
    "pyproject.toml",
    "Cargo.toml",
    "go.mod",
    "pom.xml",
    "build.gradle",
];

const EXCLUDED_DIRS: &[&str] = &[
    "lib",
    "libs",
    "plugins",
    "jbr",
    "jre",
    "locales",
    "swiftshader",
    "resources",
    "node_modules",
];

const ICON_EXTS: &[&str] = &[".svg", ".png", ".xpm"];
const ICON_BAD_STEMS: &[&str] = &[
    "tray",
    "symbolic",
    "mono",
    "small",
    "16",
    "22",
    "24",
    "notification",
    "status",
    "badge",
    "toolbar",
];
const FONT_EXTS: &[&str] = &[".ttf", ".otf", ".woff", ".woff2", ".ttc"];

/// Plain refusal sentences (T2).
pub const ERR_NOT_TAR: &str = "This isn't a tar archive Gimbal can read.";
pub const ERR_TOO_BIG: &str = "This archive is larger than 4 GiB, which Gimbal won't open.";
pub const ERR_UNPACKED_TOO_BIG: &str =
    "This archive unpacks to more than 10 GiB, which Gimbal won't open.";
pub const ERR_TOO_MANY_ENTRIES: &str =
    "This archive has more than 200,000 files, which Gimbal won't open.";
pub const ERR_HEADER_TOO_BIG: &str =
    "This archive has an unusually large file header, which Gimbal won't open.";
pub const ERR_UNSAFE_PATH: &str = "This archive has a path or link that leaves its folder.";
pub const ERR_DEVICE_FILE: &str = "This archive contains a device file, which Gimbal refuses.";
pub const ERR_SOURCE_CODE: &str = "This looks like source code, not a ready-made program.";
pub const ERR_CURSOR_THEME: &str = "This is a cursor theme, not an app.";
pub const ERR_ICON_THEME: &str = "This is an icon theme, not an app.";
pub const ERR_THEME_OR_FONTS: &str = "This is a theme or font pack, not an app.";
pub const ERR_LIBRARIES_ONLY: &str =
    "This archive only holds libraries, not a program you can start.";
pub const ERR_WRONG_ARCH: &str = "This program is built for a different processor (not x86-64).";
pub const ERR_NOTHING_TO_START: &str = "Gimbal couldn't find a program to start in this archive.";
pub const ERR_INSTALL_SH: &str = "This archive uses its own install.sh script. Extract it and choose Install with Gimbal Manager on the folder.";
pub const ERR_HAS_DEB: &str =
    "This archive holds a .deb file. Extract it and open that file instead.";
pub const ERR_HAS_APPIMAGE: &str =
    "This archive holds an AppImage. Extract it and open that file instead.";

/// Compression wrapper detected from the first bytes of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TarFormat {
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
}

impl TarFormat {
    pub fn label(self) -> &'static str {
        match self {
            TarFormat::Tar => "TAR",
            TarFormat::TarGz => "TAR.GZ",
            TarFormat::TarBz2 => "TAR.BZ2",
            TarFormat::TarXz => "TAR.XZ",
            TarFormat::TarZst => "TAR.ZST",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            TarFormat::Tar => "tar",
            TarFormat::TarGz => "tar.gz",
            TarFormat::TarBz2 => "tar.bz2",
            TarFormat::TarXz => "tar.xz",
            TarFormat::TarZst => "tar.zst",
        }
    }
}

/// Detects the tar format from the first bytes only (never the file name).
pub fn detect_format(head: &[u8]) -> Option<TarFormat> {
    if head.starts_with(b"\x1F\x8B") {
        return Some(TarFormat::TarGz);
    }
    if head.starts_with(b"BZh") && head.get(3).is_some_and(u8::is_ascii_digit) {
        return Some(TarFormat::TarBz2);
    }
    if head.starts_with(b"\xFD7zXZ\x00") {
        return Some(TarFormat::TarXz);
    }
    if head.starts_with(b"\x28\xB5\x2F\xFD") {
        return Some(TarFormat::TarZst);
    }
    if head.len() >= TAR_BLOCK && looks_like_tar(head) {
        return Some(TarFormat::Tar);
    }
    None
}

fn looks_like_tar(block: &[u8]) -> bool {
    if block.get(257..262) == Some(b"ustar") {
        return true;
    }
    tar_checksum(block)
        .is_some_and(|stored| stored == tar_sum(block, 0) || stored == tar_sum(block, 256))
}

fn tar_checksum(block: &[u8]) -> Option<u64> {
    let field = block.get(148..156)?;
    let text: Vec<u8> = field
        .iter()
        .copied()
        .take_while(|&b| b != 0)
        .filter(|&b| b != b' ')
        .collect();
    if text.is_empty() || !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(&text)
        .ok()
        .and_then(|s| u64::from_str_radix(s, 8).ok())
}

fn tar_sum(block: &[u8], high: i64) -> u64 {
    block
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                i64::from(b' ')
            } else {
                i64::from(b) - if b >= 128 { high } else { 0 }
            }
        })
        .sum::<i64>() as u64
}

/// Whether `name` ends with a recognized tar extension (case-insensitive).
pub fn has_tar_suffix(name: &str) -> bool {
    strip_suffix(name).is_some()
}

/// Strips the longest matching tar suffix (case-insensitive).
pub fn strip_suffix(name: &str) -> Option<&str> {
    let low = name.to_ascii_lowercase();
    for s in SUFFIXES {
        if low.ends_with(s) {
            return Some(&name[..name.len() - s.len()]);
        }
    }
    None
}

/// Checks a tar entry path and returns a clean relative path without leading
/// `./` or trailing `/`. Returns `Ok(None)` for the root entry `.` or empty
/// strings, or `Err(ERR_UNSAFE_PATH)` for absolute or `..` paths.
pub fn normalize_entry_path(raw: &str) -> Result<Option<String>, &'static str> {
    if raw.contains('\0') || raw.contains('\n') || raw.contains('\r') {
        return Err(ERR_UNSAFE_PATH);
    }
    if raw.starts_with('/') {
        return Err(ERR_UNSAFE_PATH);
    }
    let mut parts = Vec::new();
    for part in raw.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(ERR_UNSAFE_PATH);
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Ok(None);
    }
    Ok(Some(parts.join("/")))
}

/// Checks whether a symlink/hardlink target stays inside the archive root.
pub fn check_link_target(entry_path: &str, target: &str) -> Result<(), &'static str> {
    if target.contains('\0') || target.starts_with('/') {
        return Err(ERR_UNSAFE_PATH);
    }
    let mut depth: isize = entry_path.split('/').count().saturating_sub(1) as isize;
    for part in target.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            depth -= 1;
            if depth < 0 {
                return Err(ERR_UNSAFE_PATH);
            }
        } else {
            depth += 1;
        }
    }
    Ok(())
}

/// Checks whether a hard link target stays inside the archive root.
/// Unlike symlinks, tar hard link targets are relative to the archive top,
/// not the entry's parent directory (M52 r1 F5).
pub fn check_hardlink_target(target: &str) -> Result<(), &'static str> {
    if target.contains('\0') || target.starts_with('/') {
        return Err(ERR_UNSAFE_PATH);
    }
    let mut depth: isize = 0;
    for part in target.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            depth -= 1;
            if depth < 0 {
                return Err(ERR_UNSAFE_PATH);
            }
        } else {
            depth += 1;
        }
    }
    Ok(())
}

/// True for macOS AppleDouble metadata entries (`._*` or `__MACOSX/`).
pub fn is_macos_junk(rel: &str) -> bool {
    rel == "__MACOSX"
        || rel.starts_with("__MACOSX/")
        || rel.rsplit('/').next().is_some_and(|b| b.starts_with("._"))
}

/// Kind of a tar entry (device files are rejected before building this).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    Other,
}

/// One scanned tar entry with only the small header bytes we sampled.
#[derive(Debug, Clone)]
pub struct ScannedEntry {
    pub path: String,
    pub kind: EntryKind,
    pub size: u64,
    pub mode: u32,
    pub head: Vec<u8>,
}

/// If every non-empty entry sits under one top-level folder, returns that
/// folder's name and strips it from every entry in `entries`.
pub fn unwrap_top_dir(entries: &mut Vec<ScannedEntry>) -> Option<String> {
    let mut tops = BTreeSet::new();
    let mut has_root_file = false;
    let mut saw_dir = false;
    for e in entries.iter() {
        if let Some((first, _rest)) = e.path.split_once('/') {
            tops.insert(first.to_string());
            saw_dir = true;
        } else if e.kind == EntryKind::Dir {
            tops.insert(e.path.clone());
            saw_dir = true;
        } else {
            has_root_file = true;
        }
    }
    if has_root_file || !saw_dir || tops.len() != 1 {
        return None;
    }
    let top = tops.into_iter().next()?;
    let prefix = format!("{top}/");
    let mut out = Vec::with_capacity(entries.len());
    for mut e in entries.drain(..) {
        if e.path == top {
            continue;
        }
        if let Some(rest) = e.path.strip_prefix(&prefix) {
            if !rest.is_empty() {
                e.path = rest.to_string();
                out.push(e);
            }
        } else {
            out.push(e);
        }
    }
    *entries = out;
    Some(top)
}

/// Reads the ELF `e_machine` field if `head` starts with `\x7fELF`.
pub fn elf_machine(head: &[u8]) -> Option<u16> {
    if head.len() < 20 || &head[0..4] != b"\x7fELF" {
        return None;
    }
    let bytes: [u8; 2] = head[18..20].try_into().ok()?;
    match head[5] {
        1 => Some(u16::from_le_bytes(bytes)),
        2 => Some(u16::from_be_bytes(bytes)),
        _ => None,
    }
}

/// Reads PNG width & height from the IHDR chunk (first 24 bytes).
pub fn png_size(head: &[u8]) -> Option<(u32, u32)> {
    if head.len() < 24 || &head[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes(head[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(head[20..24].try_into().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// Splits a name on `-`, `_`, `.`, or space.
fn tokenize(s: &str) -> Vec<String> {
    s.split(['-', '_', '.', ' '])
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

fn looks_like_version_token(tok: &str) -> bool {
    let t = tok.strip_prefix(['v', 'V']).unwrap_or(tok);
    if t.is_empty() || !t.as_bytes()[0].is_ascii_digit() {
        return false;
    }
    t.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        && t.chars().any(|c| c.is_ascii_digit())
}

/// Finds a version number like `3.9.0.88839`, `v2.1.6`, `0.17.2` inside a name.
pub fn version_from_name(name: &str) -> Option<String> {
    let stem = strip_suffix(name).unwrap_or(name);
    for seg in stem.split(['-', '_', ' ']) {
        let s = seg.strip_prefix(['v', 'V']).unwrap_or(seg);
        let parts: Vec<&str> = s.split('.').collect();
        if parts.len() >= 2
            && parts[0].chars().all(|c| c.is_ascii_digit())
            && !parts[0].is_empty()
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()))
        {
            return Some(s.to_string());
        }
    }
    None
}

/// The version of a tar that names none (M52 r2 G2).
pub const UNKNOWN_VERSION: &str = "unknown";

/// The version a tar's download address names: in the file's own name, else
/// a GitHub release's tag (`…/releases/download/v1.33.0/zed-linux.tar.gz`),
/// else a folder (M52 r2 G2).
pub fn version_from_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let file = path.rsplit('/').next().unwrap_or("");
    if let Some(v) = version_from_name(file) {
        return Some(v);
    }
    if let Some((_, rest)) = path.split_once("/releases/download/") {
        let tag = rest.split('/').next().unwrap_or("");
        let v = tag.trim_start_matches(|c: char| !c.is_ascii_digit());
        return (!v.is_empty()
            && v.chars()
                .all(|c| c.is_ascii_alphanumeric() || ".+-_~".contains(c)))
        .then(|| v.to_string());
    }
    crate::deb_update::version_in_url(path)
}

/// What to say when an app's own version isn't known (G2).
pub fn unknown_version_line(found: &str) -> String {
    format!("Version {found} is out. Gimbal doesn't know which one you have.")
}

/// Whether a release is worth offering to someone who has `installed`: a
/// newer version, or any version when the installed one is unknown (G2).
pub fn worth_offering(found: &str, installed: &str) -> bool {
    !found.trim().is_empty()
        && (installed == UNKNOWN_VERSION || crate::debver::is_newer(found, installed))
}

/// Derives `(id, display_name, version)` from a filename or top folder name.
pub fn derive_from_name(raw: &str) -> (String, String, Option<String>) {
    let base = strip_suffix(raw).unwrap_or(raw);
    let version = version_from_name(raw);
    // Split on separators, keeping dotted versions intact so we can drop them.
    let id_tokens: Vec<String> = base
        .split(['-', '_', ' '])
        .filter(|t| !t.is_empty())
        .filter(|t| !looks_like_version_token(t))
        .filter(|t| !PLATFORM_TOKENS.contains(&t.to_ascii_lowercase().as_str()))
        .flat_map(|t| t.split('.'))
        .filter(|t| !t.is_empty())
        .filter(|t| !looks_like_version_token(t))
        .filter(|t| !PLATFORM_TOKENS.contains(&t.to_ascii_lowercase().as_str()))
        .map(|t| t.to_ascii_lowercase())
        .collect();
    let id = safe_id(&id_tokens.join("-"));
    let display = id_tokens
        .iter()
        .map(|t| {
            let mut c = t.chars();
            match c.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let display = if display.is_empty() {
        id.clone()
    } else {
        display
    };
    (id, display, version)
}

/// Makes an app id safe for `apps.json` and the Nix store.
pub fn safe_id(raw: &str) -> String {
    let mut id: String = raw
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "+-._".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    while id.contains("--") {
        id = id.replace("--", "-");
    }
    let id = id.trim_matches(['.', '-']).to_string();
    let mut id = id;
    id.truncate(100);
    if id.is_empty() { "app".into() } else { id }
}

/// Makes a safe `.desktop` file name (`<stem>.desktop`).
pub fn safe_desktop_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') {
        return None;
    }
    let stem = trimmed.strip_suffix(".desktop").unwrap_or(trimmed);
    let clean: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._+-".contains(*c))
        .collect();
    let clean = clean.trim_matches(['.', '-']);
    if clean.is_empty() || clean.len() > 100 {
        return None;
    }
    Some(format!("{clean}.desktop"))
}

/// Nix store file name for a stored tar archive.
pub fn store_file_name(id: &str, version: &str, format: TarFormat) -> String {
    let mut stem = safe_id(&format!("{id}-{version}"));
    stem.truncate(180);
    format!("{stem}.{}", format.extension())
}

/// Command-line binary name for `$out/bin/<bin_name>`.
pub fn bin_name(program: &str, id: &str) -> String {
    let base = program.rsplit('/').next().unwrap_or(program);
    let clean = base.strip_suffix(".sh").unwrap_or(base);
    if !clean.is_empty()
        && !clean.starts_with(['.', '-'])
        && clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
    {
        clean.to_string()
    } else {
        id.to_string()
    }
}

/// Validates a relative path stored in `apps.json` (`program`, `icon`, `desktop`, `iconAsar`).
pub fn rel_path_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 512
        && !p.starts_with('/')
        && !p.contains('\0')
        && !p.contains('\n')
        && !p.contains('\r')
        && !p.contains('\t')
        && p.split('/').all(|seg| seg != ".." && !seg.is_empty())
}

// ---- Bounded Electron ASAR reader ------------------------------------------

/// Parsed ASAR header: where the payload starts and the JSON directory index.
#[derive(Debug, Clone)]
pub struct AsarHeader {
    pub data_start: u64,
    pub index: serde_json::Value,
}

/// One file location inside an ASAR archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AsarEntry {
    /// Absolute byte offset from the start of the ASAR file.
    pub abs_offset: u64,
    pub size: u64,
}

/// Parses the 16-byte Electron ASAR prefix `(json_outer, json_len)`.
pub fn parse_asar_prefix(prefix: &[u8]) -> Result<(u64, usize), &'static str> {
    if prefix.len() < 16 {
        return Err("truncated ASAR header");
    }
    let data_size = u32::from_le_bytes(prefix[0..4].try_into().unwrap());
    let json_outer = u32::from_le_bytes(prefix[4..8].try_into().unwrap());
    let json_inner = u32::from_le_bytes(prefix[8..12].try_into().unwrap());
    let json_len = u32::from_le_bytes(prefix[12..16].try_into().unwrap());
    if data_size != 4
        || json_len == 0
        || (json_len as u64) > MAX_FILE_READ
        || json_inner < json_len
        || json_outer < json_inner
    {
        return Err("invalid ASAR header");
    }
    Ok((8u64 + u64::from(json_outer), json_len as usize))
}

/// Parses an ASAR archive header from its full byte slice or prefix slice.
pub fn parse_asar_header(bytes: &[u8]) -> Result<AsarHeader, &'static str> {
    let (data_start, json_len) = parse_asar_prefix(bytes)?;
    let end = 16usize.checked_add(json_len).ok_or("invalid ASAR header")?;
    let json_bytes = bytes.get(16..end).ok_or("truncated ASAR index")?;
    let index: serde_json::Value =
        serde_json::from_slice(json_bytes).map_err(|_| "corrupt ASAR index")?;
    if !index.get("files").is_some_and(serde_json::Value::is_object) {
        return Err("corrupt ASAR index");
    }
    Ok(AsarHeader { data_start, index })
}

/// Looks up a file inside a parsed ASAR header, checking offset & size bounds.
pub fn asar_lookup(header: &AsarHeader, total_len: u64, path: &str) -> Option<AsarEntry> {
    let mut node = &header.index;
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains('\\') {
            return None;
        }
        node = node.get("files")?.get(part)?;
    }
    if node
        .get("unpacked")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    let size = node.get("size")?.as_u64()?;
    if size > MAX_FILE_READ {
        return None;
    }
    let off = match node.get("offset")? {
        serde_json::Value::String(s) => s.parse::<u64>().ok()?,
        serde_json::Value::Number(n) => n.as_u64()?,
        _ => return None,
    };
    let abs_offset = header.data_start.checked_add(off)?;
    let end = abs_offset.checked_add(size)?;
    if end > total_len {
        return None;
    }
    Some(AsarEntry { abs_offset, size })
}

/// Reads a single file from an in-memory ASAR slice, bounds-checked.
pub fn asar_read_file<'a>(bytes: &'a [u8], path: &str) -> Option<&'a [u8]> {
    let hdr = parse_asar_header(bytes).ok()?;
    let entry = asar_lookup(&hdr, bytes.len() as u64, path)?;
    let start = usize::try_from(entry.abs_offset).ok()?;
    let end = start.checked_add(usize::try_from(entry.size).ok()?)?;
    bytes.get(start..end)
}

/// Subset of `package.json` we read from Electron apps.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageJson {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub product_name: String,
    #[serde(default)]
    pub desktop_name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: serde_json::Value,
    #[serde(default)]
    pub dependencies: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub dev_dependencies: BTreeMap<String, serde_json::Value>,
}

impl PackageJson {
    pub fn publisher(&self) -> Option<String> {
        match &self.author {
            serde_json::Value::String(s) => {
                let name = s.split('<').next().unwrap_or(s).trim();
                (!name.is_empty()).then(|| name.to_string())
            }
            serde_json::Value::Object(map) => map
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            _ => None,
        }
    }

    pub fn uses_electron_updater(&self) -> bool {
        self.dependencies.contains_key("electron-updater")
            || self.dev_dependencies.contains_key("electron-updater")
    }
}

/// Minimal parser for Mozilla/Zen `application.ini` `[App]` section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppIni {
    pub name: String,
    pub version: String,
    pub vendor: String,
}

pub fn parse_app_ini(text: &str) -> Option<AppIni> {
    let mut in_app = false;
    let mut ini = AppIni::default();
    for line in text.lines() {
        let s = line.trim();
        if s.starts_with('[') {
            in_app = s == "[App]";
        } else if in_app && let Some((k, v)) = s.split_once('=') {
            match k.trim() {
                "Name" => ini.name = v.trim().to_string(),
                "Version" => ini.version = v.trim().to_string(),
                "Vendor" => ini.vendor = v.trim().to_string(),
                _ => {}
            }
        }
    }
    (!ini.name.is_empty() || !ini.version.is_empty()).then_some(ini)
}

// ---- Analysis & selection --------------------------------------------------

/// A candidate executable found in the tar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub path: String,
    pub elf: bool,
    pub size: u64,
    pub score: i32,
}

/// Where the chosen icon lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IconSource {
    /// A file inside the tar archive (relative path).
    File(String),
    /// A file inside an ASAR archive (e.g. `resources/app.asar`, `icon.png`).
    Asar { asar: String, path: String },
}

/// Complete analysis of a tar archive (returned to the preview UI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TarInfo {
    pub format: TarFormat,
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub summary: String,
    pub desktop_name: String,
    /// Relative path to shipped `.desktop` inside the tar, if any.
    pub shipped_desktop: Option<String>,
    /// Best candidate program (relative path inside unwrapped root).
    pub program: String,
    /// All ranked candidate programs (best first).
    pub candidates: Vec<Candidate>,
    /// True when Gimbal shouldn't guess (equal top scores or Vulkan layer + multiple programs).
    pub ask_program: bool,
    /// Chosen icon, if found.
    pub icon: Option<IconSource>,
    pub electron: bool,
    pub command_only: bool,
    pub has_own_updater: bool,
    pub has_vulkan_layer: bool,
    pub notes: Vec<String>,
    /// Lowercased keys for matching `lib/tar-nixpkgs.nix` (T1).
    pub match_keys: Vec<String>,
    pub size: u64,
    pub unpacked_size: u64,
    pub entry_count: usize,
    /// Top folder that was unwrapped, if any.
    pub top_dir: Option<String>,
}

/// Small files read from the archive during the streaming pass.
#[derive(Debug, Default)]
pub struct SampledFiles {
    pub desktops: BTreeMap<String, String>,
    pub package_json: Option<PackageJson>,
    pub asar_path: Option<String>,
    pub asar_icons: Vec<String>,
    pub app_ini: Option<AppIni>,
    pub icon_heads: BTreeMap<String, Vec<u8>>,
}

fn name_excluded(basename: &str) -> bool {
    let low = basename.to_ascii_lowercase();
    if low == "chrome-sandbox" || low == "askpass" || low.starts_with("xdg-") {
        return true;
    }
    if low.ends_with(".so") || low.contains(".so.") {
        return true;
    }
    for word in [
        "crashpad",
        "-sandbox",
        "helper",
        "updater",
        "update",
        "uninstall",
        "install",
        "crash",
        "report",
    ] {
        if low.contains(word) {
            return true;
        }
    }
    false
}

fn path_in_excluded_dir(rel: &str) -> bool {
    let Some((dir, _)) = rel.rsplit_once('/') else {
        return false;
    };
    dir.split('/')
        .any(|p| EXCLUDED_DIRS.contains(&p.to_ascii_lowercase().as_str()))
}

fn is_icon_file(rel: &str) -> bool {
    let low = rel.to_ascii_lowercase();
    ICON_EXTS.iter().any(|ext| low.ends_with(ext))
}

fn icon_stem(rel: &str) -> String {
    let base = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    for ext in ICON_EXTS {
        if let Some(s) = base.strip_suffix(ext) {
            return s.to_string();
        }
    }
    base
}

fn icon_ext(rel: &str) -> &'static str {
    let low = rel.to_ascii_lowercase();
    if low.ends_with(".svg") {
        ".svg"
    } else if low.ends_with(".png") {
        ".png"
    } else {
        ".xpm"
    }
}

fn pick_best_icon(pool: &[&String], heads: &BTreeMap<String, Vec<u8>>) -> Option<String> {
    pool.iter()
        .min_by_key(|rel| {
            let stem = icon_stem(rel);
            let penalty: i32 = if ICON_BAD_STEMS.iter().any(|b| stem.contains(b)) {
                1
            } else {
                0
            };
            let ext = icon_ext(rel);
            let (rank, neg_area): (i32, i64) = if ext == ".svg" {
                (0, 0)
            } else if ext == ".png" {
                let wh = heads
                    .get(rel.as_str())
                    .map(|h| h.as_slice())
                    .and_then(png_size);
                match wh {
                    Some((w, h)) if w == h && w >= 48 => (1, -(i64::from(w) * i64::from(h))),
                    Some((w, h)) => (2, -(i64::from(w) * i64::from(h))),
                    None => (2, 0),
                }
            } else {
                (3, 0)
            };
            (penalty, rank, neg_area, (*rel).as_str())
        })
        .map(|s| (*s).clone())
}

/// The file name of the program an `Exec=` line starts, looking past
/// `env NAME=value …`. `lib/tar-desktop.py` in gimbal-nix rewrites the same
/// lines (M52 r2 G9).
fn exec_program_name(exec_val: &str) -> Option<String> {
    let mut rest = exec_val.trim();
    let mut after_env = false;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }
        let (word, tail) = match rest.strip_prefix('"') {
            Some(q) => q.split_once('"')?,
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        rest = tail;
        if after_env && word.contains('=') {
            continue;
        }
        let base = word.rsplit('/').next().unwrap_or(word);
        if base == "env" && !after_env {
            after_env = true;
            continue;
        }
        return (!base.is_empty()).then(|| base.to_string());
    }
}

/// Checks refusal rules and selects program, identity, icon, and match keys.
pub fn analyze(
    file_name: &str,
    size: u64,
    format: TarFormat,
    top_dir: Option<String>,
    entries: &[ScannedEntry],
    sampled: &SampledFiles,
) -> Result<TarInfo, String> {
    let unpacked_size: u64 = entries.iter().map(|e| e.size).sum();
    let entry_count = entries.len();

    let mut has_deb = false;
    let mut has_appimage = false;
    let mut has_source_marker = false;
    let mut has_cursor_theme = false;
    let mut has_index_theme = false;
    let mut has_icon_theme_dir = false;
    let mut has_gtk_theme_dir = false;
    let mut has_vulkan_layer = false;
    let mut has_install_sh = false;
    let mut has_so = false;
    let mut font_count = 0usize;
    let mut regular_count = 0usize;
    let mut has_resources_dir = false;
    let mut has_chrome_pak = false;
    let mut has_updater_bin = false;

    let mut cands_all: Vec<Candidate> = Vec::new();
    let mut cands_non_py: Vec<Candidate> = Vec::new();
    let mut wrong_arch_count = 0usize;

    for e in entries {
        let low = e.path.to_ascii_lowercase();
        let base = e.path.rsplit('/').next().unwrap_or(&e.path);
        let base_low = base.to_ascii_lowercase();
        let depth = e.path.matches('/').count();

        if e.kind == EntryKind::Dir {
            if base_low == "cursors" {
                has_cursor_theme = true;
            }
            if base_low == "resources" && depth == 0 {
                has_resources_dir = true;
            }
            if low.starts_with("gtk-3.0") || low.starts_with("gtk-4.0") || low.contains("/gtk-3.0")
            {
                has_gtk_theme_dir = true;
            }
            if low.starts_with("scalable/") || low.contains("/apps") && has_index_theme {
                has_icon_theme_dir = true;
            }
            continue;
        }
        if e.kind != EntryKind::File {
            continue;
        }
        regular_count += 1;

        if low.ends_with(".deb") && depth <= 1 {
            has_deb = true;
        }
        if low.ends_with(".appimage") && depth <= 1 {
            has_appimage = true;
        }
        if base_low == "cursor.theme" {
            has_cursor_theme = true;
        }
        if base_low == "index.theme" && depth <= 1 {
            has_index_theme = true;
        }
        if low.starts_with("share/vulkan/implicit_layer.d/")
            || low.starts_with("share/vulkan/explicit_layer.d/")
        {
            has_vulkan_layer = true;
        }
        if depth <= 1 && (base_low == "install.sh" || base_low == "setup.sh") {
            has_install_sh = true;
        }
        if depth <= 2 && SOURCE_MARKERS.contains(&base) {
            has_source_marker = true;
        }
        if base_low == "chrome_100_percent.pak" && depth == 0 {
            has_chrome_pak = true;
        }
        if depth == 0 && base_low == "updater" {
            has_updater_bin = true;
        }
        if base_low.ends_with(".so") || base_low.contains(".so.") {
            has_so = true;
        }
        if FONT_EXTS.iter().any(|ext| base_low.ends_with(ext)) {
            font_count += 1;
        }
        if low.contains("/apps/") || low.starts_with("scalable/") || low.contains("/scalable/") {
            has_icon_theme_dir = true;
        }

        // Candidate executable check.
        if depth > 3 || path_in_excluded_dir(&e.path) {
            continue;
        }
        if (e.mode & 0o111) == 0 {
            continue;
        }
        let is_elf = e.head.starts_with(b"\x7fELF");
        let is_script = e.head.starts_with(b"#!");
        if !is_elf && !is_script {
            continue;
        }
        if is_elf && elf_machine(&e.head) != Some(EM_X86_64) {
            wrong_arch_count += 1;
            continue;
        }
        if name_excluded(base) {
            continue;
        }
        let cand = Candidate {
            path: e.path.clone(),
            elf: is_elf,
            size: e.size,
            score: 0,
        };
        if !base_low.ends_with(".py") {
            cands_non_py.push(cand.clone());
        }
        cands_all.push(cand);
    }

    let mut cands = if !cands_non_py.is_empty() {
        cands_non_py
    } else {
        cands_all
            .into_iter()
            .filter(|c| c.path.to_ascii_lowercase().ends_with(".py"))
            .collect()
    };

    // Parse shipped Application .desktop files (not macOS junk) before
    // deciding whether script-only candidates should be refused (M52 r1 F6).
    let mut app_desktops: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (rel, text) in &sampled.desktops {
        let kv = crate::appimage::desktop_entry(text);
        let typ = kv
            .iter()
            .find(|(k, _)| k == "Type")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        if typ == "Application" {
            app_desktops.push((rel.clone(), kv));
        }
    }
    app_desktops.sort_by(|a, b| a.0.cmp(&b.0));

    let desktop_key = |kv: &[(String, String)], k: &str| -> Option<String> {
        kv.iter()
            .find(|(kk, _)| kk == k)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty())
    };

    let exec_names: BTreeSet<String> = app_desktops
        .iter()
        .filter_map(|(_, kv)| desktop_key(kv, "Exec").and_then(|v| exec_program_name(&v)))
        .collect();

    let has_real_app_candidate = cands.iter().any(|c| {
        if c.elf {
            return true;
        }
        let base = c.path.rsplit('/').next().unwrap_or(&c.path);
        let stem = base.strip_suffix(".sh").unwrap_or(base);
        exec_names.contains(base) || exec_names.contains(stem)
    });

    // Refusal rules (T2, M52 r1 F6): run when there are no candidates at all,
    // OR when no candidate is an x86-64 ELF and no shipped .desktop names one
    // (so source trees with an executable `configure` or icon themes with
    // `build.sh` are refused instead of installed as a command). A script
    // that can start may well bring libraries or programs for other
    // computers, as Java apps do, so those two rules are only for archives
    // with nothing to start (M52 r2 G8).
    let nothing_to_start = cands.is_empty();
    let refuse_if_marked = || -> Option<String> {
        if has_deb {
            Some(ERR_HAS_DEB.into())
        } else if has_appimage {
            Some(ERR_HAS_APPIMAGE.into())
        } else if has_cursor_theme {
            Some(ERR_CURSOR_THEME.into())
        } else if has_index_theme && has_icon_theme_dir {
            Some(ERR_ICON_THEME.into())
        } else if has_gtk_theme_dir || (font_count > 0 && font_count * 2 >= regular_count.max(1)) {
            Some(ERR_THEME_OR_FONTS.into())
        } else if nothing_to_start && wrong_arch_count > 0 {
            Some(ERR_WRONG_ARCH.into())
        } else if has_install_sh {
            Some(ERR_INSTALL_SH.into())
        } else if has_source_marker {
            Some(ERR_SOURCE_CODE.into())
        } else if nothing_to_start && has_so {
            Some(ERR_LIBRARIES_ONLY.into())
        } else {
            None
        }
    };

    if cands.is_empty() {
        return Err(refuse_if_marked().unwrap_or_else(|| ERR_NOTHING_TO_START.into()));
    }
    if !has_real_app_candidate && let Some(err) = refuse_if_marked() {
        return Err(err);
    }

    let electron = has_resources_dir && has_chrome_pak;
    let pkg = sampled.package_json.as_ref();
    let ini = sampled.app_ini.as_ref();

    // Base identity from file name / top dir (fallback).
    let (file_id, file_display, file_ver) = derive_from_name(file_name);
    let top_derived = top_dir.as_deref().map(derive_from_name);

    // Choose primary shipped desktop (prefer one whose stem matches the id).
    let primary_desktop = app_desktops
        .iter()
        .min_by_key(|(rel, _)| {
            let stem = rel
                .rsplit('/')
                .next()
                .unwrap_or(rel)
                .trim_end_matches(".desktop")
                .to_ascii_lowercase();
            let matches_id = stem == file_id
                || pkg.is_some_and(|p| stem == p.name.to_ascii_lowercase())
                || top_derived.as_ref().is_some_and(|(tid, _, _)| stem == *tid);
            (!matches_id, rel.matches('/').count(), rel.as_str())
        })
        .cloned();

    // Identity order (Part A): shipped .desktop -> package.json -> application.ini -> filename.
    // Never Electron's top-level `version` file!
    let name = primary_desktop
        .as_ref()
        .and_then(|(_, kv)| desktop_key(kv, "Name"))
        .or_else(|| {
            pkg.and_then(|p| {
                if !p.product_name.is_empty() {
                    Some(p.product_name.clone())
                } else if !p.name.is_empty() {
                    Some(p.name.clone())
                } else {
                    None
                }
            })
        })
        .or_else(|| ini.map(|i| i.name.clone()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| file_display.clone());

    let summary = primary_desktop
        .as_ref()
        .and_then(|(_, kv)| desktop_key(kv, "Comment"))
        .or_else(|| pkg.map(|p| p.description.clone()).filter(|s| !s.is_empty()))
        .unwrap_or_default();

    let version = pkg
        .map(|p| p.version.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| ini.map(|i| i.version.clone()).filter(|s| !s.is_empty()))
        .or(file_ver)
        .or_else(|| top_derived.as_ref().and_then(|(_, _, v)| v.clone()))
        .unwrap_or_else(|| UNKNOWN_VERSION.into());

    let publisher = pkg
        .and_then(PackageJson::publisher)
        .or_else(|| ini.map(|i| i.vendor.clone()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "Unknown publisher".into());

    let id = pkg
        .map(|p| p.name.clone())
        .filter(|s| !s.is_empty())
        .map(|s| safe_id(&s))
        .or_else(|| {
            primary_desktop
                .as_ref()
                .map(|(rel, _)| {
                    rel.rsplit('/')
                        .next()
                        .unwrap_or(rel)
                        .trim_end_matches(".desktop")
                })
                .filter(|s| !s.is_empty())
                .map(safe_id)
        })
        .or_else(|| ini.map(|i| safe_id(&i.name)).filter(|s| s != "app"))
        .unwrap_or_else(|| file_id.clone());

    let desktop_name = pkg
        .and_then(|p| safe_desktop_name(&p.desktop_name))
        .or_else(|| {
            primary_desktop
                .as_ref()
                .and_then(|(rel, _)| safe_desktop_name(rel.rsplit('/').next().unwrap_or(rel)))
        })
        .unwrap_or_else(|| format!("{id}.desktop"));

    // Score executable candidates.
    let id_tokens: BTreeSet<String> = tokenize(&id).into_iter().collect();
    let elf_by_name: BTreeMap<String, &Candidate> = cands
        .iter()
        .filter(|c| c.elf)
        .map(|c| {
            let b = c.path.rsplit('/').next().unwrap_or(&c.path).to_string();
            (b, c)
        })
        .collect();
    let mut sh_wins = BTreeSet::new();
    let mut elf_demoted = BTreeSet::new();
    for c in &cands {
        let b = c.path.rsplit('/').next().unwrap_or(&c.path);
        if let Some(stem) = b.strip_suffix(".sh").or_else(|| b.strip_suffix(".SH"))
            && let Some(other) = elf_by_name.get(stem)
            && other.path != c.path
            && other.size < 50 * 1024
        {
            sh_wins.insert(c.path.clone());
            elf_demoted.insert(other.path.clone());
        }
    }

    let desktop_stem_low = desktop_name
        .trim_end_matches(".desktop")
        .to_ascii_lowercase();
    for c in &mut cands {
        let base = c.path.rsplit('/').next().unwrap_or(&c.path);
        let stem = base.strip_suffix(".sh").unwrap_or(base);
        let stem_low = stem.to_ascii_lowercase();
        let mut s = 0i32;
        if exec_names.contains(stem) || exec_names.contains(base) {
            s += 20;
        }
        if stem_low == id || stem_low == desktop_stem_low || stem_low == file_id {
            s += 10;
        }
        if electron && !c.path.contains('/') && c.elf {
            s += 12;
        }
        if tokenize(&stem_low).iter().any(|t| id_tokens.contains(t)) {
            s += 5;
        }
        let depth = c.path.matches('/').count();
        if depth == 0 || (depth == 1 && c.path.to_ascii_lowercase().starts_with("bin/")) {
            s += 3;
        }
        if c.elf && !elf_demoted.contains(&c.path) {
            s += 2;
        }
        if sh_wins.contains(&c.path) {
            s += 2;
        }
        if base.to_ascii_lowercase().ends_with("-bin")
            || base.to_ascii_lowercase().ends_with(".bin")
        {
            s -= 4;
        }
        c.score = s;
    }
    cands.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.path.len().cmp(&b.path.len()))
            .then_with(|| a.path.cmp(&b.path))
    });

    let program = cands[0].path.clone();
    let ask_program = cands.len() > 1 && (has_vulkan_layer || cands[0].score == cands[1].score);

    // Icon selection (Part A).
    let icon_files: Vec<&String> = entries
        .iter()
        .filter(|e| e.kind == EntryKind::File && is_icon_file(&e.path))
        .map(|e| &e.path)
        .collect();
    let shipped_icon = primary_desktop
        .as_ref()
        .and_then(|(_, kv)| desktop_key(kv, "Icon"));

    let mut icon: Option<IconSource> = None;
    if let Some(val) = shipped_icon.as_deref() {
        if val.contains('/') {
            let trimmed = val.trim_start_matches('/');
            if icon_files.iter().any(|p| p.as_str() == trimmed) {
                icon = Some(IconSource::File(trimmed.to_string()));
            }
        } else {
            let target = val.to_ascii_lowercase();
            let pool: Vec<&String> = icon_files
                .iter()
                .copied()
                .filter(|p| icon_stem(p) == target)
                .collect();
            if let Some(hit) = pick_best_icon(&pool, &sampled.icon_heads) {
                icon = Some(IconSource::File(hit));
            }
        }
    }
    if icon.is_none() {
        let pool: Vec<&String> = icon_files
            .iter()
            .copied()
            .filter(|p| {
                let low = p.to_ascii_lowercase();
                low.split('/').any(|seg| seg == "icons" || seg == "pixmaps")
            })
            .collect();
        if let Some(hit) = pick_best_icon(&pool, &sampled.icon_heads) {
            icon = Some(IconSource::File(hit));
        }
    }
    if icon.is_none() {
        let prog_stem = program
            .rsplit('/')
            .next()
            .unwrap_or(&program)
            .strip_suffix(".sh")
            .unwrap_or(&program)
            .to_ascii_lowercase();
        let prog_tokens: BTreeSet<String> = tokenize(&prog_stem).into_iter().collect();
        let pool: Vec<&String> = icon_files
            .iter()
            .copied()
            .filter(|p| p.matches('/').count() <= 4)
            .filter(|p| {
                let st = icon_stem(p);
                tokenize(&st)
                    .iter()
                    .any(|t| id_tokens.contains(t) || prog_tokens.contains(t))
            })
            .collect();
        if let Some(hit) = pick_best_icon(&pool, &sampled.icon_heads) {
            icon = Some(IconSource::File(hit));
        }
    }
    if icon.is_none()
        && let Some(asar) = sampled.asar_path.as_deref()
        && let Some(hit) = pick_best_icon(
            &sampled.asar_icons.iter().collect::<Vec<_>>(),
            &sampled.icon_heads,
        )
    {
        icon = Some(IconSource::Asar {
            asar: asar.to_string(),
            path: hit,
        });
    }
    if icon.is_none() {
        let generic = [
            "icon".to_string(),
            "logo".to_string(),
            "app".to_string(),
            format!("{id}-icon"),
            format!("{id}-logo"),
        ];
        let pool: Vec<&String> = icon_files
            .iter()
            .copied()
            .filter(|p| {
                let st = icon_stem(p);
                generic.contains(&st)
                    || p.to_ascii_lowercase()
                        .split('/')
                        .any(|seg| seg == "resources")
            })
            .collect();
        if let Some(hit) = pick_best_icon(&pool, &sampled.icon_heads) {
            icon = Some(IconSource::File(hit));
        }
    }

    // Firefox and its relatives (`application.ini`) ship no `.desktop` but do
    // open windows (M52 r2 G6).
    let command_only = primary_desktop.is_none() && !electron && ini.is_none();
    let has_own_updater = pkg.is_some_and(PackageJson::uses_electron_updater) || has_updater_bin;

    let mut notes = Vec::new();
    if has_vulkan_layer {
        notes.push("This archive includes a Vulkan layer, which Gimbal won't set up.".into());
    }
    if has_own_updater {
        notes.push(
            "This app's built-in updater won't work here. Install a newer tar file to update it."
                .into(),
        );
    }

    // Keys for matching `lib/tar-nixpkgs.nix` (T1).
    let mut match_keys = Vec::new();
    let mut push_key = |raw: &str| {
        let k = raw.trim().to_ascii_lowercase();
        if !k.is_empty() && !match_keys.contains(&k) {
            match_keys.push(k);
        }
    };
    if let Some(p) = pkg {
        push_key(&p.name);
        push_key(&p.product_name);
    }
    if let Some((rel, _)) = &primary_desktop {
        let stem = rel
            .rsplit('/')
            .next()
            .unwrap_or(rel)
            .trim_end_matches(".desktop");
        push_key(stem);
    }
    push_key(desktop_name.trim_end_matches(".desktop"));
    push_key(&id);
    push_key(&name);
    push_key(&file_id);
    push_key(&bin_name(&program, &id));

    Ok(TarInfo {
        format,
        id,
        name,
        version,
        publisher,
        summary,
        desktop_name,
        shipped_desktop: primary_desktop.map(|(rel, _)| rel),
        program,
        candidates: cands,
        ask_program,
        icon,
        electron,
        command_only,
        has_own_updater,
        has_vulkan_layer,
        notes,
        match_keys,
        size,
        unpacked_size,
        entry_count,
        top_dir,
    })
}

/// Fixture helper for building synthetic ELF headers in tests.
#[doc(hidden)]
pub mod testing {
    pub fn elf_head(machine: u16) -> Vec<u8> {
        let mut h = vec![0u8; 64];
        h[0..4].copy_from_slice(b"\x7fELF");
        h[4] = 2; // 64-bit
        h[5] = 1; // little-endian
        h[6] = 1;
        h[18..20].copy_from_slice(&machine.to_le_bytes());
        h
    }

    pub fn build_asar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        let mut map = serde_json::Map::new();
        for (name, data) in files {
            let offset = body.len();
            body.extend_from_slice(data);
            map.insert(
                (*name).to_string(),
                serde_json::json!({
                    "size": data.len(),
                    "offset": offset.to_string(),
                }),
            );
        }
        let json = serde_json::to_vec(&serde_json::json!({ "files": map })).unwrap();
        let pad = (4 - (json.len() % 4)) % 4;
        let json_padded = json.len() + pad;
        let json_inner = json_padded + 4;
        let json_outer = json_inner + 4;
        let mut out = Vec::with_capacity(16 + json_padded + body.len());
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&(json_outer as u32).to_le_bytes());
        out.extend_from_slice(&(json_inner as u32).to_le_bytes());
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(&json);
        out.resize(16 + json_padded, 0);
        out.extend_from_slice(&body);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, mode: u32, size: u64, head: Vec<u8>) -> ScannedEntry {
        ScannedEntry {
            path: path.into(),
            kind: EntryKind::File,
            size,
            mode,
            head,
        }
    }

    fn dir(path: &str) -> ScannedEntry {
        ScannedEntry {
            path: path.into(),
            kind: EntryKind::Dir,
            size: 0,
            mode: 0o755,
            head: Vec::new(),
        }
    }

    #[test]
    fn format_is_detected_by_bytes_only() {
        assert_eq!(detect_format(b"\x1F\x8B\x08\x00"), Some(TarFormat::TarGz));
        assert_eq!(detect_format(b"BZh91AY&SY"), Some(TarFormat::TarBz2));
        assert_eq!(detect_format(b"\xFD7zXZ\x00"), Some(TarFormat::TarXz));
        assert_eq!(detect_format(b"\x28\xB5\x2F\xFD"), Some(TarFormat::TarZst));
        let mut block = vec![0u8; 512];
        block[257..262].copy_from_slice(b"ustar");
        assert_eq!(detect_format(&block), Some(TarFormat::Tar));
        assert_eq!(detect_format(b"PK\x03\x04"), None);
        assert_eq!(detect_format(b"!<arch>\n"), None);
    }

    #[test]
    fn paths_and_links_are_checked_and_top_dir_unwrapped() {
        assert_eq!(
            normalize_entry_path("./foo/bar"),
            Ok(Some("foo/bar".into()))
        );
        assert_eq!(normalize_entry_path("."), Ok(None));
        assert_eq!(normalize_entry_path("/etc/passwd"), Err(ERR_UNSAFE_PATH));
        assert_eq!(normalize_entry_path("a/../../b"), Err(ERR_UNSAFE_PATH));
        assert_eq!(check_link_target("bin/a", "../lib/x.so"), Ok(()));
        assert_eq!(
            check_link_target("bin/a", "../../etc/passwd"),
            Err(ERR_UNSAFE_PATH)
        );
        assert_eq!(check_link_target("a", "/etc/passwd"), Err(ERR_UNSAFE_PATH));
        assert!(is_macos_junk("._foo"));
        assert!(is_macos_junk("__MACOSX/bar"));

        let mut entries = vec![
            dir("App-x64"),
            file("App-x64/app", 0o755, 100, testing::elf_head(EM_X86_64)),
        ];
        assert_eq!(unwrap_top_dir(&mut entries), Some("App-x64".into()));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "app");
    }

    #[test]
    fn asar_reader_is_bounded_and_rejects_broken_indexes() {
        let asar = testing::build_asar(&[
            (
                "package.json",
                br#"{"name":"antigravity","version":"2.42.0"}"#,
            ),
            ("icon.png", b"PNGDATA"),
        ]);
        assert_eq!(
            asar_read_file(&asar, "package.json"),
            Some(&br#"{"name":"antigravity","version":"2.42.0"}"#[..])
        );
        assert_eq!(asar_read_file(&asar, "icon.png"), Some(&b"PNGDATA"[..]));
        assert_eq!(asar_read_file(&asar, "../etc/passwd"), None);
        assert!(parse_asar_header(b"short").is_err());
        let mut bad = asar.clone();
        bad[12..16].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        assert!(parse_asar_header(&bad).is_err());
    }

    #[test]
    fn electron_app_uses_package_json_not_electron_version_file() {
        let entries = vec![
            file(
                "antigravity-app",
                0o755,
                200_000_000,
                testing::elf_head(EM_X86_64),
            ),
            file(
                "chrome-sandbox",
                0o755,
                15_000,
                testing::elf_head(EM_X86_64),
            ),
            file(
                "chrome_crashpad_handler",
                0o755,
                1_900_000,
                testing::elf_head(EM_X86_64),
            ),
            file("chrome_100_percent.pak", 0o644, 700_000, Vec::new()),
            file("version", 0o644, 6, b"44.9.1".to_vec()),
            dir("resources"),
            file("resources/app.asar", 0o644, 8_000_000, Vec::new()),
            file(
                "resources/bin/language_server",
                0o755,
                10_000_000,
                testing::elf_head(EM_X86_64),
            ),
        ];
        let pkg: PackageJson = serde_json::from_str(
            r#"{"name":"antigravity","productName":"Antigravity","desktopName":"antigravity-app.desktop","version":"2.42.0","description":"Agentic app","author":{"name":"Google"},"dependencies":{"electron-updater":"^6.8.9"}}"#,
        )
        .unwrap();
        let sampled = SampledFiles {
            package_json: Some(pkg),
            asar_path: Some("resources/app.asar".into()),
            asar_icons: vec!["trayTemplate.png".into(), "icon.png".into()],
            ..Default::default()
        };
        let info = analyze(
            "Antigravity.tar.gz",
            234_000_000,
            TarFormat::TarGz,
            Some("Antigravity-x64".into()),
            &entries,
            &sampled,
        )
        .unwrap();
        assert_eq!(info.id, "antigravity");
        assert_eq!(info.name, "Antigravity");
        assert_eq!(info.version, "2.42.0");
        assert_eq!(info.publisher, "Google");
        assert_eq!(info.desktop_name, "antigravity-app.desktop");
        assert_eq!(info.program, "antigravity-app");
        assert!(!info.ask_program);
        assert!(info.electron);
        assert!(info.has_own_updater);
        assert_eq!(
            info.icon,
            Some(IconSource::Asar {
                asar: "resources/app.asar".into(),
                path: "icon.png".into(),
            })
        );
        assert!(info.match_keys.contains(&"antigravity".into()));
    }

    #[test]
    fn refusals_are_each_in_their_own_sentence() {
        let refused = |entries: Vec<ScannedEntry>| {
            analyze(
                "test.tar.xz",
                1000,
                TarFormat::TarXz,
                None,
                &entries,
                &SampledFiles::default(),
            )
            .unwrap_err()
        };
        assert_eq!(
            refused(vec![file("Cargo.toml", 0o644, 10, Vec::new())]),
            ERR_SOURCE_CODE
        );
        assert_eq!(
            refused(vec![
                dir("cursors"),
                file("index.theme", 0o644, 10, Vec::new())
            ]),
            ERR_CURSOR_THEME
        );
        assert_eq!(
            refused(vec![file("app", 0o755, 100, testing::elf_head(183))]),
            ERR_WRONG_ARCH
        );
        assert_eq!(
            refused(vec![file("install.sh", 0o755, 10, b"#!/bin/sh".to_vec())]),
            ERR_INSTALL_SH
        );
        assert_eq!(
            refused(vec![file("install.sh", 0o644, 10, Vec::new())]),
            ERR_INSTALL_SH
        );
        assert_eq!(
            refused(vec![file("libfoo.so.1", 0o644, 10, Vec::new())]),
            ERR_LIBRARIES_ONLY
        );
        assert_eq!(
            refused(vec![file("app.deb", 0o644, 10, Vec::new())]),
            ERR_HAS_DEB
        );
        assert_eq!(
            refused(vec![file("app.AppImage", 0o755, 10, Vec::new())]),
            ERR_HAS_APPIMAGE
        );
        assert_eq!(
            refused(vec![file("README.md", 0o644, 10, Vec::new())]),
            ERR_NOTHING_TO_START
        );
    }

    #[test]
    fn single_command_and_two_equal_programs_and_vulkan_layer() {
        let cli = vec![file("mytool", 0o755, 100, testing::elf_head(EM_X86_64))];
        let info = analyze(
            "mytool-1.0.tar.gz",
            100,
            TarFormat::TarGz,
            None,
            &cli,
            &SampledFiles::default(),
        )
        .unwrap();
        assert!(info.command_only);
        assert!(!info.ask_program);

        let two = vec![
            file("alpha", 0o755, 100, testing::elf_head(EM_X86_64)),
            file("beta", 0o755, 100, testing::elf_head(EM_X86_64)),
        ];
        let info = analyze(
            "pack-1.0.tar.gz",
            100,
            TarFormat::TarGz,
            None,
            &two,
            &SampledFiles::default(),
        )
        .unwrap();
        assert!(info.ask_program);

        let vk = vec![
            file("bin/lsfg-vk-cli", 0o755, 100, testing::elf_head(EM_X86_64)),
            file("bin/lsfg-vk-ui", 0o755, 100, testing::elf_head(EM_X86_64)),
            file(
                "share/vulkan/implicit_layer.d/layer.json",
                0o644,
                10,
                Vec::new(),
            ),
            file(
                "share/applications/gay.pancake.lsfg-vk-ui.desktop",
                0o644,
                100,
                Vec::new(),
            ),
        ];
        let mut s = SampledFiles::default();
        s.desktops.insert(
            "share/applications/gay.pancake.lsfg-vk-ui.desktop".into(),
            "[Desktop Entry]\nType=Application\nName=Configure lsfg-vk\nExec=lsfg-vk-ui %U\n"
                .into(),
        );
        let info = analyze("lsfg-vk-2.0.tar.xz", 100, TarFormat::TarXz, None, &vk, &s).unwrap();
        assert!(info.ask_program);
        assert!(info.has_vulkan_layer);
        assert!(info.notes.iter().any(|n| n.contains("Vulkan layer")));
    }

    #[test]
    fn f6_source_and_theme_with_scripts_refused_but_script_tool_accepted() {
        let refused = |entries: Vec<ScannedEntry>| {
            analyze(
                "src-1.0.tar.gz",
                1000,
                TarFormat::TarGz,
                None,
                &entries,
                &SampledFiles::default(),
            )
            .unwrap_err()
        };
        // Autotools source tree with executable configure script.
        assert_eq!(
            refused(vec![
                file("configure", 0o755, 500, b"#!/bin/sh\necho hi".to_vec()),
                file("Makefile.in", 0o644, 100, Vec::new()),
            ]),
            ERR_SOURCE_CODE
        );
        // Rust source tree with Cargo.toml + executable scripts/check.sh.
        assert_eq!(
            refused(vec![
                file("Cargo.toml", 0o644, 100, Vec::new()),
                file("scripts/check.sh", 0o755, 100, b"#!/bin/sh\n".to_vec()),
            ]),
            ERR_SOURCE_CODE
        );
        // Icon theme with executable build.sh.
        assert_eq!(
            refused(vec![
                file("index.theme", 0o644, 100, Vec::new()),
                file("16x16/apps/foo.png", 0o644, 100, Vec::new()),
                file("build.sh", 0o755, 100, b"#!/bin/sh\n".to_vec()),
            ]),
            ERR_ICON_THEME
        );
        // Standalone script-only tool with no source/theme markers still installs.
        let ok = analyze(
            "myscript-1.0.tar.gz",
            100,
            TarFormat::TarGz,
            None,
            &[file(
                "myscript.sh",
                0o755,
                100,
                b"#!/bin/sh\necho ok".to_vec(),
            )],
            &SampledFiles::default(),
        )
        .unwrap();
        assert!(ok.command_only);
        assert_eq!(ok.program, "myscript.sh");
    }

    #[test]
    fn g2_versions_from_the_download_address() {
        let v = |u: &str| version_from_url(u);
        let gh = "https://github.com/o/r/releases/download";
        assert_eq!(
            v(&format!("{gh}/v1.33.0/zed-linux-x86_64.tar.gz")).as_deref(),
            Some("1.33.0")
        );
        assert_eq!(
            v(&format!("{gh}/1.27.1b/zen.linux-x86_64.tar.xz")).as_deref(),
            Some("1.27.1b")
        );
        assert_eq!(
            v(&format!("{gh}/cli-v2.0/x-1.9-linux-x86_64.tar.gz")).as_deref(),
            Some("1.9")
        );
        assert_eq!(v(&format!("{gh}/nightly/x-linux-x86_64.tar.gz")), None);
        assert_eq!(
            v("https://example.org/prod/7.2.5/app-linux.tar.gz").as_deref(),
            Some("7.2.5")
        );
        assert_eq!(v("https://example.org/app-linux.tar.gz"), None);

        assert!(worth_offering("1.33.0", UNKNOWN_VERSION));
        assert!(worth_offering("2.0", "1.0"));
        assert!(!worth_offering("1.0", "1.0"));
        assert!(!worth_offering("", UNKNOWN_VERSION));
    }

    #[test]
    fn g6_a_browser_with_application_ini_is_a_window_app() {
        let files = [
            file("zen", 0o755, 100, testing::elf_head(EM_X86_64)),
            file("application.ini", 0o644, 100, Vec::new()),
        ];
        let sampled = SampledFiles {
            app_ini: parse_app_ini("[App]\nVendor=Mozilla\nName=Zen\nVersion=1.26b\n"),
            ..Default::default()
        };
        let read = |s: &SampledFiles| {
            analyze("zen.tar.xz", 100, TarFormat::TarXz, None, &files, s).unwrap()
        };
        assert!(sampled.app_ini.is_some());
        assert!(!read(&sampled).command_only);
        assert!(read(&SampledFiles::default()).command_only);
    }

    #[test]
    fn g8_a_script_app_with_libraries_is_accepted() {
        let mut files = vec![
            file("bin/japp", 0o755, 100, b"#!/bin/sh\nexec java".to_vec()),
            file("lib/libnative.so", 0o644, 100, testing::elf_head(EM_X86_64)),
            file("tools/helper-arm", 0o755, 100, testing::elf_head(183)),
        ];
        let read = |files: &[ScannedEntry]| {
            analyze(
                "japp-1.0.tar.gz",
                100,
                TarFormat::TarGz,
                None,
                files,
                &SampledFiles::default(),
            )
        };
        assert_eq!(read(&files).unwrap().program, "bin/japp");
        // With no script left there's nothing to start: both rules hold.
        files.remove(0);
        assert_eq!(read(&files).unwrap_err(), ERR_WRONG_ARCH);
        files.remove(1);
        assert_eq!(read(&files).unwrap_err(), ERR_LIBRARIES_ONLY);
    }

    #[test]
    fn g9_the_program_an_exec_line_starts() {
        let p = |s: &str| exec_program_name(s);
        assert_eq!(p("demo %U").as_deref(), Some("demo"));
        assert_eq!(p("env FOO=1 BAR=x demo %U").as_deref(), Some("demo"));
        assert_eq!(p("/usr/bin/env A=1 /opt/x/demo").as_deref(), Some("demo"));
        assert_eq!(p("env \"A=b c\" demo").as_deref(), Some("demo"));
        assert_eq!(p("\"/opt/e/My Demo\" --flag").as_deref(), Some("My Demo"));
        assert_eq!(p("sh -c 'demo'").as_deref(), Some("sh"));
        assert_eq!(p("env FOO=1"), None);
        assert_eq!(p(""), None);
    }

    #[test]
    fn f4_bin_name_and_f10_command_only_with_multiple_programs() {
        assert_eq!(bin_name("bin/_tool", "id"), "_tool");
        assert_eq!(bin_name("bin/+tool", "id"), "+tool");
        assert_eq!(bin_name("My App", "my-app"), "my-app");
        assert_eq!(bin_name("bin/tool.sh", "id"), "tool");

        // F10 / T7: command_only is true for any tar without .desktop and not Electron,
        // even when there are multiple candidates.
        let two = vec![
            file("alpha", 0o755, 100, testing::elf_head(EM_X86_64)),
            file("beta", 0o755, 100, testing::elf_head(EM_X86_64)),
        ];
        let info = analyze(
            "pack-1.0.tar.gz",
            100,
            TarFormat::TarGz,
            None,
            &two,
            &SampledFiles::default(),
        )
        .unwrap();
        assert!(info.ask_program);
        assert!(info.command_only);
    }
}
