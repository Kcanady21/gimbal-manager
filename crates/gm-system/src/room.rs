// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs an app in its room (gimbal-manager-prompts/M51-rooms.md): builds the
//! view gm-core's `rooms` describes, starts it with bubblewrap in a scope of
//! its own, and stays beside it, outside the room, writing down what it
//! reached and catching what it wants to start by itself.
//!
//! **On**: the real system, with
//! - the hidden places replaced by stand-ins: the same file names, empty, so
//!   opening one is seen (inotify) and gives nothing away but its name;
//! - a home whose top level is the room's: what's really there is bound
//!   through, new things land in the room, and when the app closes ordinary
//!   ones move to the real home;
//! - the folders things start from swapped for the room's (`caught`);
//! - a runtime folder with only the sockets apps need, the session bus
//!   through the filtering proxy, and processes of its own.
//!
//! **Recording**: the real system. The bus proxy reports and blocks nothing,
//! and gimbald's watcher says which hidden places it opened.
//!
//! A command install's **locker** is its home: only the person's ordinary
//! folders are bound through.
//!
//! Nothing here runs as root. If the view can't be built, a recording app
//! starts without it and a room that's on says so instead of starting.

use gm_core::rooms::{self, Caught, Event, EventKind, Mode, Rooms};
use gm_core::sandbox::is_shell_file;
use rustix::fs::inotify;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The slice every room app's scope is in (Part A6): inside the desktop
/// apps' slice, so it keeps their weights and ends at logout with them.
pub const SLICE: &str = "app-graphical-rooms.slice";
pub const WATCHER: &str = "/run/gimbal-watcher/socket";
/// Set inside a room: a program started from one stays in it.
pub const IN_ROOM: &str = "GIMBAL_ROOM";

/// Where things are; tests point it elsewhere.
#[derive(Debug, Clone)]
pub struct Dirs {
    pub home: PathBuf,
    pub runtime: PathBuf,
    /// `~/.local/share/gimbal/rooms`: each app's room, never shown to one.
    pub state: PathBuf,
    /// gimbald's `rooms.json`.
    pub rooms: PathBuf,
}

impl Dirs {
    pub fn user() -> Dirs {
        let home = glib::home_dir();
        Dirs {
            state: home.join(".local/share/gimbal/rooms"),
            runtime: glib::user_runtime_dir(),
            rooms: std::env::var_os("GIMBAL_ROOMS_FILE").map_or_else(
                || PathBuf::from("/var/lib/gimbal").join(rooms::FILE_NAME),
                PathBuf::from,
            ),
            home,
        }
    }

    /// For tests: everything in one folder.
    pub fn at(dir: &Path) -> Dirs {
        Dirs {
            home: dir.join("home"),
            runtime: dir.join("run"),
            state: dir.join("home/.local/share/gimbal/rooms"),
            rooms: dir.join(rooms::FILE_NAME),
        }
    }

    pub fn app(&self, app: &str) -> PathBuf {
        self.state.join(app)
    }
    pub fn log(&self, app: &str) -> PathBuf {
        self.app(app).join("log.jsonl")
    }
    pub fn locker(&self, app: &str) -> PathBuf {
        self.app(app).join("home")
    }

    /// Unreadable: everyone's room on, nothing allowed. That can break an
    /// app; the other way round would let one out.
    pub fn read_rooms(&self) -> Rooms {
        Rooms::parse(fs::read_to_string(&self.rooms).ok().as_deref()).unwrap_or(Rooms {
            default: Mode::On,
            ..Rooms::default()
        })
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The room's own notes about an app (`room.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// The app's name, for notices and pages.
    #[serde(default)]
    pub name: String,
    /// When it first ran in a room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_run: Option<u64>,
    /// When each thing was last said (once a day).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub said: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub caught: Vec<Caught>,
    /// A locker's settings: folders for its PATH and variables, from the
    /// lines its installer wanted in the shell's start-up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<(String, String)>,
}

pub fn read_state(d: &Dirs, app: &str) -> State {
    fs::read_to_string(d.app(app).join("room.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn write_state(d: &Dirs, app: &str, s: &State) -> Result<(), String> {
    let dir = d.app(app);
    private_dir(&dir)?;
    let tmp = dir.join(".room.json.new");
    fs::write(&tmp, serde_json::to_string_pretty(s).unwrap_or_default())
        .and_then(|()| fs::rename(&tmp, dir.join("room.json")))
        .map_err(|e| format!("Couldn't save the room's notes: {e}"))
}

fn private_dir(p: &Path) -> Result<(), String> {
    fs::create_dir_all(p)
        .and_then(|()| fs::set_permissions(p, fs::Permissions::from_mode(0o700)))
        .map_err(|e| format!("Couldn't make {}: {e}", p.display()))
}

pub fn read_log(d: &Dirs, app: &str) -> Vec<Event> {
    rooms::summary(&fs::read_to_string(d.log(app)).unwrap_or_default())
}

fn write_log(d: &Dirs, app: &str, e: &Event) {
    let p = d.log(app);
    // Kept small: the newest half once it's over a megabyte.
    if fs::metadata(&p).is_ok_and(|m| m.len() > 1 << 20) {
        let t = fs::read_to_string(&p).unwrap_or_default();
        let half = t.len() / 2;
        let cut = t[half..].find('\n').map_or(half, |i| half + i + 1);
        let _ = fs::write(&p, &t[cut..]);
    }
    if let (Ok(mut f), Ok(l)) = (
        fs::OpenOptions::new().create(true).append(true).open(&p),
        serde_json::to_string(e),
    ) {
        let _ = writeln!(f, "{l}");
    }
}

/// What each app's stand-in folder watches, and what to run.
#[derive(Debug, Default)]
pub struct View {
    pub args: Vec<OsString>,
    /// Stand-in folder -> (place, path inside it).
    pub stand_ins: Vec<(PathBuf, String, String)>,
    /// Places bound over themselves for the watcher (Recording).
    pub watched: Vec<String>,
    /// The marked Wayland socket, if Mango offered one.
    pub wayland: crate::room_wayland::Prepared,
    /// Folders containing the writable `/dev/uinput` stand-in. These are
    /// watched only in On; Recording deliberately does not note them.
    pub desktop_stand_ins: Vec<PathBuf>,
}

fn push<S: Into<OsString>>(a: &mut Vec<OsString>, words: impl IntoIterator<Item = S>) {
    a.extend(words.into_iter().map(Into::into));
}
fn bind(a: &mut Vec<OsString>, how: &str, from: &Path, to: &Path) {
    push(
        a,
        [
            OsString::from(how),
            from.as_os_str().into(),
            to.as_os_str().into(),
        ],
    );
}

/// Linux prints the key bitmap from its highest word down to word zero;
/// empty high words are omitted. KEY_ENTER (28) and KEY_A (30) are therefore
/// in the **last** word, not the first one printed.
pub fn has_a_and_enter(capabilities: &str) -> bool {
    let Some(last) = capabilities.split_whitespace().last() else {
        return false;
    };
    let Ok(word) = u64::from_str_radix(last, 16) else {
        return false;
    };
    word & (1 << 28) != 0 && word & (1 << 30) != 0
}

/// The writable evdev keyboards a room must cover. The controller's own
/// joystick node has no letter-A/Enter pair and stays (D14), as do hidraw
/// nodes (we only look at `/dev/input/event*`). The arguments make the rule
/// testable with made-up sysfs folders; production uses `/dev` and
/// `/sys/class/input`.
pub fn keyboard_nodes_at(dev_root: &Path, sys_root: &Path) -> Vec<PathBuf> {
    use rustix::fs::{Access, access};
    let mut nodes = Vec::new();
    for entry in fs::read_dir(dev_root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name
            .strip_prefix("event")
            .and_then(|n| n.parse::<u32>().ok())
            .is_none()
        {
            continue;
        }
        let path = entry.path();
        if access(&path, Access::WRITE_OK).is_err() {
            continue;
        }
        let device = sys_root.join(&name).join("device");
        let Ok(capabilities) = fs::read_to_string(device.join("capabilities/key")) else {
            continue;
        };
        if has_a_and_enter(&capabilities) {
            nodes.push(path);
        }
    }
    nodes.sort();
    nodes
}

/// Close the two input routes which do not go through Mango. The writable
/// empty file is intentional: a read-only empty file gives a different error
/// and does not produce the inotify open event we need for the notice.
fn device_view(v: &mut View, run: &Path) -> Result<(), String> {
    let uinput = std::env::var_os("GIMBAL_ROOM_UINPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/dev/uinput"));
    if uinput.exists() {
        let dir = run.join("uinput");
        private_dir(&dir)?;
        let empty = dir.join("empty");
        fs::write(&empty, "").map_err(|e| e.to_string())?;
        fs::set_permissions(&empty, fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
        let target = std::env::var_os("GIMBAL_ROOM_UINPUT_TARGET")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/dev/uinput"));
        bind(&mut v.args, "--bind", &empty, &target);
        v.desktop_stand_ins.push(dir);
    }
    for node in keyboard_nodes_at(Path::new("/dev/input"), Path::new("/sys/class/input")) {
        bind(&mut v.args, "--ro-bind", Path::new("/dev/null"), &node);
    }
    Ok(())
}

/// Folders on the PATH inside the home (written by hand often enough:
/// `~/.cargo/bin`): what's in them runs outside the room.
fn path_folders(home: &Path) -> Vec<String> {
    std::env::var_os("PATH")
        .map(|p| {
            std::env::split_paths(&p)
                .filter_map(|d| Some(d.strip_prefix(home).ok()?.to_string_lossy().into_owned()))
                .filter(|r| !r.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Copies a hidden folder's names, two levels deep, as empty files.
fn stand_in(from: &Path, to: &Path, place: &str, rel: &str, view: &mut View, left: &mut usize) {
    if fs::create_dir_all(to).is_err() {
        return;
    }
    view.stand_ins
        .push((to.to_path_buf(), place.to_string(), rel.to_string()));
    let depth = rel.matches('/').count() + usize::from(!rel.is_empty());
    for e in fs::read_dir(from).into_iter().flatten().flatten() {
        if *left == 0 {
            return;
        }
        *left -= 1;
        let name = e.file_name();
        let shown = name.to_string_lossy();
        let sub = if rel.is_empty() {
            shown.to_string()
        } else {
            format!("{rel}/{shown}")
        };
        // By what it leads to: a link's own target is never shown.
        if e.path().is_dir() {
            if depth < 2 {
                stand_in(&e.path(), &to.join(&name), place, &sub, view, left);
            } else {
                let _ = fs::create_dir(to.join(&name));
            }
        } else {
            let _ = fs::write(to.join(&name), "");
        }
    }
}

/// The room's copy of a caught folder, and what it held at the start.
fn caught_dir(d: &Dirs, app: &str, rel: &str) -> PathBuf {
    d.app(app).join("caught").join(rel.replace('/', "+"))
}

/// Fresh copies of the folders and files things start from. What an app
/// changed there last time was collected before this.
fn lay_out_caught(d: &Dirs, app: &str) -> Result<(), String> {
    for rel in rooms::CAUGHT {
        let (from, to) = (d.home.join(rel), caught_dir(d, app, rel));
        let _ = fs::remove_dir_all(&to);
        private_dir(&to)?;
        copy_plain(&from, &to, 3);
    }
    Ok(())
}

fn copy_plain(from: &Path, to: &Path, depth: u8) {
    for e in fs::read_dir(from).into_iter().flatten().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            if depth > 0 && fs::create_dir_all(&dst).is_ok() {
                copy_plain(&src, &dst, depth - 1);
            }
        } else if fs::metadata(&src).is_ok_and(|m| m.is_file() && m.len() < 1 << 20) {
            let _ = fs::copy(&src, &dst);
            let _ = fs::set_permissions(&dst, fs::Permissions::from_mode(0o644));
        }
    }
}

/// Files under `dir`, as relative paths.
fn files_under(dir: &Path, rel: &str, out: &mut Vec<String>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let sub = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            files_under(&e.path(), &sub, out);
        } else if out.len() < 2000 {
            out.push(sub);
        }
    }
}

/// What the app changed among the things that start by themselves, against
/// the real home: new menu entries, autostart files, services, and lines
/// in shell start-up files.
pub fn collect(d: &Dirs, app: &str, locker: bool) -> Vec<Caught> {
    let mut out = Vec::new();
    let read = |p: &Path| -> Option<String> {
        // A link is followed only if the app's own folder holds its end.
        let m = fs::symlink_metadata(p).ok()?;
        (m.is_file() && m.len() < 256 * 1024).then(|| fs::read_to_string(p).ok())?
    };
    for rel in rooms::CAUGHT {
        let dir = if locker {
            d.locker(app).join(rel)
        } else {
            caught_dir(d, app, rel)
        };
        let mut files = Vec::new();
        files_under(&dir, "", &mut files);
        for f in files {
            let Some(text) = read(&dir.join(&f)) else {
                continue;
            };
            let path = format!("{rel}/{f}");
            let real = fs::read_to_string(d.home.join(&path)).unwrap_or_default();
            if text != real
                && rooms::desktop_through_room(&text, app) != real
                && through_room(&text, app) != real
                && rooms::unit_through_room(&text, app) != real
            {
                out.push(Caught {
                    path,
                    text,
                    at: now(),
                    denied: false,
                });
            }
        }
    }
    if !locker {
        for f in gm_core::sandbox::SHELL_FILES {
            if f.contains('/') {
                continue;
            }
            let Some(new) = read(&d.app(app).join("top").join(f)) else {
                continue;
            };
            let old = fs::read_to_string(d.home.join(f)).unwrap_or_default();
            let added = rooms::added_lines(&old, &new);
            if added.iter().any(|l| !l.trim().is_empty()) {
                out.push(Caught {
                    path: f.to_string(),
                    text: added.join("\n"),
                    at: now(),
                    denied: false,
                });
            }
        }
    }
    out
}

/// The installed programs, by their lasting names.
pub const SW_BIN: &str = "/run/current-system/sw/bin";
const STORE: &str = "/nix/store";

/// Whether `path` is in a package of `id`: `STORE/<hash>-<id>-<version>/…`,
/// whatever the version.
fn in_package_of(store: &Path, path: &Path, id: &str) -> bool {
    path.strip_prefix(store)
        .ok()
        .and_then(|p| p.components().next())
        .and_then(|c| c.as_os_str().to_str())
        .and_then(|n| n.split_once('-'))
        .and_then(|(_, n)| n.strip_prefix(id))
        .and_then(|v| v.strip_prefix('-'))
        .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
}

/// The lasting command for a file in one version of an app's package (M54
/// D): `/run/current-system/sw/bin/NAME`, when the installed system has a
/// command of that name from the same app. It starts the version installed
/// now, in the app's room, with the settings Gimbal gives it.
fn lasting_command(sw_bin: &Path, store: &Path, ids: &[&str], program: &str) -> Option<String> {
    let path = Path::new(program);
    let id = ids.iter().find(|id| in_package_of(store, path, id))?;
    let name = path.file_name()?.to_str()?;
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
    let command = sw_bin.join(name);
    (plain && fs::canonicalize(&command).is_ok_and(|p| in_package_of(store, &p, id)))
        .then(|| command.display().to_string())
}

/// An app's caught entry as it goes into the real home.
fn through_room(text: &str, app: &str) -> String {
    let name_of = |p: &str| lasting_command(Path::new(SW_BIN), Path::new(STORE), &[app], p);
    let named = rooms::by_name(text, &name_of);
    rooms::desktop_through_room(named.as_deref().unwrap_or(text), app)
}

/// Corrects the menu and login entries that imported apps (`ids`) wrote for
/// themselves (M54 D). Only an entry's `Exec` and `TryExec`, and only where
/// they name a file in the app's own package. Links (home-manager's) are
/// left alone. Returns how many files changed.
pub fn fix_entries(dirs: &[PathBuf], sw_bin: &Path, store: &Path, ids: &[&str]) -> usize {
    let name_of = |p: &str| lasting_command(sw_bin, store, ids, p);
    let mut changed = 0;
    for e in dirs
        .iter()
        .filter_map(|d| fs::read_dir(d).ok())
        .flatten()
        .flatten()
    {
        let p = e.path();
        let ours = p.extension().is_some_and(|x| x == "desktop")
            && fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() && m.len() < 256 * 1024);
        let Some(new) = ours
            .then(|| fs::read_to_string(&p).ok())
            .flatten()
            .and_then(|t| rooms::by_name(&t, &name_of))
        else {
            continue;
        };
        // Whole or not at all: the app may read it at any time.
        let tmp = p.with_extension("gimbal-new");
        if fs::write(&tmp, new)
            .and_then(|()| fs::rename(&tmp, &p))
            .is_ok()
        {
            changed += 1;
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
    changed
}

/// The same for this person and this computer (`gimbal-room fix-entries`,
/// run by gimbal-nix's user unit whenever one of the folders changes).
pub fn fix_own_entries() -> usize {
    let apps = crate::installed(Path::new("/etc/nixos")).unwrap_or_default();
    let ids: Vec<&str> = apps
        .debs
        .iter()
        .map(|d| d.id.as_str())
        .chain(apps.tars.iter().map(|t| t.id.as_str()))
        .collect();
    let dirs = [
        glib::user_config_dir().join("autostart"),
        glib::user_data_dir().join("applications"),
    ];
    fix_entries(&dirs, Path::new(SW_BIN), Path::new(STORE), &ids)
}

/// Things that never move from a room to the real home by themselves.
fn stays(name: &str) -> bool {
    let top = |list: &[&str]| list.iter().any(|p| p.split('/').next() == Some(name));
    is_shell_file(name)
        || name.starts_with(".bash")
        || name.starts_with(".zsh")
        || name.starts_with(".x")
        || matches!(
            name,
            ".login" | ".logout" | ".cshrc" | ".kshrc" | ".inputrc" | ".tmux.conf"
        )
        || top(rooms::READ_ONLY)
        || top(rooms::MADE)
        || gm_core::protected::PLACES
            .iter()
            .any(|p| p.path.split('/').next() == Some(name))
}

/// After the last window of an app closed: what it made at the top of its
/// home moves to the real one, placeholders go. A name that was taken
/// meanwhile gets a free one, and the person is told.
fn move_out(d: &Dirs, app: &str) {
    let top = d.app(app).join("top");
    let (mut renamed, mut stuck) = (Vec::new(), Vec::new());
    for e in fs::read_dir(&top).into_iter().flatten().flatten() {
        let (name, path) = (e.file_name(), e.path());
        let shown = name.to_string_lossy();
        let Ok(kind) = e.file_type() else { continue };
        let taken = fs::symlink_metadata(d.home.join(&name)).is_ok();
        let content = !stays(&shown)
            && (kind.is_dir() || kind.is_file() && e.metadata().is_ok_and(|m| m.len() > 0));
        // What the room put there itself: bubblewrap's mount points (empty),
        // copies of shell files and of links. A folder goes only when empty.
        if taken
            && (!content || kind.is_dir())
            && match kind.is_dir() {
                true => fs::remove_dir(&path),
                false => fs::remove_file(&path),
            }
            .is_ok()
        {
            continue;
        }
        if stays(&shown) || !(kind.is_dir() || kind.is_file()) {
            continue;
        }
        match move_free(&path, &d.home, &name, kind.is_dir()) {
            Ok(new) if new != name => renamed.push(new.to_string_lossy().into_owned()),
            Ok(_) => {}
            Err(why) => {
                eprintln!("gimbal-room: {}: {why}", path.display());
                stuck.push(path.display().to_string());
            }
        }
    }
    let name = read_state(d, app).name;
    let name = if name.is_empty() { app } else { &name };
    if !renamed.is_empty() {
        say(app, name, &rooms::renamed_words(name, &renamed));
    }
    if !stuck.is_empty() {
        say(app, name, &rooms::stuck_words(name, &stuck));
    }
}

/// Moves `from` into `home` as `name`, or as the first of "NAME (2)",
/// "NAME (3)"… that's free, and returns the name it got. The kernel refuses
/// a taken name in the same step, so nothing is ever replaced.
fn move_free(from: &Path, home: &Path, name: &OsStr, folder: bool) -> std::io::Result<OsString> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    let whole = Path::new(name);
    let (stem, end) = match (whole.file_stem(), whole.extension()) {
        (Some(s), Some(e)) if !folder => (s, Some(e)),
        _ => (name, None),
    };
    for n in 1..1000 {
        let mut new = name.to_os_string();
        if n > 1 {
            new = stem.to_os_string();
            new.push(format!(" ({n})"));
            if let Some(end) = end {
                new.push(".");
                new.push(end);
            }
        }
        match renameat_with(CWD, from, CWD, home.join(&new), RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(new),
            Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(std::io::Error::other("no free name for it"))
}

/// Everything a room's bubblewrap is told, and the files it needs made in
/// `run` (this start's folder) and the app's state folder.
#[allow(clippy::too_many_arguments)]
pub fn view(
    d: &Dirs,
    all: &Rooms,
    app: &str,
    mode: Mode,
    locker: bool,
    first: bool,
    run: &Path,
    buses: &Buses,
) -> Result<View, String> {
    let display = std::env::var_os("WAYLAND_DISPLAY");
    view_for(
        d,
        all,
        app,
        mode,
        locker,
        first,
        run,
        buses,
        display.as_deref(),
    )
}

/// The same view with an explicit desktop display, for tests which must not
/// inherit Kyle's session environment.
#[allow(clippy::too_many_arguments)]
pub fn view_for(
    d: &Dirs,
    all: &Rooms,
    app: &str,
    mode: Mode,
    locker: bool,
    first: bool,
    run: &Path,
    buses: &Buses,
    display: Option<&std::ffi::OsStr>,
) -> Result<View, String> {
    let wayland = crate::room_wayland::prepare_for(&d.runtime, run, app, mode, all, display)?;
    let mut v = View {
        wayland,
        ..View::default()
    };
    let home = &d.home;
    push(&mut v.args, ["--dev-bind", "/", "/"]);
    let hidden = rooms::hidden(all, app);
    if mode == Mode::Recording && !locker {
        for p in &hidden {
            let real = home.join(p.path);
            if real.exists() {
                bind(&mut v.args, "--bind", &real, &real);
                v.watched.push(p.path.to_string());
            }
        }
        for rel in rooms::CAUGHT {
            let real = home.join(rel);
            if real.is_dir() {
                bind(&mut v.args, "--bind", &real, &real);
                v.watched.push(rel.to_string());
            }
        }
        if let Some(b) = &buses.session {
            bind(&mut v.args, "--bind", b, &d.runtime.join("bus"));
        }
        // Recording keeps the rest of the real runtime folder. The marked
        // socket goes where the app will look for it: the usual path in the
        // runtime folder, or — when the desktop's own path is somewhere
        // else, an absolute WAYLAND_DISPLAY outside the runtime folder —
        // over that path, which `--dev-bind / /` already shows. Binding a
        // path that isn't there would make bubblewrap create a stray file
        // in the real runtime folder (M53 r1 F4).
        if let Some(socket) = v.wayland.socket.clone() {
            let usual = d.runtime.join(&socket.display);
            let desktop = crate::room_wayland::desktop_socket_path_for(&d.runtime, display);
            let (to, word) = match desktop.as_deref() {
                Some(path) if path != usual.as_path() => {
                    (path.to_path_buf(), path.as_os_str().to_os_string())
                }
                _ => (usual, socket.display.clone()),
            };
            bind(&mut v.args, "--ro-bind", &socket.host, &to);
            push(&mut v.args, ["--setenv", "WAYLAND_DISPLAY"]);
            v.args.push(word);
            push(&mut v.args, ["--unsetenv", "WAYLAND_SOCKET"]);
        }
        return Ok(v);
    }

    // ---- The home ----
    let on_path = path_folders(home);
    if !locker {
        for rel in rooms::made(&on_path) {
            let p = home.join(&rel);
            if fs::symlink_metadata(&p).is_err() {
                let _ = fs::create_dir_all(&p);
                if rel == ".ssh" {
                    let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o700));
                }
            }
        }
    }
    let entries: Vec<(OsString, fs::FileType)> = fs::read_dir(home)
        .map_err(|e| format!("Couldn't read the home folder: {e}"))?
        .flatten()
        .filter_map(|e| Some((e.file_name(), e.file_type().ok()?)))
        .collect();
    let base = if locker {
        d.locker(app)
    } else {
        d.app(app).join("top")
    };
    private_dir(&base)?;
    bind(&mut v.args, "--bind", &base, home);
    for (name, kind) in &entries {
        let shown = name.to_string_lossy();
        let (real, there) = (home.join(name), base.join(name));
        if locker && shown.starts_with('.') {
            continue;
        }
        if !locker && is_shell_file(&shown) {
            // A copy, so an editor's save works; its new lines are caught.
            if first {
                let _ = fs::remove_file(&there);
                let _ = fs::write(&there, fs::read(&real).unwrap_or_default());
            }
        } else if kind.is_symlink() {
            if first && let Ok(t) = fs::read_link(&real) {
                let _ = fs::remove_file(&there);
                let _ = std::os::unix::fs::symlink(t, &there);
            }
        } else if kind.is_dir() || kind.is_file() {
            bind(&mut v.args, "--bind", &real, &real);
        }
    }
    if locker {
        // What was allowed, or (out of the room) everything hidden.
        for p in gm_core::protected::PLACES {
            let real = home.join(p.path);
            if (mode == Mode::Off || all.allows(app, p.path)) && real.exists() {
                bind(&mut v.args, "--bind", &real, &real);
            }
        }
    } else {
        let mut keep: Vec<String> = rooms::READ_ONLY.iter().map(|s| s.to_string()).collect();
        keep.extend(on_path);
        keep.sort();
        keep.dedup();
        // First, under everything below.
        let held = keep
            .iter()
            .map(String::as_str)
            .chain(rooms::CAUGHT.iter().copied())
            .chain(hidden.iter().map(|p| p.path))
            .chain([ROOMS_PARENT]);
        for rel in rooms::between(held) {
            let real = home.join(&rel);
            if fs::symlink_metadata(&real).is_ok_and(|m| m.is_dir()) {
                bind(&mut v.args, "--bind", &real, &real);
            }
        }
        for rel in &keep {
            let real = home.join(rel);
            let m = fs::symlink_metadata(&real);
            if m.is_ok_and(|m| m.is_dir() || m.is_file()) {
                bind(&mut v.args, "--ro-bind", &real, &real);
            }
        }
        if first {
            lay_out_caught(d, app)?;
        }
        for rel in rooms::CAUGHT {
            bind(
                &mut v.args,
                "--bind",
                &caught_dir(d, app, rel),
                &home.join(rel),
            );
        }
        let mut left = 600usize;
        for (i, p) in hidden.iter().enumerate() {
            let real = home.join(p.path);
            let Ok(m) = fs::metadata(&real) else { continue };
            let to = run.join("hide").join(i.to_string());
            if m.is_dir() {
                stand_in(&real, &to, p.path, "", &mut v, &mut left);
                bind(&mut v.args, "--bind", &to, &real);
            } else {
                let dir = run.join("hide-files").join(i.to_string());
                private_dir(&dir)?;
                let f = dir.join("empty");
                fs::write(&f, "").map_err(|e| e.to_string())?;
                bind(&mut v.args, "--ro-bind", &f, &real);
                v.stand_ins.push((dir, p.path.to_string(), String::new()));
            }
        }
        // Every app's room, this one's included.
        push(&mut v.args, ["--tmpfs"]);
        v.args.push(home.join(ROOMS_PARENT).into());
    }
    if mode == Mode::Off {
        return Ok(v);
    }

    if mode == Mode::On && !all.allows(app, rooms::TYPING) {
        device_view(&mut v, run)?;
    }

    // ---- Sockets ----
    push(&mut v.args, ["--perms", "0700", "--tmpfs"]);
    v.args.push(d.runtime.clone().into());
    let room_socket = v.wayland.socket.clone();
    let marked = room_socket.is_some();
    // With a marked socket there must be no second Wayland door. With an
    // older Mango, retain the ordinary sockets exactly as rooms did before;
    // with no Wayland, show none of them.
    let plain_wayland = !marked && v.wayland.wayland_present;
    let mut shown: Vec<OsString> = fs::read_dir(&d.runtime)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name())
        .filter(|n| {
            let name = n.to_string_lossy();
            (plain_wayland && name.starts_with("wayland-")) || rooms::runtime_shown(&name)
        })
        .collect();
    shown.sort();
    for n in shown {
        let p = d.runtime.join(&n);
        bind(&mut v.args, "--bind-try", &p, &p);
    }
    let display_name = crate::room_wayland::room_display(
        display.unwrap_or_else(|| std::ffi::OsStr::new("wayland-0")),
    );
    let desktop_path = crate::room_wayland::desktop_socket_path_for(&d.runtime, display);
    if !marked && v.wayland.wayland_present {
        // An absolute or unusual desktop name is not preserved in the room.
        // Put the plain socket at the usual path too, so an older Mango keeps
        // working without leaving the original absolute path as a second door.
        if let Some(from) = desktop_path.as_deref() {
            let to = d.runtime.join(&display_name);
            if from != to {
                bind(&mut v.args, "--bind-try", from, &to);
            }
        }
        push(&mut v.args, ["--setenv", "WAYLAND_DISPLAY"]);
        v.args.push(display_name);
    }
    if let Some(socket) = room_socket {
        if let Some(from) = desktop_path.as_deref() {
            let to = d.runtime.join(&socket.display);
            if from != to {
                // `/dev` is bound through, so an absolute socket outside the
                // runtime folder would otherwise remain a hard-coded way back
                // to Mango. Cover it; the marked socket is at `to`.
                bind(&mut v.args, "--ro-bind-try", Path::new("/dev/null"), from);
            }
        }
        bind(
            &mut v.args,
            "--ro-bind",
            &socket.host,
            &d.runtime.join(&socket.display),
        );
        push(&mut v.args, ["--setenv", "WAYLAND_DISPLAY"]);
        v.args.push(socket.display);
    }
    // A one-shot, possibly privileged fd is never a room app's second way
    // into the desktop, even when an older Mango needs the plain socket.
    push(&mut v.args, ["--unsetenv", "WAYLAND_SOCKET"]);
    if let Some(b) = &buses.session {
        let to = d.runtime.join("bus");
        bind(&mut v.args, "--bind", b, &to);
        push(&mut v.args, ["--setenv", "DBUS_SESSION_BUS_ADDRESS"]);
        v.args.push(format!("unix:path={}", to.display()).into());
    }
    if let Some(b) = &buses.system {
        let usual = Path::new(SYSTEM_BUS);
        let to = if usual.exists() {
            usual.to_path_buf()
        } else {
            d.runtime.join("system-bus")
        };
        bind(&mut v.args, "--bind", b, &to);
        push(&mut v.args, ["--setenv", "DBUS_SYSTEM_BUS_ADDRESS"]);
        v.args.push(format!("unix:path={}", to.display()).into());
    }
    for s in rooms::SYSTEM_SOCKETS {
        if Path::new(s).exists() {
            bind(
                &mut v.args,
                "--ro-bind",
                Path::new("/dev/null"),
                Path::new(s),
            );
        }
    }
    // Terminals' and key agents' folders in the shared /tmp.
    for e in fs::read_dir("/tmp").into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if (n.starts_with("tmux-") || n.starts_with("ssh-"))
            && e.metadata()
                .is_ok_and(|m| m.is_dir() && m.uid() == rustix::process::getuid().as_raw())
        {
            push(&mut v.args, ["--tmpfs"]);
            v.args.push(e.path().into());
        }
    }
    push(&mut v.args, ["--unshare-pid", "--proc", "/proc"]);
    let agent = std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from);
    match agent {
        Some(a) if all.allows(app, ".ssh") && a.exists() => bind(&mut v.args, "--bind", &a, &a),
        _ => push(&mut v.args, ["--unsetenv", "SSH_AUTH_SOCK"]),
    }
    for k in [
        "SSH_AGENT_PID",
        "GPG_AGENT_INFO",
        "GNOME_KEYRING_CONTROL",
        "MANGO_INSTANCE_SIGNATURE",
        "NIRI_SOCKET",
        "SWAYSOCK",
        "I3SOCK",
        "HYPRLAND_INSTANCE_SIGNATURE",
        "DOCKER_HOST",
        "TMUX",
        "KITTY_LISTEN_ON",
        "WEZTERM_UNIX_SOCKET",
    ] {
        push(&mut v.args, ["--unsetenv", k]);
    }
    // Links and files open in the app you'd use outside, by the portal.
    push(&mut v.args, ["--setenv", "NIXOS_XDG_OPEN_USE_PORTAL", "1"]);
    Ok(v)
}

/// The filtered ends of the buses, in this start's folder.
#[derive(Debug, Default, Clone)]
pub struct Buses {
    pub session: Option<PathBuf>,
    pub system: Option<PathBuf>,
}

/// Where every program finds the system bus.
const SYSTEM_BUS: &str = "/run/dbus/system_bus_socket";
/// Every app's room is in here, in the home.
const ROOMS_PARENT: &str = ".local/share/gimbal";

/// The bus proxy beside a room, ended when its pipe closes.
struct Proxy {
    child: std::process::Child,
    _alive: OwnedFd,
    buses: Buses,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A program Gimbal's package builds in by path, else the one on PATH.
fn program(built_in: Option<&str>, name: &str) -> Option<PathBuf> {
    built_in
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .or_else(|| crate::sandbox::system_program(name))
}

/// One process for both buses. A recording room blocks nothing, so it gets
/// the system bus as it is.
fn start_proxy(
    run: &Path,
    mode: Mode,
    refused: &[&str],
    system_refused: &[&str],
) -> Result<Option<Proxy>, String> {
    let session = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok();
    let system = std::env::var("DBUS_SYSTEM_BUS_ADDRESS")
        .ok()
        .or_else(|| {
            Path::new(SYSTEM_BUS)
                .exists()
                .then(|| format!("unix:path={SYSTEM_BUS}"))
        })
        .filter(|_| mode == Mode::On);
    if session.is_none() && system.is_none() {
        return Ok(None);
    }
    // Only Gimbal's own build knows `--open`.
    let proxy = option_env!("GIMBAL_DBUS_PROXY")
        .map(str::to_string)
        .or_else(|| std::env::var("GIMBAL_DBUS_PROXY").ok())
        .filter(|p| Path::new(p).exists())
        .ok_or("the filter for the system's messages (D-Bus) isn't installed")?;
    let mut buses = Buses::default();
    let (mut ready, theirs) = std::io::pipe().map_err(|e| e.to_string())?;
    let theirs: OwnedFd = theirs.into();
    rustix::io::fcntl_setfd(&theirs, rustix::io::FdFlags::empty()).map_err(|e| e.to_string())?;
    let mut c = Command::new(proxy);
    c.arg(format!("--fd={}", theirs.as_raw_fd()));
    let mut add = |address: Option<String>, name: &str, refused: &[&str]| {
        let socket = run.join(name);
        c.arg(address?).arg(&socket).arg(match mode {
            Mode::Recording => "--watch-only",
            _ => "--open",
        });
        for r in refused {
            c.arg(format!("--refuse={r}"));
        }
        Some(socket)
    };
    buses.session = add(session, "bus", refused);
    buses.system = add(system, "system-bus", system_refused);
    let child = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("the filter for the system's messages (D-Bus) didn't start: {e}"))?;
    drop(theirs);
    // It writes one byte once it listens.
    let mut b = [0u8; 1];
    let p = Proxy {
        child,
        buses,
        _alive: ready.try_clone().map_err(|e| e.to_string())?.into(),
    };
    match ready.read(&mut b) {
        Ok(1) => Ok(Some(p)),
        _ => Err("the filter for the system's messages (D-Bus) didn't start".into()),
    }
}

enum Told {
    Reached(Event),
    Ended,
}

/// A Mango `watch rooms` process beside one start. It is killed when the
/// room ends; its reader and forwarding threads finish when the channel goes
/// away.
struct RoomWatch {
    child: std::process::Child,
}

impl Drop for RoomWatch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn watch_event(line: &str, app: &str, instance: &str, mode: Mode) -> Option<Event> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    if value.get("app")?.as_str()? != app || value.get("instance")?.as_str()? != instance {
        return None;
    }
    let what = match value.get("used")?.as_str()? {
        rooms::TYPING => rooms::TYPING,
        rooms::SCREEN => rooms::SCREEN,
        rooms::CLIPBOARD => rooms::CLIPBOARD,
        _ => return None,
    };
    Some(Event {
        at: now(),
        kind: EventKind::Desktop,
        what: what.to_string(),
        detail: String::new(),
        blocked: mode != Mode::Recording
            && value
                .get("blocked")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
    })
}

/// Start `mmsg watch rooms` with Mango's socket chosen before the room's own
/// socket exists. The first `{"rooms":true}` line is awaited for at most one
/// second; an older mmsg simply means there is no usage watch.
fn start_room_watch(
    app: &str,
    instance: &str,
    mode: Mode,
    mango: Option<String>,
    tx: &mpsc::Sender<Told>,
) -> Option<RoomWatch> {
    let mango = mango?;
    let program = std::env::var_os("GIMBAL_ROOM_MMSG")
        .or_else(|| std::env::var_os("GIMBAL_TEST_MMSG"))
        .unwrap_or_else(|| "mmsg".into());
    let mut command = Command::new(program);
    command
        .args(["watch", "rooms"])
        .env(gm_core::mango::SIGNATURE_VAR, mango)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().ok()?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let (line_tx, line_rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    let mut pending = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match line_rx.recv_timeout(remaining) {
            Ok(line) if line.contains("\"rooms\":true") => break,
            Ok(line) => pending.push(line),
            Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let tx = tx.clone();
    let app = app.to_string();
    let instance = instance.to_string();
    std::thread::spawn(move || {
        for line in pending.into_iter().chain(line_rx) {
            let Some(event) = watch_event(&line, &app, &instance, mode) else {
                continue;
            };
            if tx.send(Told::Reached(event)).is_err() {
                break;
            }
        }
    });
    Some(RoomWatch { child })
}

/// Says when a stand-in, or a file in one, is opened.
fn watch_stand_ins(v: &View, tx: &mpsc::Sender<Told>) {
    if v.stand_ins.is_empty() && v.desktop_stand_ins.is_empty() {
        return;
    }
    let Ok(fd) = inotify::init(inotify::CreateFlags::CLOEXEC) else {
        return;
    };
    // The bool says this is the desktop/uinput event, not a hidden home
    // place. It has its own words and its own Allow button.
    let mut by: BTreeMap<i32, (String, String, bool)> = BTreeMap::new();
    for (dir, place, rel) in &v.stand_ins {
        if let Ok(w) = inotify::add_watch(&fd, dir, inotify::WatchFlags::OPEN) {
            by.insert(w, (place.clone(), rel.clone(), false));
        }
    }
    for dir in &v.desktop_stand_ins {
        if let Ok(w) = inotify::add_watch(&fd, dir, inotify::WatchFlags::OPEN) {
            by.insert(w, (rooms::TYPING.to_string(), "uinput".to_string(), true));
        }
    }
    let tx = tx.clone();
    std::thread::spawn(move || {
        let mut buf = [std::mem::MaybeUninit::uninit(); 8192];
        let mut r = inotify::Reader::new(fd, &mut buf);
        while let Ok(e) = r.next() {
            let Some((place, rel, desktop)) = by.get(&e.wd()) else {
                continue;
            };
            if *desktop {
                if tx
                    .send(Told::Reached(Event {
                        at: now(),
                        kind: EventKind::Desktop,
                        what: rooms::TYPING.to_string(),
                        detail: "uinput".to_string(),
                        blocked: true,
                    }))
                    .is_err()
                {
                    return;
                }
                continue;
            }
            let name = e
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| n != "empty")
                .unwrap_or_default();
            let detail = match (rel.is_empty(), name.is_empty()) {
                (true, _) => name,
                (false, true) => rel.clone(),
                (false, false) => format!("{rel}/{name}"),
            };
            if !rooms::worth_saying(place, &detail) {
                continue;
            }
            if tx
                .send(Told::Reached(Event {
                    at: now(),
                    kind: EventKind::Place,
                    what: place.clone(),
                    detail,
                    blocked: true,
                }))
                .is_err()
            {
                return;
            }
        }
    });
}

/// One line from gimbald's watcher.
#[derive(Debug, Serialize, Deserialize)]
pub struct Opened {
    /// Which of the folders sent, by number.
    pub folder: usize,
    pub path: String,
    pub program: String,
    pub wrote: bool,
}

fn mount_root(f: &OwnedFd) -> bool {
    use rustix::fs::{AtFlags, StatxAttributes, StatxFlags, statx};
    statx(f, "", AtFlags::EMPTY_PATH, StatxFlags::TYPE)
        .is_ok_and(|x| x.stx_attributes.contains(StatxAttributes::MOUNT_ROOT))
}

/// The watcher reports a path from the room's mount, with or without the
/// leading slash. Make it relative to the watched place before the room uses
/// it in a log line or decides whether the name is worth saying.
fn event_path(home: &Path, place: &str, path: &str) -> String {
    let full = PathBuf::from(path);
    let base = home.join(place);
    let relative = full.strip_prefix(&base).ok().or_else(|| {
        let base = base.strip_prefix("/").ok()?;
        full.strip_prefix(base).ok()
    });
    relative.map_or_else(
        || path.trim_start_matches('/').to_string(),
        |p| p.to_string_lossy().into_owned(),
    )
}

/// Asks the watcher to mark this room's folders, before anything in it
/// runs. `pid`: bubblewrap's child, whose view they're opened through.
fn ask_watcher(
    socket: &Path,
    pid: i32,
    home: &Path,
    watched: &[String],
    tx: &mpsc::Sender<Told>,
) -> bool {
    use std::os::unix::net::UnixStream;
    let Ok(s) = UnixStream::connect(socket) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    // bubblewrap names its child before it has built the view, so wait for
    // the folders to be mounts of their own.
    let open = || {
        let mut fds: Vec<OwnedFd> = Vec::new();
        let mut names = Vec::new();
        for w in watched {
            let p = PathBuf::from(format!("/proc/{pid}/root"))
                .join(home.join(w).strip_prefix("/").unwrap_or(Path::new(w)));
            if let Ok(f) = rustix::fs::open(
                &p,
                rustix::fs::OFlags::PATH | rustix::fs::OFlags::CLOEXEC,
                rustix::fs::Mode::empty(),
            ) && mount_root(&f)
            {
                fds.push(f);
                names.push(w.clone());
            }
        }
        (fds, names)
    };
    let until = std::time::Instant::now() + Duration::from_secs(3);
    let (fds, names) = loop {
        let got = open();
        if got.0.len() == watched.len() || std::time::Instant::now() > until {
            break got;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    if fds.is_empty() {
        return false;
    }
    use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
    use std::os::fd::AsFd;
    let borrowed: Vec<_> = fds.iter().map(|f| f.as_fd()).collect();
    let mut space = vec![std::mem::MaybeUninit::uninit(); 64 + 8 * borrowed.len()];
    let mut anc = SendAncillaryBuffer::new(&mut space);
    if !anc.push(SendAncillaryMessage::ScmRights(&borrowed)) {
        return false;
    }
    if rustix::net::sendmsg(
        &s,
        &[std::io::IoSlice::new(b"watch\n")],
        &mut anc,
        SendFlags::empty(),
    )
    .is_err()
    {
        return false;
    }
    let mut r = BufReader::new(s);
    let mut line = String::new();
    if r.read_line(&mut line).is_err() || line.trim() != "ok" {
        return false;
    }
    let _ = r.get_ref().set_read_timeout(None);
    let tx = tx.clone();
    let home = home.to_path_buf();
    std::thread::spawn(move || {
        for l in r.lines().map_while(Result::ok) {
            let Ok(o) = serde_json::from_str::<Opened>(&l) else {
                continue;
            };
            let Some(place) = names.get(o.folder) else {
                continue;
            };
            let caught = rooms::CAUGHT.contains(&place.as_str());
            let path = event_path(&home, place, &o.path);
            if caught && !o.wrote || !caught && !rooms::worth_saying(place, &path) {
                continue;
            }
            let e = Event {
                at: now(),
                kind: if caught {
                    EventKind::Caught
                } else {
                    EventKind::Place
                },
                what: if caught {
                    format!("{place}/{path}")
                } else {
                    place.clone()
                },
                detail: o.program,
                blocked: false,
            };
            if tx.send(Told::Reached(e)).is_err() {
                return;
            }
        }
    });
    true
}

/// Whether an app is running in its room. An app with its room off isn't
/// seen.
pub fn is_running(d: &Dirs, app: &str) -> bool {
    use rustix::fs::{FlockOperation as Op, flock};
    fs::File::open(d.app(app).join("lock"))
        .is_ok_and(|f| flock(&f, Op::NonBlockingLockExclusive).is_err())
}

/// The app's name from the menu entry beside its program, else its id.
fn name_for(program: &Path, app: &str) -> String {
    let real = fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf());
    real.ancestors()
        .take(5)
        .map(|d| d.join("share/applications"))
        .find(|d| d.is_dir())
        .and_then(|d| {
            let mut all: Vec<PathBuf> = fs::read_dir(d).ok()?.flatten().map(|e| e.path()).collect();
            all.sort();
            all.iter().find_map(|p| {
                gm_core::appimage::desktop_entry(&fs::read_to_string(p).ok()?)
                    .into_iter()
                    .find(|(k, _)| k == "Name")
                    .map(|(_, v)| v)
            })
        })
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| app.trim_start_matches("command-").to_string())
}

/// Whether the app's own lock is free: no other start of it is running.
fn only_one(d: &Dirs, app: &str) -> Option<(fs::File, bool)> {
    private_dir(&d.app(app)).ok()?;
    let f = fs::File::create(d.app(app).join("lock")).ok()?;
    use rustix::fs::{FlockOperation as Op, flock};
    let alone = flock(&f, Op::NonBlockingLockExclusive).is_ok();
    Some((f, alone))
}

fn share(f: &fs::File) {
    let _ = rustix::fs::flock(f, rustix::fs::FlockOperation::LockShared);
}

fn plain(program: &[OsString]) -> i32 {
    plain_with(program, &[])
}

/// The same, with variables of its own.
fn plain_with(program: &[OsString], env: &[(&str, OsString)]) -> i32 {
    use std::os::unix::process::CommandExt;
    let Some((p, args)) = program.split_first() else {
        return 2;
    };
    // Replaces this process; comes back only if it couldn't start.
    let e = Command::new(p)
        .args(args)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .exec();
    eprintln!("{}: {e}", Path::new(p).display());
    127
}

/// What the bridge adds to a room (M30): bubblewrap arguments, put after
/// the view's.
pub type Extra = Vec<OsString>;

/// `gimbal-room run APP -- PROGRAM…`: the exit code of what ran.
pub fn run(d: &Dirs, app: &str, program_words: &[OsString], extra: Extra) -> i32 {
    // Started by an app that's in a room: it stays in that one. In the
    // install sandbox and the trial (M50), those hide everything already.
    if std::env::var_os(IN_ROOM).is_some() || std::env::var_os("GIMBAL_SANDBOX").is_some() {
        return plain(program_words);
    }
    let all = d.read_rooms();
    let mode = all.mode(app);
    let locker = d.locker(app).is_dir();
    // M54: the app's own Update button, for a .deb that has one.
    let own = || -> Vec<(&str, OsString)> {
        match crate::ownupdate::path_for(program_words) {
            Some(path) if extra.is_empty() => {
                vec![("PATH", path), (crate::ownupdate::APP, app.into())]
            }
            _ => Vec::new(),
        }
    };
    if mode == Mode::Off && !locker && extra.is_empty() {
        return plain_with(program_words, &own());
    }
    match in_room(d, &all, app, mode, locker, program_words, &extra) {
        Ok(code) => code,
        Err(why) if mode == Mode::Recording && !locker => {
            eprintln!("gimbal-room: {why}; starting without the room");
            plain_with(program_words, &own())
        }
        Err(why) => {
            let name = read_state(d, app).name;
            let name = if name.is_empty() { app } else { &name };
            eprintln!("gimbal-room: {why}");
            say(
                app,
                &format!("{name} didn't start"),
                &format!(
                    "Its room couldn't be made: {why}. You can turn the room off on {name}'s page in Gimbal Manager."
                ),
            );
            1
        }
    }
}

fn in_room(
    d: &Dirs,
    all: &Rooms,
    app: &str,
    mode: Mode,
    locker: bool,
    program_words: &[OsString],
    extra: &Extra,
) -> Result<i32, String> {
    let bwrap =
        program(option_env!("GIMBAL_BWRAP"), "bwrap").ok_or("bubblewrap isn't installed")?;
    // The room socket's peer will be gimbal-room, so choose Mango's IPC
    // socket now, while the desktop socket still leads to Mango itself.
    // The caller's runtime folder, not the process environment's (M53 r1 F4).
    let mango = crate::room_wayland::desktop_mango_socket(&d.runtime);
    let (lock, first) = only_one(d, app).ok_or("its folder can't be made")?;
    let mut state = read_state(d, app);
    if state.name.is_empty()
        && let Some(p) = program_words.first()
    {
        state.name = name_for(Path::new(p), app);
    }
    state.first_run.get_or_insert_with(now);
    write_state(d, app, &state)?;
    if locker
        && let Ok(cwd) = std::env::current_dir()
        && let Ok(rel) = cwd.strip_prefix(&d.home)
        && rel.to_string_lossy().starts_with('.')
    {
        eprintln!(
            "{} can't see this folder (~/{}): it's hidden from apps you downloaded. Run it from another folder.",
            state.name,
            rel.display()
        );
        return Ok(1);
    }
    // Anything a crash left from last time.
    if first && !locker {
        move_out(d, app);
    }
    let run = d
        .runtime
        .join("gimbal-rooms")
        .join(format!("{app}-{}", std::process::id()));
    private_dir(&run)?;
    let gone = Gone(run.clone());
    let refused = rooms::refused(all, app);
    let proxy = if mode == Mode::Off {
        None
    } else {
        start_proxy(
            &run,
            mode,
            &refused,
            &rooms::system_refused(!extra.is_empty()),
        )?
    };
    let mut v = view(
        d,
        all,
        app,
        mode,
        locker,
        first,
        &run,
        &proxy.as_ref().map(|p| p.buses.clone()).unwrap_or_default(),
    )?;
    share(&lock);

    let (tx, rx) = mpsc::channel::<Told>();
    watch_stand_ins(&v, &tx);
    // Keep the watch alive until the app and its readers are done.
    let _room_watch = if mode != Mode::Off {
        start_room_watch(
            app,
            &crate::room_wayland::instance(app, mode, all),
            mode,
            mango,
            &tx,
        )
    } else {
        None
    };

    // bubblewrap waits until the watcher is ready.
    let watch = mode == Mode::Recording && !v.watched.is_empty() && watcher().exists();
    let mut words: Vec<OsString> = Vec::new();
    let mut pipes = None;
    if watch {
        let (info, info_w) = std::io::pipe().map_err(|e| e.to_string())?;
        let (go_r, go) = std::io::pipe().map_err(|e| e.to_string())?;
        let (info_w, go_r): (OwnedFd, OwnedFd) = (info_w.into(), go_r.into());
        for f in [&info_w, &go_r] {
            rustix::io::fcntl_setfd(f, rustix::io::FdFlags::empty()).map_err(|e| e.to_string())?;
        }
        push(
            &mut words,
            [
                "--info-fd".to_string(),
                info_w.as_raw_fd().to_string(),
                "--block-fd".to_string(),
                go_r.as_raw_fd().to_string(),
            ],
        );
        pipes = Some((info, info_w, go_r, go));
    }
    // bubblewrap keeps this fd open for the whole sandbox. Clear CLOEXEC on
    // this one fd only, then close our copy after spawn so the last program
    // in the room, rather than gimbal-room itself, controls the socket's life.
    let wayland_sync = v.wayland.sync.take();
    if let Some(sync) = &wayland_sync {
        rustix::io::fcntl_setfd(sync, rustix::io::FdFlags::empty()).map_err(|e| e.to_string())?;
        push(
            &mut words,
            ["--sync-fd".to_string(), sync.as_raw_fd().to_string()],
        );
    }
    words.extend(v.args.iter().cloned());
    if extra.is_empty()
        && let Some(path) = crate::ownupdate::path_for(program_words)
    {
        // The app starts without its Update button's help if this fails.
        let dir = run.join("update");
        match private_dir(&dir).and_then(|()| crate::ownupdate::open_door(&dir, app)) {
            Ok(door) => {
                bind(&mut words, "--bind", &dir, &dir);
                push(&mut words, ["--setenv", "PATH"]);
                words.push(path);
                push(&mut words, ["--setenv", crate::ownupdate::DOOR]);
                words.push(door.into());
                push(&mut words, ["--setenv", crate::ownupdate::APP, app]);
            }
            Err(e) => eprintln!("gimbal-room: {app}'s own updates: {e}"),
        }
    }
    words.extend(extra.iter().cloned());
    push(&mut words, ["--setenv", IN_ROOM, app]);
    if locker {
        let mut path: Vec<String> = state
            .path
            .iter()
            .map(|p| d.home.join(p).display().to_string())
            .collect();
        path.push(std::env::var("PATH").unwrap_or_default());
        push(&mut words, ["--setenv", "PATH"]);
        words.push(path.join(":").into());
        for (k, val) in &state.env {
            push(&mut words, ["--setenv", k, val]);
        }
    }
    push(&mut words, ["--"]);
    words.extend(program_words.iter().cloned());

    let mut c = scoped(d, app, &bwrap);
    let mut child = c
        .args(&words)
        .spawn()
        .map_err(|e| format!("bubblewrap didn't start: {e}"))?;
    // Bubblewrap's own sync fd now controls the socket's lifetime.
    drop(wayland_sync);
    if let Some((mut info, info_w, go_r, mut go)) = pipes {
        drop((info_w, go_r));
        let mut text = String::new();
        let mut b = [0u8; 256];
        while !text.contains('}') {
            match info.read(&mut b) {
                Ok(n) if n > 0 => text.push_str(&String::from_utf8_lossy(&b[..n])),
                _ => break,
            }
        }
        let pid = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v["child-pid"].as_i64());
        if let Some(pid) = pid {
            ask_watcher(&watcher(), pid as i32, &d.home, &v.watched, &tx);
        }
        let _ = go.write_all(b"x");
    }
    let mut proxy = proxy;
    if let Some(out) = proxy.as_mut().and_then(|p| p.child.stdout.take()) {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let (blocked, what) = match l.split_once(' ') {
                    Some(("REFUSED", n)) => (true, n),
                    Some(("ASKED", n)) => (false, n),
                    _ => continue,
                };
                let _ = tx.send(Told::Reached(Event {
                    at: now(),
                    kind: EventKind::Bus,
                    what: what.to_string(),
                    detail: String::new(),
                    blocked,
                }));
            }
        });
    }
    let ended = std::thread::spawn({
        let tx = tx.clone();
        move || {
            let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
            let _ = tx.send(Told::Ended);
            code
        }
    });
    drop(tx);
    // Beside the app until it ends.
    let catches = mode == Mode::On;
    let mut over = false;
    while !over {
        match rx.recv_timeout(Duration::from_secs(if catches { 5 } else { 3600 })) {
            Ok(Told::Reached(e)) => tell(d, app, &e),
            Ok(Told::Ended) => {
                // What was said just before it ended.
                while let Ok(Told::Reached(e)) = rx.recv_timeout(Duration::from_millis(200)) {
                    tell(d, app, &e);
                }
                over = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => over = true,
        }
        if catches {
            remember_caught(d, app, collect(d, app, locker));
        }
    }
    let code = ended.join().unwrap_or(1);
    drop(proxy);
    drop(lock);
    if !locker
        && mode == Mode::On
        && let Some((_l, true)) = only_one(d, app)
    {
        move_out(d, app);
    }
    drop(gone);
    Ok(code)
}

/// This start's folder, deleted at the end.
struct Gone(PathBuf);
impl Drop for Gone {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn watcher() -> PathBuf {
    std::env::var_os("GIMBAL_WATCHER").map_or_else(|| PathBuf::from(WATCHER), PathBuf::from)
}

/// bubblewrap in a scope of its own in the rooms' slice, where the person
/// has a systemd (Part A6); plain otherwise.
fn scoped(d: &Dirs, app: &str, bwrap: &Path) -> Command {
    let run = crate::sandbox::system_program("systemd-run");
    match run {
        Some(r) if d.runtime.join("systemd/private").exists() => {
            let mut c = Command::new(r);
            let unit: String = app
                .chars()
                .map(|c| if c == '+' { '_' } else { c })
                .collect();
            // The program's words are data, not a command for systemd to
            // expand in the manager's environment.
            c.args([
                "--user",
                "--scope",
                "--collect",
                "--quiet",
                "--expand-environment=no",
            ])
            .arg(format!("--slice={SLICE}"))
            .arg(format!("--unit=gimbal-room-{unit}-{}", std::process::id()))
            .arg("--")
            .arg(bwrap);
            c
        }
        _ => Command::new(bwrap),
    }
}

/// Writes an event down, and says a blocked one, once a day.
fn tell(d: &Dirs, app: &str, e: &Event) {
    let mut s = read_state(d, app);
    // Read while recording and blocked later the same day are two things.
    let key = format!("{}{}", if e.blocked { "blocked " } else { "" }, e.key());
    let fresh = rooms::say_again(s.said.get(&key).copied(), e.at);
    if fresh {
        write_log(d, app, e);
        s.said.insert(key, e.at);
        let _ = write_state(d, app, &s);
        if e.blocked {
            // Mango hides typing and screen globals from an On app, so it
            // cannot have a useful request moment to attach a notice to.
            // The uinput stand-in and refused clipboard reads do have one.
            let noticeable = !matches!(
                e.kind,
                EventKind::Desktop if e.detail.is_empty() && e.what != rooms::CLIPBOARD
            );
            if noticeable {
                notify(app, &s.name, &rooms::notice(&s.name, e), e.allow());
            }
        }
    }
}

fn remember_caught(d: &Dirs, app: &str, found: Vec<Caught>) {
    let mut s = read_state(d, app);
    let mut new = Vec::new();
    for c in found {
        let known = s
            .caught
            .iter()
            .any(|k| k.path == c.path && k.text == c.text);
        if known {
            continue;
        }
        s.caught.retain(|k| k.path != c.path);
        s.caught.push(c.clone());
        new.push(c);
    }
    if new.is_empty() {
        return;
    }
    let _ = write_state(d, app, &s);
    for c in new {
        let links = gm_core::wanted::and_list(&c.links());
        write_log(
            d,
            app,
            &Event {
                at: c.at,
                kind: EventKind::Caught,
                what: c.path.clone(),
                detail: links.clone(),
                blocked: true,
            },
        );
        notify(
            app,
            &s.name,
            &rooms::caught_words(&s.name, &c.path, &links),
            Some("answer"),
        );
    }
}

/// A person's answer to a caught change (Part D). Allowed: put in the real
/// home, starting through the room. Not: kept only so it isn't asked again.
pub fn answer(d: &Dirs, app: &str, path: &str, allow: bool) -> Result<(), String> {
    let mut s = read_state(d, app);
    let i = s
        .caught
        .iter()
        .position(|c| c.path == path)
        .ok_or("That isn't waiting any more.")?;
    if !allow {
        s.caught[i].denied = true;
        return write_state(d, app, &s);
    }
    let c = s.caught[i].clone();
    // Only the places Gimbal catches, whatever the notes say.
    let ok = c.is_shell()
        || rooms::CAUGHT
            .iter()
            .any(|r| c.path.starts_with(&format!("{r}/")));
    if !ok || c.path.split('/').any(|p| p == ".." || p.is_empty()) {
        return Err("Gimbal doesn't put anything there.".into());
    }
    let real = d.home.join(&c.path);
    let text = if c.is_shell() {
        let old = fs::read_to_string(&real).unwrap_or_default();
        let lines: Vec<String> = c.text.lines().map(String::from).collect();
        gm_core::homeapps::add_block(&old, app, &lines)
    } else if c.path.starts_with(".config/systemd/user/") {
        rooms::unit_through_room(&c.text, app)
    } else {
        through_room(&c.text, app)
    };
    real.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&real, text))
        .map_err(|e| format!("Couldn't write ~/{}: {e}", c.path))?;
    s.caught.remove(i);
    write_state(d, app, &s)
}

/// Pauses or resumes every room app at once.
pub fn pause(on: bool) -> Result<(), String> {
    let out = Command::new("systemctl")
        .args(["--user", if on { "freeze" } else { "thaw" }, SLICE])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Whether room apps run, and whether they're paused.
pub fn running() -> (bool, bool) {
    let show = |p: &str| {
        Command::new("systemctl")
            .args(["--user", "show", "-P", p, SLICE])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    (
        show("ActiveState") == "active",
        show("FreezerState") == "frozen",
    )
}

fn say(app: &str, title: &str, body: &str) {
    notify(app, title, body, None);
}

/// Shows a notice from a process of its own, which outlives the app and
/// waits for the answer.
fn notify(app: &str, title: &str, body: &str, allow: Option<&str>) {
    let Ok(me) = std::env::current_exe() else {
        return;
    };
    // Tests: no notices, or written to a file instead.
    if let Some(quiet) = std::env::var_os("GIMBAL_ROOM_QUIET") {
        if Path::new(&quiet).is_absolute()
            && let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(quiet)
        {
            let _ = writeln!(f, "{title}: {body}");
        }
        return;
    }
    let _ = Command::new(me)
        .args(["notice", app, title, body, allow.unwrap_or("")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_paths_are_relative_to_the_watched_place() {
        let home = Path::new("/home/ada");
        for path in [
            "home/ada/.config/autostart/app.desktop",
            "/home/ada/.config/autostart/app.desktop",
        ] {
            assert_eq!(event_path(home, ".config/autostart", path), "app.desktop");
        }
        assert_eq!(
            event_path(home, ".ssh", "home/ada/.ssh/known_hosts"),
            "known_hosts"
        );
        assert_eq!(event_path(home, ".ssh", "id_rsa"), "id_rsa");
    }
}
