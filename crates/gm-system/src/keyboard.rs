// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Keyboard's links (gimbal-manager-prompts/M6-keyboard.md):
//! - the layout in use, from Mango's IPC (`mmsg watch keyboardlayout`), so
//!   the page follows a switch made with the shortcut or Noctalia's widget
//!   (KB7). It runs only while the page is shown;
//! - `keyboard.conf` written for Mango, all at once (a temporary file, then
//!   a rename), so Mango never reloads half a file.
//!
//! The main layout goes through gimbald (`Client::set_keyboard`).

use std::path::Path;

use gio::prelude::*;

/// Mango's name for the layout in use ("English (Workman)"), from one line
/// of `mmsg`'s output (`{"layout":"…"}`).
pub fn layout_from_line(line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    v.get("layout")?.as_str().map(str::to_string)
}

/// Follows the layout in use while it lives.
pub struct LayoutWatch {
    process: gio::Subprocess,
    cancel: gio::Cancellable,
}

impl Drop for LayoutWatch {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.process.force_exit();
    }
}

/// Starts `mmsg watch keyboardlayout`; `f` gets each layout name. `None`
/// when `mmsg` can't start (another compositor).
pub fn watch_layout(f: impl Fn(String) + 'static) -> Option<LayoutWatch> {
    let process = gio::Subprocess::newv(
        &["mmsg".as_ref(), "watch".as_ref(), "keyboardlayout".as_ref()],
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .ok()?;
    let stdout = process.stdout_pipe()?;
    let lines = gio::DataInputStream::new(&stdout);
    let cancel = gio::Cancellable::new();
    let c = cancel.clone();
    glib::spawn_future_local(async move {
        while !c.is_cancelled() {
            match lines.read_line_utf8_future(glib::Priority::DEFAULT).await {
                Ok(Some(line)) => {
                    if let Some(name) = layout_from_line(&line) {
                        f(name);
                    }
                }
                _ => break,
            }
        }
    });
    Some(LayoutWatch { process, cancel })
}

/// Writes `keyboard.conf` beside Mango's config: a temporary file in the
/// same folder, then a rename.
pub fn write_conf(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("conf.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't save the keyboard settings: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("couldn't save the keyboard settings: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mangos_line() {
        assert_eq!(
            layout_from_line("{\"layout\":\"English (Workman)\"}\n").as_deref(),
            Some("English (Workman)")
        );
        assert_eq!(layout_from_line("not json"), None);
    }

    #[test]
    fn written_whole() {
        let dir = std::env::temp_dir().join(format!("gm-kb-{}", std::process::id()));
        let p = dir.join("mango/keyboard.conf");
        write_conf(&p, "a=1\n").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "a=1\n");
        assert!(!p.with_extension("conf.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
