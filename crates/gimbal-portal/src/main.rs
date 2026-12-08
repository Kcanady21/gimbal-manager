// SPDX-License-Identifier: GPL-3.0-or-later
//! gimbal-portal: Gimbal's backend for xdg-desktop-portal's Background portal
//! (gimbal-manager-prompts/M23-background-portal.md). A user service on the
//! session bus, started by D-Bus when the portal first needs it.
//!
//! - **`GetAppState`:** which apps have windows, from Mango's client list
//!   (`mmsg get all-clients`): running (1), the focused one active (2);
//!   apps not listed are in the background. A Flatpak app's window counts
//!   under its Flatpak id too, found from the window's process.
//! - **`RunningApplicationsChanged`:** when that list changes (checked
//!   every few seconds while running).
//! - **`NotifyBackground`:** a notification "X is running in the
//!   background" with **Let it run** and **Stop it**. The answer goes back
//!   to the portal: 1 allow, 0 forbid (the portal stops the app), 2 this
//!   time only (dismissed). The notification stays until answered.
//!
//! The portal itself handles an app's request to run in the background or
//! start at login (it writes the autostart file); Gimbal Manager's Startup
//! apps and Privacy pages show and change the results.
//!
//! For tests: `GIMBAL_PORTAL_MMSG` (the `mmsg` to run), `GIMBAL_PORTAL_PROC`
//! (in place of `/proc`), `GIMBAL_PORTAL_POLL_MS` and `GIMBAL_PORTAL_IDLE_S`.

#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gio::prelude::*;
use gm_core::background as bg;

const NAME: &str = "org.freedesktop.impl.portal.desktop.gimbal-manager";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.impl.portal.Background";

const XML: &str = r#"<node>
  <interface name="org.freedesktop.impl.portal.Background">
    <method name="GetAppState">
      <arg type="a{sv}" name="apps" direction="out"/>
    </method>
    <method name="NotifyBackground">
      <arg type="o" name="handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="name" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="EnableAutostart">
      <arg type="s" name="app_id" direction="in"/>
      <arg type="b" name="enable" direction="in"/>
      <arg type="as" name="commandline" direction="in"/>
      <arg type="u" name="flags" direction="in"/>
      <arg type="b" name="result" direction="out"/>
    </method>
    <signal name="RunningApplicationsChanged"/>
  </interface>
</node>"#;

const REQUEST_XML: &str = r#"<node>
  <interface name="org.freedesktop.impl.portal.Request">
    <method name="Close"/>
  </interface>
</node>"#;

const NOTIFY_NAME: &str = "org.freedesktop.Notifications";
const NOTIFY_PATH: &str = "/org/freedesktop/Notifications";

/// A question on screen: its call, and the Request object the portal may
/// close it through.
struct Pending {
    invocation: gio::DBusMethodInvocation,
    request: Option<gio::RegistrationId>,
}

struct Portal {
    bus: gio::DBusConnection,
    request_info: gio::DBusInterfaceInfo,
    last: RefCell<Vec<(String, u32)>>,
    pending: RefCell<HashMap<u32, Pending>>,
    idle_generation: Cell<u64>,
    main_loop: glib::MainLoop,
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// Mango's IPC socket: `MANGO_INSTANCE_SIGNATURE`, else the newest
/// `mango-*.sock` (a D-Bus-started service doesn't get the variable; as
/// gm-system's `keyboard::mango_socket`).
fn mango_socket() -> Option<String> {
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

/// The apps with windows now.
fn app_states() -> Vec<(String, u32)> {
    let mmsg = std::env::var("GIMBAL_PORTAL_MMSG").unwrap_or_else(|_| "mmsg".into());
    let mut cmd = std::process::Command::new(mmsg);
    if let Some(sock) = mango_socket() {
        cmd.env("MANGO_INSTANCE_SIGNATURE", sock);
    }
    let Ok(out) = cmd
        .args(["get", "all-clients"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    bg::app_states_with(&String::from_utf8_lossy(&out.stdout), flatpak_id)
}

/// The Flatpak app a window's process belongs to: its systemd scope, or the
/// sandbox's `/.flatpak-info` (the portal asks by Flatpak id, which a
/// window's own app id may not match).
fn flatpak_id(pid: u32) -> Option<String> {
    let proc = std::env::var("GIMBAL_PORTAL_PROC").unwrap_or_else(|_| "/proc".into());
    let dir = std::path::Path::new(&proc).join(pid.to_string());
    std::fs::read_to_string(dir.join("cgroup"))
        .ok()
        .and_then(|t| bg::flatpak_id_from_cgroup(&t))
        .or_else(|| {
            std::fs::read_to_string(dir.join("root").join(".flatpak-info"))
                .ok()
                .and_then(|t| bg::flatpak_id_from_info(&t))
        })
}

fn states_variant(states: &[(String, u32)]) -> glib::Variant {
    let dict = glib::VariantDict::new(None);
    for (id, s) in states {
        dict.insert_value(id, &s.to_variant());
    }
    // A tuple of the dict itself (a Rust tuple of a Variant would box it as
    // `v`; caught by the tests).
    glib::Variant::tuple_from_iter([dict.end()])
}

fn results(result: u32) -> glib::Variant {
    let dict = glib::VariantDict::new(None);
    dict.insert_value("result", &result.to_variant());
    glib::Variant::tuple_from_iter([0u32.to_variant(), dict.end()])
}

impl Portal {
    /// Something happened: an idle exit waiting is out of date.
    fn touch(self: &Rc<Self>) {
        self.idle_generation.set(self.idle_generation.get() + 1);
        let generation = self.idle_generation.get();
        let p = self.clone();
        glib::timeout_add_seconds_local_once(
            env_u64("GIMBAL_PORTAL_IDLE_S", 300) as u32,
            move || {
                if p.idle_generation.get() == generation && p.pending.borrow().is_empty() {
                    p.main_loop.quit();
                }
            },
        );
    }

    /// The list of apps with windows changed: tell the portal.
    fn check_changes(self: &Rc<Self>) {
        let now = app_states();
        if *self.last.borrow() != now {
            self.last.replace(now);
            let _ = self
                .bus
                .emit_signal(None, PATH, IFACE, "RunningApplicationsChanged", None);
        }
    }

    /// Answers a question: the notification's action, or none.
    fn answer(self: &Rc<Self>, id: u32, action: Option<&str>) {
        let Some(p) = self.pending.borrow_mut().remove(&id) else {
            return;
        };
        if let Some(r) = p.request {
            let _ = self.bus.unregister_object(r);
        }
        p.invocation
            .return_value(Some(&results(bg::result(action))));
        self.touch();
    }

    async fn notify(
        self: Rc<Self>,
        invocation: gio::DBusMethodInvocation,
        handle: String,
        app_id: String,
        name: String,
    ) {
        let (summary, body) = bg::notification(&name, &app_id);
        let mut actions: Vec<String> = Vec::new();
        for (k, label) in bg::ACTIONS {
            actions.push(k.into());
            actions.push(label.into());
        }
        let hints = glib::VariantDict::new(None);
        hints.insert_value(
            "desktop-entry",
            &"io.github.kcanady21.GimbalManager".to_variant(),
        );
        hints.insert_value("urgency", &1u8.to_variant());
        // Built item by item: a Variant inside a Rust tuple would be boxed
        // as `v` (the hints), and the call wouldn't match `Notify`.
        let args = glib::Variant::tuple_from_iter([
            "Gimbal Manager".to_variant(),
            0u32.to_variant(),
            app_id.to_variant(),
            summary.to_variant(),
            body.to_variant(),
            actions.to_variant(),
            hints.end(),
            // Stays until answered (Noctalia keeps it: "persistence").
            0i32.to_variant(),
        ]);
        let reply = self
            .bus
            .call_future(
                Some(NOTIFY_NAME),
                NOTIFY_PATH,
                NOTIFY_NAME,
                "Notify",
                Some(&args),
                Some(glib::VariantTy::new("(u)").unwrap()),
                gio::DBusCallFlags::NONE,
                -1,
            )
            .await;
        let id = match reply.ok().and_then(|v| v.child_value(0).get::<u32>()) {
            Some(id) => id,
            None => {
                // No notification server: this time only, never a stop.
                invocation.return_value(Some(&results(bg::ALLOW_ONCE)));
                self.touch();
                return;
            }
        };
        // The portal may close the question (the app went away).
        let p = self.clone();
        let request = self
            .bus
            .register_object(&handle, &self.request_info)
            .method_call(move |conn, _, _, _, _, _, inv| {
                conn.call(
                    Some(NOTIFY_NAME),
                    NOTIFY_PATH,
                    NOTIFY_NAME,
                    "CloseNotification",
                    Some(&(id,).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    -1,
                    gio::Cancellable::NONE,
                    |_| {},
                );
                inv.return_value(None);
                p.answer(id, None);
            })
            .build()
            .ok();
        self.pending.borrow_mut().insert(
            id,
            Pending {
                invocation,
                request,
            },
        );
    }
}

fn main() -> glib::ExitCode {
    let bus = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("gimbal-portal: no session bus: {e}");
            return glib::ExitCode::FAILURE;
        }
    };
    let node = gio::DBusNodeInfo::for_xml(XML).expect("interface XML");
    let interface = node.lookup_interface(IFACE).expect("interface");
    let request_node = gio::DBusNodeInfo::for_xml(REQUEST_XML).expect("request XML");
    let request_info = request_node
        .lookup_interface("org.freedesktop.impl.portal.Request")
        .expect("request interface");
    let portal = Rc::new(Portal {
        bus: bus.clone(),
        request_info,
        last: RefCell::new(app_states()),
        pending: RefCell::default(),
        idle_generation: Cell::new(0),
        main_loop: glib::MainLoop::new(None, false),
    });

    // The person's answers.
    let p = portal.clone();
    let _actions = bus.subscribe_to_signal(
        Some(NOTIFY_NAME),
        Some(NOTIFY_NAME),
        Some("ActionInvoked"),
        Some(NOTIFY_PATH),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let params = signal.parameters;
            if let (Some(id), Some(key)) = (
                params.child_value(0).get::<u32>(),
                params.child_value(1).get::<String>(),
            ) {
                p.answer(id, Some(&key));
            }
        },
    );
    let p = portal.clone();
    let _closed = bus.subscribe_to_signal(
        Some(NOTIFY_NAME),
        Some(NOTIFY_NAME),
        Some("NotificationClosed"),
        Some(NOTIFY_PATH),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some(id) = signal.parameters.child_value(0).get::<u32>() {
                p.answer(id, None);
            }
        },
    );

    let p = portal.clone();
    let registration = bus
        .register_object(PATH, &interface)
        .method_call(move |_, _, _, _, method, params, invocation| {
            p.touch();
            match method {
                "GetAppState" => {
                    let now = app_states();
                    invocation.return_value(Some(&states_variant(&now)));
                    p.last.replace(now);
                }
                "NotifyBackground" => {
                    let handle = params.child_value(0).str().unwrap_or_default().to_string();
                    let app_id = params.child_value(1).str().unwrap_or_default().to_string();
                    let name = params.child_value(2).str().unwrap_or_default().to_string();
                    glib::spawn_future_local(p.clone().notify(invocation, handle, app_id, name));
                }
                // No longer called by the portal (it writes autostart files
                // itself); say no rather than pretend.
                "EnableAutostart" => invocation.return_value(Some(&(false,).to_variant())),
                other => invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.UnknownMethod",
                    &format!("no method {other}"),
                ),
            }
        })
        .build();
    if let Err(e) = registration {
        eprintln!("gimbal-portal: couldn't export the portal: {e}");
        return glib::ExitCode::FAILURE;
    }

    let p = portal.clone();
    let _owner = gio::bus_own_name_on_connection(
        &bus,
        NAME,
        gio::BusNameOwnerFlags::NONE,
        |_, _| {},
        move |_, name| {
            eprintln!("gimbal-portal: lost the bus name {name}");
            p.main_loop.quit();
        },
    );

    let p = portal.clone();
    glib::timeout_add_local(
        Duration::from_millis(env_u64("GIMBAL_PORTAL_POLL_MS", 5000)),
        move || {
            p.check_changes();
            glib::ControlFlow::Continue
        },
    );
    portal.touch();
    portal.main_loop.run();
    glib::ExitCode::SUCCESS
}
