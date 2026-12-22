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
    self, ERR_DEVICE_FILE, ERR_NOT_TAR, ERR_TOO_BIG, ERR_TOO_MANY_ENTRIES, ERR_UNPACKED_TOO_BIG,
    EntryKind, PackageJson, SampledFiles, ScannedEntry, TarFormat, TarInfo,
};
use lzma_rust2::XzReader;
use ruzstd::decoding::StreamingDecoder;
use tar::{Archive, EntryType};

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
    let url = crate::appimage::origin_url(path);

    let (top_dir, entries, sampled) = scan_streaming(path, format, cancel)?;
    let info = tarapp::analyze(&file_name, size, format, top_dir, &entries, &sampled)?;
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

fn scan_streaming(
    path: &Path,
    format: TarFormat,
    cancel: &dyn Fn() -> bool,
) -> Result<(Option<String>, Vec<ScannedEntry>, SampledFiles), String> {
    let file = File::open(path).map_err(|e| format!("Couldn't read the file: {e}"))?;
    let reader = decoder(format, file)?;
    let mut archive = Archive::new(reader);
    let iter = archive.entries().map_err(|_| ERR_NOT_TAR.to_string())?;

    let mut entries = Vec::new();
    let mut sampled = SampledFiles::default();
    let mut total_unpacked: u64 = 0;
    let mut count = 0usize;

    // Collect raw sampled data keyed by original normalized path; after
    // unwrapping any lone top directory, we remap keys cleanly.
    let mut raw_desktops = Vec::new();
    let mut raw_pkg: Option<(String, PackageJson)> = None;
    let mut raw_asar: Option<(String, Vec<String>)> = None;
    let mut raw_app_ini: Option<(String, tarapp::AppIni)> = None;
    let mut raw_icon_heads = Vec::new();

    for entry in iter {
        if cancel() {
            return Err("Cancelled.".into());
        }
        count += 1;
        if count > tarapp::MAX_ENTRIES {
            return Err(ERR_TOO_MANY_ENTRIES.into());
        }
        let mut entry = entry.map_err(|_| ERR_NOT_TAR.to_string())?;
        let raw_path = entry.path_bytes().into_owned();
        let raw_str = String::from_utf8_lossy(&raw_path).into_owned();
        let Some(rel) = tarapp::normalize_entry_path(&raw_str).map_err(|e| e.to_string())? else {
            continue;
        };
        if tarapp::is_macos_junk(&rel) {
            continue;
        }
        let header = entry.header();
        let etype = header.entry_type();
        let kind = match etype {
            EntryType::Regular | EntryType::Continuous => EntryKind::File,
            EntryType::Directory => EntryKind::Dir,
            EntryType::Symlink => EntryKind::Symlink,
            EntryType::Char | EntryType::Block | EntryType::Fifo => {
                return Err(ERR_DEVICE_FILE.into());
            }
            _ => EntryKind::Other,
        };
        if matches!(etype, EntryType::Symlink | EntryType::Link)
            && let Some(link) = entry.link_name_bytes()
        {
            let target = String::from_utf8_lossy(&link);
            tarapp::check_link_target(&rel, &target).map_err(|e| e.to_string())?;
        }
        let size = if kind == EntryKind::File {
            entry.size()
        } else {
            0
        };
        total_unpacked = total_unpacked.saturating_add(size);
        if total_unpacked > tarapp::MAX_UNPACKED_SIZE {
            return Err(ERR_UNPACKED_TOO_BIG.into());
        }
        let mode = header.mode().unwrap_or(0) & 0o777;
        let low = rel.to_ascii_lowercase();
        let mut head = Vec::new();

        if kind == EntryKind::File {
            if low.ends_with(".desktop") && size <= (1 << 20) && rel.matches('/').count() <= 5 {
                let bytes = read_capped_bytes(&mut entry, 1 << 20).map_err(|_| ERR_NOT_TAR)?;
                raw_desktops.push((rel.clone(), String::from_utf8_lossy(&bytes).into_owned()));
            } else if low.ends_with("resources/app/package.json") && size <= tarapp::MAX_FILE_READ {
                let bytes = read_capped_bytes(&mut entry, tarapp::MAX_FILE_READ)
                    .map_err(|_| ERR_NOT_TAR)?;
                if let Ok(pkg) = serde_json::from_slice::<PackageJson>(&bytes) {
                    raw_pkg = Some((rel.clone(), pkg));
                }
            } else if low.ends_with("resources/app.asar") {
                if let Some((pkg, icons)) = read_asar_stream(&mut entry, size) {
                    if let Some(p) = pkg {
                        raw_pkg = Some((rel.clone(), p));
                    }
                    raw_asar = Some((rel.clone(), icons));
                }
            } else if low.ends_with("application.ini")
                && size <= (1 << 20)
                && rel.matches('/').count() <= 2
            {
                let bytes = read_capped_bytes(&mut entry, 1 << 20).map_err(|_| ERR_NOT_TAR)?;
                if let Some(ini) = tarapp::parse_app_ini(&String::from_utf8_lossy(&bytes)) {
                    raw_app_ini = Some((rel.clone(), ini));
                }
            } else if low.ends_with(".png") {
                let mut buf = [0u8; 24];
                let got = read_up_to(&mut entry, &mut buf).unwrap_or(0);
                head = buf[..got].to_vec();
                raw_icon_heads.push((rel.clone(), head.clone()));
            } else if (mode & 0o111) != 0 && rel.matches('/').count() <= 4 {
                let mut buf = [0u8; 64];
                let got = read_up_to(&mut entry, &mut buf).unwrap_or(0);
                head = buf[..got].to_vec();
            }
        }

        entries.push(ScannedEntry {
            path: rel,
            kind,
            size,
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
}
