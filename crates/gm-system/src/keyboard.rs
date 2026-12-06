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

/// Mango's IPC socket for `mmsg`: `MANGO_INSTANCE_SIGNATURE`, else the
/// newest `mango-*.sock` in the runtime folder. Apps started by a systemd
/// user service (and some launchers) don't get the variable (M7, M8).
pub fn mango_socket() -> Option<String> {
    if let Ok(s) = std::env::var("MANGO_INSTANCE_SIGNATURE") {
        return Some(s);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let mut socks: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with("mango-") && n.ends_with(".sock")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    socks.sort();
    socks.pop().map(|(_, p)| p.display().to_string())
}

/// Starts `mmsg` with Mango's socket set.
pub(crate) fn mmsg(args: &[&str], flags: gio::SubprocessFlags) -> Option<gio::Subprocess> {
    let launcher = gio::SubprocessLauncher::new(flags);
    if let Some(sock) = mango_socket() {
        launcher.setenv("MANGO_INSTANCE_SIGNATURE", sock, true);
    }
    let argv: Vec<&std::ffi::OsStr> = std::iter::once("mmsg")
        .chain(args.iter().copied())
        .map(std::ffi::OsStr::new)
        .collect();
    launcher.spawn(&argv).ok()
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
    let process = mmsg(
        &["watch", "keyboardlayout"],
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )?;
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
    write_whole(path, text, "the keyboard settings")
}

/// A file for Mango written whole: a temporary file in the same folder,
/// then a rename. `what` names it in the error.
pub(crate) fn write_whole(path: &Path, text: &str, what: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("conf.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't save {what}: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("couldn't save {what}: {e}"))
}

/// The apps open now, from Mango (M7's per-app list): `(app ID, title)`,
/// each app once.
pub fn open_apps() -> Vec<(String, String)> {
    let mut cmd = std::process::Command::new("mmsg");
    if let Some(sock) = mango_socket() {
        cmd.env("MANGO_INSTANCE_SIGNATURE", sock);
    }
    let Ok(out) = cmd
        .args(["get", "all-clients"])
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let mut apps: Vec<(String, String)> = Vec::new();
    for c in v
        .get("clients")
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default()
    {
        let id = c.get("appid").and_then(|x| x.as_str()).unwrap_or("");
        let title = c.get("title").and_then(|x| x.as_str()).unwrap_or("");
        if !id.is_empty() && !apps.iter().any(|(a, _)| a == id) {
            apps.push((id.to_string(), title.to_string()));
        }
    }
    apps
}

/// What `gimbal-accents` said last (`running`, `unavailable`, `off`, …).
pub fn accents_status() -> Option<String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    std::fs::read_to_string(Path::new(&dir).join("gimbal-accents.status"))
        .ok()
        .map(|s| s.trim().to_string())
}

/// Starts the user service again after it was switched on (it exits when
/// switched off).
pub fn start_accents() {
    let _ = gio::Subprocess::newv(
        &[
            "systemctl".as_ref(),
            "--user".as_ref(),
            "start".as_ref(),
            "gimbal-accents.service".as_ref(),
        ],
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    );
}

/// `gimbal-manager --apply-shortcuts` (M6b SK4): `shortcuts.conf` from
/// Gimbal's defaults and the user's changes. No defaults: an error, so
/// home-manager's step copies the defaults itself.
pub fn apply_shortcuts(defaults: &Path, changes: &Path, out: &Path) -> Result<(), String> {
    let d = std::fs::read_to_string(defaults)
        .map_err(|e| format!("couldn't read {}: {e}", defaults.display()))?;
    let c = gm_core::shortcuts::Changes::parse(std::fs::read_to_string(changes).ok().as_deref());
    write_conf(out, &gm_core::shortcuts::to_conf(&d, &c))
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

    #[test]
    fn shortcuts_applied() {
        let dir = std::env::temp_dir().join(format!("gm-sc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.join("default-shortcuts.conf");
        std::fs::write(&d, "bind=ALT,q,killclient,\n").unwrap();
        let out = dir.join("shortcuts.conf");
        apply_shortcuts(&d, &dir.join("none.json"), &out).unwrap();
        assert!(
            std::fs::read_to_string(&out)
                .unwrap()
                .contains("bind=ALT,q,killclient\n")
        );
        assert!(apply_shortcuts(&dir.join("missing"), &dir.join("none.json"), &out).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
