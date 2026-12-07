// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Appearance (M20), as the person: fonts, the pointer style and
//! the title-bar buttons through GSettings (apps follow through the settings
//! portal), `~/.config/mango/appearance.conf` (Mango reloads it on its own),
//! `~/.config/environment.d/gimbal-pointer.conf`, the person's fonts in
//! `~/.local/share/fonts`, and Noctalia's style read with `noctalia msg`
//! (D17: never changed). No password. Blocking: the font and Noctalia calls
//! run off the main thread.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gio::prelude::*;
use gm_core::appearance::{self as ap, CursorImage, Keys, Noctalia};

const INTERFACE: &str = "org.gnome.desktop.interface";
const WM: &str = "org.gnome.desktop.wm.preferences";

/// A schema's settings, or `None` when it isn't installed (GIO aborts on a
/// missing schema).
fn settings(schema: &str) -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    source.lookup(schema, true)?;
    Some(gio::Settings::new(schema))
}

/// The keys now; Gimbal's for what can't be read.
pub fn read_keys() -> Keys {
    let mut k = Keys::default();
    if let Some(s) = settings(INTERFACE) {
        k.font = s.string("font-name").into();
        k.document_font = s.string("document-font-name").into();
        k.monospace_font = s.string("monospace-font-name").into();
        k.cursor_theme = s.string("cursor-theme").into();
    }
    if let Some(s) = settings(WM) {
        k.button_layout = s.string("button-layout").into();
    }
    k
}

/// Writes the keys that differ from what's set.
pub fn write_keys(k: &Keys) -> Result<(), String> {
    let now = read_keys();
    let fail = |e: glib::BoolError| format!("Couldn't save the setting: {e}");
    let Some(s) = settings(INTERFACE) else {
        return Err("GTK's settings aren't installed on this computer.".into());
    };
    for (key, new, old) in [
        ("font-name", &k.font, &now.font),
        ("document-font-name", &k.document_font, &now.document_font),
        (
            "monospace-font-name",
            &k.monospace_font,
            &now.monospace_font,
        ),
        ("cursor-theme", &k.cursor_theme, &now.cursor_theme),
    ] {
        if new != old {
            s.set_string(key, new).map_err(fail)?;
        }
    }
    if k.button_layout != now.button_layout {
        let Some(w) = settings(WM) else {
            return Err("GTK's settings aren't installed on this computer.".into());
        };
        w.set_string("button-layout", &k.button_layout)
            .map_err(fail)?;
    }
    gio::Settings::sync();
    Ok(())
}

/// Back to Gimbal's values (the system's defaults): the three fonts, or the
/// pointer.
pub fn reset_keys(keys: &[&str]) {
    if let Some(s) = settings(INTERFACE) {
        for k in keys {
            s.reset(k);
        }
        gio::Settings::sync();
    }
}

/// Where Mango's file goes.
pub fn mango_path() -> PathBuf {
    glib::user_config_dir().join("mango").join(ap::FILE_NAME)
}

/// Where the X11 pointer file goes.
pub fn env_path() -> PathBuf {
    glib::user_config_dir()
        .join("environment.d")
        .join(ap::ENV_FILE)
}

/// Writes a file whole.
pub fn write_file(path: &Path, text: &str) -> Result<(), String> {
    crate::keyboard::write_whole(path, text, "the appearance settings")
}

/// Removes a file; gone already is fine.
pub fn remove_file(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Couldn't remove {}: {e}", path.display())),
    }
}

/// The folders pointer themes are found in, first wins.
pub fn icon_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        glib::user_data_dir().join("icons"),
        glib::home_dir().join(".icons"),
    ];
    dirs.extend(
        glib::system_data_dirs()
            .into_iter()
            .map(|d| d.join("icons")),
    );
    dirs.dedup();
    dirs
}

/// An installed pointer theme.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// Its folder's name (what Mango, GSettings and XCURSOR_THEME take).
    pub name: String,
    pub words: String,
    pub preview: Option<CursorImage>,
}

fn index_name(dir: &Path) -> Option<String> {
    for f in ["index.theme", "cursor.theme"] {
        if let Ok(t) = std::fs::read_to_string(dir.join(f))
            && let Some(n) = t
                .lines()
                .find_map(|l| l.trim().strip_prefix("Name=").map(str::to_string))
        {
            return Some(n);
        }
    }
    None
}

/// The pointer themes in `dirs` (folders with a `cursors` folder), Gimbal's
/// first, then by name.
pub fn themes(dirs: &[PathBuf], size: u32) -> Vec<Theme> {
    let mut out: Vec<Theme> = Vec::new();
    for d in dirs {
        let Ok(entries) = std::fs::read_dir(d) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        found.sort();
        for p in found {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.is_empty() || out.iter().any(|t| t.name == name) {
                continue;
            }
            let cursors = p.join("cursors");
            if !cursors.is_dir() {
                continue;
            }
            let preview = ["left_ptr", "default", "arrow"]
                .iter()
                .find_map(|f| std::fs::read(cursors.join(f)).ok())
                .and_then(|b| ap::xcursor_image(&b, size));
            out.push(Theme {
                words: ap::pointer_words(&name, index_name(&p).as_deref()),
                name,
                preview,
            });
        }
    }
    out.sort_by_key(|t| (t.name != ap::GIMBAL_POINTER, t.words.to_lowercase()));
    out
}

/// The person's fonts folder.
pub fn fonts_dir() -> PathBuf {
    glib::user_data_dir().join("fonts")
}

/// One of the person's own fonts.
#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    pub path: PathBuf,
    /// Its family, from `fc-scan`, or the file's name.
    pub name: String,
}

fn family(path: &Path) -> Option<String> {
    let out = Command::new("fc-scan")
        .args(["--format", "%{family[0]}\n"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)
}

/// The font files in `dir` (and its folders), by name.
pub fn own_fonts(dir: &Path) -> Vec<Font> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if ap::is_font_file(&e.file_name().to_string_lossy()) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, &mut files);
    let mut out: Vec<Font> = files
        .into_iter()
        .map(|path| {
            let stem = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let name = match family(&path) {
                Some(f) => format!("{f} ({stem})"),
                None => stem,
            };
            Font { path, name }
        })
        .collect();
    out.sort_by_key(|f| f.name.to_lowercase());
    out
}

/// Copies font files into `dir`; other files are skipped. The number
/// copied.
pub fn add_fonts(dir: &Path, files: &[PathBuf]) -> Result<usize, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    let mut n = 0;
    for f in files {
        let Some(name) = f.file_name() else {
            continue;
        };
        if !ap::is_font_file(&name.to_string_lossy()) {
            continue;
        }
        std::fs::copy(f, dir.join(name))
            .map_err(|e| format!("Couldn't add {}: {e}", name.to_string_lossy()))?;
        n += 1;
    }
    Ok(n)
}

/// fontconfig reads the folder again.
pub fn fc_cache(dir: &Path) {
    let _ = Command::new("fc-cache")
        .arg("-f")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn noctalia(cmd: &str) -> Option<String> {
    let out = Command::new("timeout")
        .args(["3", "noctalia", "msg", cmd])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Noctalia's style; `None` when Noctalia isn't there.
pub fn read_noctalia() -> Option<Noctalia> {
    let mode = noctalia("theme-mode-get")?;
    Some(Noctalia {
        mode,
        colors: noctalia("color-scheme-get").unwrap_or_default(),
        wallpaper: noctalia("wallpaper-get").unwrap_or_default(),
    })
}

/// Noctalia's settings at `section` ("appearance" or "wallpaper"). An open
/// settings window is closed first: Noctalia only goes to a section when
/// it opens.
pub fn open_noctalia(section: &str) {
    let section = if section == "wallpaper" {
        "wallpaper"
    } else {
        "appearance"
    };
    let script =
        format!("noctalia msg settings-close; sleep 0.3; noctalia msg settings-open {section}");
    let _ = gio::Subprocess::newv(
        &["sh".as_ref(), "-c".as_ref(), script.as_ref()],
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    );
}
