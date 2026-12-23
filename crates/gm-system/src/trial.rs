// SPDX-License-Identifier: GPL-3.0-or-later
//! The trial launch (M50 Part B): the installed app runs for a minute in
//! the same sandbox its installer used, on a recorded network, with a
//! hidden screen of its own (a private headless Mango, never the person's
//! own screen), then everything is stopped by pid. What it connected to,
//! the files it wrote (autostart entries, services, link handlers among
//! them) and one picture of the screen go into the review.
//!
//! X11-only apps can't draw on the hidden screen (the desktop's own X
//! server is never shown to the sandbox); their connections are still
//! recorded.

use crate::netrec;
use crate::sandbox::{self, Places, Work};
use gm_core::netrec::{Connection, Phase};
use gm_core::sandbox::Network;
use gm_core::sandbox::shell_words;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long the app runs, unless Skip ends it sooner (question 5).
pub const SECONDS: u64 = 60;

/// Skip, from the progress line.
#[derive(Default)]
pub struct Control {
    skipped: Cell<bool>,
}

impl Control {
    pub fn skip(&self) {
        self.skipped.set(true);
    }
    pub fn was_skipped(&self) -> bool {
        self.skipped.get()
    }
}

/// What the trial showed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrialResult {
    /// Seconds it ran.
    pub ran_for: u64,
    pub skipped: bool,
    /// It ended by itself before its time was up.
    pub quit: bool,
    pub connections: Vec<Connection>,
    pub network: Network,
    /// Files it wrote in the home folder (home-relative).
    pub new_files: Vec<String>,
    /// Protected places it opened (`~/.ssh/id_rsa (by app)`).
    pub looked_for: Vec<String>,
    /// Commands it ran (the trace's new lines).
    pub ran: Vec<String>,
    /// The picture of the hidden screen at the end.
    pub picture: Option<PathBuf>,
    /// It couldn't be started at all, in words.
    pub failed: Option<String>,
    /// The hidden screen couldn't be made (no Mango), in words.
    pub no_screen: Option<String>,
}

/// What to start after an install command's run: its menu entry's
/// program, else the first command it added (`None`: nothing to start).
pub fn what_to_start(
    work: &Work,
    places: &Places,
    report: &gm_core::sandbox::Report,
) -> Option<Vec<String>> {
    for entry in &report.menu_entries {
        let text = sandbox::read_made(work, entry);
        let words = gm_core::screen::desktop_exec(&text);
        if !words.is_empty() {
            return Some(words);
        }
    }
    report
        .commands
        .first()
        .map(|c| vec![places.home.join(&c.path).display().to_string()])
}

/// A private headless Mango: its pid and its socket's name.
struct Screen {
    child: gio::Subprocess,
    runtime: PathBuf,
    socket: String,
}

fn start_screen() -> Result<Screen, String> {
    let mango = sandbox::system_program("mango").ok_or("Mango isn't installed")?;
    // In the short runtime folder: a Wayland socket's path can't be longer
    // than 107 bytes, and the sandbox's own folder can be.
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let runtime = glib::user_runtime_dir().join(format!("gimbal-trial-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&runtime);
    fs::create_dir_all(&runtime).map_err(|e| e.to_string())?;
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700));
    let conf = runtime.join("screen.conf");
    fs::write(&conf, "").map_err(|e| e.to_string())?;
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    );
    for k in [
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "MANGO_INSTANCE_SIGNATURE",
        "WAYLAND_SOCKET",
    ] {
        launcher.unsetenv(k);
    }
    launcher.setenv("XDG_RUNTIME_DIR", &runtime, true);
    launcher.setenv("WLR_BACKENDS", "headless", true);
    launcher.setenv("WLR_RENDERER", "pixman", true);
    // Its exit must never end the desktop session (Gimbal's Mango honours
    // this; plain upstream doesn't, and isn't what Gimbal OS ships).
    launcher.setenv("MANGO_NO_SESSION", "1", true);
    let child = launcher
        .spawn(&[mango.as_os_str(), OsStr::new("-c"), conf.as_os_str()])
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        if let Some(socket) = fs::read_dir(&runtime).ok().and_then(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .find(|n| n.starts_with("wayland-") && !n.ends_with(".lock"))
        }) {
            return Ok(Screen {
                child,
                runtime,
                socket,
            });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    child.force_exit();
    Err("the hidden screen didn't start".into())
}

fn stop_screen(screen: Screen) {
    if let Some(pid) = screen
        .child
        .identifier()
        .and_then(|p| p.parse::<i32>().ok())
    {
        netrec::kill_tree(pid);
    }
    screen.child.force_exit();
    let _ = fs::remove_dir_all(&screen.runtime);
}

fn files_in(home: &Path) -> BTreeSet<String> {
    sandbox::walk(home)
        .into_iter()
        .filter(|e| !matches!(e.kind, gm_core::sandbox::EntryKind::Dir))
        .map(|e| e.path)
        .collect()
}

/// Runs `program` (words, as the sandbox sees them) for `seconds`, or
/// until Skip.
pub async fn launch(
    work: &Work,
    places: &Places,
    program: &[String],
    seconds: u64,
    control: Rc<Control>,
) -> TrialResult {
    let mut result = TrialResult::default();
    let before = files_in(&work.home());
    let trace_len = fs::symlink_metadata(work.record().join("trace"))
        .map(|m| m.len())
        .unwrap_or(0);
    let screen = match start_screen() {
        Ok(s) => Some(s),
        Err(e) => {
            result.no_screen = Some(format!(
                "Gimbal couldn't make a hidden screen for it ({e}), so it ran without one."
            ));
            None
        }
    };
    let uid = rustix::process::getuid().as_raw();
    let run_dir = format!("/run/user/{uid}");
    // Mesa from the system, for drawing in software: the trial never gets
    // the graphics card itself.
    let mut extra: Vec<String> = Vec::new();
    if let Ok(mesa) = fs::canonicalize("/run/opengl-driver") {
        extra.extend([
            "--symlink".into(),
            mesa.display().to_string(),
            "/run/opengl-driver".into(),
        ]);
    }
    if let Some(s) = &screen {
        // Its Wayland socket, and nothing else of the screen's folder: that
        // also holds Mango's settings and the socket it takes orders on, and
        // "start this program" is one of them, outside the sandbox.
        extra.extend([
            "--perms".into(),
            "0700".into(),
            "--dir".into(),
            run_dir.clone(),
            "--ro-bind".into(),
            s.runtime.join(&s.socket).display().to_string(),
            format!("{run_dir}/{}", s.socket),
            "--setenv".into(),
            "XDG_RUNTIME_DIR".into(),
            run_dir.clone(),
            "--setenv".into(),
            "WAYLAND_DISPLAY".into(),
            s.socket.clone(),
            "--setenv".into(),
            "XDG_SESSION_TYPE".into(),
            "wayland".into(),
            "--setenv".into(),
            "NIXOS_OZONE_WL".into(),
            "1".into(),
            "--setenv".into(),
            "ELECTRON_OZONE_PLATFORM_HINT".into(),
            "auto".into(),
        ]);
    }
    let mut trial = work.clone();
    let words = shell_words(program);
    trial.command = match sandbox::system_program("dbus-run-session") {
        // A session bus of its own: many apps won't start without one.
        Some(d) => format!(
            "exec {} -- {words}",
            shell_words(&[d.display().to_string()])
        ),
        None => format!("exec {words}"),
    };
    // What it printed, for telling why an app didn't start.
    trial
        .command
        .push_str(&format!(" >{}/record/trial-output 2>&1", sandbox::INSIDE));
    let recorder = netrec::start(&work.watched(), Phase::Trial);
    let argv = match sandbox::argv(
        &trial,
        places,
        recorder.as_ref().ok().and_then(|r| r.dns.as_deref()),
        &extra,
    ) {
        Ok(a) => a,
        Err(e) => {
            result.failed = Some(e);
            if let Some(s) = screen {
                stop_screen(s);
            }
            return result;
        }
    };
    let argv: Vec<String> = match &recorder {
        Ok(r) => r.prefix.iter().cloned().chain(argv).collect(),
        Err(_) => argv,
    };
    let args: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    let child = match gio::Subprocess::newv(
        &args,
        gio::SubprocessFlags::STDOUT_SILENCE
            | gio::SubprocessFlags::STDERR_SILENCE
            | gio::SubprocessFlags::STDIN_PIPE,
    ) {
        Ok(c) => c,
        Err(e) => {
            result.failed = Some(format!("It couldn't be started: {e}"));
            if let Some(s) = screen {
                stop_screen(s);
            }
            return result;
        }
    };
    let ended = Rc::new(Cell::new(false));
    {
        let ended = ended.clone();
        let child = child.clone();
        glib::spawn_future_local(async move {
            let _ = child.wait_future().await;
            ended.set(true);
        });
    }
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(seconds) && !control.was_skipped() && !ended.get()
    {
        glib::timeout_future(Duration::from_millis(250)).await;
    }
    result.ran_for = started.elapsed().as_secs();
    result.skipped = control.was_skipped();
    result.quit = !result.skipped && ended.get();
    if let Some(s) = &screen {
        let to = work.dir.join("trial.png");
        result.picture = gio::spawn_blocking({
            let runtime = s.runtime.clone();
            let socket = s.socket.clone();
            move || {
                let fake = Screen2 { runtime, socket };
                fake.picture(&to)
            }
        })
        .await
        .ok()
        .flatten();
    }
    if let Some(pid) = child.identifier().and_then(|p| p.parse::<i32>().ok()) {
        netrec::kill_tree(pid);
    }
    child.force_exit();
    while !ended.get() && started.elapsed() < Duration::from_secs(seconds + 10) {
        glib::timeout_future(Duration::from_millis(50)).await;
    }
    if let Some(s) = screen {
        stop_screen(s);
    }
    result.network = match recorder {
        Ok(r) => r.finish().await,
        Err(why) => {
            let n = Network::NotRecorded(why);
            netrec::save_status(&work.watched(), Phase::Trial, &n);
            n
        }
    };
    result.connections = netrec::load(&work.watched(), Phase::Trial).1;
    result.looked_for = gm_core::screen::looked_in(
        &sandbox::read_capped(
            &netrec::strace_path(&work.watched(), Phase::Trial),
            8 << 20,
            false,
        ),
        &places.home.display().to_string(),
        &sandbox::run_path(work, places),
    );
    let after = files_in(&work.home());
    result.new_files = after.difference(&before).cloned().collect();
    let trace = sandbox::read_capped(&work.record().join("trace"), 8 << 20, true);
    let new_part = if (trace.len() as u64) > trace_len && trace_len > 0 {
        trace
            .get(trace_len as usize..)
            .unwrap_or(&trace)
            .to_string()
    } else {
        trace.clone()
    };
    let home = places.home.display().to_string();
    result.ran = gm_core::sandbox::ran(&new_part)
        .into_iter()
        .map(|l| l.replace(&format!("{home}/"), "~/"))
        .collect();
    result
}

/// The screen's two names, for taking its picture off the main thread.
struct Screen2 {
    runtime: PathBuf,
    socket: String,
}

impl Screen2 {
    fn picture(&self, to: &Path) -> Option<PathBuf> {
        let grim = sandbox::system_program("grim")?;
        let out = std::process::Command::new(grim)
            .arg(to)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("WAYLAND_DISPLAY", &self.socket)
            .env_remove("DISPLAY")
            .output()
            .ok()?;
        (out.status.success() && to.exists()).then(|| to.to_path_buf())
    }
}

/// Where the trial build finds gimbal-nix: the system's own (its config's
/// locked `gimbal` input), unless `GIMBAL_TRIAL_FLAKE` names another (the
/// build VM, a checkout).
fn gimbal_expr() -> String {
    match std::env::var("GIMBAL_TRIAL_FLAKE") {
        Ok(r) if !r.trim().is_empty() => format!("(builtins.getFlake {})", nix_string(r.trim())),
        _ => "(builtins.getFlake \"path:/etc/nixos\").inputs.gimbal".into(),
    }
}

/// A Nix string literal.
pub fn nix_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The expression for an imported app's trial build (gimbal-nix
/// `lib.trialApp`).
pub fn trial_expr(kind: &str, entry: &serde_json::Value) -> String {
    format!(
        "{}.lib.trialApp {{ kind = {}; app = builtins.fromJSON {}; }}",
        gimbal_expr(),
        nix_string(kind),
        nix_string(&entry.to_string())
    )
}

/// Builds an imported `.deb` (`kind` "deb") or AppImage ("appimage") as
/// the person, the way the system would (M50 B3): the file is added to the
/// store under `file_name` (the name gimbald gives it), then gimbal-nix's
/// builder runs. A .deb that doesn't build patched is tried in FHS mode,
/// as gimbald does.
pub async fn build_import(
    kind: &str,
    file: &Path,
    file_name: &str,
    entry: serde_json::Value,
    cancel: &gio::Cancellable,
    mut on_line: impl FnMut(&str),
) -> Result<PathBuf, String> {
    let sum = std::process::Command::new("sha256sum")
        .arg(file)
        .output()
        .map_err(|e| format!("Couldn't read the file: {e}"))?;
    let sha256 = String::from_utf8_lossy(&sum.stdout)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string();
    let dir = std::env::temp_dir().join(format!("gimbal-trial-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let named = dir.join(file_name);
    let _ = fs::remove_file(&named);
    if fs::hard_link(file, &named).is_err() {
        fs::copy(file, &named).map_err(|e| format!("Couldn't copy the file: {e}"))?;
    }
    let added = std::process::Command::new("nix-store")
        .args(["--add-fixed", "sha256"])
        .arg(&named)
        .output();
    let _ = fs::remove_file(&named);
    let _ = fs::remove_dir(&dir);
    match added {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            return Err(format!(
                "Couldn't add the file to the Nix store: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ));
        }
        Err(e) => return Err(format!("Couldn't add the file to the Nix store: {e}")),
    }
    let mut entry = entry;
    entry["file"] = file_name.into();
    entry["sha256"] = sha256.into();
    let nix = "nix";
    let first =
        crate::flake::build_expr(nix, &trial_expr(kind, &entry), cancel, &mut on_line).await;
    match first {
        Ok(p) => Ok(p),
        Err(e) if kind == "deb" && !gio::prelude::CancellableExt::is_cancelled(cancel) => {
            on_line(
                "(It didn't build with its programs patched; trying it in a compatibility environment, as an install would.)",
            );
            entry["mode"] = "fhs".into();
            crate::flake::build_expr(nix, &trial_expr(kind, &entry), cancel, &mut on_line)
                .await
                .map_err(|_| e)
        }
        Err(e) => Err(e),
    }
}

/// What to start from a built package: its first menu entry's program
/// (the entry's own wrapper), else its first program.
pub fn program_of(out: &Path) -> Option<Vec<String>> {
    let apps = out.join("share/applications");
    let mut entries: Vec<PathBuf> = fs::read_dir(&apps)
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    for e in entries {
        let words = gm_core::screen::desktop_exec(&fs::read_to_string(&e).unwrap_or_default());
        if let Some(first) = words.first() {
            let mut words = words.clone();
            if !first.starts_with('/') && out.join("bin").join(first).exists() {
                words[0] = out.join("bin").join(first).display().to_string();
            }
            return Some(words);
        }
    }
    let mut bins: Vec<PathBuf> = fs::read_dir(out.join("bin"))
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    bins.sort();
    bins.first().map(|b| vec![b.display().to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nix_strings_and_the_trial_expression() {
        assert_eq!(nix_string("a\"b\\c${d}"), "\"a\\\"b\\\\c\\${d}\"");
        let e = trial_expr("deb", &serde_json::json!({"id": "x", "file": "x.deb"}));
        assert!(
            e.contains(".lib.trialApp { kind = \"deb\"; app = builtins.fromJSON \"{"),
            "{e}"
        );
    }

    /// The hidden screen's folder holds the socket Mango takes orders on, and
    /// "start this program" is one of them. The app being tried must find its
    /// Wayland socket there and nothing else.
    #[test]
    fn a_tried_app_finds_only_the_screens_wayland_socket() {
        let probe = std::process::Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status();
        if !probe.is_ok_and(|s| s.success()) || sandbox::system_program("mango").is_none() {
            eprintln!("skipped: bubblewrap or Mango can't run here");
            return;
        }
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch/trial-socket");
        let _ = fs::remove_dir_all(&root);
        let places = Places {
            home: root.join("realhome"),
            data: root.join("data"),
            cache: root.join("cache"),
        };
        fs::create_dir_all(&places.home).unwrap();
        let work = sandbox::prepare(&places, "true", gm_core::sandbox::Distro::Ubuntu).unwrap();
        let result = glib::MainContext::new().block_on(launch(
            &work,
            &places,
            &[
                "bash".into(),
                "-c".into(),
                "ls -A $XDG_RUNTIME_DIR; [ -S $XDG_RUNTIME_DIR/$WAYLAND_DISPLAY ] && echo ready"
                    .into(),
            ],
            10,
            Rc::default(),
        ));
        assert_eq!(result.no_screen, None);
        assert_eq!(result.failed, None);
        let said = sandbox::read_capped(&work.record().join("trial-output"), 4096, false);
        // `dbus-1` is its own session bus's.
        let said: Vec<&str> = said.lines().filter(|l| *l != "dbus-1").collect();
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(
            said[0].starts_with("wayland-") && said[1] == "ready",
            "{said:?}"
        );
        sandbox::discard(&places, &work);
    }

    #[test]
    fn a_built_package_starts_from_its_menu_entry() {
        let dir = std::env::temp_dir().join(format!("gm-trial-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("share/applications")).unwrap();
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("bin/x"), "").unwrap();
        fs::write(dir.join("bin/a-helper"), "").unwrap();
        assert_eq!(
            program_of(&dir).unwrap(),
            [dir.join("bin/a-helper").display().to_string()]
        );
        fs::write(
            dir.join("share/applications/x.desktop"),
            "[Desktop Entry]\nExec=x --gui %U\n",
        )
        .unwrap();
        assert_eq!(
            program_of(&dir).unwrap(),
            [dir.join("bin/x").display().to_string(), "--gui".to_string()]
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
