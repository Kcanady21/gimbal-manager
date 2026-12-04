// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading an AppImage for the preview (P5a-appimages.md, B2, B5, B6),
//! unprivileged and without running it: the ELF header and runtime are read
//! directly, and a few files are extracted with `unsquashfs -o` into a
//! scratch folder that's removed afterwards. gimbald reads the file again
//! itself and never trusts this.

use std::io::Read;
use std::path::Path;

use gm_core::appimage;

/// What the preview shows about an AppImage.
#[derive(Debug, Clone, PartialEq)]
pub struct AppImagePreview {
    pub meta: appimage::Meta,
    pub size: u64,
    /// The runtime's update information (part 2), if any.
    pub update_info: Option<String>,
    /// Why it can't be added to the apps (it may still run once), if so.
    pub problem: Option<String>,
    /// Where the browser saved it from (`user.xdg.origin.url`), https only.
    pub url: Option<String>,
}

/// Whether the file starts like an AppImage (any type), by content.
pub fn is_appimage(path: &Path) -> bool {
    let mut head = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && appimage::looks_like_appimage(&head)
}

/// The download link browsers record on a saved file (Firefox and Chromium
/// set `user.xdg.origin.url`), if it's https (B9).
pub fn origin_url(path: &Path) -> Option<String> {
    use gio::prelude::*;
    let info = gio::File::for_path(path)
        .query_info(
            "xattr::xdg.origin.url",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let url = info.attribute_string("xattr::xdg.origin.url")?.to_string();
    (url.starts_with("https://") && !url.contains(char::is_whitespace)).then_some(url)
}

/// Reads an AppImage (blocking: call it off the main thread).
/// `unsquashfs` is the program to extract with.
pub fn inspect_appimage(path: &Path, unsquashfs: &str) -> Result<AppImagePreview, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("Couldn't read the file: {e}"))?
        .len();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let url = origin_url(path);
    // An AppImage Gimbal can't install can still run once: show what the
    // file name says about it.
    let unsupported = |problem: String| AppImagePreview {
        meta: appimage::Meta {
            id: appimage::safe_id(file_name.trim_end_matches(".AppImage")),
            name: file_name.trim_end_matches(".AppImage").to_string(),
            summary: String::new(),
            version: appimage::version_from_file_name(&file_name)
                .unwrap_or_else(|| "unknown".into()),
            publisher: "Unknown publisher".into(),
        },
        size,
        update_info: None,
        problem: Some(problem),
        url: url.clone(),
    };
    let (offset, runtime, image) = match appimage::read_runtime(path) {
        Ok(r) => r,
        Err(e) if e == appimage::UNSUPPORTED => return Ok(unsupported(e)),
        Err(e) => return Err(e),
    };
    if let Err(e) = appimage::check_image(&image) {
        return Ok(unsupported(e));
    }
    let scratch = scratch_dir()?;
    let dest = scratch.join("root");
    let out = std::process::Command::new(unsquashfs)
        .args(appimage::unsquashfs_args(
            offset,
            &dest.to_string_lossy(),
            &path.to_string_lossy(),
        ))
        .output();
    let result = match out {
        Ok(o) if o.status.success() => appimage::read_extracted(&dest, &file_name),
        Ok(_) => Err("Gimbal couldn't read this AppImage.".to_string()),
        Err(e) => Err(format!("Couldn't run unsquashfs: {e}")),
    };
    let _ = std::fs::remove_dir_all(&scratch);
    let (_, meta) = match result {
        Ok(r) => r,
        Err(e) => return Ok(unsupported(e)),
    };
    Ok(AppImagePreview {
        meta,
        size,
        update_info: appimage::update_info(&runtime),
        problem: None,
        url,
    })
}

/// A new private folder for one extraction.
fn scratch_dir() -> Result<std::path::PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    for n in 0..100u32 {
        let dir = base.join(format!(
            "gimbal-appimage-{}-{}-{n}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        ));
        if std::fs::DirBuilder::new().mode(0o700).create(&dir).is_ok() {
            return Ok(dir);
        }
    }
    Err("Couldn't make a scratch folder.".into())
}

/// Starts the AppImage once, as the user, without installing it (B8):
/// `appimage-run FILE`, detached from Gimbal Manager.
pub fn run_once(path: &Path, appimage_run: &str) -> Result<(), String> {
    let child = gio::Subprocess::newv(
        &[std::ffi::OsStr::new(appimage_run), path.as_os_str()],
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .map_err(|e| format!("Couldn't start the AppImage: {e}"))?;
    // Reap it whenever it ends.
    child.wait_async(gio::Cancellable::NONE, |_| {});
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An AppImage made from a fake ELF runtime and a real SquashFS image
    /// (`mksquashfs`), with a desktop file and metainfo.
    pub fn fixture(dir: &Path) -> std::path::PathBuf {
        let app = dir.join("app");
        std::fs::create_dir_all(app.join("usr/share/applications")).unwrap();
        std::fs::create_dir_all(app.join("usr/share/metainfo")).unwrap();
        std::fs::write(
            app.join("usr/share/applications/org.example.Tool.desktop"),
            "[Desktop Entry]\nName=Example Tool\nComment=Does things\nExec=tool %U\nIcon=org.example.Tool\n",
        )
        .unwrap();
        std::fs::write(
            app.join("usr/share/metainfo/org.example.Tool.metainfo.xml"),
            "<component><developer><name>Example Inc</name></developer><releases><release version=\"2.4.1\"/></releases></component>",
        )
        .unwrap();
        std::os::unix::fs::symlink(
            "usr/share/applications/org.example.Tool.desktop",
            app.join("org.example.Tool.desktop"),
        )
        .unwrap();
        let image = dir.join("image.sqfs");
        let ok = std::process::Command::new("mksquashfs")
            .arg(&app)
            .arg(&image)
            .args(["-quiet", "-all-root", "-noappend"])
            .status()
            .expect("mksquashfs (squashfs-tools) is needed for this test")
            .success();
        assert!(ok);
        let (runtime, _) = gm_core::appimage::testing::fake_runtime(
            2,
            &[(
                ".upd_info",
                b"zsync|https://example.org/Tool.AppImage.zsync\0\0",
            )],
            &[],
        );
        let mut bytes = runtime;
        bytes.extend(std::fs::read(&image).unwrap());
        let path = dir.join("Tool-2.4.1-x86_64.AppImage");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn an_appimage_is_read_without_running_it() {
        let dir = std::env::temp_dir().join(format!("gm-system-appimage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = fixture(&dir);
        assert!(is_appimage(&path));
        let p = inspect_appimage(&path, "unsquashfs").unwrap();
        assert_eq!(p.problem, None);
        assert_eq!(p.meta.id, "org.example.Tool");
        assert_eq!(p.meta.name, "Example Tool");
        assert_eq!(p.meta.version, "2.4.1");
        assert_eq!(p.meta.publisher, "Example Inc");
        assert_eq!(
            p.update_info.as_deref(),
            Some("zsync|https://example.org/Tool.AppImage.zsync")
        );

        // A type-1 AppImage: refused, but it can still run once.
        let mut type1 = std::fs::read(&path).unwrap();
        type1[10] = 1;
        let old = dir.join("Old-1.0.AppImage");
        std::fs::write(&old, &type1).unwrap();
        let p = inspect_appimage(&old, "unsquashfs").unwrap();
        assert_eq!(p.problem.as_deref(), Some(gm_core::appimage::UNSUPPORTED));
        assert_eq!(p.meta.version, "1.0");

        // A .deb isn't an AppImage at all.
        let deb = dir.join("x.deb");
        std::fs::write(&deb, b"!<arch>\ndebian-binary   1234").unwrap();
        assert!(!is_appimage(&deb));
        assert!(inspect_appimage(&deb, "unsquashfs").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
