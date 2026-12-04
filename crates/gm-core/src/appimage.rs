// SPDX-License-Identifier: GPL-3.0-or-later
//! AppImages (gimbal-manager-prompts/P5a-appimages.md): reading one
//! without running it. An AppImage (type 2) is an ELF program, the
//! "runtime", followed by a SquashFS image holding the app. Nothing here
//! executes the file: the image's offset comes from the ELF header the way
//! nixpkgs' `appimage-exec.sh` computes it (B2), so the preview, gimbald and
//! the Nix build agree; the app's files are then read with `unsquashfs -o`.
//!
//! What the preview and gimbald need: the kind (B1), the offset, the
//! update information (`.upd_info`, part 2), and the app's identity from
//! its desktop file and AppStream metainfo (B5).

/// The bytes the header check needs.
pub const HEADER_LEN: usize = 64;
/// The most of the runtime read for its section headers (runtimes are
/// a few hundred KB; this only guards against a hostile header).
pub const MAX_RUNTIME: u64 = 32 << 20;
/// SquashFS's magic, at the image's offset.
pub const SQUASHFS_MAGIC: &[u8; 4] = b"hsqs";

/// Shown when the file is an AppImage Gimbal can't install (B1).
pub const UNSUPPORTED: &str = "This is an older or unusual kind of AppImage that Gimbal can't install. You can still run it directly.";
/// Shown when the file isn't an AppImage for this computer.
pub const NOT_FOR_THIS: &str = "This isn't an AppImage for this computer.";

const ELF_MAGIC: &[u8; 4] = b"\x7fELF";
const EM_X86_64: u16 = 62;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Whether the first bytes look like any AppImage (`AI` at byte 8), for
/// telling an AppImage from a `.deb` by content.
pub fn looks_like_appimage(head: &[u8]) -> bool {
    head.len() >= 11 && &head[0..4] == ELF_MAGIC && &head[8..10] == b"AI"
}

/// Checks the ELF header (the first `HEADER_LEN` bytes) and returns where
/// the SquashFS image starts: `e_shoff + e_shentsize * e_shnum`.
pub fn image_offset(head: &[u8]) -> Result<u64, String> {
    if head.len() < HEADER_LEN || &head[0..4] != ELF_MAGIC {
        return Err(NOT_FOR_THIS.into());
    }
    if &head[8..10] != b"AI" {
        return Err(NOT_FOR_THIS.into());
    }
    if head[10] != 2 {
        return Err(UNSUPPORTED.into());
    }
    // 64-bit, little-endian, x86-64.
    if head[4] != 2 || head[5] != 1 || u16_at(head, 18) != Some(EM_X86_64) {
        return Err(NOT_FOR_THIS.into());
    }
    let shoff = u64_at(head, 40).ok_or(NOT_FOR_THIS)?;
    let shentsize = u64::from(u16_at(head, 58).ok_or(NOT_FOR_THIS)?);
    let shnum = u64::from(u16_at(head, 60).ok_or(NOT_FOR_THIS)?);
    let offset = shentsize
        .checked_mul(shnum)
        .and_then(|n| n.checked_add(shoff))
        .ok_or(NOT_FOR_THIS)?;
    if offset < HEADER_LEN as u64 || offset > MAX_RUNTIME {
        return Err(NOT_FOR_THIS.into());
    }
    Ok(offset)
}

/// Whether the bytes at the image's offset start a SquashFS image (B1:
/// AppImages whose image is DwarFS or anything else are refused).
pub fn check_image(at_offset: &[u8]) -> Result<(), String> {
    if at_offset.get(0..4) == Some(SQUASHFS_MAGIC) {
        Ok(())
    } else {
        Err(UNSUPPORTED.into())
    }
}

/// An ELF section's contents by name, from the whole runtime (the bytes
/// before the image). Bounds-checked throughout.
pub fn section<'a>(runtime: &'a [u8], wanted: &str) -> Option<&'a [u8]> {
    let shoff = usize::try_from(u64_at(runtime, 40)?).ok()?;
    let shentsize = usize::from(u16_at(runtime, 58)?);
    let shnum = usize::from(u16_at(runtime, 60)?);
    let shstrndx = usize::from(u16_at(runtime, 62)?);
    if shentsize < 64 || shstrndx >= shnum {
        return None;
    }
    let header = |i: usize| -> Option<(u32, u64, u64)> {
        let at = shoff.checked_add(i.checked_mul(shentsize)?)?;
        Some((
            u32_at(runtime, at)?,
            u64_at(runtime, at + 24)?,
            u64_at(runtime, at + 32)?,
        ))
    };
    let slice = |off: u64, size: u64| -> Option<&'a [u8]> {
        let start = usize::try_from(off).ok()?;
        let end = start.checked_add(usize::try_from(size).ok()?)?;
        runtime.get(start..end)
    };
    let (_, str_off, str_size) = header(shstrndx)?;
    let names = slice(str_off, str_size)?;
    for i in 0..shnum {
        let (name_at, off, size) = header(i)?;
        let rest = names.get(name_at as usize..)?;
        let name = rest.split(|b| *b == 0).next()?;
        if name == wanted.as_bytes() {
            return slice(off, size);
        }
    }
    None
}

/// The runtime's update information (`.upd_info`), trimmed of its padding.
pub fn update_info(runtime: &[u8]) -> Option<String> {
    let raw = section(runtime, ".upd_info")?;
    let text = String::from_utf8_lossy(raw);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Where an AppImage says its updates come from (part 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateSource {
    /// `gh-releases-zsync|OWNER|REPO|TAG|PATTERN`: TAG is `latest` or a
    /// tag; PATTERN is a glob for the `.zsync` asset.
    GitHub {
        owner: String,
        repo: String,
        tag: String,
        pattern: String,
    },
    /// `zsync|URL` of a `.zsync` file.
    Zsync(String),
}

/// Reads the update information; formats Gimbal can't check give `None`.
pub fn update_source(info: &str) -> Option<UpdateSource> {
    let parts: Vec<&str> = info.split('|').collect();
    match parts.as_slice() {
        ["gh-releases-zsync", owner, repo, tag, pattern]
            if ![owner, repo, tag, pattern].iter().any(|s| s.is_empty()) =>
        {
            Some(UpdateSource::GitHub {
                owner: owner.to_string(),
                repo: repo.to_string(),
                tag: tag.to_string(),
                pattern: pattern.to_string(),
            })
        }
        ["zsync", url] if url.starts_with("https://") => Some(UpdateSource::Zsync(url.to_string())),
        _ => None,
    }
}

/// What the preview and gimbald know about the app (B5).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Meta {
    /// The desktop file's name without `.desktop`, made safe: also the
    /// app's id in `apps.json`.
    pub id: String,
    pub name: String,
    pub summary: String,
    pub version: String,
    pub publisher: String,
}

/// The `[Desktop Entry]` group's unlocalized keys.
pub fn desktop_entry(text: &str) -> Vec<(String, String)> {
    let mut in_entry = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry
            && let Some((key, value)) = line.split_once('=')
            && !key.contains('[')
        {
            out.push((key.trim().to_string(), value.trim().to_string()));
        }
    }
    out
}

fn desktop_key(entry: &[(String, String)], key: &str) -> Option<String> {
    entry
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        .filter(|v| !v.is_empty())
}

/// The text between `<tag ...>` and `</tag>`, unescaped, for the first
/// match after `from`.
fn xml_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let mut at = 0;
    while let Some(i) = xml[at..].find(&open) {
        let start = at + i + open.len();
        let next = xml[start..].chars().next()?;
        if next == '>' || next.is_whitespace() {
            let body_start = start + xml[start..].find('>')? + 1;
            let close = format!("</{tag}>");
            let body_end = body_start + xml[body_start..].find(&close)?;
            let text = xml_unescape(xml[body_start..body_end].trim());
            return (!text.is_empty()).then_some(text);
        }
        at = start;
    }
    None
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// `version="1.2"` from the first `<release ...>` (AppStream lists the
/// newest first).
fn first_release(xml: &str) -> Option<String> {
    let at = xml.find("<release ")? + "<release ".len();
    let tag = &xml[at..at + xml[at..].find('>')?];
    let v = tag.find("version=")? + "version=".len();
    let quote = tag[v..].chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &tag[v + 1..];
    let value = &rest[..rest.find(quote)?];
    (!value.is_empty()).then(|| xml_unescape(value))
}

/// The publisher from metainfo: `<developer_name>` or `<developer><name>`.
fn developer(xml: &str) -> Option<String> {
    xml_text(xml, "developer_name").or_else(|| {
        let at = xml.find("<developer")?;
        let end = at + xml[at..].find("</developer>")?;
        xml_text(&xml[at..end], "name")
    })
}

/// A version in the file name: the first `-`, `_` or space separated word
/// that is digits and dots (after an optional `v`), like `LocalSend-1.17.0
/// -linux-x86-64.AppImage`.
pub fn version_from_file_name(file_name: &str) -> Option<String> {
    let stem = file_name
        .strip_suffix(".AppImage")
        .or_else(|| file_name.strip_suffix(".appimage"))
        .unwrap_or(file_name);
    stem.split(['-', '_', ' '])
        .map(|w| w.strip_prefix('v').unwrap_or(w))
        .find(|w| {
            let parts: Vec<&str> = w.split('.').collect();
            parts.len() >= 2
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        })
        .map(str::to_string)
}

/// Keeps what a Nix store name and an `apps.json` id may hold.
pub fn safe_id(raw: &str) -> String {
    let mut id: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "+-._".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    while id.starts_with(['.', '-']) {
        id.remove(0);
    }
    id.truncate(100);
    if id.is_empty() { "app".into() } else { id }
}

/// The app's identity (B5). `desktop_file` is the top-level desktop file's
/// name; `metainfo` the AppStream file's text, if there is one.
pub fn meta(desktop_file: &str, desktop: &str, metainfo: Option<&str>, file_name: &str) -> Meta {
    let entry = desktop_entry(desktop);
    let stem = desktop_file
        .strip_suffix(".desktop")
        .unwrap_or(desktop_file);
    let id = safe_id(stem);
    let name = desktop_key(&entry, "Name").unwrap_or_else(|| id.clone());
    let summary = desktop_key(&entry, "Comment").unwrap_or_default();
    let version = desktop_key(&entry, "X-AppImage-Version")
        .or_else(|| metainfo.and_then(first_release))
        .or_else(|| version_from_file_name(file_name))
        .unwrap_or_else(|| "unknown".into());
    let publisher = metainfo
        .and_then(developer)
        .unwrap_or_else(|| "Unknown publisher".into());
    Meta {
        id,
        name,
        summary,
        version,
        publisher,
    }
}

/// The Nix store file name for the AppImage: `<id>-<version>.AppImage`.
pub fn store_file_name(id: &str, version: &str) -> String {
    let mut name = safe_id(&format!("{id}-{version}"));
    name.truncate(190);
    name.push_str(".AppImage");
    name
}

/// The program the Nix package installs: the id's last dotted part,
/// lowercased (`md.obsidian.Obsidian` -> `obsidian`).
pub fn program_name(id: &str) -> String {
    let last = id.rsplit('.').next().unwrap_or(id).to_ascii_lowercase();
    safe_id(&last)
}

/// Reads the runtime (the bytes before the image) and the image's first
/// bytes from a file: `(offset, runtime, image head)`.
pub fn read_runtime(path: &std::path::Path) -> Result<(u64, Vec<u8>, Vec<u8>), String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| format!("Couldn't read the file: {e}"))?;
    let mut head = vec![0u8; HEADER_LEN];
    f.read_exact(&mut head)
        .map_err(|_| NOT_FOR_THIS.to_string())?;
    let offset = image_offset(&head)?;
    let mut runtime = vec![0u8; offset as usize];
    f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    f.read_exact(&mut runtime)
        .map_err(|_| NOT_FOR_THIS.to_string())?;
    let mut image = vec![0u8; 4];
    f.read_exact(&mut image)
        .map_err(|_| UNSUPPORTED.to_string())?;
    Ok((offset, runtime, image))
}

/// The arguments for `unsquashfs` that extract only what the preview and
/// gimbald read (the top-level desktop file, the desktop files it may link
/// to, and AppStream metainfo) into `dest`, which must not exist yet.
pub fn unsquashfs_args(offset: u64, dest: &str, file: &str) -> Vec<String> {
    [
        "-no-progress",
        "-no-xattrs",
        "-o",
        &offset.to_string(),
        "-d",
        dest,
        file,
        "*.desktop",
        "usr/share/applications/*.desktop",
        "usr/share/metainfo/*.xml",
        "usr/share/appdata/*.xml",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// The largest desktop or metainfo file read.
const MAX_TEXT: u64 = 1 << 20;

/// Follows `rel` (a path inside the extracted image) through symlinks,
/// never leaving `root`: absolute targets are taken as inside the image,
/// and `..` past the top is refused. Returns a regular file's path.
pub fn resolve_inside(root: &std::path::Path, rel: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::path::{Component, PathBuf};
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    let mut pending: Vec<std::ffi::OsString> = rel
        .components()
        .rev()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_os_string()),
            Component::ParentDir => Some("..".into()),
            _ => None,
        })
        .collect();
    let mut hops = 0;
    while let Some(part) = pending.pop() {
        if part == ".." {
            parts.pop()?;
            continue;
        }
        parts.push(part);
        let here: PathBuf = parts.iter().fold(root.to_path_buf(), |p, c| p.join(c));
        let meta = std::fs::symlink_metadata(&here).ok()?;
        if meta.file_type().is_symlink() {
            hops += 1;
            if hops > 16 {
                return None;
            }
            let target = std::fs::read_link(&here).ok()?;
            parts.pop();
            if target.is_absolute() {
                parts.clear();
            }
            let mut more: Vec<std::ffi::OsString> = target
                .components()
                .rev()
                .filter_map(|c| match c {
                    Component::Normal(n) => Some(n.to_os_string()),
                    Component::ParentDir => Some("..".into()),
                    _ => None,
                })
                .collect();
            more.reverse();
            for m in more.into_iter().rev() {
                pending.push(m);
            }
        }
    }
    let path: PathBuf = parts.iter().fold(root.to_path_buf(), |p, c| p.join(c));
    let meta = std::fs::symlink_metadata(&path).ok()?;
    (meta.is_file() && meta.len() <= MAX_TEXT).then_some(path)
}

/// Reads the identity from an image extracted with `unsquashfs_args`.
/// Exactly one top-level desktop file is expected (B5).
pub fn read_extracted(root: &std::path::Path, file_name: &str) -> Result<(String, Meta), String> {
    let mut desktops: Vec<String> = std::fs::read_dir(root)
        .map_err(|_| "Gimbal couldn't read this AppImage.".to_string())?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".desktop"))
        .collect();
    desktops.sort();
    let [desktop_file] = desktops.as_slice() else {
        return Err("Gimbal can't tell which app this is.".into());
    };
    let text = resolve_inside(root, std::path::Path::new(desktop_file))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .ok_or("Gimbal can't tell which app this is.")?;
    let stem = desktop_file.trim_end_matches(".desktop");
    let metainfo = ["usr/share/metainfo", "usr/share/appdata"]
        .iter()
        .filter_map(|dir| {
            let mut names: Vec<String> = std::fs::read_dir(root.join(dir))
                .ok()?
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.ends_with(".xml"))
                .collect();
            // The one named after the app first.
            names.sort_by_key(|n| (!n.starts_with(stem), n.clone()));
            names.into_iter().find_map(|n| {
                resolve_inside(root, &std::path::Path::new(dir).join(n))
                    .and_then(|p| std::fs::read_to_string(p).ok())
            })
        })
        .next();
    Ok((
        desktop_file.clone(),
        meta(desktop_file, &text, metainfo.as_deref(), file_name),
    ))
}

/// Fixture builders for this crate's and the other crates' tests.
#[doc(hidden)]
pub mod testing {
    use super::{ELF_MAGIC, EM_X86_64};

    /// A minimal 64-bit ELF runtime with the given sections, as
    /// `(name, contents)`, then `image` appended: what the AppImage tests
    /// build fixtures from. Returns the file and the image's offset.
    pub fn fake_runtime(kind: u8, sections: &[(&str, &[u8])], image: &[u8]) -> (Vec<u8>, u64) {
        let mut f = vec![0u8; 64];
        f[0..4].copy_from_slice(ELF_MAGIC);
        f[4] = 2;
        f[5] = 1;
        f[6] = 1;
        f[8] = b'A';
        f[9] = b'I';
        f[10] = kind;
        f[18..20].copy_from_slice(&EM_X86_64.to_le_bytes());
        // Section data: the name table first, then each section.
        let mut names = vec![0u8];
        let mut name_at = Vec::new();
        for (name, _) in sections {
            name_at.push(names.len() as u32);
            names.extend_from_slice(name.as_bytes());
            names.push(0);
        }
        let strtab_name = names.len() as u32;
        names.extend_from_slice(b".shstrtab\0");
        let mut data_at = Vec::new();
        for (_, body) in sections {
            data_at.push(f.len() as u64);
            f.extend_from_slice(body);
        }
        let names_at = f.len() as u64;
        f.extend_from_slice(&names);
        let shoff = f.len() as u64;
        let mut headers = vec![0u8; 64]; // the null section
        for (i, (_, body)) in sections.iter().enumerate() {
            let mut h = vec![0u8; 64];
            h[0..4].copy_from_slice(&name_at[i].to_le_bytes());
            h[4..8].copy_from_slice(&1u32.to_le_bytes());
            h[24..32].copy_from_slice(&data_at[i].to_le_bytes());
            h[32..40].copy_from_slice(&(body.len() as u64).to_le_bytes());
            headers.extend(h);
        }
        let mut h = vec![0u8; 64];
        h[0..4].copy_from_slice(&strtab_name.to_le_bytes());
        h[4..8].copy_from_slice(&3u32.to_le_bytes());
        h[24..32].copy_from_slice(&names_at.to_le_bytes());
        h[32..40].copy_from_slice(&(names.len() as u64).to_le_bytes());
        headers.extend(h);
        let shnum = (sections.len() + 2) as u16;
        f[40..48].copy_from_slice(&shoff.to_le_bytes());
        f[58..60].copy_from_slice(&64u16.to_le_bytes());
        f[60..62].copy_from_slice(&shnum.to_le_bytes());
        f[62..64].copy_from_slice(&(shnum - 1).to_le_bytes());
        f.extend(headers);
        let offset = f.len() as u64;
        f.extend_from_slice(image);
        (f, offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testing::fake_runtime;

    #[test]
    fn the_offset_comes_from_the_header_and_bad_files_are_refused() {
        let upd = b"gh-releases-zsync|localsend|localsend|latest|*-x86-64.AppImage.zsync\0\0\0";
        let (file, offset) = fake_runtime(2, &[(".upd_info", upd)], b"hsqs....");
        assert!(looks_like_appimage(&file));
        assert_eq!(image_offset(&file[..64]), Ok(offset));
        assert_eq!(check_image(&file[offset as usize..]), Ok(()));
        let runtime = &file[..offset as usize];
        assert_eq!(
            update_info(runtime).as_deref(),
            Some("gh-releases-zsync|localsend|localsend|latest|*-x86-64.AppImage.zsync")
        );
        assert_eq!(section(runtime, ".sha256_sig"), None);

        let (type1, _) = fake_runtime(1, &[], b"");
        assert_eq!(image_offset(&type1[..64]), Err(UNSUPPORTED.to_string()));
        let (dwarfs, off) = fake_runtime(2, &[], b"DWARFS..");
        assert_eq!(
            check_image(&dwarfs[off as usize..]),
            Err(UNSUPPORTED.to_string())
        );
        let mut arm = file.clone();
        arm[18..20].copy_from_slice(&183u16.to_le_bytes());
        assert_eq!(image_offset(&arm[..64]), Err(NOT_FOR_THIS.to_string()));
        assert_eq!(image_offset(b"!<arch>\ndebian-binary   ...........................................................")
            .unwrap_err(), NOT_FOR_THIS);
        assert!(!looks_like_appimage(b"\x7fELF\x02\x01\x01\0\0\0\0"));
        // A header claiming sections far past the file is refused, not read.
        let mut huge = file.clone();
        huge[40..48].copy_from_slice(&(1u64 << 40).to_le_bytes());
        assert_eq!(image_offset(&huge[..64]), Err(NOT_FOR_THIS.to_string()));
        assert_eq!(section(&huge, ".upd_info"), None);
    }

    #[test]
    fn update_information_is_read_or_left_alone() {
        assert_eq!(
            update_source("gh-releases-zsync|kde|kdenlive|latest|kdenlive-*x86_64.AppImage.zsync"),
            Some(UpdateSource::GitHub {
                owner: "kde".into(),
                repo: "kdenlive".into(),
                tag: "latest".into(),
                pattern: "kdenlive-*x86_64.AppImage.zsync".into()
            })
        );
        assert_eq!(
            update_source("zsync|https://example.org/app/App-x86_64.AppImage.zsync"),
            Some(UpdateSource::Zsync(
                "https://example.org/app/App-x86_64.AppImage.zsync".into()
            ))
        );
        assert_eq!(update_source("zsync|http://insecure/x.zsync"), None);
        assert_eq!(update_source("pling-v1-zsync|12345"), None);
        assert_eq!(update_source("gh-releases-zsync|a||latest|x"), None);
    }

    #[test]
    fn identity_comes_from_the_desktop_file_then_metainfo_then_the_file_name() {
        let desktop = "[Desktop Entry]\nName=LocalSend\nName[de]=LokalSenden\nComment=Share files nearby\nExec=localsend_app %U\nIcon=localsend\n[Desktop Action x]\nName=Other\n";
        let metainfo = r#"<component><id>org.localsend.localsend_app</id>
            <developer id="org.localsend"><name>Tien Do Nam &amp; contributors</name></developer>
            <releases><release version="1.17.0" date="2026-01-01"/><release version="1.16.0"/></releases></component>"#;
        let m = meta(
            "org.localsend.localsend_app.desktop",
            desktop,
            Some(metainfo),
            "LocalSend-1.15.4-linux-x86-64.AppImage",
        );
        assert_eq!(
            m,
            Meta {
                id: "org.localsend.localsend_app".into(),
                name: "LocalSend".into(),
                summary: "Share files nearby".into(),
                version: "1.17.0".into(),
                publisher: "Tien Do Nam & contributors".into(),
            }
        );
        let with_version =
            desktop.replace("Icon=localsend", "Icon=localsend\nX-AppImage-Version=2.0.1");
        assert_eq!(
            meta("x.desktop", &with_version, Some(metainfo), "").version,
            "2.0.1"
        );
        let bare = meta(
            "my app!.desktop",
            "[Desktop Entry]\nExec=a\n",
            None,
            "Thing-v3.2-x86_64.AppImage",
        );
        assert_eq!(bare.id, "my-app-");
        assert_eq!(bare.name, "my-app-");
        assert_eq!(bare.version, "3.2");
        assert_eq!(bare.publisher, "Unknown publisher");
        assert_eq!(
            meta("a.desktop", "", None, "nothing.AppImage").version,
            "unknown"
        );
        let old_style = "<component><developer_name>KDE</developer_name></component>";
        assert_eq!(meta("a.desktop", "", Some(old_style), "").publisher, "KDE");
    }

    #[test]
    fn the_extracted_image_is_read_without_leaving_it() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("gm-appimage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("usr/share/applications")).unwrap();
        std::fs::create_dir_all(root.join("usr/share/metainfo")).unwrap();
        std::fs::write(
            root.join("usr/share/applications/org.example.App.desktop"),
            "[Desktop Entry]\nName=Example\nComment=An example\nExec=app\n",
        )
        .unwrap();
        std::fs::write(
            root.join("usr/share/metainfo/org.example.App.appdata.xml"),
            "<component><developer_name>Example Inc</developer_name><releases><release version=\"4.5\"/></releases></component>",
        )
        .unwrap();
        // AppImages usually link the top-level file into usr/share.
        symlink(
            "usr/share/applications/org.example.App.desktop",
            root.join("org.example.App.desktop"),
        )
        .unwrap();
        let (file, m) = read_extracted(&root, "Example.AppImage").unwrap();
        assert_eq!(file, "org.example.App.desktop");
        assert_eq!(
            (m.name.as_str(), m.version.as_str(), m.publisher.as_str()),
            ("Example", "4.5", "Example Inc")
        );

        // Links out of the image are never followed.
        std::fs::write(dir.join("secret"), "[Desktop Entry]\nName=Secret\n").unwrap();
        std::fs::remove_file(root.join("org.example.App.desktop")).unwrap();
        symlink("../secret", root.join("org.example.App.desktop")).unwrap();
        assert!(read_extracted(&root, "x").is_err());
        std::fs::remove_file(root.join("org.example.App.desktop")).unwrap();
        symlink("/etc/passwd", root.join("org.example.App.desktop")).unwrap();
        assert!(read_extracted(&root, "x").is_err());
        // Absolute links are taken as inside the image.
        std::fs::remove_file(root.join("org.example.App.desktop")).unwrap();
        symlink(
            "/usr/share/applications/org.example.App.desktop",
            root.join("org.example.App.desktop"),
        )
        .unwrap();
        assert_eq!(read_extracted(&root, "x").unwrap().1.name, "Example");
        // Two apps, or none: Gimbal can't tell.
        std::fs::write(root.join("other.desktop"), "[Desktop Entry]\nName=Other\n").unwrap();
        assert_eq!(
            read_extracted(&root, "x").unwrap_err(),
            "Gimbal can't tell which app this is."
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_are_store_safe() {
        assert_eq!(
            store_file_name("md.obsidian.Obsidian", "1.8.9"),
            "md.obsidian.Obsidian-1.8.9.AppImage"
        );
        assert_eq!(
            store_file_name("app", "1.0 beta/2"),
            "app-1.0-beta-2.AppImage"
        );
        assert_eq!(program_name("md.obsidian.Obsidian"), "obsidian");
        assert_eq!(program_name("org.kde.kdenlive"), "kdenlive");
        assert_eq!(program_name("localsend"), "localsend");
        assert_eq!(safe_id(".hidden"), "hidden");
        assert_eq!(safe_id("..."), "app");
    }
}
