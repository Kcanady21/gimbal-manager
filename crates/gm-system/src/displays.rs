// SPDX-License-Identifier: GPL-3.0-or-later
//! The screens, through Mango's `wlr-output-management` (M2): a Wayland
//! connection of its own, read on a thread of its own, whose updates reach
//! the main loop over a channel; test, apply and go back; saving the layout
//! to `~/.config/mango/monitors.conf`; mirroring through Gimbal's
//! `gimbal-mirror` user service. `Displays::fake` stands in for tests.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gm_core::displays::{CustomResolutions, Mirror, Mode, MonitorsFile, Screen};
use wayland_client::backend::ObjectId;
use wayland_client::protocol::wl_output::Transform;
use wayland_client::protocol::wl_registry;
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, event_created_child,
};
use wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_configuration_head_v1::{self, ZwlrOutputConfigurationHeadV1},
    zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
    zwlr_output_head_v1::{self, AdaptiveSyncState, ZwlrOutputHeadV1},
    zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
    zwlr_output_mode_v1::{self, ZwlrOutputModeV1},
};

/// Why a layout wasn't applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// The compositor said no (a mode or scale it can't do).
    Refused,
    /// The screens changed while asking (one plugged in or out).
    Changed,
    /// No answer, or the connection is gone.
    NoAnswer,
}

impl ApplyError {
    pub fn message(&self) -> &'static str {
        match self {
            ApplyError::Refused => "These screens can't use those settings together.",
            ApplyError::Changed => "The screens changed meanwhile. Try again.",
            ApplyError::NoAnswer => "The desktop didn't answer. Try again.",
        }
    }
}

enum Outcome {
    Done,
    Failed,
    Cancelled,
}

enum Event {
    Changed(Vec<Screen>),
    Result(u32, Outcome),
}

struct Head {
    proxy: ZwlrOutputHeadV1,
    screen: Screen,
    current_mode: Option<ObjectId>,
}

#[derive(Default)]
struct Shared {
    manager: Option<ZwlrOutputManagerV1>,
    version: u32,
    serial: u32,
    heads: Vec<Head>,
    /// Each mode object: its head, itself, and what it says.
    modes: HashMap<ObjectId, (ObjectId, ZwlrOutputModeV1, Mode)>,
}

impl Shared {
    fn snapshot(&self) -> Vec<Screen> {
        self.heads
            .iter()
            .map(|h| {
                let mut s = h.screen.clone();
                let mut modes: Vec<(ObjectId, Mode)> = self
                    .modes
                    .iter()
                    .filter(|(_, (head, _, _))| *head == h.proxy.id())
                    .map(|(id, (_, _, m))| (id.clone(), *m))
                    .collect();
                modes.sort_by_key(|(_, m)| {
                    std::cmp::Reverse((i64::from(m.width) * i64::from(m.height), m.refresh_mhz))
                });
                s.current = if s.enabled {
                    h.current_mode
                        .as_ref()
                        .and_then(|c| modes.iter().find(|(id, _)| id == c))
                        .map(|(_, m)| (m.width, m.height, m.refresh_mhz))
                } else {
                    None
                };
                s.modes = modes.into_iter().map(|(_, m)| m).collect();
                s.vrr_supported = self.version >= 4;
                s
            })
            .collect()
    }

    fn head_mut(&mut self, id: &ObjectId) -> Option<&mut Head> {
        self.heads.iter_mut().find(|h| h.proxy.id() == *id)
    }
}

struct State {
    shared: Arc<Mutex<Shared>>,
    tx: async_channel::Sender<Event>,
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
            && interface == ZwlrOutputManagerV1::interface().name
        {
            let v = version.min(4);
            let m = registry.bind::<ZwlrOutputManagerV1, _, _>(name, v, qh, ());
            let mut s = state.shared.lock().unwrap();
            s.manager = Some(m);
            s.version = v;
        }
    }
}

impl Dispatch<ZwlrOutputManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputManagerV1,
        event: zwlr_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut s = state.shared.lock().unwrap();
        match event {
            zwlr_output_manager_v1::Event::Head { head } => s.heads.push(Head {
                proxy: head,
                screen: Screen::new(""),
                current_mode: None,
            }),
            zwlr_output_manager_v1::Event::Done { serial } => {
                s.serial = serial;
                let snap = s.snapshot();
                let _ = state.tx.send_blocking(Event::Changed(snap));
            }
            zwlr_output_manager_v1::Event::Finished => {
                s.manager = None;
            }
            _ => {}
        }
    }

    event_created_child!(State, ZwlrOutputManagerV1, [
        zwlr_output_manager_v1::EVT_HEAD_OPCODE => (ZwlrOutputHeadV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputHeadV1, ()> for State {
    fn event(
        state: &mut Self,
        head: &ZwlrOutputHeadV1,
        event: zwlr_output_head_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_output_head_v1::Event as E;
        let mut s = state.shared.lock().unwrap();
        let id = head.id();
        if let E::Mode { mode } = event {
            let mid = mode.id();
            s.modes.insert(
                mid,
                (
                    id,
                    mode,
                    Mode {
                        width: 0,
                        height: 0,
                        refresh_mhz: 0,
                        preferred: false,
                    },
                ),
            );
            return;
        }
        if let E::Finished = event {
            s.heads.retain(|h| h.proxy.id() != id);
            s.modes.retain(|_, (h, _, _)| *h != id);
            head.release();
            return;
        }
        let Some(h) = s.head_mut(&id) else {
            return;
        };
        match event {
            E::Name { name } => h.screen.connector = name,
            E::Make { make } => h.screen.make = make,
            E::Model { model } => h.screen.model = model,
            E::SerialNumber { serial_number } => h.screen.serial = serial_number,
            E::Enabled { enabled } => h.screen.enabled = enabled != 0,
            E::CurrentMode { mode } => h.current_mode = Some(mode.id()),
            E::Position { x, y } => {
                h.screen.x = x;
                h.screen.y = y;
            }
            E::Transform { transform } => {
                h.screen.transform = match transform {
                    WEnum::Value(t) => u32::from(t) as u8,
                    WEnum::Unknown(t) => t as u8,
                }
            }
            E::Scale { scale } => h.screen.scale = scale,
            E::AdaptiveSync { state } => {
                h.screen.vrr = matches!(state, WEnum::Value(AdaptiveSyncState::Enabled))
            }
            _ => {}
        }
    }

    event_created_child!(State, ZwlrOutputHeadV1, [
        zwlr_output_head_v1::EVT_MODE_OPCODE => (ZwlrOutputModeV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputModeV1, ()> for State {
    fn event(
        state: &mut Self,
        mode: &ZwlrOutputModeV1,
        event: zwlr_output_mode_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_output_mode_v1::Event as E;
        let mut s = state.shared.lock().unwrap();
        let id = mode.id();
        if let E::Finished = event {
            s.modes.remove(&id);
            mode.release();
            return;
        }
        let Some((_, _, m)) = s.modes.get_mut(&id) else {
            return;
        };
        match event {
            E::Size { width, height } => {
                m.width = width;
                m.height = height;
            }
            E::Refresh { refresh } => m.refresh_mhz = refresh,
            E::Preferred => m.preferred = true,
            _ => {}
        }
    }
}

impl Dispatch<ZwlrOutputConfigurationV1, u32> for State {
    fn event(
        state: &mut Self,
        config: &ZwlrOutputConfigurationV1,
        event: zwlr_output_configuration_v1::Event,
        token: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_output_configuration_v1::Event as E;
        let outcome = match event {
            E::Succeeded => Outcome::Done,
            E::Failed => Outcome::Failed,
            E::Cancelled => Outcome::Cancelled,
            _ => return,
        };
        config.destroy();
        let _ = state.tx.send_blocking(Event::Result(*token, outcome));
    }
}

impl Dispatch<ZwlrOutputConfigurationHeadV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwlrOutputConfigurationHeadV1,
        _: zwlr_output_configuration_head_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

struct Real {
    conn: Connection,
    qh: QueueHandle<State>,
    shared: Arc<Mutex<Shared>>,
}

struct Inner {
    real: Option<Real>,
    screens: RefCell<Vec<Screen>>,
    on_change: RefCell<Vec<Box<dyn Fn()>>>,
    waiters: RefCell<HashMap<u32, async_channel::Sender<Outcome>>>,
    next: Cell<u32>,
    /// The fake's answer to the next test or apply.
    fake_refuse: Cell<bool>,
    fake_mirror: Cell<bool>,
}

/// The screens and their settings. Clones share one connection.
#[derive(Clone)]
pub struct Displays(Rc<Inner>);

impl Displays {
    /// Connects to the desktop. `None` when it doesn't offer
    /// `wlr-output-management` (DS11).
    pub fn connect() -> Option<Displays> {
        let conn = Connection::connect_to_env().ok()?;
        let mut queue: EventQueue<State> = conn.new_event_queue();
        let qh = queue.handle();
        let shared: Arc<Mutex<Shared>> = Arc::default();
        let (tx, rx) = async_channel::unbounded();
        let mut state = State {
            shared: shared.clone(),
            tx,
        };
        let _registry = conn.display().get_registry(&qh, ());
        queue.roundtrip(&mut state).ok()?;
        shared.lock().unwrap().manager.as_ref()?;
        // The heads, their modes and the first `done`.
        queue.roundtrip(&mut state).ok()?;
        let first = shared.lock().unwrap().snapshot();
        // The initial `done` is already in the channel; drain it.
        while rx.try_recv().is_ok() {}
        let inner = Rc::new(Inner {
            real: Some(Real { conn, qh, shared }),
            screens: RefCell::new(first),
            on_change: RefCell::default(),
            waiters: RefCell::default(),
            next: Cell::new(1),
            fake_refuse: Cell::new(false),
            fake_mirror: Cell::new(false),
        });
        std::thread::spawn(move || {
            let _registry = _registry;
            while queue.blocking_dispatch(&mut state).is_ok() {}
        });
        let weak = Rc::downgrade(&inner);
        glib::spawn_future_local(async move {
            while let Ok(ev) = rx.recv().await {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                match ev {
                    Event::Changed(screens) => {
                        inner.screens.replace(screens);
                        for f in inner.on_change.borrow().iter() {
                            f();
                        }
                    }
                    Event::Result(token, outcome) => {
                        if let Some(w) = inner.waiters.borrow_mut().remove(&token) {
                            let _ = w.try_send(outcome);
                        }
                    }
                }
            }
        });
        Some(Displays(inner))
    }

    /// A stand-in with these screens, for tests: apply takes the layout
    /// as given unless told to refuse.
    pub fn fake(screens: Vec<Screen>) -> Displays {
        Displays(Rc::new(Inner {
            real: None,
            screens: RefCell::new(screens),
            on_change: RefCell::default(),
            waiters: RefCell::default(),
            next: Cell::new(1),
            fake_refuse: Cell::new(false),
            fake_mirror: Cell::new(true),
        }))
    }

    /// The fake refuses the next layouts (a mode the screen can't do).
    pub fn set_fake_refuse(&self, refuse: bool) {
        self.0.fake_refuse.set(refuse);
    }

    /// The fake's screens change on their own (one plugged in or out).
    pub fn fake_replace(&self, screens: Vec<Screen>) {
        self.0.screens.replace(screens);
        for f in self.0.on_change.borrow().iter() {
            f();
        }
    }

    pub fn is_fake(&self) -> bool {
        self.0.real.is_none()
    }

    /// The screens as the desktop has them now.
    pub fn screens(&self) -> Vec<Screen> {
        self.0.screens.borrow().clone()
    }

    /// Called whenever the screens change, here or elsewhere (DS8).
    pub fn on_change(&self, f: impl Fn() + 'static) {
        self.0.on_change.borrow_mut().push(Box::new(f));
    }

    /// Asks the desktop whether it can use this layout, without using it.
    pub async fn test(&self, wanted: &[Screen]) -> Result<(), ApplyError> {
        self.send(wanted, true).await
    }

    /// Uses this layout now (DS7). Nothing is saved.
    pub async fn apply(&self, wanted: &[Screen]) -> Result<(), ApplyError> {
        self.send(wanted, false).await
    }

    async fn send(&self, wanted: &[Screen], test_only: bool) -> Result<(), ApplyError> {
        // A scale of 0 or less is a protocol error that would end the
        // connection: never sent.
        if wanted
            .iter()
            .any(|w| w.enabled && (w.scale.is_nan() || w.scale <= 0.0))
        {
            return Err(ApplyError::Refused);
        }
        let Some(real) = &self.0.real else {
            if self.0.fake_refuse.get() {
                return Err(ApplyError::Refused);
            }
            if !test_only {
                self.fake_replace(wanted.to_vec());
            }
            return Ok(());
        };
        let token = self.0.next.get();
        self.0.next.set(token + 1);
        let (tx, rx) = async_channel::bounded(1);
        self.0.waiters.borrow_mut().insert(token, tx.clone());
        {
            let s = real.shared.lock().unwrap();
            let Some(manager) = s.manager.as_ref() else {
                return Err(ApplyError::NoAnswer);
            };
            let config = manager.create_configuration(s.serial, &real.qh, token);
            for h in &s.heads {
                let want = wanted.iter().find(|w| w.connector == h.screen.connector);
                let Some(w) = want.filter(|w| w.enabled) else {
                    config.disable_head(&h.proxy);
                    continue;
                };
                let ch = config.enable_head(&h.proxy, &real.qh, ());
                if let Some((width, height, refresh)) = w.current {
                    let mode = s.modes.iter().find(|(_, (head, _, m))| {
                        *head == h.proxy.id()
                            && m.width == width
                            && m.height == height
                            && (m.refresh_mhz - refresh).abs() < 10
                    });
                    match mode {
                        Some((_, (_, proxy, _))) => ch.set_mode(proxy),
                        None => ch.set_custom_mode(width, height, refresh),
                    }
                }
                ch.set_position(w.x, w.y);
                if let Ok(t) = Transform::try_from(u32::from(w.transform)) {
                    ch.set_transform(t);
                }
                ch.set_scale(w.scale);
                if s.version >= 4 {
                    ch.set_adaptive_sync(if w.vrr {
                        AdaptiveSyncState::Enabled
                    } else {
                        AdaptiveSyncState::Disabled
                    });
                }
            }
            if test_only {
                config.test();
            } else {
                config.apply();
            }
        }
        if real.conn.flush().is_err() {
            self.0.waiters.borrow_mut().remove(&token);
            return Err(ApplyError::NoAnswer);
        }
        // No answer in 10 seconds: give up waiting. (A future, so it runs on
        // the context that awaits it.)
        let answer = glib::future_with_timeout(Duration::from_secs(10), rx.recv()).await;
        self.0.waiters.borrow_mut().remove(&token);
        drop(tx);
        match answer {
            Ok(Ok(Outcome::Done)) => Ok(()),
            Ok(Ok(Outcome::Failed)) => Err(ApplyError::Refused),
            Ok(Ok(Outcome::Cancelled)) => Err(ApplyError::Changed),
            Ok(Err(_)) | Err(_) => Err(ApplyError::NoAnswer),
        }
    }

    /// Whether mirroring can be offered: Gimbal's `gimbal-mirror` user
    /// service is installed (DS6).
    pub fn mirror_available(&self) -> bool {
        if self.is_fake() {
            return self.0.fake_mirror.get();
        }
        [
            "/etc/systemd/user/gimbal-mirror.service",
            "/run/current-system/sw/share/systemd/user/gimbal-mirror.service",
        ]
        .iter()
        .any(|p| Path::new(p).exists())
    }

    pub fn set_fake_mirror(&self, available: bool) {
        self.0.fake_mirror.set(available);
    }
}

/// Where the layout and the mirror setting live; tests use a scratch folder.
#[derive(Clone, Debug)]
pub struct Paths {
    pub monitors_conf: PathBuf,
    pub mirror_json: PathBuf,
    pub custom_json: PathBuf,
}

impl Paths {
    pub fn of_user() -> Paths {
        let config = glib::user_config_dir();
        Paths {
            monitors_conf: config.join("mango").join("monitors.conf"),
            mirror_json: config.join("gimbal").join("mirror.json"),
            custom_json: config.join("gimbal").join("custom-resolutions.json"),
        }
    }

    pub fn under(dir: &Path) -> Paths {
        Paths {
            monitors_conf: dir.join("mango").join("monitors.conf"),
            mirror_json: dir.join("gimbal").join("mirror.json"),
            custom_json: dir.join("gimbal").join("custom-resolutions.json"),
        }
    }
}

fn err(what: &str, e: impl std::fmt::Display) -> String {
    format!("{what}: {e}")
}

/// Writes the layout's rules (DS9): a temp file then a rename, the previous
/// file kept as `monitors.conf.bak`. Mango reloads it by itself.
pub fn save(paths: &Paths, screens: &[Screen]) -> Result<(), String> {
    let path = &paths.monitors_conf;
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut file = MonitorsFile::parse(&old);
    file.set(screens);
    let text = file.text();
    if text == old {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| err("couldn't save the layout", e))?;
    }
    if path.exists() {
        let bak = path.with_extension("conf.bak");
        std::fs::copy(path, bak).map_err(|e| err("couldn't save the layout", e))?;
    }
    let tmp = path.with_extension("conf.tmp");
    std::fs::write(&tmp, text).map_err(|e| err("couldn't save the layout", e))?;
    std::fs::rename(&tmp, path).map_err(|e| err("couldn't save the layout", e))
}

/// The resolutions the person added (none when there's no file).
pub fn custom_resolutions(paths: &Paths) -> CustomResolutions {
    std::fs::read_to_string(&paths.custom_json)
        .map(|t| CustomResolutions::parse(&t))
        .unwrap_or_default()
}

/// Writes them whole: a temp file then a rename.
pub fn save_custom_resolutions(paths: &Paths, c: &CustomResolutions) -> Result<(), String> {
    let path = &paths.custom_json;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| err("couldn't save the resolution", e))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, c.text()).map_err(|e| err("couldn't save the resolution", e))?;
    std::fs::rename(&tmp, path).map_err(|e| err("couldn't save the resolution", e))
}

/// The mirror in use, if any.
pub fn mirror(paths: &Paths) -> Option<Mirror> {
    let text = std::fs::read_to_string(&paths.mirror_json).ok()?;
    serde_json::from_str(&text).ok()
}

/// Saves the mirror (or none) and restarts or stops the `gimbal-mirror`
/// user service. The fake only saves.
pub fn set_mirror(displays: &Displays, paths: &Paths, m: Option<&Mirror>) -> Result<(), String> {
    match m {
        Some(m) => {
            if let Some(dir) = paths.mirror_json.parent() {
                std::fs::create_dir_all(dir).map_err(|e| err("couldn't save mirroring", e))?;
            }
            let text =
                serde_json::to_string_pretty(m).map_err(|e| err("couldn't save mirroring", e))?;
            std::fs::write(&paths.mirror_json, text + "\n")
                .map_err(|e| err("couldn't save mirroring", e))?;
        }
        None => {
            let _ = std::fs::remove_file(&paths.mirror_json);
        }
    }
    if displays.is_fake() {
        return Ok(());
    }
    let verb = if m.is_some() { "restart" } else { "stop" };
    std::process::Command::new("systemctl")
        .args(["--user", verb, "gimbal-mirror.service"])
        .status()
        .map_err(|e| err("couldn't start mirroring", e))
        .and_then(|s| {
            s.success()
                .then_some(())
                .ok_or_else(|| "couldn't start mirroring".to_string())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The private headless Mango that `scripts/headless.sh` starts, and its
    /// `mmsg` (headless.sh passes both); never the desktop's own.
    fn test_mango() -> Option<(String, String)> {
        let sig = std::env::var("GIMBAL_TEST_MANGO_SIGNATURE").ok()?;
        let mmsg = std::env::var("GIMBAL_TEST_MMSG").ok()?;
        Some((sig, mmsg))
    }

    fn mmsg(t: &(String, String), args: &[&str]) {
        let _ = std::process::Command::new(&t.1)
            .args(args)
            .env("MANGO_INSTANCE_SIGNATURE", &t.0)
            .status();
    }

    fn wait_for(ctx: &glib::MainContext, mut f: impl FnMut() -> bool) -> bool {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < end {
            if f() {
                return true;
            }
            ctx.iteration(false);
            std::thread::sleep(Duration::from_millis(20));
        }
        f()
    }

    #[test]
    fn the_real_screens_are_listed_changed_and_put_back() {
        let Some(t) = test_mango() else {
            eprintln!("skipped: not under headless.sh's private Mango");
            return;
        };
        // A main context of its own, the thread's default while it runs:
        // the client's listener and timers stay with it and go with it.
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| real_screens(&t, &ctx)).unwrap();
    }

    fn real_screens(t: &(String, String), ctx: &glib::MainContext) {
        let Some(d) = Displays::connect() else {
            panic!("the private Mango offers no wlr-output-management");
        };
        let before = d.screens().len();
        assert!(before >= 1, "{:?}", d.screens());
        // A second screen, as if plugged in: the list follows (DS8).
        let changed = Rc::new(Cell::new(0));
        {
            let c = changed.clone();
            d.on_change(move || c.set(c.get() + 1));
        }
        mmsg(t, &["dispatch", "create_virtual_output"]);
        assert!(
            wait_for(ctx, || d.screens().len() == before + 1),
            "{:?}",
            d.screens()
        );
        assert!(changed.get() > 0);
        let start = d.screens();
        let second = start.last().unwrap().connector.clone();
        // Move it, scale it, turn it: applied and read back.
        let mut want = start.clone();
        {
            let first_w = want[0].logical_size().unwrap().0;
            let s = want.iter_mut().find(|s| s.connector == second).unwrap();
            s.x = first_w;
            s.y = 0;
            s.scale = 1.5;
            s.transform = 1;
        }
        ctx.block_on(d.test(&want)).unwrap();
        ctx.block_on(d.apply(&want)).unwrap();
        assert!(wait_for(ctx, || {
            d.screens()
                .iter()
                .any(|s| s.connector == second && (s.scale - 1.5).abs() < 0.01 && s.transform == 1)
        }));
        // The headless backend accepts anything the protocol allows, so a
        // refusal is covered by the UI tests' fake. A scale of 0 is refused
        // here, never sent (it would end the connection).
        let mut bad = d.screens();
        bad.iter_mut()
            .find(|s| s.connector == second)
            .unwrap()
            .scale = 0.0;
        assert_eq!(ctx.block_on(d.test(&bad)), Err(ApplyError::Refused));
        // Going back: the old layout again.
        ctx.block_on(d.apply(&start)).unwrap();
        assert!(wait_for(ctx, || {
            d.screens()
                .iter()
                .any(|s| s.connector == second && (s.scale - 1.0).abs() < 0.01 && s.transform == 0)
        }));
        // Unplugged: under the headless backend every screen is virtual,
        // so this removes them all; one is put back for the other tests.
        mmsg(t, &["dispatch", "destroy_all_virtual_output"]);
        assert!(
            wait_for(ctx, || d.screens().len() < before + 1),
            "{:?}",
            d.screens()
        );
        mmsg(t, &["dispatch", "create_virtual_output"]);
        assert!(wait_for(ctx, || !d.screens().is_empty()));
    }

    #[test]
    fn saving_writes_rules_and_keeps_a_copy() {
        let dir = std::env::temp_dir().join(format!("gm-displays-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = Paths::under(&dir);
        std::fs::create_dir_all(paths.monitors_conf.parent().unwrap()).unwrap();
        std::fs::write(&paths.monitors_conf, "# mine\n").unwrap();
        let mut s = Screen::new("DP-1");
        s.make = "LG".into();
        s.model = "U".into();
        s.current = Some((1920, 1080, 60000));
        save(&paths, std::slice::from_ref(&s)).unwrap();
        let text = std::fs::read_to_string(&paths.monitors_conf).unwrap();
        assert!(
            text.starts_with("# mine\nmonitor_rule=make:LG,model:U,"),
            "{text}"
        );
        assert_eq!(
            std::fs::read_to_string(paths.monitors_conf.with_extension("conf.bak")).unwrap(),
            "# mine\n"
        );
        // The mirror, saved and cleared (the fake runs no service).
        let d = Displays::fake(vec![s]);
        let m = Mirror {
            source: "eDP-1".into(),
            target: "DP-1".into(),
        };
        set_mirror(&d, &paths, Some(&m)).unwrap();
        assert_eq!(mirror(&paths), Some(m));
        set_mirror(&d, &paths, None).unwrap();
        assert_eq!(mirror(&paths), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
