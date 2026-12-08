// SPDX-License-Identifier: GPL-3.0-or-later
//! gimbal-portal end to end, on a private dbus-daemon (started and stopped
//! here by PID), with a stand-in `mmsg` (tests/fixtures/fake-mmsg) and a
//! stand-in notification server in this process. Nothing touches the real
//! session bus or Mango.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gio::prelude::*;

const PORTAL: &str = "org.freedesktop.impl.portal.desktop.gimbal-manager";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.impl.portal.Background";
const NOTIFY: &str = "org.freedesktop.Notifications";
const NOTIFY_PATH: &str = "/org/freedesktop/Notifications";

const NOTIFY_XML: &str = r#"<node>
  <interface name="org.freedesktop.Notifications">
    <method name="Notify">
      <arg type="s" direction="in"/><arg type="u" direction="in"/>
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="s" direction="in"/><arg type="as" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="i" direction="in"/>
      <arg type="u" direction="out"/>
    </method>
    <method name="CloseNotification"><arg type="u" direction="in"/></method>
    <signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
    <signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
  </interface>
</node>"#;

fn scratch(name: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "gimbal-portal-test-{name}-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn settle(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What the stand-in notification server saw.
#[derive(Default, Debug, Clone)]
struct Seen {
    /// (id, app icon, summary, body, actions) per Notify.
    notified: Vec<(u32, String, String, String, Vec<String>)>,
    closed: Vec<u32>,
    running_changed: u32,
}

/// Stops a child (the bus, the portal) when dropped, even if a test panics
/// before Setup is whole.
struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Setup {
    dir: PathBuf,
    bus: Guard,
    portal: Guard,
    conn: gio::DBusConnection,
    /// The stand-in notification server's connection (it owns the name, so
    /// its signals are the ones the portal listens to).
    server: gio::DBusConnection,
    seen: std::sync::Arc<std::sync::Mutex<Seen>>,
    quit: mpsc::Sender<()>,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = self.quit.send(());
        let _ = self.portal.0.kill();
        let _ = self.portal.0.wait();
        let _ = self.bus.0.kill();
        let _ = self.bus.0.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start_bus() -> (Child, String) {
    let mut bus = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon");
    let mut address = String::new();
    {
        use std::io::BufRead;
        let out = bus.stdout.as_mut().unwrap();
        std::io::BufReader::new(out)
            .read_line(&mut address)
            .unwrap();
    }
    (bus, address.trim().to_string())
}

fn connect(address: &str) -> gio::DBusConnection {
    gio::DBusConnection::for_address_sync(
        address,
        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        gio::Cancellable::NONE,
    )
    .expect("the private bus")
}

impl Setup {
    fn new(name: &str, clients: &str) -> Setup {
        let dir = scratch(name);
        std::fs::write(dir.join("clients.json"), clients).unwrap();
        // A stand-in /proc: gedit's window (pid 4601) is in its Flatpak's
        // scope, as Flatpak runs it.
        let proc = dir.join("proc").join("4601");
        std::fs::create_dir_all(&proc).unwrap();
        std::fs::write(
            proc.join("cgroup"),
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.gnome.gedit-4588.scope\n",
        )
        .unwrap();
        let (bus, address) = start_bus();
        let bus = Guard(bus);
        let conn = connect(&address);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Seen::default()));
        let (quit, quit_rx) = mpsc::channel::<()>();
        // The stand-in notification server, on a thread of its own with its
        // own main loop; it also counts the portal's RunningApplicationsChanged.
        let server = connect(&address);
        // The name, taken now (its acquired callback would need this
        // thread's main loop).
        let owned = server
            .call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&(NOTIFY, 4u32).to_variant()),
                Some(glib::VariantTy::new("(u)").unwrap()),
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .expect("RequestName");
        assert_eq!(owned.child_value(0).get::<u32>(), Some(1), "primary owner");
        let server_keep = server.clone();
        let s = seen.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let ctx = glib::MainContext::new();
            ctx.with_thread_default(|| {
                let node = gio::DBusNodeInfo::for_xml(NOTIFY_XML).unwrap();
                let info = node.lookup_interface(NOTIFY).unwrap();
                let s2 = s.clone();
                let next = std::cell::Cell::new(0u32);
                let _reg = server
                    .register_object(NOTIFY_PATH, &info)
                    .method_call(move |_, _, _, _, method, params, inv| match method {
                        "Notify" => {
                            next.set(next.get() + 1);
                            let id = next.get();
                            let actions: Vec<String> =
                                params.child_value(5).get().unwrap_or_default();
                            s2.lock().unwrap().notified.push((
                                id,
                                params.child_value(2).get().unwrap_or_default(),
                                params.child_value(3).get().unwrap_or_default(),
                                params.child_value(4).get().unwrap_or_default(),
                                actions,
                            ));
                            inv.return_value(Some(&(id,).to_variant()));
                        }
                        _ => {
                            let id: u32 = params.child_value(0).get().unwrap_or(0);
                            s2.lock().unwrap().closed.push(id);
                            inv.return_value(None);
                        }
                    })
                    .build()
                    .unwrap();
                let s3 = s.clone();
                let _sub = server.subscribe_to_signal(
                    Some(PORTAL),
                    Some(IFACE),
                    Some("RunningApplicationsChanged"),
                    Some(PATH),
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |_| s3.lock().unwrap().running_changed += 1,
                );
                let main_loop = glib::MainLoop::new(Some(&ctx), false);
                let ml = main_loop.clone();
                // A timer on this thread's own context (timeout_add_local
                // would use the global default one).
                let mut ready = Some(ready_tx);
                glib::timeout_source_new(
                    Duration::from_millis(10),
                    None,
                    glib::Priority::DEFAULT,
                    move || {
                        if let Some(tx) = ready.take() {
                            let _ = tx.send(());
                        }
                        if quit_rx.try_recv().is_ok() {
                            ml.quit();
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    },
                )
                .attach(Some(&ctx));
                main_loop.run();
            })
            .unwrap();
        });
        ready_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the stand-in notification server");
        let portal = Command::new(env!("CARGO_BIN_EXE_gimbal-portal"))
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("GIMBAL_PORTAL_MMSG", fixture("fake-mmsg"))
            .env("GIMBAL_PORTAL_TEST_CLIENTS", dir.join("clients.json"))
            .env("GIMBAL_PORTAL_PROC", dir.join("proc"))
            .env("GIMBAL_PORTAL_POLL_MS", "100")
            .env("GIMBAL_PORTAL_IDLE_S", "600")
            .env("XDG_RUNTIME_DIR", &dir)
            .env_remove("MANGO_INSTANCE_SIGNATURE")
            .spawn()
            .expect("gimbal-portal");
        let portal = Guard(portal);
        let s = Setup {
            dir,
            bus,
            portal,
            conn,
            server: server_keep,
            seen,
            quit,
        };
        settle("the portal's name", || s.app_states().is_some());
        s
    }

    fn app_states(&self) -> Option<Vec<(String, u32)>> {
        let v = self
            .conn
            .call_sync(
                Some(PORTAL),
                PATH,
                IFACE,
                "GetAppState",
                None,
                Some(glib::VariantTy::new("(a{sv})").unwrap()),
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .ok()?;
        let dict = v.child_value(0);
        let mut out: Vec<(String, u32)> = dict
            .iter()
            .filter_map(|e| {
                let k: String = e.child_value(0).get()?;
                let val: u32 = e.child_value(1).as_variant()?.get()?;
                Some((k, val))
            })
            .collect();
        out.sort();
        Some(out)
    }

    fn seen(&self) -> Seen {
        self.seen.lock().unwrap().clone()
    }

    /// Asks NotifyBackground on another thread; the answer comes back on the
    /// returned channel.
    fn notify(&self, handle: &str, app_id: &str, name: &str) -> mpsc::Receiver<(u32, Option<u32>)> {
        let (tx, rx) = mpsc::channel();
        let conn = self.conn.clone();
        let args = (
            glib::variant::ObjectPath::try_from(handle.to_string()).unwrap(),
            app_id.to_string(),
            name.to_string(),
        )
            .to_variant();
        std::thread::spawn(move || {
            let v = conn
                .call_sync(
                    Some(PORTAL),
                    PATH,
                    IFACE,
                    "NotifyBackground",
                    Some(&args),
                    Some(glib::VariantTy::new("(ua{sv})").unwrap()),
                    gio::DBusCallFlags::NONE,
                    20000,
                    gio::Cancellable::NONE,
                )
                .expect("NotifyBackground");
            let response: u32 = v.child_value(0).get().unwrap();
            let result = glib::VariantDict::new(Some(&v.child_value(1)))
                .lookup_value("result", None)
                .and_then(|r| r.get::<u32>());
            let _ = tx.send((response, result));
        });
        rx
    }

    /// The stand-in server's signal, from its own connection.
    fn emit(&self, member: &str, args: glib::Variant) {
        self.server
            .emit_signal(None, NOTIFY_PATH, NOTIFY, member, Some(&args))
            .unwrap();
        self.server.flush_sync(gio::Cancellable::NONE).unwrap();
    }

    /// The id of the n-th notification (1-based), once it's there.
    fn notified(&self, n: usize) -> (u32, String, String, String, Vec<String>) {
        settle("the notification", || self.seen().notified.len() >= n);
        self.seen().notified[n - 1].clone()
    }
}

const CLIENTS: &str = r#"{"clients":[
  {"id":4,"title":"Gimbal Manager","appid":"io.github.kcanady21.GimbalManager","is_focused":true},
  {"id":5,"title":"Moonlight","appid":"com.moonlight_stream.Moonlight","is_focused":false,"is_minimized":true},
  {"id":7,"title":"Untitled Document 1 - gedit","appid":"gedit","pid":4601,"is_focused":false}
]}"#;

#[test]
fn app_states_come_from_mango_and_changes_are_signalled() {
    let s = Setup::new("states", CLIENTS);
    assert_eq!(
        s.app_states().unwrap(),
        vec![
            ("com.moonlight_stream.Moonlight".to_string(), 1),
            ("gedit".to_string(), 1),
            ("io.github.kcanady21.GimbalManager".to_string(), 2),
            // gedit's window says "gedit"; its process is org.gnome.gedit's
            // (M25's finding): it counts under the Flatpak id too.
            ("org.gnome.gedit".to_string(), 1),
        ]
    );
    // Moonlight's and gedit's windows close: the portal hears that the list changed.
    let before = s.seen().running_changed;
    std::fs::write(
        s.dir.join("clients.json"),
        r#"{"clients":[{"appid":"io.github.kcanady21.GimbalManager","is_focused":true}]}"#,
    )
    .unwrap();
    settle("RunningApplicationsChanged", || {
        s.seen().running_changed > before
    });
    assert_eq!(
        s.app_states().unwrap(),
        vec![("io.github.kcanady21.GimbalManager".to_string(), 2)]
    );
    // Nothing changes: no more signals.
    let after = s.seen().running_changed;
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(s.seen().running_changed, after);
}

#[test]
fn the_question_and_each_answer() {
    let s = Setup::new("notify", CLIENTS);
    // Let it run.
    let rx = s.notify(
        "/org/freedesktop/portal/desktop/notify/background1",
        "com.moonlight_stream.Moonlight",
        "Moonlight",
    );
    let (id, icon, summary, body, actions) = s.notified(1);
    assert_eq!(icon, "com.moonlight_stream.Moonlight");
    assert_eq!(summary, "Moonlight is running in the background");
    assert_eq!(body, "It has no open window. Let it keep running?");
    assert_eq!(actions, vec!["allow", "Let it run", "stop", "Stop it"]);
    s.emit("ActionInvoked", (id, "allow").to_variant());
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        (0, Some(1))
    );
    // The server closes it after the action: the answer stands.
    s.emit("NotificationClosed", (id, 3u32).to_variant());
    // Stop it.
    let rx = s.notify(
        "/org/freedesktop/portal/desktop/notify/background2",
        "org.example.Chat",
        "",
    );
    let (id, _, summary, _, _) = s.notified(2);
    assert_eq!(summary, "org.example.Chat is running in the background");
    s.emit("ActionInvoked", (id, "stop").to_variant());
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        (0, Some(0))
    );
    // Dismissed: this time only.
    let rx = s.notify(
        "/org/freedesktop/portal/desktop/notify/background3",
        "org.example.Chat",
        "Chat",
    );
    let (id, ..) = s.notified(3);
    s.emit("NotificationClosed", (id, 2u32).to_variant());
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        (0, Some(2))
    );
    // The portal closes the question itself (the app went away): the
    // notification goes, and the answer is this time only.
    let handle = "/org/freedesktop/portal/desktop/notify/background4";
    let rx = s.notify(handle, "org.example.Chat", "Chat");
    let (id, ..) = s.notified(4);
    s.conn
        .call_sync(
            Some(PORTAL),
            handle,
            "org.freedesktop.impl.portal.Request",
            "Close",
            None,
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        )
        .expect("Request.Close");
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        (0, Some(2))
    );
    settle("CloseNotification", || s.seen().closed.contains(&id));
    // An answer for a question nobody asked is ignored.
    s.emit("ActionInvoked", (999u32, "stop").to_variant());
    assert!(s.app_states().is_some(), "still running");
}
