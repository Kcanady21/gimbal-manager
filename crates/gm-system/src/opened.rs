// SPDX-License-Identifier: GPL-3.0-or-later
//! Gimbal's own copy of a file someone opened to install, made before
//! anything is read. The preview, the trial, the screener and gimbald all
//! get this copy, so what installs is what was shown, whatever happens to
//! the file meanwhile: an app's own Update button (M54) hands over one in a
//! folder that app can write.
//!
//! A copy is in a folder of its own, `~/.cache/gimbal-manager/opened/N/`,
//! which room apps can't change, and goes when the last holder drops it.

use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// The copies' folder, in Gimbal Manager's cache folder.
pub const FOLDER: &str = "opened";
const ORIGIN: &str = "xattr::xdg.origin.url";

/// A file as it was when it was opened. Clones share the copy.
#[derive(Debug, Clone)]
pub struct Opened(Arc<Copy>);

#[derive(Debug)]
struct Copy {
    folder: PathBuf,
    file: PathBuf,
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl std::ops::Deref for Opened {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0.file
    }
}

impl Opened {
    /// Copies `path` into `folder` (blocking; no space is used where the
    /// drive can share the blocks). The name stays, and so does the link a
    /// browser recorded on it.
    pub fn copy(folder: &Path, path: &Path) -> Result<Opened, String> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let failed = |e: std::io::Error| format!("Couldn't read the file: {e}");
        let name = path.file_name().ok_or("That isn't a file.")?;
        if !std::fs::metadata(path).map_err(failed)?.is_file() {
            return Err("That isn't a file.".into());
        }
        sweep(folder);
        let own = folder.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let copy = Copy {
            file: own.join(name),
            folder: own,
        };
        let unmade = |e: std::io::Error| format!("Couldn't make a copy of the file to check: {e}");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&copy.folder)
            .map_err(unmade)?;
        std::fs::copy(path, &copy.file).map_err(unmade)?;
        if let Some(url) = crate::appimage::origin_url(path) {
            use gio::prelude::*;
            let _ = gio::File::for_path(&copy.file).set_attribute_string(
                ORIGIN,
                &url,
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            );
        }
        Ok(Opened(Arc::new(copy)))
    }
}

/// Copies left by a Gimbal Manager that's gone (it was stopped, or the
/// computer was) are deleted.
fn sweep(folder: &Path) {
    for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let pid = name.split('-').next().and_then(|p| p.parse::<u32>().ok());
        if pid.is_some_and(|p| !Path::new("/proc").join(p.to_string()).exists()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_stays_as_it_was_and_goes_with_its_last_holder() {
        let dir = std::env::temp_dir().join(format!("gm-opened-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // One a stopped Gimbal Manager left; no process has this number.
        std::fs::create_dir_all(dir.join("opened/4194999-1")).unwrap();
        let file = dir.join("App 1.0.deb");
        std::fs::write(&file, "as opened").unwrap();
        use gio::prelude::*;
        let url = "https://example.com/App.deb";
        let recorded = gio::File::for_path(&file)
            .set_attribute_string(
                ORIGIN,
                url,
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .is_ok();
        let opened = Opened::copy(&dir.join("opened"), &file).unwrap();
        assert!(!dir.join("opened/4194999-1").exists());
        assert_eq!(opened.file_name().unwrap(), "App 1.0.deb");
        if recorded {
            assert_eq!(crate::appimage::origin_url(&opened).as_deref(), Some(url));
        }
        std::fs::write(&file, "rewritten").unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&*opened).unwrap(), "as opened");
        let (path, second) = (opened.to_path_buf(), opened.clone());
        drop(opened);
        assert!(path.exists());
        drop(second);
        assert_eq!(std::fs::read_dir(dir.join("opened")).unwrap().count(), 0);
        assert!(Opened::copy(&dir.join("opened"), &file).is_err(), "gone");
        assert!(Opened::copy(&dir.join("opened"), &dir).is_err(), "a folder");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
