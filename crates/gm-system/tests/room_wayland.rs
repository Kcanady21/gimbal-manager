// SPDX-License-Identifier: GPL-3.0-or-later
//! A small Wayland server for the room security-context tests. It implements
//! only the registry and the two security-context interfaces; no compositor,
//! input device or real desktop session is involved.

use std::ffi::OsStr;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use gm_core::rooms::{Mode, Rooms};
use gm_system::room::{self, Buses};
use gm_system::room_wayland;
use wayland_protocols::wp::security_context::v1::server::{
    wp_security_context_manager_v1 as server_manager, wp_security_context_v1 as server_context,
};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New,
    Resource,
};

struct ServerState {
    words: Arc<Mutex<Vec<(String, String, String)>>>,
    closed: mpsc::Sender<()>,
    listeners: Vec<OwnedFd>,
    fail_commit: bool,
    engine: String,
    app: String,
    instance: String,
}

impl GlobalDispatch<server_manager::WpSecurityContextManagerV1, ()> for ServerState {
    fn bind(
        _state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<server_manager::WpSecurityContextManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let _manager = data_init.init(resource, ());
    }
}

impl Dispatch<server_manager::WpSecurityContextManagerV1, ()> for ServerState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &server_manager::WpSecurityContextManagerV1,
        request: server_manager::Request,
        _data: &(),
        _handle: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let server_manager::Request::CreateListener {
            id,
            listen_fd,
            close_fd,
        } = request
        {
            let _context = data_init.init(id, ());
            if let Ok(fd) = listen_fd.try_clone() {
                state.listeners.push(fd);
            }
            if let Ok(fd) = close_fd.try_clone() {
                let closed = state.closed.clone();
                std::thread::spawn(move || {
                    let mut file = std::fs::File::from(fd);
                    let mut byte = [0u8; 1];
                    // There is no data on this pipe. EOF is the compositor's
                    // hangup notification when the last writer closes.
                    if file.read(&mut byte).is_ok() {
                        let _ = closed.send(());
                    }
                });
            }
        }
    }
}

impl Dispatch<server_context::WpSecurityContextV1, ()> for ServerState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &server_context::WpSecurityContextV1,
        request: server_context::Request,
        _data: &(),
        _handle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            server_context::Request::SetSandboxEngine { name } => state.engine = name,
            server_context::Request::SetAppId { app_id } => state.app = app_id,
            server_context::Request::SetInstanceId { instance_id } => state.instance = instance_id,
            server_context::Request::Commit => {
                state.words.lock().unwrap().push((
                    state.engine.clone(),
                    state.app.clone(),
                    state.instance.clone(),
                ));
                if state.fail_commit {
                    resource.post_error(3u32, "test refusal");
                }
            }
            _ => {}
        }
    }
}

struct Server {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    words: Arc<Mutex<Vec<(String, String, String)>>>,
    closed: mpsc::Receiver<()>,
}

impl Server {
    fn start(path: &Path, offer: bool, fail_commit: bool) -> Server {
        let socket = ListeningSocket::bind_absolute(path.to_path_buf()).unwrap();
        let mut display = Display::<ServerState>::new().unwrap();
        let mut handle = display.handle();
        if offer {
            handle.create_global::<ServerState, server_manager::WpSecurityContextManagerV1, ()>(
                1,
                (),
            );
        }
        let words = Arc::new(Mutex::new(Vec::new()));
        let (closed_tx, closed_rx) = mpsc::channel();
        let state = ServerState {
            words: words.clone(),
            closed: closed_tx,
            listeners: Vec::new(),
            fail_commit,
            engine: String::new(),
            app: String::new(),
            instance: String::new(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut state = state;
            while !stop_thread.load(Ordering::Relaxed) {
                while let Ok(Some(stream)) = socket.accept() {
                    let _ = handle.insert_client(stream, Arc::new(()));
                }
                let _ = display.dispatch_clients(&mut state);
                let _ = display.flush_clients();
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        Server {
            stop,
            thread: Some(thread),
            words,
            closed: closed_rx,
        }
    }

    fn words(&self) -> Vec<(String, String, String)> {
        self.words.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let path = PathBuf::from(format!("/tmp/gmr-wayland-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("run")).unwrap();
        std::fs::create_dir_all(path.join("start")).unwrap();
        std::fs::create_dir_all(path.join("home")).unwrap();
        Scratch(path)
    }

    fn runtime(&self) -> PathBuf {
        self.0.join("run")
    }
    fn start(&self) -> PathBuf {
        self.0.join("start")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn context_words_and_close_pipe() {
    let scratch = Scratch::new("words");
    let server = Server::start(&scratch.runtime().join("wayland-0"), true, false);
    let prepared = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::On,
        &Rooms::default(),
        Some(OsStr::new("wayland-0")),
    )
    .unwrap();
    let socket = prepared.socket.clone().unwrap();
    assert_eq!(socket.host, scratch.start().join("wayland"));
    assert_eq!(socket.display, "wayland-0");
    assert!(prepared.sync.is_some());
    let words = server.words();
    assert_eq!(words.len(), 1, "{words:?}");
    assert_eq!(words[0].0, room_wayland::ENGINE);
    assert_eq!(words[0].1, "app");
    assert!(
        words[0]
            .2
            .starts_with(&format!("{}/on/", std::process::id())),
        "{}",
        words[0].2
    );
    drop(prepared.sync);
    server.closed.recv_timeout(Duration::from_secs(2)).unwrap();
}

#[test]
fn older_no_wayland_and_failed_context_follow_the_table() {
    let scratch = Scratch::new("fallback");
    let old = Server::start(&scratch.runtime().join("wayland-0"), false, false);
    let prepared = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::On,
        &Rooms::default(),
        Some(OsStr::new("wayland-0")),
    )
    .unwrap();
    assert!(!prepared.manager_offered && prepared.socket.is_none());
    assert!(prepared.wayland_present);
    drop(old);

    let missing = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::On,
        &Rooms::default(),
        Some(OsStr::new("wayland-9")),
    )
    .unwrap();
    assert!(!missing.wayland_present && missing.socket.is_none());

    let _failed = Server::start(&scratch.runtime().join("wayland-0"), true, true);
    let on = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::On,
        &Rooms::default(),
        Some(OsStr::new("wayland-0")),
    );
    assert!(on.is_err(), "On must not start without its context: {on:?}");
    let recording = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::Recording,
        &Rooms::default(),
        Some(OsStr::new("wayland-0")),
    )
    .unwrap();
    assert!(recording.manager_offered && recording.socket.is_none());
}

fn bound(view: &room::View, how: &str, from: &Path, to: &Path) -> bool {
    view.args.windows(3).any(|words| {
        words[0].to_string_lossy() == how
            && Path::new(&words[1]) == from
            && Path::new(&words[2]) == to
    })
}

fn unsets(view: &room::View, variable: &str) -> bool {
    view.args.windows(2).any(|words| {
        words[0].to_string_lossy() == "--unsetenv" && words[1].to_string_lossy() == variable
    })
}

fn has_wayland_mount(view: &room::View) -> bool {
    view.args.windows(3).any(|words| {
        let how = words[0].to_string_lossy();
        (how == "--bind" || how == "--bind-try" || how == "--ro-bind")
            && Path::new(&words[2])
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("wayland-"))
    })
}

#[test]
fn an_unanswerable_socket_fails_closed_only_for_on() {
    let scratch = Scratch::new("inspect-failure");
    let listener =
        std::os::unix::net::UnixListener::bind(scratch.runtime().join("wayland-0")).unwrap();
    let thread = std::thread::spawn(move || {
        for _ in 0..2 {
            let (stream, _) = listener.accept().unwrap();
            drop(stream);
        }
    });
    let on = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::On,
        &Rooms::default(),
        Some(OsStr::new("wayland-0")),
    );
    assert!(on.is_err(), "On must not use an uninspected socket: {on:?}");
    let recording = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::Recording,
        &Rooms::default(),
        Some(OsStr::new("wayland-0")),
    )
    .unwrap();
    assert!(recording.socket.is_none());
    thread.join().unwrap();
}

#[test]
fn view_binds_the_marked_socket_in_on_and_recording() {
    let scratch = Scratch::new("view");
    let _server = Server::start(&scratch.runtime().join("wayland-0"), true, false);
    let d = room::Dirs::at(&scratch.0);
    let on = room::view_for(
        &d,
        &Rooms::default(),
        "app",
        Mode::On,
        false,
        true,
        &scratch.start(),
        &Buses::default(),
        Some(OsStr::new("wayland-0")),
    )
    .unwrap();
    assert!(bound(
        &on,
        "--ro-bind",
        &scratch.start().join("wayland"),
        &scratch.runtime().join("wayland-0")
    ));
    assert!(!bound(
        &on,
        "--bind-try",
        &scratch.runtime().join("wayland-0"),
        &scratch.runtime().join("wayland-0")
    ));
    assert!(unsets(&on, "WAYLAND_SOCKET"));

    let recording = room::view_for(
        &d,
        &Rooms::default(),
        "app",
        Mode::Recording,
        false,
        true,
        &scratch.start(),
        &Buses::default(),
        Some(OsStr::new("wayland-0")),
    )
    .unwrap();
    assert!(bound(
        &recording,
        "--ro-bind",
        &scratch.start().join("wayland"),
        &scratch.runtime().join("wayland-0")
    ));
    assert!(unsets(&recording, "WAYLAND_SOCKET"));
}

#[test]
fn view_keeps_plain_socket_for_old_mango_but_not_without_wayland() {
    let scratch = Scratch::new("view-fallback");
    let _old = Server::start(&scratch.runtime().join("wayland-0"), false, false);
    let d = room::Dirs::at(&scratch.0);
    let old = room::view_for(
        &d,
        &Rooms::default(),
        "app",
        Mode::On,
        false,
        true,
        &scratch.start(),
        &Buses::default(),
        Some(OsStr::new("wayland-0")),
    )
    .unwrap();
    assert!(bound(
        &old,
        "--bind-try",
        &scratch.runtime().join("wayland-0"),
        &scratch.runtime().join("wayland-0")
    ));
    assert!(!bound(
        &old,
        "--ro-bind",
        &scratch.start().join("wayland"),
        &scratch.runtime().join("wayland-0")
    ));

    let missing = room::view_for(
        &d,
        &Rooms::default(),
        "app",
        Mode::On,
        false,
        true,
        &scratch.start(),
        &Buses::default(),
        Some(OsStr::new("wayland-9")),
    )
    .unwrap();
    assert!(!has_wayland_mount(&missing), "{:?}", missing.args);
}

#[test]
fn view_refuses_on_but_recording_falls_back_when_commit_fails() {
    let scratch = Scratch::new("view-failure");
    let _failed = Server::start(&scratch.runtime().join("wayland-0"), true, true);
    let d = room::Dirs::at(&scratch.0);
    let on = room::view_for(
        &d,
        &Rooms::default(),
        "app",
        Mode::On,
        false,
        true,
        &scratch.start(),
        &Buses::default(),
        Some(OsStr::new("wayland-0")),
    );
    assert!(on.is_err());
    let recording = room::view_for(
        &d,
        &Rooms::default(),
        "app",
        Mode::Recording,
        false,
        true,
        &scratch.start(),
        &Buses::default(),
        Some(OsStr::new("wayland-0")),
    )
    .unwrap();
    assert!(!bound(
        &recording,
        "--ro-bind",
        &scratch.start().join("wayland"),
        &scratch.runtime().join("wayland-0")
    ));
}

#[test]
fn a_real_room_start_closes_its_socket_pipe() {
    let scratch = Scratch::new("run");
    let server = Server::start(&scratch.runtime().join("wayland-0"), true, false);
    let _other =
        std::os::unix::net::UnixListener::bind(scratch.runtime().join("wayland-1")).unwrap();
    let source = scratch.0.join("fake-uinput");
    let target = PathBuf::from(format!("/tmp/gmr-run-uinput-{}", std::process::id()));
    std::fs::write(&source, "").unwrap();
    std::fs::write(&target, "").unwrap();
    std::fs::write(
        scratch.0.join("rooms.json"),
        r#"{"schema":1,"default":"on"}"#,
    )
    .unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_gimbal-room"))
        .args([
            "run",
            "app",
            "--",
            "sh",
            "-c",
            "echo \"display=$WAYLAND_DISPLAY\"; ls -A \"$XDG_RUNTIME_DIR\"; test -S \"$XDG_RUNTIME_DIR/wayland-0\"",
        ])
        .env("HOME", scratch.0.join("home"))
        .env("XDG_RUNTIME_DIR", scratch.runtime())
        .env("GIMBAL_ROOMS_FILE", scratch.0.join("rooms.json"))
        .env("GIMBAL_ROOM_QUIET", "1")
        .env("WAYLAND_DISPLAY", "wayland-0")
        .env("GIMBAL_ROOM_UINPUT", &source)
        .env("GIMBAL_ROOM_UINPUT_TARGET", &target)
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env_remove("DBUS_SYSTEM_BUS_ADDRESS")
        .env_remove("MANGO_INSTANCE_SIGNATURE")
        .env_remove("GIMBAL_ROOM")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    assert!(text.contains("display=wayland-0"), "{text}");
    assert!(text.contains("wayland-0"), "{text}");
    assert!(!text.contains("wayland-1"), "{text}");
    server.closed.recv_timeout(Duration::from_secs(3)).unwrap();
    let _ = std::fs::remove_file(target);
}

fn sets(view: &room::View, variable: &str, value: &str) -> bool {
    view.args.windows(3).any(|words| {
        words[0].to_string_lossy() == "--setenv"
            && words[1].to_string_lossy() == variable
            && words[2].to_string_lossy() == value
    })
}

#[test]
fn an_absolute_display_is_normalized_and_the_old_path_is_covered() {
    let scratch = Scratch::new("absolute");
    let desktop = scratch.0.join("absolute-wayland");
    let _server = Server::start(&desktop, true, false);
    let d = room::Dirs::at(&scratch.0);
    let view = room::view_for(
        &d,
        &Rooms::default(),
        "app",
        Mode::On,
        false,
        true,
        &scratch.start(),
        &Buses::default(),
        Some(desktop.as_os_str()),
    )
    .unwrap();
    assert!(bound(
        &view,
        "--ro-bind",
        &scratch.start().join("wayland"),
        &scratch.runtime().join("wayland-0")
    ));
    assert!(bound(
        &view,
        "--ro-bind-try",
        Path::new("/dev/null"),
        &desktop
    ));
    assert!(sets(&view, "WAYLAND_DISPLAY", "wayland-0"));
}

#[test]
fn mango_socket_comes_from_the_desktop_peer_not_a_stray() {
    let scratch = Scratch::new("mango-socket");
    let _server = Server::start(&scratch.runtime().join("wayland-0"), false, false);
    let pid = std::process::id();
    let own =
        std::os::unix::net::UnixListener::bind(scratch.runtime().join(format!("mango-{pid}.sock")))
            .unwrap();
    let _stray =
        std::os::unix::net::UnixListener::bind(scratch.runtime().join("mango-999999.sock"))
            .unwrap();
    assert_eq!(
        room_wayland::mango_socket_for(&scratch.runtime(), Some(OsStr::new("wayland-0")), None,),
        Some(
            own.local_addr()
                .unwrap()
                .as_pathname()
                .unwrap()
                .display()
                .to_string()
        )
    );
    assert_eq!(
        room_wayland::mango_socket_for(
            &scratch.runtime(),
            Some(OsStr::new("wayland-0")),
            Some("chosen"),
        ),
        Some("chosen".into())
    );
}

/// M53 r1 F1: an empty `WAYLAND_DISPLAY` is the unset one, not the runtime
/// folder itself. It marks the usual socket and never falls back to the
/// plain-socket behaviour.
#[test]
fn an_empty_display_is_the_usual_one() {
    let scratch = Scratch::new("empty-display");
    let _server = Server::start(&scratch.runtime().join("wayland-0"), true, false);
    let prepared = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::On,
        &Rooms::default(),
        Some(OsStr::new("")),
    )
    .unwrap();
    assert!(prepared.manager_offered);
    let socket = prepared.socket.clone().unwrap();
    assert_eq!(socket.display, "wayland-0");
    assert_eq!(socket.host, scratch.start().join("wayland"));

    let d = room::Dirs::at(&scratch.0);
    let view = room::view_for(
        &d,
        &Rooms::default(),
        "app",
        Mode::On,
        false,
        true,
        &scratch.start(),
        &Buses::default(),
        Some(OsStr::new("")),
    )
    .unwrap();
    // The marked socket at the usual path — not the plain fallback.
    assert!(bound(
        &view,
        "--ro-bind",
        &scratch.start().join("wayland"),
        &scratch.runtime().join("wayland-0")
    ));
    assert!(!bound(
        &view,
        "--bind-try",
        &scratch.runtime().join("wayland-0"),
        &scratch.runtime().join("wayland-0")
    ));
}

/// M53 r1 F1: a plain file or a directory where a display would be is not a
/// Wayland display. The room sees no Wayland at all and never fails open to
/// the plain sockets.
#[test]
fn a_plain_file_or_directory_is_not_a_display() {
    let scratch = Scratch::new("plain-file");
    std::fs::write(scratch.runtime().join("wayland-0"), "not a socket").unwrap();
    let prepared = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::On,
        &Rooms::default(),
        Some(OsStr::new("wayland-0")),
    )
    .unwrap();
    assert!(!prepared.wayland_present && prepared.socket.is_none());

    std::fs::create_dir(scratch.runtime().join("wayland-9")).unwrap();
    let prepared = room_wayland::prepare_for(
        &scratch.runtime(),
        &scratch.start(),
        "app",
        Mode::On,
        &Rooms::default(),
        Some(OsStr::new("wayland-9")),
    )
    .unwrap();
    assert!(!prepared.wayland_present && prepared.socket.is_none());

    let d = room::Dirs::at(&scratch.0);
    for display in [Some(OsStr::new("wayland-0")), Some(OsStr::new("wayland-9"))] {
        let view = room::view_for(
            &d,
            &Rooms::default(),
            "app",
            Mode::On,
            false,
            true,
            &scratch.start(),
            &Buses::default(),
            display,
        )
        .unwrap();
        assert!(!has_wayland_mount(&view), "{:?}", view.args);
    }
}

/// M53 r1 F4: in Recording, a marked socket for an absolute desktop path
/// outside the runtime folder is bound over that path itself, which
/// `--dev-bind / /` already shows — never over a new file in the real
/// runtime folder.
#[test]
fn recording_binds_an_absolute_display_in_place() {
    let scratch = Scratch::new("rec-absolute");
    let desktop = scratch.0.join("elsewhere").join("wayland-7");
    std::fs::create_dir_all(desktop.parent().unwrap()).unwrap();
    let _server = Server::start(&desktop, true, false);
    let d = room::Dirs::at(&scratch.0);
    let view = room::view_for(
        &d,
        &Rooms::default(),
        "app",
        Mode::Recording,
        false,
        true,
        &scratch.start(),
        &Buses::default(),
        Some(desktop.as_os_str()),
    )
    .unwrap();
    assert!(bound(
        &view,
        "--ro-bind",
        &scratch.start().join("wayland"),
        &desktop
    ));
    assert!(!bound(
        &view,
        "--ro-bind",
        &scratch.start().join("wayland"),
        &scratch.runtime().join("wayland-0")
    ));
    assert!(sets(
        &view,
        "WAYLAND_DISPLAY",
        &desktop.display().to_string()
    ));
    assert!(unsets(&view, "WAYLAND_SOCKET"));
}
