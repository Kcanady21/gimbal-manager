// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Bluetooth's link to BlueZ (gimbal-manager-prompts/
//! M5-bluetooth.md), as the user: BlueZ's D-Bus API on the system bus,
//! through GIO (BT2). BlueZ's policy lets any user call it, as Noctalia
//! does; nothing here needs root (BT8).
//!
//! - The adapters, devices and batteries come from BlueZ's object manager,
//!   read again whenever BlueZ reports a change (live, and in step with
//!   Noctalia, BT7). The page connects only while it's shown.
//! - The setters: power (clearing a soft radio block first, BT4), names,
//!   discoverable, discovery, pair, connect, disconnect, trust, block,
//!   forget.
//! - **The pairing agent (BT3, D17):** an `org.bluez.Agent1` object on this
//!   app's own bus connection, registered only while a dialog needs it
//!   ([`Bluetooth::agent`]; dropping the guard unregisters it). Pairing the
//!   app starts uses this agent without being the default; only the "find
//!   this one" dialog asks to be the default, and BlueZ gives the default
//!   back to the previous agent (Noctalia's) when it leaves (seen in the
//!   build VM, m5-logs/step0-vm-agent.log).
//!
//! Nothing is stored here: BlueZ keeps it all (D17). `Bluetooth::fake`
//! stands in for tests.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gio::prelude::*;
use gm_core::bluetooth::{self as bt, Answer, Request, State};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const AGENT_MANAGER: &str = "org.bluez.AgentManager1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const AGENT_PATH: &str = "/io/github/kcanady21/GimbalManager/BluetoothAgent";
/// Pairing and connecting wait on the person and the device.
const LONG: i32 = 120_000;

const AGENT_XML: &str = r#"<node>
  <interface name="org.bluez.Agent1">
    <method name="Release"/>
    <method name="RequestPinCode">
      <arg type="o" direction="in"/><arg type="s" direction="out"/>
    </method>
    <method name="DisplayPinCode">
      <arg type="o" direction="in"/><arg type="s" direction="in"/>
    </method>
    <method name="RequestPasskey">
      <arg type="o" direction="in"/><arg type="u" direction="out"/>
    </method>
    <method name="DisplayPasskey">
      <arg type="o" direction="in"/><arg type="u" direction="in"/><arg type="q" direction="in"/>
    </method>
    <method name="RequestConfirmation">
      <arg type="o" direction="in"/><arg type="u" direction="in"/>
    </method>
    <method name="RequestAuthorization">
      <arg type="o" direction="in"/>
    </method>
    <method name="AuthorizeService">
      <arg type="o" direction="in"/><arg type="s" direction="in"/>
    </method>
    <method name="Cancel"/>
  </interface>
</node>"#;

type Reply = Box<dyn FnOnce(Option<Answer>)>;

/// One question from BlueZ to the agent, and the way to answer it. A
/// prompt dropped without an answer is turned down, so BlueZ never waits.
pub struct Prompt {
    /// The device's object path.
    pub device: String,
    /// Its name and icon as BlueZ has them when it asks: a device pairing
    /// with this computer may not be in the page's list yet (seen in the
    /// build VM).
    pub alias: Option<String>,
    pub icon: String,
    pub request: Request,
    reply: Option<Reply>,
}

impl Prompt {
    /// The device as far as it's known: the state's entry, or what BlueZ
    /// said when it asked.
    pub fn device_in(&self, st: &State) -> bt::Device {
        st.device(&self.device)
            .cloned()
            .unwrap_or_else(|| bt::Device {
                path: self.device.clone(),
                alias: self.alias.clone().unwrap_or_default(),
                name: self.alias.clone(),
                icon: self.icon.clone(),
                ..bt::Device::default()
            })
    }
}

impl Prompt {
    pub fn answer(mut self, answer: Answer) {
        if let Some(r) = self.reply.take() {
            r(Some(answer));
        }
    }

    pub fn reject(mut self) {
        if let Some(r) = self.reply.take() {
            r(None);
        }
    }
}

impl Drop for Prompt {
    fn drop(&mut self) {
        if let Some(r) = self.reply.take() {
            r(None);
        }
    }
}

/// What the agent passes on to its dialog.
pub enum AgentEvent {
    Ask(Prompt),
    /// BlueZ gave up on the last request (the device cancelled or timed
    /// out): close its prompt.
    Cancel,
}

type Handler = Rc<dyn Fn(AgentEvent)>;

/// The registered agent.
struct AgentReg {
    handler: Handler,
    /// The real system's registration (`None` for the stand-in).
    id: Option<gio::RegistrationId>,
}

/// Keeps the agent registered; dropping it unregisters (BT3).
pub struct Agent {
    inner: Weak<Inner>,
}

impl Drop for Agent {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            stop_agent(&inner);
        }
    }
}

struct Conn {
    bus: gio::DBusConnection,
    _signals: Vec<gio::SignalSubscription>,
}

struct Inner {
    state: RefCell<State>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
    conn: RefCell<Option<Conn>>,
    fake: bool,
    calls: RefCell<Vec<String>>,
    live: Cell<bool>,
    failed: Cell<bool>,
    refreshing: Cell<bool>,
    again: Cell<bool>,
    agent: RefCell<Option<AgentReg>>,
    /// The stand-in: what pairing asks the agent.
    fake_pairing: RefCell<Option<Request>>,
}

/// BlueZ, as the page sees it.
#[derive(Clone)]
pub struct Bluetooth(Rc<Inner>);

fn inner(state: State, fake: bool) -> Rc<Inner> {
    Rc::new(Inner {
        state: RefCell::new(state),
        listeners: RefCell::default(),
        conn: RefCell::default(),
        fake,
        calls: RefCell::default(),
        live: Cell::new(fake),
        failed: Cell::new(false),
        refreshing: Cell::new(false),
        again: Cell::new(false),
        agent: RefCell::default(),
        fake_pairing: RefCell::default(),
    })
}

fn notify(inner: &Inner) {
    let listeners: Vec<Rc<dyn Fn()>> = inner.listeners.borrow().clone();
    for f in listeners {
        f();
    }
}

fn apply(inner: &Inner, state: State) {
    inner.state.replace(state);
    notify(inner);
}

/// A D-Bus error in plain words.
fn words(e: &glib::Error) -> String {
    match gio::DBusError::remote_error(e) {
        Some(name) => bt::error_words(&name).to_string(),
        None if e.matches(gio::IOErrorEnum::TimedOut) => {
            bt::error_words("AuthenticationTimeout").to_string()
        }
        None => e.message().to_string(),
    }
}

/// The radio switch, from `/sys/class/rfkill`.
fn radio() -> bt::Radio {
    let mut r = bt::Radio::default();
    let Ok(dir) = std::fs::read_dir("/sys/class/rfkill") else {
        return r;
    };
    for e in dir.flatten() {
        let p = e.path();
        let read = |f: &str| std::fs::read_to_string(p.join(f)).unwrap_or_default();
        if read("type").trim() != "bluetooth" {
            continue;
        }
        r.soft_blocked |= read("soft").trim() == "1";
        r.hard_blocked |= read("hard").trim() == "1";
    }
    r
}

fn dict_str(d: &glib::VariantDict, k: &str) -> Option<String> {
    d.lookup_value(k, None)
        .and_then(|v| v.str().map(str::to_string))
}

fn dict_bool(d: &glib::VariantDict, k: &str) -> bool {
    d.lookup_value(k, None)
        .and_then(|v| v.get::<bool>())
        .unwrap_or(false)
}

fn dict_path(d: &glib::VariantDict, k: &str) -> String {
    d.lookup_value(k, None)
        .and_then(|v| v.get::<glib::variant::ObjectPath>())
        .map(|p| p.as_str().to_string())
        .unwrap_or_default()
}

/// `GetManagedObjects`' answer (`a{oa{sa{sv}}}`) as the model.
fn read_objects(v: &glib::Variant) -> State {
    let objects = v.child_value(0);
    let mut st = State::default();
    let mut batteries: Vec<(String, u8)> = Vec::new();
    for i in 0..objects.n_children() {
        let entry = objects.child_value(i);
        let path = entry.child_value(0).str().unwrap_or_default().to_string();
        let ifaces = entry.child_value(1);
        for j in 0..ifaces.n_children() {
            let e = ifaces.child_value(j);
            let name = e.child_value(0).str().unwrap_or_default().to_string();
            let d = glib::VariantDict::new(Some(&e.child_value(1)));
            match name.as_str() {
                ADAPTER => st.adapters.push(bt::Adapter {
                    path: path.clone(),
                    address: dict_str(&d, "Address").unwrap_or_default(),
                    name: dict_str(&d, "Alias").unwrap_or_default(),
                    powered: dict_bool(&d, "Powered"),
                    discoverable: dict_bool(&d, "Discoverable"),
                }),
                DEVICE => st.devices.push(bt::Device {
                    path: path.clone(),
                    adapter: dict_path(&d, "Adapter"),
                    address: dict_str(&d, "Address").unwrap_or_default(),
                    name: dict_str(&d, "Name"),
                    alias: dict_str(&d, "Alias").unwrap_or_default(),
                    icon: dict_str(&d, "Icon").unwrap_or_default(),
                    class: d
                        .lookup_value("Class", None)
                        .and_then(|v| v.get::<u32>())
                        .unwrap_or(0),
                    paired: dict_bool(&d, "Paired"),
                    connected: dict_bool(&d, "Connected"),
                    trusted: dict_bool(&d, "Trusted"),
                    blocked: dict_bool(&d, "Blocked"),
                    battery: None,
                    uuids: d
                        .lookup_value("UUIDs", None)
                        .and_then(|v| v.get::<Vec<String>>())
                        .unwrap_or_default(),
                    rssi: d.lookup_value("RSSI", None).and_then(|v| v.get::<i16>()),
                }),
                BATTERY => {
                    if let Some(p) = d
                        .lookup_value("Percentage", None)
                        .and_then(|v| v.get::<u8>())
                    {
                        batteries.push((path.clone(), p));
                    }
                }
                _ => {}
            }
        }
    }
    for (path, p) in batteries {
        if let Some(d) = st.devices.iter_mut().find(|d| d.path == path) {
            d.battery = Some(p);
        }
    }
    st.radio = radio();
    st
}

/// Reads everything again; changes that arrive meanwhile read once more.
fn refresh(weak: &Weak<Inner>) {
    let Some(inner) = weak.upgrade() else { return };
    if inner.refreshing.replace(true) {
        inner.again.set(true);
        return;
    }
    let Some(bus) = inner.conn.borrow().as_ref().map(|c| c.bus.clone()) else {
        inner.refreshing.set(false);
        return;
    };
    let weak = weak.clone();
    glib::spawn_future_local(async move {
        loop {
            let r = bus
                .call_future(
                    Some(BLUEZ),
                    "/",
                    "org.freedesktop.DBus.ObjectManager",
                    "GetManagedObjects",
                    None,
                    None,
                    gio::DBusCallFlags::NONE,
                    10_000,
                )
                .await;
            let Some(inner) = weak.upgrade() else { return };
            match r {
                Ok(v) => {
                    inner.live.set(true);
                    inner.failed.set(false);
                    apply(&inner, read_objects(&v));
                }
                Err(_) => {
                    inner.live.set(false);
                    inner.failed.set(true);
                    apply(&inner, State::default());
                }
            }
            if !inner.again.replace(false) {
                inner.refreshing.set(false);
                return;
            }
        }
    });
}

impl Bluetooth {
    /// Connects to BlueZ on the system bus; the state arrives a moment
    /// later (`is_live`), or `has_failed` says BlueZ isn't there.
    pub fn connect() -> Bluetooth {
        let me = Bluetooth(inner(State::default(), false));
        let weak = Rc::downgrade(&me.0);
        glib::spawn_future_local(async move {
            let bus = gio::bus_get_future(gio::BusType::System).await;
            let Some(inner) = weak.upgrade() else { return };
            let Ok(bus) = bus else {
                inner.failed.set(true);
                notify(&inner);
                return;
            };
            let w = weak.clone();
            // Every signal BlueZ sends (properties, objects added and
            // removed) means "read again"; one read covers a burst.
            let changes = bus.subscribe_to_signal(
                Some(BLUEZ),
                None,
                None,
                None,
                None,
                gio::DBusSignalFlags::NONE,
                move |_| refresh(&w),
            );
            let w = weak.clone();
            // BlueZ started or stopped.
            let owner = bus.subscribe_to_signal(
                Some("org.freedesktop.DBus"),
                Some("org.freedesktop.DBus"),
                Some("NameOwnerChanged"),
                Some("/org/freedesktop/DBus"),
                Some(BLUEZ),
                gio::DBusSignalFlags::NONE,
                move |_| refresh(&w),
            );
            inner.conn.replace(Some(Conn {
                bus,
                _signals: vec![changes, owner],
            }));
            refresh(&weak);
        });
        me
    }

    /// A stand-in for tests: every call is recorded and changes the state
    /// as BlueZ would.
    pub fn fake(state: State) -> Bluetooth {
        Bluetooth(inner(state, true))
    }

    pub fn is_fake(&self) -> bool {
        self.0.fake
    }

    pub fn is_live(&self) -> bool {
        self.0.live.get()
    }

    pub fn has_failed(&self) -> bool {
        self.0.failed.get()
    }

    pub fn state(&self) -> State {
        self.0.state.borrow().clone()
    }

    pub fn on_change(&self, f: impl Fn() + 'static) {
        self.0.listeners.borrow_mut().push(Rc::new(f));
    }

    /// The stand-in's calls.
    pub fn calls(&self) -> Vec<String> {
        self.0.calls.borrow().clone()
    }

    /// Replaces the state as if BlueZ had reported it (the stand-in).
    pub fn set_state(&self, state: State) {
        apply(&self.0, state);
    }

    /// The stand-in: what pairing asks the agent next (`None`: nothing).
    pub fn set_fake_pairing(&self, request: Option<Request>) {
        self.0.fake_pairing.replace(request);
    }

    /// The stand-in: BlueZ asks the agent, as for a device pairing with
    /// this computer. Nothing happens without a registered agent.
    pub fn fake_ask(&self, device: &str, request: Request) {
        let Some(handler) = self.0.agent.borrow().as_ref().map(|a| a.handler.clone()) else {
            return;
        };
        let weak = Rc::downgrade(&self.0);
        handler(AgentEvent::Ask(Prompt {
            device: device.to_string(),
            alias: None,
            icon: String::new(),
            request,
            reply: Some(Box::new(move |a| {
                if let Some(i) = weak.upgrade() {
                    i.calls.borrow_mut().push(answer_words(&a));
                }
            })),
        }));
    }

    /// The stand-in: BlueZ cancels the request.
    pub fn fake_cancel(&self) {
        let handler = self.0.agent.borrow().as_ref().map(|a| a.handler.clone());
        if let Some(h) = handler {
            h(AgentEvent::Cancel);
        }
    }

    /// Whether an agent is registered now (for the tests).
    pub fn has_agent(&self) -> bool {
        self.0.agent.borrow().is_some()
    }

    fn record(&self, words: String, change: impl FnOnce(&mut State)) {
        self.0.calls.borrow_mut().push(words);
        let mut st = self.state();
        change(&mut st);
        apply(&self.0, st);
    }

    fn bus(&self) -> Result<gio::DBusConnection, String> {
        self.0
            .conn
            .borrow()
            .as_ref()
            .map(|c| c.bus.clone())
            .ok_or_else(|| "Bluetooth isn't running on this computer.".to_string())
    }

    async fn call(
        &self,
        path: &str,
        iface: &str,
        method: &str,
        args: Option<glib::Variant>,
        timeout: i32,
    ) -> Result<glib::Variant, String> {
        // gio asserts on a bad path and the call never answers.
        if !glib::Variant::is_object_path(path) {
            return Err(bt::error_words("DoesNotExist").to_string());
        }
        self.bus()?
            .call_future(
                Some(BLUEZ),
                path,
                iface,
                method,
                args.as_ref(),
                None,
                gio::DBusCallFlags::NONE,
                timeout,
            )
            .await
            .map_err(|e| words(&e))
    }

    async fn set(
        &self,
        path: &str,
        iface: &str,
        name: &str,
        value: glib::Variant,
    ) -> Result<(), String> {
        let args = (iface, name, value).to_variant();
        self.call(path, PROPERTIES, "Set", Some(args), 10_000)
            .await
            .map(|_| ())
    }

    fn with_device(st: &mut State, path: &str, f: impl FnOnce(&mut bt::Device)) {
        if let Some(d) = st.devices.iter_mut().find(|d| d.path == path) {
            f(d);
        }
    }

    /// Bluetooth on or off (BT4). Turning it on clears a soft radio block
    /// first (`/dev/rfkill` is the seat user's).
    pub async fn set_powered(&self, adapter: &str, on: bool) -> Result<(), String> {
        let soft = self.state().radio.soft_blocked;
        if self.is_fake() {
            if on && soft {
                self.record("rfkill unblock".into(), |s| s.radio.soft_blocked = false);
            }
            let a = adapter.to_string();
            self.record(format!("power {adapter} {}", u8::from(on)), |s| {
                if let Some(x) = s.adapters.iter_mut().find(|x| x.path == a) {
                    x.powered = on;
                }
            });
            return Ok(());
        }
        if on && soft {
            let p = gio::Subprocess::newv(
                &["rfkill".as_ref(), "unblock".as_ref(), "bluetooth".as_ref()],
                gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
            )
            .map_err(|e| e.to_string())?;
            let _ = p.wait_future().await;
            // BlueZ sees the adapter again a moment later.
            glib::timeout_future(std::time::Duration::from_millis(500)).await;
        }
        self.set(adapter, ADAPTER, "Powered", on.to_variant()).await
    }

    /// The name other devices see (the adapter's Alias).
    pub async fn set_adapter_name(&self, adapter: &str, name: &str) -> Result<(), String> {
        if self.is_fake() {
            let (a, n) = (adapter.to_string(), name.to_string());
            self.record(format!("adapter-name {adapter} {name}"), |s| {
                if let Some(x) = s.adapters.iter_mut().find(|x| x.path == a) {
                    x.name = n;
                }
            });
            return Ok(());
        }
        self.set(adapter, ADAPTER, "Alias", name.to_variant()).await
    }

    /// Discoverable for 3 minutes, or not (BT3's "find this one").
    pub async fn set_discoverable(&self, adapter: &str, on: bool) -> Result<(), String> {
        if self.is_fake() {
            let a = adapter.to_string();
            self.record(format!("discoverable {adapter} {}", u8::from(on)), |s| {
                if let Some(x) = s.adapters.iter_mut().find(|x| x.path == a) {
                    x.discoverable = on;
                }
            });
            return Ok(());
        }
        if on {
            self.set(adapter, ADAPTER, "DiscoverableTimeout", 180u32.to_variant())
                .await?;
        }
        self.set(adapter, ADAPTER, "Discoverable", on.to_variant())
            .await
    }

    /// Scanning, while "Add a device" is open. BlueZ counts each app's
    /// scan apart, so Noctalia's own scanning is untouched.
    pub async fn discover(&self, adapter: &str, on: bool) -> Result<(), String> {
        if self.is_fake() {
            self.record(format!("discover {adapter} {}", u8::from(on)), |_| {});
            return Ok(());
        }
        let method = if on {
            "StartDiscovery"
        } else {
            "StopDiscovery"
        };
        self.call(adapter, ADAPTER, method, None, 10_000)
            .await
            .map(|_| ())
    }

    /// Pairs, using this app's agent (register one first), then trusts and
    /// connects it, as a settings app does. `Ok(Some(note))`: paired, but
    /// it didn't connect (seen in the build VM with a device that offers
    /// nothing to connect to).
    pub async fn pair(&self, device: &str) -> Result<Option<String>, String> {
        if self.is_fake() {
            self.0.calls.borrow_mut().push(format!("pair {device}"));
            let request = self.0.fake_pairing.borrow().clone();
            if let Some(request) = request {
                let handler = self.0.agent.borrow().as_ref().map(|a| a.handler.clone());
                let Some(handler) = handler else {
                    return Err(bt::error_words("AuthenticationFailed").into());
                };
                let waits = request.waits();
                let (tx, rx) = async_channel::bounded::<Option<Answer>>(1);
                let weak = Rc::downgrade(&self.0);
                handler(AgentEvent::Ask(Prompt {
                    device: device.to_string(),
                    alias: None,
                    icon: String::new(),
                    request,
                    reply: Some(Box::new(move |a| {
                        if let Some(i) = weak.upgrade() {
                            i.calls.borrow_mut().push(answer_words(&a));
                        }
                        let _ = tx.try_send(a);
                    })),
                }));
                if waits {
                    match rx.recv().await {
                        Ok(Some(Answer::No)) | Ok(None) | Err(_) => {
                            return Err(bt::error_words("AuthenticationRejected").into());
                        }
                        Ok(Some(_)) => {}
                    }
                }
            }
            let d = device.to_string();
            self.record(format!("paired {device}"), |s| {
                Bluetooth::with_device(s, &d, |x| {
                    x.paired = true;
                    x.trusted = true;
                    x.connected = true;
                    x.rssi = None;
                });
            });
            return Ok(None);
        }
        self.call(device, DEVICE, "Pair", None, LONG).await?;
        let _ = self.set(device, DEVICE, "Trusted", true.to_variant()).await;
        Ok(self
            .call(device, DEVICE, "Connect", None, LONG)
            .await
            .err()
            .map(|e| format!("Paired, but it didn't connect: {e}")))
    }

    /// Stops a pairing in progress.
    pub async fn cancel_pairing(&self, device: &str) -> Result<(), String> {
        if self.is_fake() {
            self.0
                .calls
                .borrow_mut()
                .push(format!("cancel-pairing {device}"));
            return Ok(());
        }
        self.call(device, DEVICE, "CancelPairing", None, 10_000)
            .await
            .map(|_| ())
    }

    pub async fn set_connected(&self, device: &str, on: bool) -> Result<(), String> {
        if self.is_fake() {
            let d = device.to_string();
            let word = if on { "connect" } else { "disconnect" };
            self.record(format!("{word} {device}"), |s| {
                Bluetooth::with_device(s, &d, |x| x.connected = on);
            });
            return Ok(());
        }
        let method = if on { "Connect" } else { "Disconnect" };
        self.call(device, DEVICE, method, None, LONG)
            .await
            .map(|_| ())
    }

    /// "Connect automatically" (BlueZ's Trusted).
    pub async fn set_trusted(&self, device: &str, on: bool) -> Result<(), String> {
        if self.is_fake() {
            let d = device.to_string();
            self.record(format!("trust {device} {}", u8::from(on)), |s| {
                Bluetooth::with_device(s, &d, |x| x.trusted = on);
            });
            return Ok(());
        }
        self.set(device, DEVICE, "Trusted", on.to_variant()).await
    }

    /// "Block": BlueZ refuses its connections until unblocked.
    pub async fn set_blocked(&self, device: &str, on: bool) -> Result<(), String> {
        if self.is_fake() {
            let d = device.to_string();
            self.record(format!("block {device} {}", u8::from(on)), |s| {
                Bluetooth::with_device(s, &d, |x| {
                    x.blocked = on;
                    if on {
                        x.connected = false;
                    }
                });
            });
            return Ok(());
        }
        self.set(device, DEVICE, "Blocked", on.to_variant()).await
    }

    /// The device's name here; "" goes back to the device's own.
    pub async fn set_alias(&self, device: &str, name: &str) -> Result<(), String> {
        if self.is_fake() {
            let (d, n) = (device.to_string(), name.to_string());
            self.record(format!("rename {device} {name}"), |s| {
                Bluetooth::with_device(s, &d, |x| {
                    x.alias = if n.is_empty() {
                        x.name
                            .clone()
                            .unwrap_or_else(|| x.address.replace(':', "-"))
                    } else {
                        n
                    };
                });
            });
            return Ok(());
        }
        self.set(device, DEVICE, "Alias", name.to_variant()).await
    }

    /// "Forget this device" (the adapter's RemoveDevice).
    pub async fn forget(&self, device: &str) -> Result<(), String> {
        let adapter = self
            .state()
            .device(device)
            .map(|d| d.adapter.clone())
            .ok_or_else(|| bt::error_words("DoesNotExist").to_string())?;
        if self.is_fake() {
            let d = device.to_string();
            self.record(format!("forget {device}"), |s| {
                s.devices.retain(|x| x.path != d);
            });
            return Ok(());
        }
        let path = glib::variant::ObjectPath::try_from(device.to_string())
            .map_err(|_| bt::error_words("DoesNotExist").to_string())?;
        self.call(
            &adapter,
            ADAPTER,
            "RemoveDevice",
            Some((path,).to_variant()),
            10_000,
        )
        .await
        .map(|_| ())
    }

    /// Registers the pairing agent while the guard lives (BT3). `default`:
    /// also ask to be BlueZ's default agent (only "find this one"); BlueZ
    /// gives the default back when it leaves. A second call replaces the
    /// first.
    pub async fn agent(
        &self,
        default: bool,
        handler: impl Fn(AgentEvent) + 'static,
    ) -> Result<Agent, String> {
        stop_agent(&self.0);
        let handler: Handler = Rc::new(handler);
        if self.is_fake() {
            self.0.calls.borrow_mut().push("agent on".into());
            if default {
                self.0.calls.borrow_mut().push("agent default".into());
            }
            self.0.agent.replace(Some(AgentReg { handler, id: None }));
            return Ok(Agent {
                inner: Rc::downgrade(&self.0),
            });
        }
        let bus = self.bus()?;
        // Only BlueZ may ask; anyone else on the bus is turned away.
        let owner = bus
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "GetNameOwner",
                Some(&(BLUEZ,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                5_000,
            )
            .await
            .map_err(|e| words(&e))?
            .child_value(0)
            .str()
            .unwrap_or_default()
            .to_string();
        let node = gio::DBusNodeInfo::for_xml(AGENT_XML).map_err(|e| e.to_string())?;
        let iface = node
            .lookup_interface("org.bluez.Agent1")
            .ok_or("no agent interface")?;
        let h = handler.clone();
        let id = bus
            .register_object(AGENT_PATH, &iface)
            .method_call(move |bus, sender, _, _, method, params, inv| {
                if sender != Some(owner.as_str()) {
                    inv.return_dbus_error("org.bluez.Error.Rejected", "Not BlueZ");
                    return;
                }
                agent_call(&bus, &h, method, &params, inv);
            })
            .build()
            .map_err(|e| e.to_string())?;
        self.0.agent.replace(Some(AgentReg {
            handler,
            id: Some(id),
        }));
        let path = glib::variant::ObjectPath::try_from(AGENT_PATH.to_string())
            .map_err(|e| e.to_string())?;
        let registered = self
            .call(
                "/org/bluez",
                AGENT_MANAGER,
                "RegisterAgent",
                Some((path.clone(), "KeyboardDisplay").to_variant()),
                5_000,
            )
            .await;
        let guard = Agent {
            inner: Rc::downgrade(&self.0),
        };
        registered?;
        if default {
            self.call(
                "/org/bluez",
                AGENT_MANAGER,
                "RequestDefaultAgent",
                Some((path,).to_variant()),
                5_000,
            )
            .await?;
        }
        Ok(guard)
    }
}

fn answer_words(a: &Option<Answer>) -> String {
    match a {
        Some(Answer::Pin(p)) => format!("answer pin {p}"),
        Some(Answer::Passkey(k)) => format!("answer passkey {k}"),
        Some(Answer::Yes) => "answer yes".into(),
        Some(Answer::No) | None => "answer no".into(),
    }
}

/// Unregisters the agent (the stand-in records it).
fn stop_agent(inner: &Rc<Inner>) {
    let Some(reg) = inner.agent.take() else {
        return;
    };
    if inner.fake {
        inner.calls.borrow_mut().push("agent off".into());
        return;
    }
    let Some(bus) = inner.conn.borrow().as_ref().map(|c| c.bus.clone()) else {
        return;
    };
    if let Some(id) = reg.id {
        let _ = bus.unregister_object(id);
    }
    let Ok(path) = glib::variant::ObjectPath::try_from(AGENT_PATH.to_string()) else {
        return;
    };
    glib::spawn_future_local(async move {
        let _ = bus
            .call_future(
                Some(BLUEZ),
                "/org/bluez",
                AGENT_MANAGER,
                "UnregisterAgent",
                Some(&(path,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                5_000,
            )
            .await;
    });
}

/// The device's Alias and Icon, as BlueZ has them now.
async fn about(bus: &gio::DBusConnection, path: &str) -> (Option<String>, String) {
    if !glib::Variant::is_object_path(path) {
        return (None, String::new());
    }
    let Ok(v) = bus
        .call_future(
            Some(BLUEZ),
            path,
            PROPERTIES,
            "GetAll",
            Some(&(DEVICE,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2_000,
        )
        .await
    else {
        return (None, String::new());
    };
    let d = glib::VariantDict::new(Some(&v.child_value(0)));
    (
        dict_str(&d, "Alias"),
        dict_str(&d, "Icon").unwrap_or_default(),
    )
}

/// One method call from BlueZ to the agent.
fn agent_call(
    bus: &gio::DBusConnection,
    h: &Handler,
    method: &str,
    params: &glib::Variant,
    inv: gio::DBusMethodInvocation,
) {
    let device = || {
        params
            .try_child_value(0)
            .and_then(|v| v.str().map(str::to_string))
            .unwrap_or_default()
    };
    let request = match method {
        "Release" => {
            inv.return_value(None);
            return;
        }
        "Cancel" => {
            inv.return_value(None);
            h(AgentEvent::Cancel);
            return;
        }
        "RequestPinCode" => Request::PinCode,
        "RequestPasskey" => Request::Passkey,
        "DisplayPinCode" => Request::DisplayPinCode(
            params
                .try_child_value(1)
                .and_then(|v| v.str().map(str::to_string))
                .unwrap_or_default(),
        ),
        "DisplayPasskey" => Request::DisplayPasskey(
            params
                .try_child_value(1)
                .and_then(|v| v.get::<u32>())
                .unwrap_or(0),
        ),
        "RequestConfirmation" => Request::Confirm(
            params
                .try_child_value(1)
                .and_then(|v| v.get::<u32>())
                .unwrap_or(0),
        ),
        "RequestAuthorization" => Request::Authorize,
        "AuthorizeService" => Request::AuthorizeService(
            params
                .try_child_value(1)
                .and_then(|v| v.str().map(str::to_string))
                .unwrap_or_default(),
        ),
        _ => {
            inv.return_dbus_error("org.bluez.Error.Rejected", "Unknown method");
            return;
        }
    };
    let (bus, h, path) = (bus.clone(), h.clone(), device());
    // The display methods only show a code: BlueZ doesn't wait.
    if !request.waits() {
        inv.return_value(None);
        glib::spawn_future_local(async move {
            let (alias, icon) = about(&bus, &path).await;
            h(AgentEvent::Ask(Prompt {
                device: path,
                alias,
                icon,
                request,
                reply: None,
            }));
        });
        return;
    }
    let kind = request.clone();
    let reply: Reply = Box::new(move |a| match (kind, a) {
        (Request::PinCode, Some(Answer::Pin(p))) => inv.return_value(Some(&(p,).to_variant())),
        (Request::Passkey, Some(Answer::Passkey(k))) => {
            inv.return_value(Some(&(k,).to_variant()));
        }
        (
            Request::Confirm(_) | Request::Authorize | Request::AuthorizeService(_),
            Some(Answer::Yes),
        ) => inv.return_value(None),
        _ => inv.return_dbus_error("org.bluez.Error.Rejected", "Rejected by the user"),
    });
    glib::spawn_future_local(async move {
        let (alias, icon) = about(&bus, &path).await;
        h(AgentEvent::Ask(Prompt {
            device: path,
            alias,
            icon,
            request,
            reply: Some(reply),
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::bluetooth::testing::{self, ADAPTER as HCI0, HEADSET, KEYBOARD, MOUSE};

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        let ctx = glib::MainContext::new();
        ctx.block_on(f)
    }

    #[test]
    fn a_prompt_for_a_device_not_listed_yet_uses_what_bluez_said() {
        let p = Prompt {
            device: "/org/bluez/hci0/dev_00_11_22_33_44_55".into(),
            alias: Some("Pixel 9".into()),
            icon: "phone".into(),
            request: Request::Authorize,
            reply: None,
        };
        let d = p.device_in(&testing::state());
        assert_eq!(d.alias, "Pixel 9");
        assert_eq!(bt::kind(&d), bt::Kind::Phone);
        let p = Prompt {
            device: MOUSE.into(),
            alias: None,
            icon: String::new(),
            request: Request::Authorize,
            reply: None,
        };
        assert_eq!(p.device_in(&testing::state()).alias, "MX Anywhere 3");
    }

    #[test]
    fn the_stand_in_records_and_changes() {
        let b = Bluetooth::fake(testing::state());
        block_on(async {
            b.set_connected(MOUSE, true).await.unwrap();
            b.set_trusted(MOUSE, false).await.unwrap();
            b.set_blocked(HEADSET, true).await.unwrap();
            b.set_alias(MOUSE, "Work mouse").await.unwrap();
            b.set_adapter_name(HCI0, "laptop").await.unwrap();
            b.forget(MOUSE).await.unwrap();
        });
        let st = b.state();
        assert!(st.device(MOUSE).is_none());
        let h = st.device(HEADSET).unwrap();
        assert!(h.blocked && !h.connected);
        assert_eq!(st.adapter().unwrap().name, "laptop");
        assert_eq!(
            b.calls(),
            vec![
                format!("connect {MOUSE}"),
                format!("trust {MOUSE} 0"),
                format!("block {HEADSET} 1"),
                format!("rename {MOUSE} Work mouse"),
                format!("adapter-name {HCI0} laptop"),
                format!("forget {MOUSE}"),
            ]
        );
    }

    #[test]
    fn power_clears_a_soft_block_first() {
        let mut st = testing::state();
        st.radio.soft_blocked = true;
        st.adapters[0].powered = false;
        let b = Bluetooth::fake(st);
        block_on(b.set_powered(HCI0, true)).unwrap();
        assert_eq!(
            b.calls(),
            vec!["rfkill unblock".to_string(), format!("power {HCI0} 1")]
        );
        assert!(!b.state().radio.soft_blocked);
        assert!(b.state().adapters[0].powered);
    }

    #[test]
    fn pairing_asks_the_agent_and_its_answer_decides() {
        let b = Bluetooth::fake(testing::state());
        b.set_fake_pairing(Some(Request::Confirm(123456)));
        block_on(async {
            let _agent = b
                .agent(false, |e| {
                    if let AgentEvent::Ask(p) = e {
                        assert_eq!(p.request, Request::Confirm(123456));
                        p.answer(Answer::Yes);
                    }
                })
                .await
                .unwrap();
            assert_eq!(b.pair(KEYBOARD).await, Ok(None));
        });
        assert!(b.state().device(KEYBOARD).unwrap().paired);
        assert!(!b.has_agent(), "dropped with its guard");
        assert_eq!(
            b.calls(),
            vec![
                "agent on".to_string(),
                format!("pair {KEYBOARD}"),
                "answer yes".to_string(),
                format!("paired {KEYBOARD}"),
                "agent off".to_string(),
            ]
        );
        // Turned down: not paired.
        let b = Bluetooth::fake(testing::state());
        b.set_fake_pairing(Some(Request::Confirm(1)));
        let r = block_on(async {
            let _agent = b.agent(false, drop).await.unwrap();
            b.pair(KEYBOARD).await
        });
        assert_eq!(r, Err("Pairing was turned down.".to_string()));
        assert!(!b.state().device(KEYBOARD).unwrap().paired);
    }

    #[test]
    fn an_incoming_request_reaches_the_default_agent_only_while_it_lives() {
        let b = Bluetooth::fake(testing::state());
        let asked = Rc::new(Cell::new(0));
        block_on(async {
            let a = asked.clone();
            let agent = b
                .agent(true, move |e| {
                    if let AgentEvent::Ask(p) = e {
                        a.set(a.get() + 1);
                        p.answer(Answer::Yes);
                    }
                })
                .await
                .unwrap();
            b.fake_ask(KEYBOARD, Request::Authorize);
            drop(agent);
            b.fake_ask(KEYBOARD, Request::Authorize);
        });
        assert_eq!(asked.get(), 1);
        assert_eq!(
            b.calls(),
            vec!["agent on", "agent default", "answer yes", "agent off"]
        );
    }
}
