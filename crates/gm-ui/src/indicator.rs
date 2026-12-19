// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-manager --update-indicator` (M38, gimbal-manager-prompts/
//! M38-update-indicator.md): an update icon in the bar's tray for as long as
//! anything is waiting, gone once it's installed. No window.
//!
//! It's a StatusNotifierItem (the tray protocol Steam and Discord use), so
//! any tray shows it: Noctalia's, Waybar's, KDE's (D17). Its menu is a
//! `com.canonical.dbusmenu` with Open Library and Remind me tomorrow. All of
//! it through gio's D-Bus, no crate of its own.
//!
//! - The item exists only while something is waiting: the bus name
//!   `org.kde.StatusNotifierItem-PID-1` is owned then and released when
//!   nothing is, which takes the icon off every tray.
//! - With no tray running it waits for `org.kde.StatusNotifierWatcher` to
//!   appear (a name watch, no polling) and registers then, and again if the
//!   tray restarts.
//! - What's waiting is `weekly::waiting_from`, the Saturday notice's count.
//!   The newest Gimbal OS is asked (`git ls-remote`) once an hour; the
//!   installed `flake.lock`, the prepare's `state.json` and the weekly
//!   check's caches are watched, so an update that just finished takes the
//!   icon away at once.
//! - "Remind me tomorrow" hides it until 06:00 (`~/.cache/gimbal-manager/
//!   update-icon-hidden-until`). The Library's switch (U6) writes
//!   `~/.config/gimbal-manager/update-icon-off`; with it there this exits.
//!
//! `GIMBAL_MANAGER_FAKE_APPS=<folder>` reads the tests' stand-in folder
//! (library_page's), and `GIMBAL_INDICATOR_HOUR_S` shortens the hour.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gio::prelude::*;
use gm_core::update_icon::{self as icon, Waiting};

use crate::apps_page::Source;

const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU_IFACE: &str = "com.canonical.dbusmenu";

const OPEN_LIBRARY: i32 = 1;
const REMIND: i32 = 2;

const XML: &str = r#"<node>
  <interface name="org.kde.StatusNotifierItem">
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="WindowId" type="i" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconPixmap" type="a(iiay)" access="read"/>
    <property name="OverlayIconName" type="s" access="read"/>
    <property name="OverlayIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionIconName" type="s" access="read"/>
    <property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionMovieName" type="s" access="read"/>
    <property name="IconThemePath" type="s" access="read"/>
    <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
    <signal name="NewTitle"/>
    <signal name="NewIcon"/>
    <signal name="NewAttentionIcon"/>
    <signal name="NewOverlayIcon"/>
    <signal name="NewToolTip"/>
    <signal name="NewStatus"><arg name="status" type="s"/></signal>
  </interface>
  <interface name="com.canonical.dbusmenu">
    <property name="Version" type="u" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconThemePath" type="as" access="read"/>
    <method name="GetLayout">
      <arg name="parentId" type="i" direction="in"/>
      <arg name="recursionDepth" type="i" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="revision" type="u" direction="out"/>
      <arg name="layout" type="(ia{sv}av)" direction="out"/>
    </method>
    <method name="GetGroupProperties">
      <arg name="ids" type="ai" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="properties" type="a(ia{sv})" direction="out"/>
    </method>
    <method name="GetProperty">
      <arg name="id" type="i" direction="in"/>
      <arg name="name" type="s" direction="in"/>
      <arg name="value" type="v" direction="out"/>
    </method>
    <method name="Event">
      <arg name="id" type="i" direction="in"/>
      <arg name="eventId" type="s" direction="in"/>
      <arg name="data" type="v" direction="in"/>
      <arg name="timestamp" type="u" direction="in"/>
    </method>
    <method name="EventGroup">
      <arg name="events" type="a(isvu)" direction="in"/>
      <arg name="idErrors" type="ai" direction="out"/>
    </method>
    <method name="AboutToShow">
      <arg name="id" type="i" direction="in"/>
      <arg name="needUpdate" type="b" direction="out"/>
    </method>
    <method name="AboutToShowGroup">
      <arg name="ids" type="ai" direction="in"/>
      <arg name="updatesNeeded" type="ai" direction="out"/>
      <arg name="idErrors" type="ai" direction="out"/>
    </method>
    <signal name="ItemsPropertiesUpdated">
      <arg name="updatedProps" type="a(ia{sv})"/>
      <arg name="removedProps" type="a(ias)"/>
    </signal>
    <signal name="LayoutUpdated">
      <arg name="revision" type="u"/>
      <arg name="parent" type="i"/>
    </signal>
    <signal name="ItemActivationRequested">
      <arg name="id" type="i"/>
      <arg name="timestamp" type="u"/>
    </signal>
  </interface>
</node>"#;

fn now() -> i64 {
    glib::DateTime::now_local()
        .map(|d| d.to_unix())
        .unwrap_or(0)
}

fn hour() -> u32 {
    std::env::var("GIMBAL_INDICATOR_HOUR_S")
        .ok()
        .and_then(|t| t.parse().ok())
        .filter(|s| *s > 0)
        .unwrap_or(3600)
}

fn config_dir() -> PathBuf {
    glib::user_config_dir().join("gimbal-manager")
}

fn cache_dir() -> PathBuf {
    glib::user_cache_dir().join("gimbal-manager")
}

/// The Library's off file (U6): in the tests' stand-in folder for them,
/// never the person's own.
fn off_path(source: &Source) -> PathBuf {
    match source {
        Source::Fake(dir) => dir.join(icon::OFF_FILE),
        Source::System => config_dir().join(icon::OFF_FILE),
    }
}

/// "Remind me tomorrow"'s time, likewise.
fn hidden_path(source: &Source) -> PathBuf {
    match source {
        Source::Fake(dir) => dir.join(icon::HIDDEN_FILE),
        Source::System => cache_dir().join(icon::HIDDEN_FILE),
    }
}

/// The icon is switched off in the Library (U6).
pub fn switched_off(source: &Source) -> bool {
    off_path(source).exists()
}

/// The Library's switch (U6): writes or removes the off file, then starts
/// or stops the user service (only for the real system).
pub fn set_switched_on(source: &Source, on: bool) {
    let off = off_path(source);
    if on {
        let _ = std::fs::remove_file(&off);
    } else {
        if let Some(dir) = off.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(
            &off,
            "The update icon is off (Library). Delete this file to show it again.\n",
        );
    }
    if matches!(source, Source::System) {
        let verb = if on { "start" } else { "stop" };
        let _ = std::process::Command::new("systemctl")
            .args([
                "--user",
                "--no-block",
                verb,
                "gimbal-update-indicator.service",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

fn hidden_until(source: &Source) -> Option<i64> {
    std::fs::read_to_string(hidden_path(source))
        .ok()
        .and_then(|t| t.trim().parse().ok())
}

/// A theme icon by name, if any icon folder on the data path has it.
fn theme_has(name: &str) -> bool {
    let mut dirs = vec![glib::user_data_dir()];
    dirs.extend(glib::system_data_dirs());
    dirs.iter().any(|d| {
        let base = d.join("icons");
        let Ok(themes) = std::fs::read_dir(&base) else {
            return false;
        };
        themes.flatten().any(|theme| {
            // <theme>/<a>/<b>/<name>.svg (both "16x16/status" and
            // "symbolic/status" orders).
            let Ok(a) = std::fs::read_dir(theme.path()) else {
                return false;
            };
            a.flatten().any(|a| {
                let Ok(b) = std::fs::read_dir(a.path()) else {
                    return false;
                };
                b.flatten().any(|b| {
                    ["svg", "png"]
                        .iter()
                        .any(|ext| b.path().join(format!("{name}.{ext}")).exists())
                })
            })
        })
    })
}

/// The theme's "update available" icon, else Gimbal Manager's own.
fn pick_icon(name: &str) -> String {
    if theme_has(name) {
        name.to_string()
    } else {
        crate::APP_ID.to_string()
    }
}

struct Indicator {
    bus: gio::DBusConnection,
    source: Source,
    waiting: RefCell<Waiting>,
    /// The newest Gimbal OS from the last `git ls-remote`.
    latest: RefCell<Option<String>>,
    /// When it was last asked (unix seconds), answered or not.
    asked: Cell<i64>,
    /// A refresh that asks the network is waiting behind the running one.
    network_again: Cell<bool>,
    owner: RefCell<Option<gio::OwnerId>>,
    name: String,
    shown: Cell<bool>,
    watcher_up: Cell<bool>,
    refreshing: Cell<bool>,
    again: Cell<bool>,
    /// Bumped by each file change, so a burst of them refreshes once.
    debounce: Cell<u64>,
    icon: String,
    attention_icon: String,
    main_loop: glib::MainLoop,
}

impl Indicator {
    fn status(&self) -> &'static str {
        if self.waiting.borrow().attention() {
            "NeedsAttention"
        } else {
            "Active"
        }
    }

    fn tooltip(&self) -> glib::Variant {
        let w = self.waiting.borrow();
        let title = w.title().unwrap_or_default();
        let body = w.body().unwrap_or_default().to_string();
        let pixmaps: Vec<(i32, i32, Vec<u8>)> = Vec::new();
        (self.icon.clone(), pixmaps, title, body).to_variant()
    }

    fn property(&self, interface: &str, name: &str) -> glib::Variant {
        let no_pixmaps: Vec<(i32, i32, Vec<u8>)> = Vec::new();
        match (interface, name) {
            (ITEM_IFACE, "Category") => "SystemServices".to_variant(),
            (ITEM_IFACE, "Id") => "gimbal-updates".to_variant(),
            (ITEM_IFACE, "Title") => "Gimbal OS updates".to_variant(),
            (ITEM_IFACE, "Status") => self.status().to_variant(),
            (ITEM_IFACE, "WindowId") => 0i32.to_variant(),
            (ITEM_IFACE, "IconName") => self.icon.to_variant(),
            (ITEM_IFACE, "AttentionIconName") => self.attention_icon.to_variant(),
            (ITEM_IFACE, "OverlayIconName")
            | (ITEM_IFACE, "AttentionMovieName")
            | (ITEM_IFACE, "IconThemePath") => "".to_variant(),
            (ITEM_IFACE, "IconPixmap")
            | (ITEM_IFACE, "OverlayIconPixmap")
            | (ITEM_IFACE, "AttentionIconPixmap") => no_pixmaps.to_variant(),
            (ITEM_IFACE, "ToolTip") => self.tooltip(),
            (ITEM_IFACE, "ItemIsMenu") => false.to_variant(),
            (ITEM_IFACE, "Menu") => glib::variant::ObjectPath::try_from(MENU_PATH)
                .expect("menu path")
                .to_variant(),
            (MENU_IFACE, "Version") => 3u32.to_variant(),
            (MENU_IFACE, "TextDirection") => "ltr".to_variant(),
            (MENU_IFACE, "Status") => "normal".to_variant(),
            (MENU_IFACE, "IconThemePath") => Vec::<String>::new().to_variant(),
            _ => "".to_variant(),
        }
    }

    fn emit(&self, path: &str, interface: &str, signal: &str, params: Option<glib::Variant>) {
        if !self.shown.get() {
            return;
        }
        if let Err(e) = self
            .bus
            .emit_signal(None, path, interface, signal, params.as_ref())
        {
            eprintln!("gimbal-manager: couldn't send {signal}: {e}");
        }
    }

    /// Hand the item to the tray, if one is running.
    fn register(&self) {
        if !(self.shown.get() && self.watcher_up.get()) {
            return;
        }
        let name = self.name.clone();
        self.bus.call(
            Some(WATCHER),
            WATCHER_PATH,
            WATCHER,
            "RegisterStatusNotifierItem",
            Some(&(name.as_str(),).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            10_000,
            gio::Cancellable::NONE,
            move |r| match r {
                Ok(_) => println!("gimbal-manager: the update icon is in the tray ({name})"),
                Err(e) => eprintln!("gimbal-manager: the tray refused the update icon: {e}"),
            },
        );
    }

    fn show(self: &Rc<Self>) {
        if self.shown.get() {
            self.emit(ITEM_PATH, ITEM_IFACE, "NewToolTip", None);
            self.emit(ITEM_PATH, ITEM_IFACE, "NewIcon", None);
            self.emit(
                ITEM_PATH,
                ITEM_IFACE,
                "NewStatus",
                Some((self.status(),).to_variant()),
            );
            return;
        }
        self.shown.set(true);
        let me = self.clone();
        let lost = self.clone();
        let id = gio::bus_own_name_on_connection(
            &self.bus,
            &self.name,
            gio::BusNameOwnerFlags::NONE,
            move |_, _| me.register(),
            move |_, name| {
                if lost.shown.get() {
                    eprintln!("gimbal-manager: lost the bus name {name}");
                }
            },
        );
        self.owner.replace(Some(id));
        println!(
            "gimbal-manager: updates waiting: {}",
            self.waiting.borrow().title().unwrap_or_default()
        );
    }

    fn hide(&self) {
        if !self.shown.get() {
            return;
        }
        self.shown.set(false);
        if let Some(id) = self.owner.take() {
            gio::bus_unown_name(id);
        }
        println!("gimbal-manager: the update icon is gone");
    }

    /// Reads everything again; asks for the newest Gimbal OS when the last
    /// answer is older than an hour (or `network`).
    fn refresh(self: &Rc<Self>, network: bool) {
        if self.refreshing.get() {
            self.again.set(true);
            self.network_again.set(self.network_again.get() || network);
            return;
        }
        self.refreshing.set(true);
        let me = self.clone();
        glib::spawn_future_local(async move {
            let mut network = network;
            loop {
                me.again.set(false);
                me.network_again.set(false);
                me.refresh_once(network).await;
                if !me.again.get() {
                    break;
                }
                network = me.network_again.get();
            }
            me.refreshing.set(false);
        });
    }

    async fn refresh_once(self: &Rc<Self>, network: bool) {
        if switched_off(&self.source) {
            println!("gimbal-manager: the update icon was switched off");
            self.hide();
            self.main_loop.quit();
            return;
        }
        let current = crate::library_page::installed(&self.source);
        // The network at most once an hour (a failed ask counts too), and
        // on the hourly tick.
        let stale = now() - self.asked.get() >= i64::from(hour());
        if (network || stale)
            && let Some(cur) = current.as_ref()
        {
            self.asked.set(now());
            println!("gimbal-manager: asking for the newest Gimbal OS");
            if let crate::library_page::Latest::Known(rev) =
                crate::library_page::latest(&self.source, Some(cur)).await
            {
                self.latest.replace(Some(rev));
            }
        }
        let newer = match (self.latest.borrow().as_ref(), current.as_ref()) {
            (Some(rev), Some(cur)) if *rev != cur.rev => Some(rev.clone()),
            _ => None,
        };
        let w = crate::weekly::waiting_from(&self.source, newer).await;
        let anything = w.title().is_some();
        self.waiting.replace(w);
        let until = hidden_until(&self.source);
        if anything && !icon::hidden(now(), until) {
            self.show();
        } else {
            self.hide();
            if anything && let Some(u) = until {
                self.wake_at(u);
            }
        }
    }

    /// Look again when "Remind me tomorrow" is over.
    fn wake_at(self: &Rc<Self>, until: i64) {
        let wait = (until - now()).clamp(1, i64::from(u32::MAX)) as u32;
        let me = self.clone();
        glib::timeout_add_seconds_local_once(wait, move || me.refresh(false));
    }

    /// A watched file changed: refresh once things settle.
    fn changed(self: &Rc<Self>) {
        let n = self.debounce.get() + 1;
        self.debounce.set(n);
        let me = self.clone();
        glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
            if me.debounce.get() == n {
                me.refresh(false);
            }
        });
    }

    fn open_library(&self) {
        println!("gimbal-manager: opening the Library");
        crate::weekly::open_with("--library");
    }

    fn remind_tomorrow(self: &Rc<Self>) {
        let offset = glib::DateTime::now_local()
            .map(|d| d.utc_offset().as_seconds())
            .unwrap_or(0);
        let until = icon::remind_until(now(), offset);
        let path = hidden_path(&self.source);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, until.to_string());
        println!("gimbal-manager: the update icon is hidden until {until}");
        self.hide();
        self.wake_at(until);
    }

    fn menu_item(id: i32) -> glib::Variant {
        let label = match id {
            OPEN_LIBRARY => "Open Library",
            _ => "Remind me tomorrow",
        };
        (id, Self::item_props(label), Vec::<glib::Variant>::new()).to_variant()
    }

    fn item_props(label: &str) -> HashMap<String, glib::Variant> {
        let mut p = HashMap::new();
        p.insert("label".to_string(), label.to_variant());
        p.insert("enabled".to_string(), true.to_variant());
        p.insert("visible".to_string(), true.to_variant());
        p
    }

    fn props_of(id: i32) -> HashMap<String, glib::Variant> {
        match id {
            0 => {
                let mut p = HashMap::new();
                p.insert("children-display".to_string(), "submenu".to_variant());
                p
            }
            OPEN_LIBRARY => Self::item_props("Open Library"),
            REMIND => Self::item_props("Remind me tomorrow"),
            _ => HashMap::new(),
        }
    }

    fn layout(parent: i32) -> glib::Variant {
        let children: Vec<glib::Variant> = if parent == 0 {
            vec![Self::menu_item(OPEN_LIBRARY), Self::menu_item(REMIND)]
        } else {
            Vec::new()
        };
        let root = (parent, Self::props_of(parent), children);
        (1u32, root).to_variant()
    }

    fn clicked(self: &Rc<Self>, id: i32) {
        match id {
            OPEN_LIBRARY => self.open_library(),
            REMIND => self.remind_tomorrow(),
            _ => {}
        }
    }

    fn call(self: &Rc<Self>, method: &str, params: &glib::Variant) -> Option<glib::Variant> {
        match method {
            "Activate" | "SecondaryActivate" => {
                self.open_library();
                None
            }
            "ContextMenu" | "Scroll" => None,
            "GetLayout" => {
                let parent = params.child_value(0).get::<i32>().unwrap_or(0);
                Some(Self::layout(parent))
            }
            "GetGroupProperties" => {
                let ids = params.child_value(0).get::<Vec<i32>>().unwrap_or_default();
                let ids = if ids.is_empty() {
                    vec![0, OPEN_LIBRARY, REMIND]
                } else {
                    ids
                };
                let out: Vec<(i32, HashMap<String, glib::Variant>)> =
                    ids.into_iter().map(|id| (id, Self::props_of(id))).collect();
                Some((out,).to_variant())
            }
            "GetProperty" => {
                let id = params.child_value(0).get::<i32>().unwrap_or(0);
                let name = params.child_value(1).get::<String>().unwrap_or_default();
                let v = Self::props_of(id)
                    .remove(&name)
                    .unwrap_or_else(|| "".to_variant());
                Some((v,).to_variant())
            }
            "Event" => {
                let id = params.child_value(0).get::<i32>().unwrap_or(0);
                let event = params.child_value(1).get::<String>().unwrap_or_default();
                if event == "clicked" {
                    self.clicked(id);
                }
                None
            }
            "EventGroup" => {
                let events = params.child_value(0);
                for e in events.iter() {
                    let id = e.child_value(0).get::<i32>().unwrap_or(0);
                    if e.child_value(1).get::<String>().as_deref() == Some("clicked") {
                        self.clicked(id);
                    }
                }
                Some((Vec::<i32>::new(),).to_variant())
            }
            "AboutToShow" => Some((false,).to_variant()),
            "AboutToShowGroup" => Some((Vec::<i32>::new(), Vec::<i32>::new()).to_variant()),
            _ => None,
        }
    }
}

/// Whether a changed file's name matters.
type Pick = Box<dyn Fn(&str) -> bool>;

/// Watches a folder; `pick` says whether a changed file matters.
fn watch(
    dir: PathBuf,
    ind: &Rc<Indicator>,
    pick: impl Fn(&str) -> bool + 'static,
) -> Option<gio::FileMonitor> {
    let monitor = gio::File::for_path(&dir)
        .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .ok()?;
    let me = ind.clone();
    monitor.connect_changed(move |_, file, other, _| {
        let names = [Some(file.clone()), other.cloned()];
        let matters = names.iter().flatten().any(|f| {
            f.basename()
                .and_then(|b| b.to_str().map(&pick))
                .unwrap_or(false)
        });
        if matters {
            me.changed();
        }
    });
    Some(monitor)
}

pub fn run(_args: &[String]) -> glib::ExitCode {
    let source = crate::apps_source_from_env();
    if switched_off(&source) {
        println!("gimbal-manager: the update icon is switched off (Library)");
        return glib::ExitCode::SUCCESS;
    }
    let bus = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("gimbal-manager: no session bus: {e}");
            return glib::ExitCode::FAILURE;
        }
    };
    let node = gio::DBusNodeInfo::for_xml(XML).expect("interface XML");
    let item_iface = node.lookup_interface(ITEM_IFACE).expect("item interface");
    let menu_iface = node.lookup_interface(MENU_IFACE).expect("menu interface");
    let ind = Rc::new(Indicator {
        bus: bus.clone(),
        source,
        waiting: RefCell::default(),
        latest: RefCell::default(),
        asked: Cell::new(0),
        network_again: Cell::new(false),
        owner: RefCell::default(),
        name: format!("org.kde.StatusNotifierItem-{}-1", std::process::id()),
        shown: Cell::new(false),
        watcher_up: Cell::new(false),
        refreshing: Cell::new(false),
        again: Cell::new(false),
        debounce: Cell::new(0),
        icon: pick_icon("software-update-available-symbolic"),
        attention_icon: pick_icon("software-update-urgent-symbolic"),
        main_loop: glib::MainLoop::new(None, false),
    });

    let mut registrations = Vec::new();
    for (path, iface) in [(ITEM_PATH, &item_iface), (MENU_PATH, &menu_iface)] {
        let (m, p) = (ind.clone(), ind.clone());
        let r = bus
            .register_object(path, iface)
            .method_call(move |_, _, _, interface, method, params, invocation| {
                let reply = m.call(method, &params);
                let _ = interface;
                invocation.return_value(reply.as_ref());
            })
            .property(move |_, _, _, interface, property| p.property(interface, property))
            .build();
        match r {
            Ok(r) => registrations.push(r),
            Err(e) => {
                eprintln!("gimbal-manager: couldn't export the update icon: {e}");
                return glib::ExitCode::FAILURE;
            }
        }
    }

    // The tray: register whenever it (re)appears; no polling.
    let (up, down) = (ind.clone(), ind.clone());
    let _watch = gio::bus_watch_name_on_connection(
        &bus,
        WATCHER,
        gio::BusNameWatcherFlags::NONE,
        move |_, _, _| {
            println!("gimbal-manager: a tray is running");
            up.watcher_up.set(true);
            up.register();
        },
        move |_, _| {
            down.watcher_up.set(false);
        },
    );

    // Files that change what's waiting.
    let mut monitors = Vec::new();
    let lock = crate::library_page::lock_path(&ind.source);
    let state = crate::library_page::state_path(&ind.source);
    let dirs: Vec<(PathBuf, Pick)> = vec![
        (
            lock.parent().map(PathBuf::from).unwrap_or_default(),
            // The installed version, and (tests) the stand-in folder's counts
            // and off file. The newest version is only asked hourly.
            Box::new(|n: &str| n == "flake.lock" || n.ends_with("-waiting") || n == icon::OFF_FILE),
        ),
        (
            state.parent().map(PathBuf::from).unwrap_or_default(),
            Box::new(|n: &str| n == "state.json"),
        ),
        (cache_dir(), Box::new(|n: &str| n.ends_with(".json"))),
        (
            config_dir(),
            Box::new(|n: &str| n == icon::OFF_FILE || n == "auto-update.json"),
        ),
    ];
    for (dir, pick) in dirs {
        if let Some(m) = watch(dir, &ind, pick) {
            monitors.push(m);
        }
    }

    // Every hour: the newest Gimbal OS and everything else.
    let me = ind.clone();
    glib::timeout_add_seconds_local(hour(), move || {
        me.refresh(true);
        glib::ControlFlow::Continue
    });
    ind.refresh(true);
    ind.main_loop.run();
    drop(monitors);
    for r in registrations {
        let _ = bus.unregister_object(r);
    }
    glib::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_has_two_items_and_the_layout_types_are_dbusmenus() {
        let layout = Indicator::layout(0);
        assert_eq!(layout.type_().as_str(), "(u(ia{sv}av))");
        let root = layout.child_value(1);
        let children = root.child_value(2);
        assert_eq!(children.n_children(), 2);
        let first = children.child_value(0).as_variant().expect("boxed item");
        assert_eq!(first.child_value(0).get::<i32>(), Some(OPEN_LIBRARY));
        let label = |item: &glib::Variant| {
            item.child_value(1)
                .get::<HashMap<String, glib::Variant>>()
                .and_then(|p| p.get("label").and_then(|v| v.get::<String>()))
        };
        assert_eq!(label(&first).as_deref(), Some("Open Library"));
        let second = children.child_value(1).as_variant().expect("boxed item");
        assert_eq!(label(&second).as_deref(), Some("Remind me tomorrow"));
        // The XML parses and has both interfaces.
        let node = gio::DBusNodeInfo::for_xml(XML).unwrap();
        assert!(node.lookup_interface(ITEM_IFACE).is_some());
        assert!(node.lookup_interface(MENU_IFACE).is_some());
    }
}
