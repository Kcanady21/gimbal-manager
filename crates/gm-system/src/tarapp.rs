// SPDX-License-Identifier: GPL-3.0-or-later
//! Streaming tar archive reader for Gimbal Manager's preview (M52 T3, Part A).
//! Never unpacks the archive and never runs anything in it. Reads only headers
//! and a few small bounded files (`*.desktop`, `application.ini`,
//! `resources/app/package.json`, `resources/app.asar` metadata, and PNG IHDR
//! headers).

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use bzip2::read::MultiBzDecoder;
use flate2::read::MultiGzDecoder;
use gm_core::tarapp::{
    self, ERR_DEVICE_FILE, ERR_HEADER_TOO_BIG, ERR_NOT_TAR, ERR_TOO_BIG, ERR_TOO_MANY_ENTRIES,
    ERR_UNPACKED_TOO_BIG, EntryKind, PackageJson, SampledFiles, ScannedEntry, TarFormat, TarInfo,
};
use lzma_rust2::XzReader;
use ruzstd::decoding::StreamingDecoder;
use tar::{EntryType, GnuExtSparseHeader, Header};

/// What the preview shows about a tar archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TarPreview {
    pub info: TarInfo,
    /// Where the browser saved it from (`user.xdg.origin.url`), https only.
    pub url: Option<String>,
}

/// Checks whether the file's first bytes look like any of the five tar formats.
pub fn is_tar(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut head = [0u8; 512];
    let n = f.read(&mut head).unwrap_or(0);
    tarapp::detect_format(&head[..n]).is_some()
}

/// Reads the archive's metadata in a single streaming pass (blocking: run off
/// the main thread).
pub fn inspect_tar(path: &Path) -> Result<TarPreview, String> {
    inspect_tar_cancel(path, &|| false)
}

/// Same as [`inspect_tar`], polling `cancel` between entries.
pub fn inspect_tar_cancel(path: &Path, cancel: &dyn Fn() -> bool) -> Result<TarPreview, String> {
    inspect_tar_from(path, None, cancel)
}

/// Same as [`inspect_tar_cancel`], for a file Gimbal downloaded from `url`
/// itself, which no browser marked with its address (M52 r2 G1).
pub fn inspect_tar_from(
    path: &Path,
    url: Option<&str>,
    cancel: &dyn Fn() -> bool,
) -> Result<TarPreview, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("Couldn't read the file: {e}"))?
        .len();
    if size > tarapp::MAX_ARCHIVE_SIZE {
        return Err(ERR_TOO_BIG.into());
    }
    let mut f = File::open(path).map_err(|e| format!("Couldn't read the file: {e}"))?;
    let mut head = [0u8; 512];
    let n = read_up_to(&mut f, &mut head).map_err(|e| format!("Couldn't read the file: {e}"))?;
    let format = tarapp::detect_format(&head[..n]).ok_or(ERR_NOT_TAR)?;
    drop(f);

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let url = url
        .map(str::to_string)
        .or_else(|| crate::appimage::origin_url(path));

    let (top_dir, entries, sampled) = scan_streaming(path, format, cancel)?;
    let mut info = tarapp::analyze(&file_name, size, format, top_dir, &entries, &sampled)?;
    // G2: `zed-linux-x86_64.tar.gz` names no version; its address does.
    if info.version == tarapp::UNKNOWN_VERSION
        && let Some(v) = url.as_deref().and_then(tarapp::version_from_url)
    {
        info.version = v;
    }
    Ok(TarPreview { info, url })
}

fn decoder(format: TarFormat, file: File) -> Result<Box<dyn Read>, String> {
    Ok(match format {
        TarFormat::Tar => Box::new(file),
        TarFormat::TarGz => Box::new(MultiGzDecoder::new(file)),
        TarFormat::TarBz2 => Box::new(MultiBzDecoder::new(file)),
        TarFormat::TarXz => Box::new(XzReader::new(file, true)),
        TarFormat::TarZst => {
            Box::new(StreamingDecoder::new(file).map_err(|_| ERR_NOT_TAR.to_string())?)
        }
    })
}

fn read_up_to(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut done = 0;
    while done < buf.len() {
        match r.read(&mut buf[done..]) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(done)
}

fn read_capped_bytes(r: &mut dyn Read, max: u64) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut limited = r.take(max);
    limited.read_to_end(&mut out)?;
    Ok(out)
}

fn skip_exact(r: &mut dyn Read, mut n: u64) -> Result<(), String> {
    let mut buf = [0u8; 8192];
    while n > 0 {
        let want = (n as usize).min(buf.len());
        let got = r
            .read(&mut buf[..want])
            .map_err(|_| ERR_NOT_TAR.to_string())?;
        if got == 0 {
            return Err(ERR_NOT_TAR.into());
        }
        n -= got as u64;
    }
    Ok(())
}

fn read_exact_bounded(r: &mut dyn Read, n: u64) -> Result<Vec<u8>, String> {
    if n > tarapp::MAX_META_HEADER {
        return Err(ERR_HEADER_TOO_BIG.into());
    }
    let len = usize::try_from(n).map_err(|_| ERR_HEADER_TOO_BIG.to_string())?;
    let mut out = vec![0u8; len];
    let mut done = 0;
    while done < len {
        let got = r
            .read(&mut out[done..])
            .map_err(|_| ERR_NOT_TAR.to_string())?;
        if got == 0 {
            return Err(ERR_NOT_TAR.into());
        }
        done += got;
    }
    Ok(out)
}

fn skip_padding(r: &mut dyn Read, size: u64) -> Result<(), String> {
    let rem = size % 512;
    if rem != 0 {
        skip_exact(r, 512 - rem)?;
    }
    Ok(())
}

/// Whether a header's checksum is right, as the `tar` crate checks it. Some
/// old programs summed the bytes as signed numbers.
fn checksum_ok(header: &Header) -> bool {
    let Ok(want) = header.cksum() else {
        return false;
    };
    let bytes = header.as_bytes();
    let blanks = 8 * u32::from(b' ');
    let rest = || bytes[..148].iter().chain(&bytes[156..]);
    let unsigned: u32 = rest().map(|b| u32::from(*b)).sum::<u32>() + blanks;
    let signed: i64 = rest().map(|b| i64::from(*b as i8)).sum::<i64>() + i64::from(blanks);
    want == unsigned || i64::from(want) == signed
}

/// What a PAX extended header says about the entry after it.
#[derive(Debug, Default)]
struct Pax {
    path: Option<String>,
    link: Option<String>,
    size: Option<u64>,
    /// GNU's sparse files (`tar -S --format=posix`).
    sparse: PaxSparse,
}

#[derive(Debug, Default)]
struct PaxSparse {
    name: Option<String>,
    real_size: Option<u64>,
    /// Format 1.0: the list of pieces comes before the file's bytes.
    map_in_data: bool,
    /// Formats 0.0 and 0.1: where the first piece starts.
    first_offset: Option<u64>,
}

/// Parses PAX extended header lines (`LEN KEY=VALUE\n`).
fn parse_pax(bytes: &[u8]) -> Pax {
    let mut out = Pax::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let Some(sp) = bytes[pos..].iter().position(|&b| b == b' ') else {
            break;
        };
        let Ok(len_str) = std::str::from_utf8(&bytes[pos..pos + sp]) else {
            break;
        };
        let Ok(rec_len) = len_str.parse::<usize>() else {
            break;
        };
        // The record holds at least its own length and the space after it.
        if rec_len <= sp || pos.saturating_add(rec_len) > bytes.len() {
            break;
        }
        let rec = &bytes[pos + sp + 1..pos + rec_len];
        let rec = rec.strip_suffix(b"\n").unwrap_or(rec);
        if let Some(eq) = rec.iter().position(|&b| b == b'=') {
            let text = String::from_utf8_lossy(&rec[eq + 1..]).into_owned();
            let number = || text.parse::<u64>().ok();
            match &rec[..eq] {
                b"path" => out.path = Some(text),
                b"linkpath" => out.link = Some(text),
                b"size" => out.size = number(),
                b"GNU.sparse.name" => out.sparse.name = Some(text),
                b"GNU.sparse.realsize" | b"GNU.sparse.size" => out.sparse.real_size = number(),
                b"GNU.sparse.major" => out.sparse.map_in_data = text == "1",
                b"GNU.sparse.offset" if out.sparse.first_offset.is_none() => {
                    out.sparse.first_offset = number();
                }
                b"GNU.sparse.map" => {
                    out.sparse.first_offset = text.split(',').next().and_then(|n| n.parse().ok());
                }
                _ => {}
            }
        }
        pos += rec_len;
    }
    out
}

/// Reads the list of pieces in front of a sparse file's bytes (PAX format
/// 1.0): numbers, one a line, filled up to whole blocks. Returns the bytes
/// read and where the first piece starts.
fn read_sparse_map(r: &mut dyn Read, stored: u64) -> Result<(u64, u64), String> {
    let mut read = 0u64;
    let mut numbers = 0u64;
    let mut want = 1u64;
    let mut current = 0u64;
    let mut first_offset = 0u64;
    let mut block = [0u8; 512];
    while numbers < want {
        if read.saturating_add(512) > stored {
            return Err(ERR_NOT_TAR.into());
        }
        if read >= tarapp::MAX_META_HEADER {
            return Err(ERR_HEADER_TOO_BIG.into());
        }
        let got = read_up_to(r, &mut block).map_err(|_| ERR_NOT_TAR.to_string())?;
        if got < 512 {
            return Err(ERR_NOT_TAR.into());
        }
        read += 512;
        for b in block {
            if numbers == want {
                break;
            }
            match b {
                b'0'..=b'9' => {
                    current = current
                        .saturating_mul(10)
                        .saturating_add(u64::from(b - b'0'));
                }
                b'\n' => {
                    match numbers {
                        // How many pieces there are, two numbers each.
                        0 => want = current.saturating_mul(2).saturating_add(1),
                        1 => first_offset = current,
                        _ => {}
                    }
                    numbers += 1;
                    current = 0;
                }
                _ => return Err(ERR_NOT_TAR.into()),
            }
        }
    }
    Ok((read, first_offset))
}

fn trim_nul(bytes: &[u8]) -> Vec<u8> {
    match bytes.iter().position(|&b| b == 0) {
        Some(i) => bytes[..i].to_vec(),
        None => bytes.to_vec(),
    }
}

/// Streams a tar archive block-by-block so GNU long names, GNU long links, and
/// PAX headers are size-checked against `MAX_META_HEADER` *before* allocation
/// (M52 r1 F7), and `pax_global_header` entries (e.g. `git archive`) are
/// skipped cleanly (M52 r1 F5).
fn scan_streaming(
    path: &Path,
    format: TarFormat,
    cancel: &dyn Fn() -> bool,
) -> Result<(Option<String>, Vec<ScannedEntry>, SampledFiles), String> {
    let file = File::open(path).map_err(|e| format!("Couldn't read the file: {e}"))?;
    let mut reader = decoder(format, file)?;
    scan_reader(&mut reader, cancel)
}

fn scan_reader(
    mut reader: &mut dyn Read,
    cancel: &dyn Fn() -> bool,
) -> Result<(Option<String>, Vec<ScannedEntry>, SampledFiles), String> {
    let mut entries = Vec::new();
    let mut sampled = SampledFiles::default();
    let mut total_unpacked: u64 = 0;
    let mut count = 0usize;

    let mut raw_desktops = Vec::new();
    let mut raw_pkg: Option<(String, PackageJson)> = None;
    let mut raw_asar: Option<(String, Vec<String>)> = None;
    let mut raw_app_ini: Option<(String, tarapp::AppIni)> = None;
    let mut raw_icon_heads = Vec::new();

    let mut gnu_long_name: Option<String> = None;
    let mut gnu_long_link: Option<String> = None;
    let mut pax = Pax::default();

    let mut hdr_buf = [0u8; 512];
    loop {
        if cancel() {
            return Err("Cancelled.".into());
        }
        let got = read_up_to(&mut reader, &mut hdr_buf).map_err(|_| ERR_NOT_TAR.to_string())?;
        if got == 0 {
            break;
        }
        if got < 512 {
            return Err(ERR_NOT_TAR.into());
        }
        if hdr_buf.iter().all(|&b| b == 0) {
            break;
        }
        let header = Header::from_byte_slice(&hdr_buf);
        if !checksum_ok(header) {
            return Err(ERR_NOT_TAR.into());
        }
        let etype = header.entry_type();
        let hdr_size = header.entry_size().map_err(|_| ERR_NOT_TAR.to_string())?;

        // Metadata headers: enforce 1 MiB limit BEFORE allocating/reading (F7).
        match etype {
            EntryType::GNULongName
            | EntryType::GNULongLink
            | EntryType::XHeader
            | EntryType::XGlobalHeader => {
                count += 1;
                if count > tarapp::MAX_ENTRIES {
                    return Err(ERR_TOO_MANY_ENTRIES.into());
                }
                if hdr_size > tarapp::MAX_META_HEADER {
                    return Err(ERR_HEADER_TOO_BIG.into());
                }
                total_unpacked = total_unpacked.saturating_add(hdr_size);
                if total_unpacked > tarapp::MAX_UNPACKED_SIZE {
                    return Err(ERR_UNPACKED_TOO_BIG.into());
                }
                let meta_bytes = read_exact_bounded(&mut reader, hdr_size)?;
                skip_padding(&mut reader, hdr_size)?;
                match etype {
                    EntryType::GNULongName => {
                        gnu_long_name =
                            Some(String::from_utf8_lossy(&trim_nul(&meta_bytes)).into_owned());
                    }
                    EntryType::GNULongLink => {
                        gnu_long_link =
                            Some(String::from_utf8_lossy(&trim_nul(&meta_bytes)).into_owned());
                    }
                    EntryType::XHeader => {
                        pax = parse_pax(&meta_bytes);
                    }
                    EntryType::XGlobalHeader => {
                        // Skipped completely (matches GNU tar / git archive).
                    }
                    _ => {}
                }
                continue;
            }
            _ => {}
        }

        count += 1;
        if count > tarapp::MAX_ENTRIES {
            return Err(ERR_TOO_MANY_ENTRIES.into());
        }

        let Pax {
            path: pax_path,
            link: pax_link,
            size: pax_size,
            sparse: pax_sparse,
        } = std::mem::take(&mut pax);
        // What's stored in the archive; a sparse file is bigger unpacked.
        let mut size = pax_size.unwrap_or(hdr_size);
        let mut real_size = size;
        // Whether the stored bytes start with the file's own first bytes.
        let mut starts_at_zero = true;
        let mut sparse = false;
        if etype == EntryType::GNUSparse {
            sparse = true;
            let gnu = header.as_gnu().ok_or(ERR_NOT_TAR)?;
            real_size = gnu.real_size().map_err(|_| ERR_NOT_TAR.to_string())?;
            let first = &gnu.sparse[0];
            starts_at_zero = !first.is_empty() && first.offset().is_ok_and(|o| o == 0);
            // More pieces than the header holds: extra blocks before the data.
            let mut more = gnu.is_extended();
            while more {
                if cancel() {
                    return Err("Cancelled.".into());
                }
                let mut ext = GnuExtSparseHeader::new();
                let got = read_up_to(&mut reader, ext.as_mut_bytes())
                    .map_err(|_| ERR_NOT_TAR.to_string())?;
                if got < 512 {
                    return Err(ERR_NOT_TAR.into());
                }
                total_unpacked = total_unpacked.saturating_add(512);
                if total_unpacked > tarapp::MAX_UNPACKED_SIZE {
                    return Err(ERR_UNPACKED_TOO_BIG.into());
                }
                more = ext.is_extended();
            }
        } else if etype == EntryType::Regular
            && (pax_sparse.map_in_data || pax_sparse.first_offset.is_some())
        {
            sparse = true;
            real_size = pax_sparse.real_size.unwrap_or(size);
            let first = if pax_sparse.map_in_data {
                let (read, first) = read_sparse_map(&mut reader, size)?;
                size -= read;
                first
            } else {
                pax_sparse.first_offset.unwrap_or(0)
            };
            starts_at_zero = first == 0;
        }
        let raw_str = pax_sparse
            .name
            .or(pax_path)
            .or_else(|| gnu_long_name.take())
            .unwrap_or_else(|| {
                String::from_utf8_lossy(&trim_nul(header.path_bytes().as_ref())).into_owned()
            });
        let raw_link = pax_link.or_else(|| gnu_long_link.take());
        // Consume any leftover unused overrides.
        gnu_long_name = None;
        gnu_long_link = None;

        let kind = match etype {
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => EntryKind::File,
            EntryType::Directory => EntryKind::Dir,
            EntryType::Symlink => EntryKind::Symlink,
            EntryType::Char | EntryType::Block | EntryType::Fifo => {
                return Err(ERR_DEVICE_FILE.into());
            }
            _ => EntryKind::Other,
        };

        let file_size = if kind == EntryKind::File {
            real_size
        } else {
            0
        };
        // Whichever is larger, so bytes behind a folder or a wrong size count.
        total_unpacked = total_unpacked.saturating_add(real_size.max(size));
        if total_unpacked > tarapp::MAX_UNPACKED_SIZE {
            return Err(ERR_UNPACKED_TOO_BIG.into());
        }

        let Some(rel) = tarapp::normalize_entry_path(&raw_str).map_err(|e| e.to_string())? else {
            if size > 0 {
                skip_exact(&mut reader, size)?;
                skip_padding(&mut reader, size)?;
            }
            continue;
        };
        if tarapp::is_macos_junk(&rel) {
            if size > 0 {
                skip_exact(&mut reader, size)?;
                skip_padding(&mut reader, size)?;
            }
            continue;
        }

        if etype == EntryType::Symlink {
            let target = raw_link.unwrap_or_else(|| {
                header
                    .link_name_bytes()
                    .map(|b| String::from_utf8_lossy(&trim_nul(b.as_ref())).into_owned())
                    .unwrap_or_default()
            });
            tarapp::check_link_target(&rel, &target).map_err(|e| e.to_string())?;
        } else if etype == EntryType::Link {
            let target = raw_link.unwrap_or_else(|| {
                header
                    .link_name_bytes()
                    .map(|b| String::from_utf8_lossy(&trim_nul(b.as_ref())).into_owned())
                    .unwrap_or_default()
            });
            tarapp::check_hardlink_target(&target).map_err(|e| e.to_string())?;
        }

        let mode = header.mode().unwrap_or(0) & 0o777;
        let low = rel.to_ascii_lowercase();
        let mut head = Vec::new();
        let mut consumed: u64 = 0;

        // A sparse file's stored bytes leave out its holes, so only its first
        // bytes are read, and only when the file starts with them.
        let whole = !sparse;
        if kind == EntryKind::File && size > 0 && starts_at_zero {
            if whole
                && low.ends_with(".desktop")
                && size <= (1 << 20)
                && rel.matches('/').count() <= 5
            {
                let mut limited = (&mut reader).take(size);
                let bytes = read_capped_bytes(&mut limited, 1 << 20).map_err(|_| ERR_NOT_TAR)?;
                consumed = bytes.len() as u64;
                raw_desktops.push((rel.clone(), String::from_utf8_lossy(&bytes).into_owned()));
            } else if whole
                && low.ends_with("resources/app/package.json")
                && size <= tarapp::MAX_FILE_READ
            {
                let mut limited = (&mut reader).take(size);
                let bytes = read_capped_bytes(&mut limited, tarapp::MAX_FILE_READ)
                    .map_err(|_| ERR_NOT_TAR)?;
                consumed = bytes.len() as u64;
                if let Ok(pkg) = serde_json::from_slice::<PackageJson>(&bytes) {
                    raw_pkg = Some((rel.clone(), pkg));
                }
            } else if whole && low.ends_with("resources/app.asar") {
                let mut limited = (&mut reader).take(size);
                let mut counter = CountingRead {
                    inner: &mut limited,
                    read: 0,
                };
                if let Some((pkg, icons)) = read_asar_stream(&mut counter, size) {
                    if let Some(p) = pkg {
                        raw_pkg = Some((rel.clone(), p));
                    }
                    raw_asar = Some((rel.clone(), icons));
                }
                consumed = counter.read;
            } else if whole
                && low.ends_with("application.ini")
                && size <= (1 << 20)
                && rel.matches('/').count() <= 2
            {
                let mut limited = (&mut reader).take(size);
                let bytes = read_capped_bytes(&mut limited, 1 << 20).map_err(|_| ERR_NOT_TAR)?;
                consumed = bytes.len() as u64;
                if let Some(ini) = tarapp::parse_app_ini(&String::from_utf8_lossy(&bytes)) {
                    raw_app_ini = Some((rel.clone(), ini));
                }
            } else if low.ends_with(".png") {
                let mut buf = [0u8; 24];
                let want = size.min(buf.len() as u64) as usize;
                let got = read_up_to(&mut reader, &mut buf[..want]).unwrap_or(0);
                consumed = got as u64;
                head = buf[..got].to_vec();
                raw_icon_heads.push((rel.clone(), head.clone()));
            } else if (mode & 0o111) != 0 && rel.matches('/').count() <= 4 {
                let mut buf = [0u8; 64];
                let want = size.min(buf.len() as u64) as usize;
                let got = read_up_to(&mut reader, &mut buf[..want]).unwrap_or(0);
                consumed = got as u64;
                head = buf[..got].to_vec();
            }
        }

        if size > consumed {
            skip_exact(&mut reader, size - consumed)?;
        }
        if size > 0 {
            skip_padding(&mut reader, size)?;
        }

        entries.push(ScannedEntry {
            path: rel,
            kind,
            size: file_size,
            mode,
            head,
        });
    }

    if entries.is_empty() {
        return Err(ERR_NOT_TAR.into());
    }
    let top_dir = tarapp::unwrap_top_dir(&mut entries);
    let strip = |p: &str| -> String {
        if let Some(top) = &top_dir {
            let prefix = format!("{top}/");
            p.strip_prefix(&prefix).unwrap_or(p).to_string()
        } else {
            p.to_string()
        }
    };

    for (p, text) in raw_desktops {
        sampled.desktops.insert(strip(&p), text);
    }
    if let Some((_, pkg)) = raw_pkg {
        sampled.package_json = Some(pkg);
    }
    if let Some((p, icons)) = raw_asar {
        sampled.asar_path = Some(strip(&p));
        sampled.asar_icons = icons;
    }
    if let Some((_, ini)) = raw_app_ini {
        sampled.app_ini = Some(ini);
    }
    for (p, h) in raw_icon_heads {
        sampled.icon_heads.insert(strip(&p), h);
    }

    Ok((top_dir, entries, sampled))
}

struct CountingRead<'a> {
    inner: &'a mut dyn Read,
    read: u64,
}

impl Read for CountingRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        Ok(n)
    }
}

/// Streams an ASAR archive to read its header, `package.json`, and top-level
/// icon candidates without loading the whole file when it's huge.
fn read_asar_stream(
    r: &mut dyn Read,
    total_len: u64,
) -> Option<(Option<PackageJson>, Vec<String>)> {
    let mut prefix = [0u8; 16];
    if read_up_to(r, &mut prefix).ok()? < 16 {
        return None;
    }
    let (data_start, json_len) = tarapp::parse_asar_prefix(&prefix).ok()?;
    let mut json_bytes = vec![0u8; json_len];
    if read_up_to(r, &mut json_bytes).ok()? < json_len {
        return None;
    }
    let index: serde_json::Value = serde_json::from_slice(&json_bytes).ok()?;
    let header = tarapp::AsarHeader { data_start, index };
    let mut pos = 16u64 + json_len as u64;

    let icons: Vec<String> = header
        .index
        .get("files")
        .and_then(serde_json::Value::as_object)
        .map(|files| {
            files
                .keys()
                .filter(|name| {
                    let low = name.to_ascii_lowercase();
                    low.ends_with(".png") || low.ends_with(".svg")
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    let pkg = tarapp::asar_lookup(&header, total_len, "package.json").and_then(|entry| {
        if entry.abs_offset < pos {
            return None;
        }
        let skip = entry.abs_offset - pos;
        let mut sink = io::sink();
        io::copy(&mut r.take(skip), &mut sink).ok()?;
        pos += skip;
        let mut buf = vec![0u8; usize::try_from(entry.size).ok()?];
        if read_up_to(r, &mut buf).ok()? < buf.len() {
            return None;
        }
        let _ = pos;
        serde_json::from_slice::<PackageJson>(&buf).ok()
    });

    Some((pkg, icons))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::tarapp::IconSource;
    use tar::{Builder, Header};

    fn append_file(b: &mut Builder<Vec<u8>>, path: &str, mode: u32, data: &[u8]) {
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::Regular);
        h.set_mode(mode);
        h.set_size(data.len() as u64);
        h.set_cksum();
        b.append_data(&mut h, path, data).unwrap();
    }

    fn append_dir(b: &mut Builder<Vec<u8>>, path: &str) {
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::Directory);
        h.set_mode(0o755);
        h.set_size(0);
        h.set_cksum();
        b.append_data(&mut h, path, io::empty()).unwrap();
    }

    fn append_symlink(b: &mut Builder<Vec<u8>>, path: &str, target: &str) {
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::Symlink);
        h.set_mode(0o777);
        h.set_size(0);
        h.set_cksum();
        b.append_link(&mut h, path, target).unwrap();
    }

    fn finish_tar(b: Builder<Vec<u8>>) -> Vec<u8> {
        b.into_inner().unwrap()
    }

    fn write_compressed(
        dir: &Path,
        name: &str,
        tar_bytes: &[u8],
        prog: &str,
        args: &[&str],
    ) -> std::path::PathBuf {
        let raw = dir.join(format!("{name}.raw.tar"));
        std::fs::write(&raw, tar_bytes).unwrap();
        let out = std::process::Command::new(prog)
            .args(args)
            .arg("-c")
            .arg(&raw)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{prog} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let dest = dir.join(name);
        std::fs::write(&dest, out.stdout).unwrap();
        dest
    }

    #[test]
    fn all_five_formats_and_fixtures_work() {
        let dir = std::env::temp_dir().join(format!("gm-tarapp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Electron-shaped tar (fake app.asar, misleading version file, chrome-sandbox).
        let asar = tarapp::testing::build_asar(&[
            (
                "package.json",
                br#"{"name":"demo-electron","productName":"Demo Electron","desktopName":"demo-electron.desktop","version":"2.1.0","author":{"name":"Demo Co"},"dependencies":{"electron-updater":"^6.0.0"}}"#,
            ),
            ("icon.png", b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x01\x00\x00\x00\x01\x00"),
            ("trayTemplate.png", b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x10\x00\x00\x00\x10"),
        ]);
        let mut b = Builder::new(Vec::new());
        append_dir(&mut b, "Demo-x64");
        append_file(
            &mut b,
            "Demo-x64/demo-electron",
            0o755,
            &tarapp::testing::elf_head(62),
        );
        append_file(
            &mut b,
            "Demo-x64/chrome-sandbox",
            0o755,
            &tarapp::testing::elf_head(62),
        );
        append_file(&mut b, "Demo-x64/chrome_100_percent.pak", 0o644, b"pak");
        append_file(&mut b, "Demo-x64/version", 0o644, b"44.9.1");
        append_dir(&mut b, "Demo-x64/resources");
        append_file(&mut b, "Demo-x64/resources/app.asar", 0o644, &asar);
        let electron_tar = finish_tar(b);

        // Plain .tar
        let p_tar = dir.join("demo.tar");
        std::fs::write(&p_tar, &electron_tar).unwrap();
        let p = inspect_tar(&p_tar).unwrap();
        assert_eq!(p.info.format, TarFormat::Tar);
        assert_eq!(p.info.id, "demo-electron");
        assert_eq!(p.info.version, "2.1.0");
        assert_eq!(p.info.publisher, "Demo Co");
        assert_eq!(p.info.desktop_name, "demo-electron.desktop");
        assert_eq!(p.info.program, "demo-electron");
        assert!(p.info.has_own_updater);
        assert_eq!(
            p.info.icon,
            Some(IconSource::Asar {
                asar: "resources/app.asar".into(),
                path: "icon.png".into(),
            })
        );

        // All compressed formats (detected by magic bytes even without extensions).
        for (name, prog, expected) in [
            ("demo.bin1", "gzip", TarFormat::TarGz),
            ("demo.bin2", "xz", TarFormat::TarXz),
            ("demo.bin3", "bzip2", TarFormat::TarBz2),
            ("demo.bin4", "zstd", TarFormat::TarZst),
        ] {
            if std::process::Command::new(prog)
                .arg("--version")
                .output()
                .is_err()
            {
                continue;
            }
            let file = write_compressed(&dir, name, &electron_tar, prog, &[]);
            assert!(is_tar(&file));
            let res = inspect_tar(&file).unwrap();
            assert_eq!(res.info.format, expected);
            assert_eq!(res.info.version, "2.1.0");
        }

        // 2. Hostile symlink escaping root.
        let mut bad_link = Builder::new(Vec::new());
        append_symlink(&mut bad_link, "bin/evil", "../../etc/passwd");
        let p_bad = dir.join("bad-link.tar");
        std::fs::write(&p_bad, finish_tar(bad_link)).unwrap();
        assert_eq!(inspect_tar(&p_bad).unwrap_err(), tarapp::ERR_UNSAFE_PATH);

        // 3. Broken ASAR index shouldn't crash.
        let mut broken_asar = Builder::new(Vec::new());
        append_dir(&mut broken_asar, "App");
        append_file(
            &mut broken_asar,
            "App/app",
            0o755,
            &tarapp::testing::elf_head(62),
        );
        append_dir(&mut broken_asar, "App/resources");
        append_file(
            &mut broken_asar,
            "App/resources/app.asar",
            0o644,
            b"\x04\x00\x00\x00\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff",
        );
        let p_basar = dir.join("broken-asar-1.0.tar");
        std::fs::write(&p_basar, finish_tar(broken_asar)).unwrap();
        assert_eq!(inspect_tar(&p_basar).unwrap().info.version, "1.0");

        // 4. JetBrains-shaped tar (desktop in bin/, icon toolbox.svg).
        let mut jb = Builder::new(Vec::new());
        append_dir(&mut jb, "jb-1.0");
        append_dir(&mut jb, "jb-1.0/bin");
        append_file(
            &mut jb,
            "jb-1.0/bin/jetbrains-toolbox",
            0o755,
            &tarapp::testing::elf_head(62),
        );
        append_file(
            &mut jb,
            "jb-1.0/bin/jetbrains-toolbox.desktop",
            0o644,
            b"[Desktop Entry]\nType=Application\nName=JetBrains Toolbox\nExec=jetbrains-toolbox\nIcon=jetbrains-toolbox\n",
        );
        append_file(&mut jb, "jb-1.0/bin/toolbox.svg", 0o644, b"<svg/>");
        let p_jb = dir.join("jetbrains-toolbox-3.9.0.tar");
        std::fs::write(&p_jb, finish_tar(jb)).unwrap();
        let r = inspect_tar(&p_jb).unwrap();
        assert_eq!(r.info.program, "bin/jetbrains-toolbox");
        assert_eq!(
            r.info.icon,
            Some(IconSource::File("bin/toolbox.svg".into()))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "reads real ~/Downloads archives; run by hand with --ignored"]
    fn real_downloads_match_expected_table() {
        let home = std::env::var("HOME").unwrap_or_default();
        let dl = Path::new(&home).join("Downloads");
        if !dl.is_dir() {
            return;
        }
        let check = |name: &str, f: &dyn Fn(Result<TarPreview, String>)| {
            let p = dl.join(name);
            if p.is_file() {
                f(inspect_tar(&p));
            }
        };

        check("Antigravity.tar.gz", &|r| {
            let p = r.expect("Antigravity");
            assert_eq!(p.info.name, "Antigravity");
            assert_eq!(p.info.version, "2.42.0");
            assert_eq!(p.info.program, "antigravity-app");
            assert_eq!(p.info.desktop_name, "antigravity-app.desktop");
            assert_eq!(p.info.id, "antigravity");
            assert_eq!(
                p.info.icon,
                Some(IconSource::Asar {
                    asar: "resources/app.asar".into(),
                    path: "icon.png".into(),
                })
            );
            assert!(p.info.has_own_updater);
        });

        check("jetbrains-toolbox-3.9.0.88839.tar.gz", &|r| {
            let p = r.expect("jetbrains-toolbox");
            assert_eq!(p.info.program, "bin/jetbrains-toolbox");
            assert_eq!(
                p.info.icon,
                Some(IconSource::File("bin/toolbox.svg".into()))
            );
            assert!(p.info.match_keys.contains(&"jetbrains-toolbox".into()));
        });

        check("syncthing-linux-amd64-v2.1.6.tar.gz", &|r| {
            let p = r.expect("syncthing");
            assert_eq!(p.info.program, "syncthing");
            assert!(p.info.match_keys.contains(&"syncthing".into()));
        });

        check("zen.linux-x86_64.tar.xz", &|r| {
            let p = r.expect("zen");
            assert_eq!(p.info.id, "zen");
            assert!(p.info.match_keys.contains(&"zen".into()));
        });

        check("spotifast-v0.17.2-x86_64-unknown-linux-gnu.tar.gz", &|r| {
            let p = r.expect("spotifast");
            assert_eq!(p.info.program, "spotifast");
        });

        check("Bibata-Modern-Ice.tar.xz", &|r| {
            assert_eq!(r.unwrap_err(), tarapp::ERR_CURSOR_THEME);
        });

        check("lsfg-vk-2.0.0.r16.g21fbd1b.tar.xz", &|r| {
            let p = r.expect("lsfg-vk");
            assert!(p.info.ask_program);
            assert!(p.info.has_vulkan_layer);
            assert!(p.info.notes.iter().any(|n| n.contains("Vulkan layer")));
        });
    }

    #[test]
    fn f5_git_archive_macosx_and_hardlink_escape() {
        let dir = std::env::temp_dir().join(format!("gm-tarapp-f5-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. git archive style tar starting with pax_global_header should still unwrap top dir.
        let mut ga = Builder::new(Vec::new());
        let mut pax = Header::new_ustar();
        pax.set_entry_type(EntryType::XGlobalHeader);
        pax.set_mode(0o644);
        let comment = b"52 comment=0123456789abcdef0123456789abcdef01234567\n";
        pax.set_size(comment.len() as u64);
        pax.set_cksum();
        ga.append_data(&mut pax, "pax_global_header", &comment[..])
            .unwrap();
        append_dir(&mut ga, "repo-1.2.3");
        append_file(
            &mut ga,
            "repo-1.2.3/mytool",
            0o755,
            &tarapp::testing::elf_head(62),
        );
        let p_ga = dir.join("repo-1.2.3.tar");
        std::fs::write(&p_ga, finish_tar(ga)).unwrap();
        let r = inspect_tar(&p_ga).unwrap();
        assert_eq!(r.info.program, "mytool");

        // 2. macOS __MACOSX and ._* junk ignored before top-dir check.
        let mut mac = Builder::new(Vec::new());
        append_dir(&mut mac, "__MACOSX");
        append_file(&mut mac, "__MACOSX/._app", 0o644, b"junk");
        append_file(&mut mac, "._top", 0o644, b"junk");
        append_dir(&mut mac, "MacApp-2.0");
        append_file(
            &mut mac,
            "MacApp-2.0/macapp",
            0o755,
            &tarapp::testing::elf_head(62),
        );
        append_file(&mut mac, "MacApp-2.0/._macapp", 0o644, b"junk");
        let p_mac = dir.join("macapp-2.0.tar");
        std::fs::write(&p_mac, finish_tar(mac)).unwrap();
        let r = inspect_tar(&p_mac).unwrap();
        assert_eq!(r.info.program, "macapp");

        // 3. Hard link target resolves from archive root, so `../../evil` from `bin/x/y` escapes!
        let mut hl = Builder::new(Vec::new());
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::Link);
        h.set_mode(0o755);
        h.set_size(0);
        h.set_cksum();
        hl.append_link(&mut h, "bin/x/y", "../../evil").unwrap();
        let p_hl = dir.join("hardlink-escape.tar");
        std::fs::write(&p_hl, finish_tar(hl)).unwrap();
        assert_eq!(inspect_tar(&p_hl).unwrap_err(), tarapp::ERR_UNSAFE_PATH);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Made with `tar -S` (GNU's own format, and both PAX ones): `demo` is
    /// an x86-64 program in 30 pieces, `holefirst` starts with a hole.
    #[test]
    fn g7_sparse_archives_are_read_whole() {
        let dir = std::env::temp_dir().join(format!("gm-tarapp-g7-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, bytes) in [
            (
                "gnu",
                &include_bytes!("../tests/data/sparse-gnu-1.0.tar.gz")[..],
            ),
            (
                "posix",
                &include_bytes!("../tests/data/sparse-posix-1.0.tar.gz")[..],
            ),
            (
                "posix01",
                &include_bytes!("../tests/data/sparse-posix01-1.0.tar.gz")[..],
            ),
        ] {
            let p = dir.join(format!("{name}-1.0.tar.gz"));
            std::fs::write(&p, bytes).unwrap();
            let r = inspect_tar(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
            // The `.desktop` comes last, so nothing before it was misread.
            assert_eq!(r.info.name, "Sparse Demo", "{name}");
            assert_eq!(r.info.program, "demo", "{name}");
            assert_eq!(r.info.entry_count, 3, "{name}");
            // The unpacked sizes: 29 × 64 KiB + 4 KiB, 1 MiB + 4 KiB, the entry.
            assert!(
                r.info.unpacked_size > 2_900_000 && r.info.unpacked_size < 3_000_000,
                "{name}: {}",
                r.info.unpacked_size
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn g7_a_wrong_checksum_and_a_sparse_size_over_the_limit_are_refused() {
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::Regular);
        h.set_path("f").unwrap();
        h.set_mode(0o644);
        h.set_size(0);
        h.set_cksum();
        assert!(checksum_ok(&h));
        let mut bytes = h.as_bytes().to_vec();
        bytes[0] = b'g';
        bytes.extend_from_slice(&[0u8; 1024]);
        assert_eq!(
            scan_reader(&mut &bytes[..], &|| false).unwrap_err(),
            ERR_NOT_TAR
        );

        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::GNUSparse);
        h.set_path("huge").unwrap();
        h.set_mode(0o644);
        h.set_size(0);
        h.as_gnu_mut().unwrap().realsize = *b"200000000000";
        h.set_cksum();
        let mut bytes = h.as_bytes().to_vec();
        bytes.extend_from_slice(&[0u8; 1024]);
        assert_eq!(
            scan_reader(&mut &bytes[..], &|| false).unwrap_err(),
            ERR_UNPACKED_TOO_BIG
        );
    }

    /// G1, G2: a file Gimbal downloaded keeps its address, and its version
    /// comes from there when its name has none.
    #[test]
    fn g2_the_address_gives_the_version() {
        let dir = std::env::temp_dir().join(format!("gm-tarapp-g2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = Builder::new(Vec::new());
        append_file(&mut b, "zed", 0o755, &tarapp::testing::elf_head(62));
        let p = dir.join("zed-linux-x86_64.tar");
        std::fs::write(&p, finish_tar(b)).unwrap();
        assert_eq!(
            inspect_tar(&p).unwrap().info.version,
            tarapp::UNKNOWN_VERSION
        );
        let url = "https://github.com/o/r/releases/download/v1.33.0/zed-linux-x86_64.tar";
        let r = inspect_tar_from(&p, Some(url), &|| false).unwrap();
        assert_eq!(r.info.version, "1.33.0");
        assert_eq!(r.url.as_deref(), Some(url));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn f7_header_bomb_size_limit_entry_limit_and_device_file() {
        let dir = std::env::temp_dir().join(format!("gm-tarapp-f7-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. GNU long name claiming 1.5 GiB refused immediately without reading/allocating it.
        let mut bomb = Vec::new();
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::GNULongName);
        h.set_path("././@LongLink").unwrap();
        h.set_mode(0o644);
        h.set_size(1536 * 1024 * 1024); // 1.5 GiB
        h.set_cksum();
        bomb.extend_from_slice(h.as_bytes());
        bomb.extend_from_slice(&[0u8; 1024]);
        let p_bomb = dir.join("bomb.tar");
        std::fs::write(&p_bomb, &bomb).unwrap();
        assert_eq!(inspect_tar(&p_bomb).unwrap_err(), ERR_HEADER_TOO_BIG);

        // 2. Claimed unpacked file size > 10 GiB refused immediately.
        let mut big = Vec::new();
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::Regular);
        h.set_path("huge.bin").unwrap();
        h.set_mode(0o644);
        h.set_size(11 * 1024 * 1024 * 1024); // 11 GiB
        h.set_cksum();
        big.extend_from_slice(h.as_bytes());
        big.extend_from_slice(&[0u8; 1024]);
        let p_big = dir.join("huge.tar");
        std::fs::write(&p_big, &big).unwrap();
        assert_eq!(inspect_tar(&p_big).unwrap_err(), ERR_UNPACKED_TOO_BIG);

        // 3. Device file refused.
        for ty in [EntryType::Char, EntryType::Block, EntryType::Fifo] {
            let mut dev = Vec::new();
            let mut h = Header::new_gnu();
            h.set_entry_type(ty);
            h.set_path("devnode").unwrap();
            h.set_mode(0o660);
            h.set_size(0);
            h.set_cksum();
            dev.extend_from_slice(h.as_bytes());
            dev.extend_from_slice(&[0u8; 1024]);
            let p_dev = dir.join("dev.tar");
            std::fs::write(&p_dev, &dev).unwrap();
            assert_eq!(inspect_tar(&p_dev).unwrap_err(), ERR_DEVICE_FILE);
        }

        // 4. Entry count limit (> MAX_ENTRIES) refused without allocating 100 MB.
        struct ManyEntries {
            hdr: [u8; 512],
            remaining: usize,
            offset: usize,
        }
        impl Read for ManyEntries {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let mut written = 0;
                while written < buf.len() && self.remaining > 0 {
                    let take = (512 - self.offset).min(buf.len() - written);
                    buf[written..written + take]
                        .copy_from_slice(&self.hdr[self.offset..self.offset + take]);
                    written += take;
                    self.offset += take;
                    if self.offset == 512 {
                        self.offset = 0;
                        self.remaining -= 1;
                    }
                }
                Ok(written)
            }
        }
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::Regular);
        h.set_path("f").unwrap();
        h.set_mode(0o644);
        h.set_size(0);
        h.set_cksum();
        let mut hdr = [0u8; 512];
        hdr.copy_from_slice(h.as_bytes());
        let mut r = ManyEntries {
            hdr,
            remaining: tarapp::MAX_ENTRIES + 5,
            offset: 0,
        };
        assert_eq!(
            scan_reader(&mut r, &|| false).unwrap_err(),
            ERR_TOO_MANY_ENTRIES
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
