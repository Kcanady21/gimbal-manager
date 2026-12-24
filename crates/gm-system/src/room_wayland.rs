// SPDX-License-Identifier: GPL-3.0-or-later
//! The Wayland connection a room app uses (M53).
//!
//! A room does not hand its app the desktop's socket. Instead, `gimbal-room`
//! asks Mango for a security context, gives the app one listening socket with
//! the room's engine, app id and instance id, and keeps the other end of a
//! pipe open through bubblewrap's `--sync-fd`. Mango can then tell typing,
//! screen and clipboard requests from this room from every other client.
//!
//! This module only makes the context. The room view decides whether an older
//! Mango's ordinary socket is still usable, and bubblewrap gets the sync fd.

use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gm_core::rooms::{self, Mode, Rooms};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::wp::security_context::v1::client::{
    wp_security_context_manager_v1 as manager, wp_security_context_v1 as context,
};

/// The engine Mango recognizes as a Gimbal room (S1).
pub const ENGINE: &str = "io.github.kcanady21.gimbal-room";
/// The global whose presence means Mango has room support.
pub const MANAGER_INTERFACE: &str = "wp_security_context_manager_v1";

/// The listening socket and the words given to Mango. `display` is the name
/// the app will see in its own runtime folder.
#[derive(Debug, Clone)]
pub struct Socket {
    pub host: PathBuf,
    pub display: OsString,
    pub instance: String,
}

/// What the desktop offered, and what this start can use. `sync` is the write
/// end of the close pipe; it is taken out just before bubblewrap is spawned.
#[derive(Debug, Default)]
pub struct Prepared {
    pub socket: Option<Socket>,
    pub sync: Option<OwnedFd>,
    /// Keep the listener and the compositor's hangup fd alive until the app
    /// ends. Mango accepts new clients through the listener, and some
    /// compositors are less forgiving than the protocol's minimum when the
    /// creator closes these descriptors early.
    pub _listener: Option<UnixListener>,
    pub _close: Option<OwnedFd>,
    /// Mango offered the manager, even if setting the context failed.
    pub manager_offered: bool,
    /// A desktop Wayland path existed. This distinguishes an older Mango
    /// from a start with no Wayland at all.
    pub wayland_present: bool,
}

#[derive(Default)]
struct State {
    manager: Option<manager::WpSecurityContextManagerV1>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
            && interface == MANAGER_INTERFACE
        {
            state.manager = Some(registry.bind::<manager::WpSecurityContextManagerV1, _, _>(
                name,
                version.min(1),
                qh,
                (),
            ));
        }
    }
}

// Neither interface has events we need to handle. The manager and context
// are short-lived setup objects, not a window or an input device.
wayland_client::delegate_noop!(State: ignore manager::WpSecurityContextManagerV1);
wayland_client::delegate_noop!(State: ignore context::WpSecurityContextV1);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Inspection {
    present: bool,
    offered: bool,
    /// A real socket could not be inspected. Only a socket gets here; a
    /// plain file or a directory is not a Wayland display at all.
    why: Option<String>,
}

/// The desktop socket, without consuming `WAYLAND_SOCKET` (which is a
/// one-shot fd and may belong to a more privileged first connection).
pub fn desktop_socket_path(runtime: &Path) -> Option<PathBuf> {
    let display = std::env::var_os("WAYLAND_DISPLAY");
    desktop_socket_path_for(runtime, display.as_deref())
}

/// The same path calculation with an explicit `WAYLAND_DISPLAY` value. An
/// empty value counts as unset: the runtime folder itself is never a socket.
pub fn desktop_socket_path_for(runtime: &Path, display: Option<&OsStr>) -> Option<PathBuf> {
    let display = display
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| OsStr::new("wayland-0"));
    let display = PathBuf::from(display);
    if display.is_absolute() {
        Some(display)
    } else {
        Some(runtime.join(display))
    }
}

fn connect(path: &Path) -> Result<Connection, String> {
    let stream = UnixStream::connect(path).map_err(|e| e.to_string())?;
    // A plain file or a test listener must not be able to stall a room start
    // forever. Real Mango answers immediately; one second is only a guard.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    Connection::from_socket(stream).map_err(|e| e.to_string())
}

fn inspect(runtime: &Path, display: Option<&OsStr>) -> Inspection {
    let absent = || Inspection {
        present: false,
        offered: false,
        why: None,
    };
    let Some(path) = desktop_socket_path_for(runtime, display) else {
        return absent();
    };
    if !path.exists() {
        return absent();
    }
    let is_socket = std::fs::metadata(&path)
        .map(|m| {
            use std::os::unix::fs::FileTypeExt;
            m.file_type().is_socket()
        })
        .unwrap_or(false);
    if !is_socket {
        // A plain file or a directory is not a Wayland display. It must not
        // count as one: an On room would otherwise fall back to the plain
        // sockets over a leftover file (M53 r1 F1).
        return absent();
    }
    let connection = match connect(&path) {
        Ok(connection) => connection,
        Err(why) => {
            return Inspection {
                present: true,
                offered: false,
                // A real socket that cannot be inspected is not proof of an
                // older Mango: On must not silently lose its restrictions.
                why: Some(format!("couldn't inspect Mango: {why}")),
            };
        }
    };
    let mut queue: EventQueue<State> = connection.new_event_queue();
    let qh = queue.handle();
    let mut state = State::default();
    let _registry = connection.display().get_registry(&qh, ());
    if let Err(why) = queue.roundtrip(&mut state) {
        return Inspection {
            present: true,
            offered: false,
            why: Some(format!("Mango didn't answer the room question: {why}")),
        };
    }
    Inspection {
        present: true,
        offered: state.manager.is_some(),
        why: None,
    }
}

/// Whether the desktop's Mango currently offers the security-context
/// manager. This looks for the protocol, never at a version number.
pub fn manager_offered() -> bool {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else {
        return false;
    };
    let display = std::env::var_os("WAYLAND_DISPLAY");
    inspect(&runtime, display.as_deref()).offered
}

/// The same check with an explicit runtime folder, for tests and for a room
/// launcher whose environment has been scrubbed.
pub fn manager_offered_on(runtime: &Path) -> bool {
    let display = std::env::var_os("WAYLAND_DISPLAY");
    inspect(runtime, display.as_deref()).offered
}

/// The protocol check with both inputs explicit.
pub fn manager_offered_for(runtime: &Path, display: Option<&OsStr>) -> bool {
    inspect(runtime, display).offered
}

pub fn room_display(display: &OsStr) -> OsString {
    let text = display.to_string_lossy();
    if text.starts_with("wayland-") && !text.contains('/') {
        display.to_os_string()
    } else {
        // Flatpak does the same: an absolute or otherwise unusual desktop
        // name is not preserved inside the sandbox.
        "wayland-0".into()
    }
}

pub fn instance(app: &str, mode: Mode, all: &Rooms) -> String {
    let pid = std::process::id();
    match mode {
        Mode::Recording => format!("{pid}/recording/"),
        Mode::On => {
            let allowed = rooms::DESKTOP
                .iter()
                .filter(|what| all.allows(app, what))
                .copied()
                .collect::<Vec<_>>()
                .join("+");
            format!("{pid}/on/{allowed}")
        }
        Mode::Off => format!("{pid}/off/"),
    }
}

fn make_context(
    runtime: &Path,
    run: &Path,
    app: &str,
    mode: Mode,
    all: &Rooms,
    display: Option<&OsStr>,
) -> Result<(Socket, OwnedFd, UnixListener, OwnedFd), String> {
    let path =
        desktop_socket_path_for(runtime, display).ok_or("there is no desktop Wayland socket")?;
    let connection = connect(&path)?;
    let mut queue: EventQueue<State> = connection.new_event_queue();
    let qh = queue.handle();
    let mut state = State::default();
    let _registry = connection.display().get_registry(&qh, ());
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("Mango didn't answer the room question: {e}"))?;
    let manager = state
        .manager
        .clone()
        .ok_or("Mango doesn't offer the room manager")?;

    let host = run.join("wayland");
    let _ = std::fs::remove_file(&host);
    let listener =
        UnixListener::bind(&host).map_err(|e| format!("couldn't make the room socket: {e}"))?;
    let (close_read, sync) =
        std::io::pipe().map_err(|e| format!("couldn't make the room pipe: {e}"))?;
    let close_read: OwnedFd = close_read.into();
    let sync: OwnedFd = sync.into();
    let display = room_display(display.unwrap_or_else(|| OsStr::new("wayland-0")));
    let instance = instance(app, mode, all);
    let context = manager.create_listener(listener.as_fd(), close_read.as_fd(), &qh, ());
    context.set_sandbox_engine(ENGINE.to_string());
    context.set_app_id(app.to_string());
    context.set_instance_id(instance.clone());
    context.commit();
    // The compositor must have accepted the metadata before we let bubblewrap
    // start. A failed roundtrip is a real On-room failure, not a fallback.
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("Mango didn't accept the room: {e}"))?;
    Ok((
        Socket {
            host,
            display,
            instance,
        },
        sync,
        listener,
        close_read,
    ))
}

/// Prepare the room's socket. `None` in `socket` means the ordinary room
/// behaviour: an older Mango, a failed Recording setup, or no Wayland.
/// On a Mango that did offer the manager, a setup failure is returned as an
/// error so On cannot silently lose its restrictions.
pub fn prepare(
    runtime: &Path,
    run: &Path,
    app: &str,
    mode: Mode,
    all: &Rooms,
) -> Result<Prepared, String> {
    let display = std::env::var_os("WAYLAND_DISPLAY");
    prepare_for(runtime, run, app, mode, all, display.as_deref())
}

/// Prepare with an explicit display, so tests never change process-wide
/// environment variables or accidentally use Kyle's session.
pub fn prepare_for(
    runtime: &Path,
    run: &Path,
    app: &str,
    mode: Mode,
    all: &Rooms,
    display: Option<&OsStr>,
) -> Result<Prepared, String> {
    if mode == Mode::Off {
        return Ok(Prepared::default());
    }
    let inspection = inspect(runtime, display);
    let mut prepared = Prepared {
        manager_offered: inspection.offered,
        wayland_present: inspection.present,
        ..Prepared::default()
    };
    if let Some(why) = inspection.why {
        if mode != Mode::Recording {
            return Err(why);
        }
        eprintln!("gimbal-room: room Wayland: {why}; using the plain socket");
        return Ok(prepared);
    }
    if !inspection.present || !inspection.offered {
        return Ok(prepared);
    }
    match make_context(runtime, run, app, mode, all, display) {
        Ok((socket, sync, listener, close)) => {
            prepared.socket = Some(socket);
            prepared.sync = Some(sync);
            prepared._listener = Some(listener);
            prepared._close = Some(close);
            Ok(prepared)
        }
        Err(why) if mode == Mode::Recording => {
            // Recording has always started without a room view if it can't be
            // built. Keep that promise; On is the mode that must not start
            // with an unmarked socket.
            eprintln!("gimbal-room: room Wayland: {why}; using the plain socket");
            Ok(prepared)
        }
        Err(why) => Err(why),
    }
}

/// Mango's own IPC socket for a room watch. The room socket's peer is
/// `gimbal-room`, not Mango, so this must be found before that socket exists.
/// An explicitly chosen signature still wins, as it does everywhere else.
/// `runtime` is the caller's own runtime folder, not whatever this process's
/// environment says (M53 r1 F4).
pub fn desktop_mango_socket(runtime: &Path) -> Option<String> {
    let display = std::env::var_os("WAYLAND_DISPLAY");
    let signature = std::env::var(gm_core::mango::SIGNATURE_VAR).ok();
    mango_socket_for(runtime, display.as_deref(), signature.as_deref())
}

/// The input form of `desktop_mango_socket`, kept separate for tests. With no
/// explicit signature, a compositor pid is required: never guess from the
/// newest `mango-*.sock`, since a private test Mango must not win.
pub fn mango_socket_for(
    runtime: &Path,
    display: Option<&OsStr>,
    signature: Option<&str>,
) -> Option<String> {
    if let Some(signature) = signature.filter(|s| !s.is_empty()) {
        return Some(signature.to_string());
    }
    // The very same path rule as everywhere else, an empty display included.
    let path = desktop_socket_path_for(runtime, display)?;
    let stream = UnixStream::connect(path).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let pid = gm_core::mango::peer_pid(&stream)?;
    gm_core::mango::pick(None, Some(runtime), Some(pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_follow_the_desktop_rule() {
        assert_eq!(room_display(OsStr::new("wayland-2")), "wayland-2");
        assert_eq!(
            room_display(OsStr::new("/run/user/1/wayland-4")),
            "wayland-0"
        );
        assert_eq!(room_display(OsStr::new("custom")), "wayland-0");
    }

    #[test]
    fn instance_words_are_stable() {
        let mut all = Rooms::default();
        all.apply(&rooms::Change::Allow {
            app: "app".into(),
            what: rooms::CLIPBOARD.into(),
        })
        .unwrap();
        all.apply(&rooms::Change::Allow {
            app: "app".into(),
            what: rooms::TYPING.into(),
        })
        .unwrap();
        let text = instance("app", Mode::On, &all);
        assert!(text.ends_with("/on/typing+clipboard"), "{text}");
        assert!(instance("app", Mode::Recording, &all).ends_with("/recording/"));
    }
}
