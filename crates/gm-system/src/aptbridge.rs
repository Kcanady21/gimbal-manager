// SPDX-License-Identifier: GPL-3.0-or-later
//! The apt bridge's view (gimbal-manager-prompts/M30-apt-bridge.md, AB2):
//! bubblewrap, as the person and **not a sandbox**. The whole system is
//! there as it is (`--dev-bind / /`: plain `--bind` mounts without
//! devices, and the app couldn't open the graphics card); `/etc/os-release`
//! says Ubuntu, and `/usr/bin` is a folder of the bridge's own with:
//! - `env` and Gimbal's stand-ins for `apt-get`, `dpkg`, `dpkg-query` and
//!   `pkexec` (launchers find them by fixed paths or by name, so `/usr/bin`
//!   also goes first on PATH: ArtCraft Launcher calls `dpkg-query` by name);
//! - copies of the app's own `.deb` programs, where Ubuntu has them. ArtCraft
//!   Launcher updates itself only when it runs as exactly
//!   `/usr/bin/artcraft-launcher`, and copies its `craft-ai-mcp` gateway from
//!   beside itself. gimbal-nix lists each program's real file in the
//!   package's `libexec/gimbal-apt-bridge/usr-bin/`; the copies are made
//!   again whenever the package changes (a store path can't stand in: the
//!   program would see where it really is).
//!
//! The folder is `~/.cache/gimbal-apt-bridge/<app>`, on disk: the copies can
//! be large. The stand-ins' logic is gm-core's `aptbridge`.
//!
//! In the room, an app can write only in its own `bin/`, `from/` and
//! `calls.log` there (its stand-ins put its own update in place). What it
//! left there is replaced, never followed, when the next start writes the
//! view from outside the room.

use std::path::{Path, PathBuf};

use gm_core::aptbridge::{OS_RELEASE, STAND_INS};

/// The bridge's folder for an app: `bin/` (the view's `/usr/bin`), `from/`
/// (which package file each copy came from), `os-release` and `calls.log`.
pub fn view_dir(app: &str) -> PathBuf {
    glib::user_cache_dir().join("gimbal-apt-bridge").join(app)
}

/// Writes the view's files: the Ubuntu `os-release`, `env`, and one small
/// script per stand-in that runs `bridge stand-in NAME ARGS…`. Returns the
/// `os-release` file.
pub fn write_view(
    dir: &Path,
    bridge: &Path,
    app: &str,
    env: Option<&Path>,
) -> Result<PathBuf, String> {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).map_err(|e| format!("Couldn't make {}: {e}", bin.display()))?;
    let os = dir.join("os-release");
    std::fs::write(&os, OS_RELEASE).map_err(|e| e.to_string())?;
    for name in STAND_INS {
        let text = format!(
            "#!/bin/sh\nGIMBAL_APT_BRIDGE={app} exec '{}' stand-in {name} \"$@\"\n",
            bridge.display()
        );
        let tmp = dir.join(format!(".{name}.new"));
        crate::write_script(&tmp, &text)
            .and_then(|()| std::fs::rename(&tmp, bin.join(name)))
            .map_err(|e| e.to_string())?;
    }
    let link = bin.join("env");
    let _ = std::fs::remove_file(&link);
    if let Some(env) = env {
        std::os::unix::fs::symlink(env, &link).map_err(|e| e.to_string())?;
    }
    Ok(os)
}

/// Writes a new file at `path`, in place of what's there. A link there is
/// removed, not written through.
fn write_new(path: &Path, from: &mut dyn std::io::Read, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::remove_file(path);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    std::io::copy(from, &mut f)?;
    f.set_permissions(std::fs::Permissions::from_mode(mode))
}

/// Copies the package's programs (`usr_bin`, a folder of links to their
/// real files) into the view's `bin/`, each only when it came from a
/// different file before. A copy is written beside and renamed over the
/// old one, so a running program isn't disturbed. Returns how many changed.
pub fn sync_programs(dir: &Path, usr_bin: &Path) -> Result<usize, String> {
    let bin = dir.join("bin");
    let from = dir.join("from");
    std::fs::create_dir_all(&from).map_err(|e| e.to_string())?;
    let entries = std::fs::read_dir(usr_bin).map_err(|e| format!("{}: {e}", usr_bin.display()))?;
    let mut changed = 0;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "env" || STAND_INS.contains(&name.as_str()) {
            continue;
        }
        let Ok(real) = std::fs::canonicalize(e.path()) else {
            continue;
        };
        let record = from.join(&name);
        let was = std::fs::read_to_string(&record).unwrap_or_default();
        if was == real.display().to_string() && bin.join(&name).exists() {
            continue;
        }
        let tmp = bin.join(format!(".{name}.new"));
        std::fs::File::open(&real)
            .and_then(|mut f| write_new(&tmp, &mut f, 0o755))
            .map_err(|e| format!("Couldn't copy {}: {e}", real.display()))?;
        std::fs::rename(&tmp, bin.join(&name)).map_err(|e| e.to_string())?;
        write_new(&record, &mut real.display().to_string().as_bytes(), 0o644)
            .map_err(|e| e.to_string())?;
        changed += 1;
    }
    Ok(changed)
}

/// The package file the view's `/usr/bin/<name>` was copied from.
pub fn copied_from(dir: &Path, name: &str) -> Option<PathBuf> {
    if name.contains('/') || name.starts_with('.') {
        return None;
    }
    let text = std::fs::read_to_string(dir.join("from").join(name)).ok()?;
    Some(PathBuf::from(text.trim()))
}

/// The package's list of its Ubuntu `/usr/bin` programs, beside the
/// bridged program gimbal-nix made (`libexec/gimbal-apt-bridge/<name>`).
pub fn package_usr_bin(program: &Path) -> Option<PathBuf> {
    let dir = program.parent()?.join("usr-bin");
    dir.is_dir().then_some(dir)
}

/// The same list for the package now installed, found through one of its
/// bridged programs on the system's PATH (after an update, the new one).
pub fn installed_usr_bin(sw_bin: &Path, programs: &[String]) -> Option<PathBuf> {
    programs.iter().find_map(|p| {
        let real = std::fs::canonicalize(sw_bin.join(p)).ok()?;
        let out = real.parent()?.parent()?;
        let dir = out.join("libexec/gimbal-apt-bridge/usr-bin");
        dir.is_dir().then_some(dir)
    })
}

/// What the bridge adds to an app's room (M51 A1: one launcher): `bin`
/// becomes `/usr/bin`; `os_release` (the Ubuntu file) is put over
/// `os_target`, the real file `/etc/os-release` points at (bubblewrap
/// can't mount onto a symlink, and NixOS's is one).
pub fn room_args(
    bin: &Path,
    os_release: &Path,
    os_target: &Path,
    path: &str,
    app: &str,
) -> Vec<std::ffi::OsString> {
    let mut a: Vec<std::ffi::OsString> = Vec::new();
    a.extend(["--bind".into(), bin.into(), "/usr/bin".into()]);
    a.extend(["--ro-bind".into(), os_release.into(), os_target.into()]);
    a.extend([
        "--setenv".into(),
        "PATH".into(),
        format!("/usr/bin:{path}").into(),
    ]);
    a.extend(["--setenv".into(), "GIMBAL_APT_BRIDGE".into(), app.into()]);
    a
}

/// The parts of the app's own folder its stand-ins write in, inside the
/// room, where the rest of the bridge's folder can't be changed.
fn own_parts(dir: &Path) -> std::io::Result<Vec<std::ffi::OsString>> {
    let log = dir.join("calls.log");
    std::fs::create_dir_all(dir.join("from"))?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)?;
    Ok([dir.join("bin"), dir.join("from"), log]
        .iter()
        .flat_map(|p| ["--bind".into(), p.into(), p.into()])
        .collect())
}

fn index() -> gm_core::nixindex::Index {
    let path = std::env::var_os("GIMBAL_APT_BRIDGE_INDEX")
        .map_or_else(|| PathBuf::from(gm_core::nixindex::PATH), PathBuf::from);
    gm_core::nixindex::Index::parse(std::fs::read_to_string(path).ok().as_deref())
}

/// The bridge's part of an app's room, for the apps on gimbal-nix's list
/// (`aptBridge`); nothing for the rest, or when it can't be made.
pub fn for_room(app: &str, program: &[std::ffi::OsString]) -> Vec<std::ffi::OsString> {
    if !index().apt_bridge.contains_key(app) {
        return Vec::new();
    }
    // The stand-ins are `gimbal-apt-bridge`'s, beside this program.
    let Some(me) = std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("gimbal-apt-bridge"))
        .filter(|p| p.exists())
    else {
        return Vec::new();
    };
    let dir = view_dir(app);
    let env = std::fs::canonicalize("/usr/bin/env").ok();
    let os = match write_view(&dir, &me, app, env.as_deref()) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("gimbal-room: {e}");
            return Vec::new();
        }
    };
    // The app's own programs where Ubuntu has them (gimbal-nix lists them
    // beside the bridged program).
    if let Some(usr_bin) = program.first().and_then(|p| package_usr_bin(Path::new(p)))
        && let Err(e) = sync_programs(&dir, &usr_bin)
    {
        eprintln!("gimbal-room: {e}");
    }
    let os_target = std::fs::canonicalize("/etc/os-release")
        .or_else(|_| std::fs::canonicalize("/usr/lib/os-release"))
        .unwrap_or_else(|_| PathBuf::from("/etc/os-release"));
    after_room(app, program);
    let mut args = room_args(
        &dir.join("bin"),
        &os,
        &os_target,
        &std::env::var("PATH").unwrap_or_default(),
        app,
    );
    match own_parts(&dir) {
        Ok(own) => args.extend(own),
        Err(e) => eprintln!("gimbal-room: {}: {e}", dir.display()),
    }
    args
}

/// Points a bridged launcher's autostart entry, which names the file it
/// runs as, back at the command that starts it properly (AB2): before and
/// after it runs.
pub fn after_room(app: &str, program: &[std::ffi::OsString]) {
    let index = index();
    let Some(bridged) = index.apt_bridge.get(app) else {
        return;
    };
    let store = program
        .first()
        .and_then(|p| store_dir(Path::new(p)))
        .unwrap_or_else(|| PathBuf::from("/nix/store/-"));
    let in_view: Vec<PathBuf> = bridged
        .programs_or(app)
        .iter()
        .map(|p| Path::new("/usr/bin").join(p))
        .collect();
    fix_autostart(
        &glib::user_config_dir().join("autostart"),
        &store,
        &in_view,
        app,
    );
}

/// The launcher's own autostart entry names the program it runs as
/// (`current_exe()`): in the view that's `/usr/bin/<name>`, which doesn't
/// exist outside it, and without the view a file in the store. Either
/// would start it outside the view at the next login. Any autostart entry
/// whose `Exec` starts with a file in `store_dir` or one of `view_paths`
/// gets `command` (the bridged program's name on PATH, which runs through
/// the view) instead. Returns how many files were changed.
pub fn fix_autostart(
    autostart: &Path,
    store_dir: &Path,
    view_paths: &[PathBuf],
    command: &str,
) -> usize {
    let Ok(entries) = std::fs::read_dir(autostart) else {
        return 0;
    };
    let mut changed = 0;
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "desktop") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let mut touched = false;
        let lines: Vec<String> = text
            .lines()
            .map(|l| match l.strip_prefix("Exec=") {
                Some(exec) => {
                    let (first, rest) = split_exec(exec.trim_start());
                    let inside = view_paths.iter().any(|v| v == Path::new(first))
                        || std::fs::canonicalize(first)
                            .map(|f| f.starts_with(store_dir))
                            .unwrap_or_else(|_| Path::new(first).starts_with(store_dir));
                    if inside {
                        touched = true;
                        format!("Exec={command}{rest}")
                    } else {
                        l.to_string()
                    }
                }
                None => l.to_string(),
            })
            .collect();
        if touched && std::fs::write(&p, lines.join("\n") + "\n").is_ok() {
            changed += 1;
        }
    }
    changed
}

/// An `Exec=` value's program (quoted or not) and the rest of the line.
fn split_exec(exec: &str) -> (&str, &str) {
    if let Some(q) = exec.strip_prefix('"')
        && let Some(end) = q.find('"')
    {
        return (&q[..end], &q[end + 1..]);
    }
    match exec.find(char::is_whitespace) {
        Some(i) => (&exec[..i], &exec[i..]),
        None => (exec, ""),
    }
}

/// The store output a program belongs to: `/nix/store/<hash>-name`.
pub fn store_dir(program: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(program).ok()?;
    let mut parts = real.components();
    let mut out = PathBuf::new();
    for _ in 0..4 {
        out.push(parts.next()?);
    }
    out.starts_with("/nix/store").then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gm-aptbridge-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_view_replaces_only_usr_bin_and_os_release() {
        let dir = scratch("view");
        let os = write_view(
            &dir,
            Path::new("/x/gimbal-apt-bridge"),
            "artcraft-launcher",
            Some(Path::new("/nix/store/c-coreutils/bin/env")),
        )
        .unwrap();
        let script = std::fs::read_to_string(dir.join("bin/pkexec")).unwrap();
        assert!(script.contains(
            "GIMBAL_APT_BRIDGE=artcraft-launcher exec '/x/gimbal-apt-bridge' stand-in pkexec"
        ));
        for n in STAND_INS {
            assert!(dir.join("bin").join(n).is_file(), "{n}");
        }
        assert_eq!(
            std::fs::read_link(dir.join("bin/env")).unwrap(),
            Path::new("/nix/store/c-coreutils/bin/env")
        );
        let a = room_args(
            &dir.join("bin"),
            &os,
            Path::new("/nix/store/abc-etc-os-release"),
            "/run/current-system/sw/bin",
            "artcraft-launcher",
        );
        let a: Vec<String> = a.iter().map(|w| w.to_string_lossy().into_owned()).collect();
        assert_eq!(
            a.join(" "),
            format!(
                "--bind {} /usr/bin --ro-bind {} /nix/store/abc-etc-os-release \
                 --setenv PATH /usr/bin:/run/current-system/sw/bin --setenv GIMBAL_APT_BRIDGE artcraft-launcher",
                dir.join("bin").display(),
                os.display()
            )
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_apps_programs_are_copied_where_ubuntu_has_them() {
        let dir = scratch("sync");
        let pkg = scratch("pkg");
        std::fs::create_dir_all(pkg.join("usr-bin")).unwrap();
        std::fs::write(pkg.join(".launcher-wrapped"), "v1").unwrap();
        std::os::unix::fs::symlink(
            pkg.join(".launcher-wrapped"),
            pkg.join("usr-bin/artcraft-launcher"),
        )
        .unwrap();
        write_view(&dir, Path::new("/x/b"), "artcraft-launcher", None).unwrap();
        assert_eq!(sync_programs(&dir, &pkg.join("usr-bin")).unwrap(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.join("bin/artcraft-launcher")).unwrap(),
            "v1"
        );
        assert_eq!(
            copied_from(&dir, "artcraft-launcher").unwrap(),
            std::fs::canonicalize(pkg.join(".launcher-wrapped")).unwrap()
        );
        // Nothing changed: nothing copied.
        assert_eq!(sync_programs(&dir, &pkg.join("usr-bin")).unwrap(), 0);
        // The updated package: copied again.
        let pkg2 = scratch("pkg2");
        std::fs::create_dir_all(pkg2.join("usr-bin")).unwrap();
        std::fs::write(pkg2.join(".launcher-wrapped"), "v2").unwrap();
        std::os::unix::fs::symlink(
            pkg2.join(".launcher-wrapped"),
            pkg2.join("usr-bin/artcraft-launcher"),
        )
        .unwrap();
        assert_eq!(sync_programs(&dir, &pkg2.join("usr-bin")).unwrap(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.join("bin/artcraft-launcher")).unwrap(),
            "v2"
        );
        assert!(copied_from(&dir, "../x").is_none());
        for d in [dir, pkg, pkg2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn autostart_entries_into_the_store_go_through_the_bridge() {
        let dir = scratch("auto");
        let entry = dir.join("ai.storyteller.artcraft-launcher.desktop");
        std::fs::write(
            &entry,
            "[Desktop Entry]\nType=Application\nExec=\"/nix/store/aaa-artcraft-launcher-0.20.7-1/lib/x/artcraft-launcher\" --hidden\n",
        )
        .unwrap();
        let viewed = dir.join("viewed.desktop");
        std::fs::write(
            &viewed,
            "[Desktop Entry]\nExec=/usr/bin/artcraft-launcher --hidden\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("other.desktop"),
            "[Desktop Entry]\nExec=/nix/store/bbb-zoom/bin/zoom\n",
        )
        .unwrap();
        let n = fix_autostart(
            &dir,
            Path::new("/nix/store/aaa-artcraft-launcher-0.20.7-1"),
            &[PathBuf::from("/usr/bin/artcraft-launcher")],
            "artcraft-launcher",
        );
        assert_eq!(n, 2);
        assert!(
            std::fs::read_to_string(&entry)
                .unwrap()
                .contains("Exec=artcraft-launcher --hidden")
        );
        assert!(
            std::fs::read_to_string(&viewed)
                .unwrap()
                .contains("Exec=artcraft-launcher --hidden")
        );
        assert!(
            std::fs::read_to_string(dir.join("other.desktop"))
                .unwrap()
                .contains("bbb-zoom")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
