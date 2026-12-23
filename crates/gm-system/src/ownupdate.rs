// SPDX-License-Identifier: GPL-3.0-or-later
//! An app's own Update button (M54, Part B; the logic is gm-core's
//! `ownupdate`). `gimbal-room` starts every imported `.deb` app. One that
//! carries electron-updater gets two stand-ins first on its PATH, `dpkg`
//! and `pkexec`, both links to `gimbal-room` itself. The app downloads its
//! update and asks them to install it; the file then opens in Gimbal
//! Manager's usual preview, where the screener, the password and gimbald
//! come as for any `.deb`. Nothing is installed from here.
//!
//! An app in a room can't reach Gimbal Manager, so `gimbal-room`, which
//! stays outside beside it, opens the file: the stand-in sends the path
//! through a socket (the "door"). With its room off there's no room and no
//! door, and the stand-in opens it itself.
//!
//! Unlike the apt bridge (M30) the app isn't told it's on Ubuntu and
//! `/usr/bin` stays as it is: coding apps run the person's own commands.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gm_core::ownupdate::{self as own, Ask};

/// The door's socket, for the stand-ins inside.
pub const DOOR: &str = "GIMBAL_UPDATE_DOOR";
/// The app the stand-ins answer for.
pub const APP: &str = "GIMBAL_UPDATE_APP";
/// Where the stand-ins are, for tests.
const STAND_INS: &str = "GIMBAL_UPDATE_STAND_INS";

/// The package of a program in a room (gimbal-nix `lib/room.nix`): its
/// wrapper `PACKAGE/bin/NAME` starts `PACKAGE/libexec/gimbal-room/NAME`
/// through `gimbal-room`; a login entry may start the wrapper itself.
fn package(program: &Path) -> Option<PathBuf> {
    if program.parent()?.ends_with("libexec/gimbal-room") {
        return program.ancestors().nth(3).map(Path::to_path_buf);
    }
    let real = std::fs::canonicalize(program).ok()?;
    let package = real.parent().filter(|d| d.ends_with("bin"))?.parent()?;
    let inner = package.join("libexec/gimbal-room").join(real.file_name()?);
    inner.exists().then(|| package.to_path_buf())
}

/// Whether an app's program carries electron-updater for a `.deb`.
pub fn has_own_updater(program: &Path) -> bool {
    package(program)
        .and_then(|p| crate::deb_update::app_update_file(&p))
        .and_then(|f| std::fs::read_to_string(f.with_file_name("package-type")).ok())
        .is_some_and(|t| t.trim() == "deb")
}

/// The folder with the stand-ins, in Gimbal Manager's package.
fn stand_ins() -> Option<PathBuf> {
    let dir = match std::env::var_os(STAND_INS) {
        Some(d) => PathBuf::from(d),
        None => std::env::current_exe()
            .ok()?
            .parent()?
            .parent()?
            .join("libexec/gimbal-room/stand-ins"),
    };
    own::STAND_INS
        .iter()
        .all(|n| dir.join(n).exists())
        .then_some(dir)
}

/// The PATH for an app with its own updater: the stand-ins, then what it
/// was. `None` for every other app.
pub fn path_for(program: &[OsString]) -> Option<OsString> {
    if !has_own_updater(Path::new(program.first()?)) {
        return None;
    }
    let mut all = vec![stand_ins()?];
    all.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(all).ok()
}

/// Opens the door in `dir` (this start's own folder) and answers until the
/// program ends. Returns the socket.
pub fn open_door(dir: &Path, app: &str) -> Result<PathBuf, String> {
    let socket = dir.join("door");
    let listener = UnixListener::bind(&socket).map_err(|e| e.to_string())?;
    let app = app.to_string();
    std::thread::spawn(move || {
        let mut last: Option<(PathBuf, Instant)> = None;
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
            let mut line = String::new();
            let said = match BufReader::new((&s).take(4096)).read_line(&mut line) {
                Ok(_) if line.ends_with('\n') => {
                    let file = PathBuf::from(line.trim_end_matches('\n'));
                    // Asked again at once: it's already on screen.
                    let again = last
                        .as_ref()
                        .is_some_and(|(f, at)| *f == file && at.elapsed().as_secs() < 10);
                    if again {
                        Ok(())
                    } else {
                        let r = hand_over(&app, &file);
                        if r.is_ok() {
                            last = Some((file, Instant::now()));
                        }
                        r
                    }
                }
                _ => Err("nothing was asked".to_string()),
            };
            let _ = match said {
                Ok(()) => writeln!(s, "ok"),
                Err(e) => writeln!(s, "{e}"),
            };
        }
    });
    Ok(socket)
}

/// Opens the update in Gimbal Manager, when it's this app's own `.deb`.
fn hand_over(app: &str, file: &Path) -> Result<(), String> {
    let file = std::fs::canonicalize(file).map_err(|e| format!("couldn't read the file: {e}"))?;
    if !file.is_file() {
        return Err("that isn't a file".into());
    }
    let dpkg_deb = option_env!("GIMBAL_DPKG_DEB")
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .or_else(|| crate::sandbox::system_program("dpkg-deb"))
        .ok_or("dpkg-deb isn't installed")?;
    let out = Command::new(dpkg_deb)
        .arg("--field")
        .arg(&file)
        .arg("Package")
        .output()
        .map_err(|e| format!("couldn't read the file: {e}"))?;
    let package = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || package.is_empty() {
        return Err("that isn't a .deb Gimbal can read".into());
    }
    if package != app {
        return Err(format!(
            "that's {package}, and {app} may only update itself"
        ));
    }
    let mut child = Command::new("gimbal-manager")
        .arg(&file)
        .env("PATH", real_path())
        .env_remove(DOOR)
        .env_remove(APP)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Gimbal Manager didn't open: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// PATH without the stand-ins.
fn real_path() -> OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let ours = |dir: &PathBuf| {
        std::fs::read_link(dir.join("dpkg"))
            .is_ok_and(|l| l.file_name() == Some(OsStr::new("gimbal-room")))
    };
    std::env::join_paths(std::env::split_paths(&path).filter(|d| !ours(d))).unwrap_or(path)
}

/// `dpkg` or `pkexec`, as the app called it; returns the exit code.
pub fn stand_in(name: &str, args: &[OsString]) -> i32 {
    let words: Option<Vec<String>> = args
        .iter()
        .map(|a| a.to_str().map(str::to_string))
        .collect();
    let app = std::env::var(APP).unwrap_or_default();
    let ask = match words {
        Some(w) if !app.is_empty() => own::parse(name, &w),
        _ => Ask::Other,
    };
    match ask {
        Ask::Install(file) => match send(&app, Path::new(&file)) {
            Ok(()) => {
                eprintln!("Gimbal Manager is showing this update. Nothing is installed yet.");
                own::HANDED_OVER
            }
            Err(e) => {
                eprintln!("Gimbal couldn't open this update: {e}.");
                1
            }
        },
        Ask::Repair => own::HANDED_OVER,
        Ask::Other => really(name, args),
    }
}

fn send(app: &str, file: &Path) -> Result<(), String> {
    let Some(door) = std::env::var_os(DOOR) else {
        return hand_over(app, file);
    };
    let ask = || -> std::io::Result<String> {
        let mut s = UnixStream::connect(door)?;
        s.set_read_timeout(Some(Duration::from_secs(20)))?;
        writeln!(s, "{}", file.display())?;
        let mut said = String::new();
        BufReader::new(s).read_line(&mut said)?;
        Ok(said.trim_end().to_string())
    };
    match ask() {
        Ok(s) if s == "ok" => Ok(()),
        Ok(s) if s.is_empty() => Err("Gimbal didn't answer".into()),
        Ok(s) => Err(s),
        Err(e) => Err(e.to_string()),
    }
}

/// Runs the real command of that name, or says there isn't one, as a shell
/// would without the stand-ins.
fn really(name: &str, args: &[OsString]) -> i32 {
    use std::os::unix::process::CommandExt;
    let path = real_path();
    let found = std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file());
    let Some(program) = found else {
        eprintln!("{name}: command not found");
        return 127;
    };
    let e = Command::new(&program).args(args).exec();
    eprintln!("{}: {e}", program.display());
    127
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_deb_with_electron_updater_has_its_own() {
        let dir = std::env::temp_dir().join(format!("gm-ownupdate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = |name: &str, kind: Option<&str>, yml: bool| {
            let p = dir.join(name);
            let r = p.join("opt/App/resources");
            std::fs::create_dir_all(&r).unwrap();
            std::fs::create_dir_all(p.join("libexec/gimbal-room")).unwrap();
            if let Some(k) = kind {
                std::fs::write(r.join("package-type"), k).unwrap();
            }
            if yml {
                std::fs::write(r.join("app-update.yml"), "provider: generic\n").unwrap();
            }
            p.join("libexec/gimbal-room/app")
        };
        assert!(has_own_updater(&app("vibe", Some("deb"), true)));
        assert!(!has_own_updater(&app("image", Some("AppImage"), true)));
        assert!(!has_own_updater(&app("no-kind", None, true)));
        assert!(!has_own_updater(&app("no-updater", Some("deb"), false)));
        // Not started through the room's wrapper (the apt bridge's own).
        assert!(!has_own_updater(
            &dir.join("vibe/libexec/gimbal-apt-bridge/app")
        ));
        assert!(!has_own_updater(Path::new("sh")));
        // The wrapper itself, by a link to it.
        let bin = dir.join("vibe/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("app"), "").unwrap();
        std::fs::write(dir.join("vibe/libexec/gimbal-room/app"), "").unwrap();
        std::os::unix::fs::symlink(bin.join("app"), dir.join("link")).unwrap();
        assert!(has_own_updater(&dir.join("link")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
