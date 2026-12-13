// SPDX-License-Identifier: GPL-3.0-or-later
//! Which Mango to ask (gimbal-manager-prompts/M43-accents-right-mango.md).
//!
//! `mmsg` finds Mango by `MANGO_INSTANCE_SIGNATURE`, the path of its IPC
//! socket, `$XDG_RUNTIME_DIR/mango-<pid>.sock`. systemd user services and
//! D-Bus-started programs don't get the variable. Taking the newest
//! `mango-*.sock` instead picked the UI tests' private headless Mangos
//! while they ran (Dec 13: hold-for-accents named
//! `GimbalManager.Test.Run…` while Kyle typed in another app).
//!
//! The rule now:
//! 1. `MANGO_INSTANCE_SIGNATURE`, if set: someone chose on purpose.
//! 2. The compositor we're connected to: the process at the other end of
//!    the Wayland socket (`SO_PEERCRED`) is Mango itself, so its socket is
//!    `mango-<that pid>.sock`. If that file isn't there, the compositor
//!    isn't Mango and there's no Mango to ask.
//! 3. No Wayland socket to ask: the only `mango-*.sock`, if there's just
//!    one. With several, no guess.

use std::os::fd::AsFd;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

/// The variable `mmsg` reads.
pub const SIGNATURE_VAR: &str = "MANGO_INSTANCE_SIGNATURE";

/// Mango's socket for this program, from its own environment.
pub fn socket() -> Option<String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let display = std::env::var_os("WAYLAND_DISPLAY");
    let compositor = runtime
        .as_deref()
        .and_then(|r| wayland_compositor_pid(r, display.as_deref().map(Path::new)?));
    pick(
        std::env::var(SIGNATURE_VAR).ok().as_deref(),
        runtime.as_deref(),
        compositor,
    )
}

/// Mango's socket for a program already connected to Wayland: `wayland`
/// is that connection's socket (wayland-client's `poll_fd`).
pub fn socket_for_connection(wayland: impl AsFd) -> Option<String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    pick(
        std::env::var(SIGNATURE_VAR).ok().as_deref(),
        runtime.as_deref(),
        peer_pid(wayland),
    )
}

/// The rule above, from its inputs: the variable, the runtime folder and
/// the Wayland compositor's process ID (none when there was no Wayland
/// socket to ask).
pub fn pick(
    signature: Option<&str>,
    runtime: Option<&Path>,
    compositor: Option<i32>,
) -> Option<String> {
    if let Some(s) = signature.filter(|s| !s.is_empty()) {
        return Some(s.to_string());
    }
    let runtime = runtime?;
    if let Some(pid) = compositor {
        let p = runtime.join(format!("mango-{pid}.sock"));
        return is_socket(&p).then(|| p.display().to_string());
    }
    let mut socks = std::fs::read_dir(runtime)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with("mango-") && n.ends_with(".sock")
        })
        .map(|e| e.path())
        .filter(|p| is_socket(p));
    let only = socks.next()?;
    socks.next().is_none().then(|| only.display().to_string())
}

/// The process listening on the Wayland socket `display` (a name in
/// `runtime`, or a full path), found by connecting and asking the socket.
pub fn wayland_compositor_pid(runtime: &Path, display: &Path) -> Option<i32> {
    let path = if display.is_absolute() {
        display.to_path_buf()
    } else {
        runtime.join(display)
    };
    let stream = std::os::unix::net::UnixStream::connect(path).ok()?;
    peer_pid(&stream)
}

/// The process at the other end of a Unix socket.
pub fn peer_pid(fd: impl AsFd) -> Option<i32> {
    let cred = rustix::net::sockopt::socket_peercred(fd).ok()?;
    Some(cred.pid.as_raw_nonzero().get())
}

fn is_socket(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.file_type().is_socket())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    /// A scratch runtime folder, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("gimbal-m43-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Scratch(p)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn own_pid() -> i32 {
        i32::try_from(std::process::id()).unwrap()
    }

    #[test]
    fn a_newer_stray_mango_never_wins_over_our_compositor() {
        let s = Scratch::new("stray");
        // This test listens on the "Wayland" socket, so it is the
        // compositor: the peer of a connection to it is this process.
        let _wayland = UnixListener::bind(s.0.join("wayland-test")).unwrap();
        let ours = s.0.join(format!("mango-{}.sock", own_pid()));
        let _ours = UnixListener::bind(&ours).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        // A test copy of Mango started later: the newest socket.
        let stray = s.0.join("mango-999999.sock");
        let _stray = UnixListener::bind(&stray).unwrap();
        let modified = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        assert!(
            modified(&stray) > modified(&ours),
            "the stray is the newer one"
        );

        let pid = wayland_compositor_pid(&s.0, Path::new("wayland-test"));
        assert_eq!(pid, Some(own_pid()));
        assert_eq!(
            pick(None, Some(&s.0), pid),
            Some(ours.display().to_string())
        );
        // The full path form of WAYLAND_DISPLAY works the same.
        let full = wayland_compositor_pid(Path::new("/nonexistent"), &s.0.join("wayland-test"));
        assert_eq!(full, Some(own_pid()));
    }

    #[test]
    fn the_variable_wins_when_set() {
        let s = Scratch::new("var");
        let _ours = UnixListener::bind(s.0.join(format!("mango-{}.sock", own_pid()))).unwrap();
        assert_eq!(
            pick(
                Some("/run/user/1/mango-7.sock"),
                Some(&s.0),
                Some(own_pid())
            ),
            Some("/run/user/1/mango-7.sock".to_string())
        );
        // An empty variable counts as unset.
        assert_eq!(
            pick(Some(""), Some(&s.0), Some(own_pid())),
            Some(
                s.0.join(format!("mango-{}.sock", own_pid()))
                    .display()
                    .to_string()
            )
        );
    }

    #[test]
    fn a_compositor_that_isnt_mango_means_no_mango() {
        let s = Scratch::new("notmango");
        let _other = UnixListener::bind(s.0.join("mango-999999.sock")).unwrap();
        assert_eq!(pick(None, Some(&s.0), Some(own_pid())), None);
    }

    #[test]
    fn without_wayland_only_a_single_socket_is_taken() {
        let s = Scratch::new("nowayland");
        assert_eq!(pick(None, Some(&s.0), None), None);
        let one = s.0.join("mango-111.sock");
        let _one = UnixListener::bind(&one).unwrap();
        // A plain file with the name isn't a socket.
        std::fs::write(s.0.join("mango-222.sock"), "").unwrap();
        assert_eq!(
            pick(None, Some(&s.0), None),
            Some(one.display().to_string())
        );
        let _two = UnixListener::bind(s.0.join("mango-333.sock")).unwrap();
        assert_eq!(pick(None, Some(&s.0), None), None);
        assert_eq!(pick(None, None, None), None);
    }

    #[test]
    fn no_wayland_socket_means_no_compositor() {
        let s = Scratch::new("nosock");
        assert_eq!(wayland_compositor_pid(&s.0, Path::new("wayland-9")), None);
    }
}
