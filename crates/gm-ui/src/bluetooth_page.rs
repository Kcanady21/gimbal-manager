// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Bluetooth (gimbal-manager-prompts/M5-bluetooth.md): on/off
//! and this computer's name, "My devices" with a page per device (name,
//! type, battery, connected, connect automatically, block, Sound settings…,
//! forget), "Add a device…" and "Let a phone or computer find this one…".
//! Everything acts on BlueZ through gm-system's `Bluetooth` (D17: nothing
//! of Noctalia's is read or changed, and both show the same state). On the
//! real system the page connects only while it's shown.
//!
//! The pairing agent (BT3) lives only while one of the two dialogs is
//! open: "Add a device" registers it without taking BlueZ's default, so
//! Noctalia's agent stays the default; "find this one" also asks to be the
//! default, and BlueZ gives it back when the dialog closes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::bluetooth::{self as bt, Answer, Request, State};
use gm_system::bluetooth::{Agent, AgentEvent, Bluetooth, Prompt};

/// One device's page.
pub struct DevicePage {
    pub path: String,
    pub nav_page: adw::NavigationPage,
    pub name: adw::EntryRow,
    pub reset: adw::ButtonRow,
    pub kind: adw::ActionRow,
    pub battery: adw::ActionRow,
    pub connected: adw::SwitchRow,
    pub trusted: adw::SwitchRow,
    pub blocked: adw::SwitchRow,
    pub sound: adw::ButtonRow,
    pub address: adw::ActionRow,
    pub services: adw::ActionRow,
    pub forget: adw::ButtonRow,
}

/// "Add a device…".
pub struct AddDialog {
    pub dialog: adw::Dialog,
    pub status: gtk::Label,
    pub list: adw::PreferencesGroup,
    pub unnamed: adw::SwitchRow,
    pub rows: RefCell<Vec<(String, adw::ActionRow)>>,
    adapter: String,
    shape: RefCell<String>,
    /// The device being paired.
    pub pairing: RefCell<Option<String>>,
    agent: RefCell<Option<Agent>>,
}

/// "Let a phone or computer find this one…".
pub struct FindDialog {
    pub dialog: adw::Dialog,
    pub left: gtk::Label,
    adapter: String,
    seconds: Cell<u32>,
    timer: RefCell<Option<glib::SourceId>>,
    agent: RefCell<Option<Agent>>,
}

pub struct BluetoothPage {
    pub root: gtk::Widget,
    pub nav: adw::NavigationView,
    /// The connection while the page is shown (the stand-in: always).
    pub bt: RefCell<Option<Bluetooth>>,
    connects: bool,
    waited: Cell<bool>,
    pub status: adw::PreferencesGroup,
    pub radio_group: adw::PreferencesGroup,
    pub power: adw::SwitchRow,
    pub name: adw::EntryRow,
    pub adapters: adw::ComboRow,
    pub devices_group: adw::PreferencesGroup,
    pub device_rows: RefCell<Vec<(String, adw::ActionRow, gtk::Button)>>,
    pub actions_group: adw::PreferencesGroup,
    pub add: adw::ButtonRow,
    pub find: adw::ButtonRow,
    /// The chosen adapter (several: the combo row; else the only one).
    adapter: RefCell<Option<String>>,
    adapter_paths: RefCell<Vec<String>>,
    pub device_page: RefCell<Option<Rc<DevicePage>>>,
    pub add_dialog: RefCell<Option<Rc<AddDialog>>>,
    pub find_dialog: RefCell<Option<Rc<FindDialog>>>,
    /// The agent's question on screen, and its entry (PIN, passkey).
    pub prompt: RefCell<Option<adw::AlertDialog>>,
    pub prompt_entry: RefCell<Option<gtk::Entry>>,
    pub forget_dialog: RefCell<Option<adw::AlertDialog>>,
    /// "Sound settings…": the window opens Settings → Sound.
    pub on_sound: RefCell<Option<Box<dyn Fn()>>>,
    filling: Cell<bool>,
    shape: RefCell<String>,
}

fn row(title: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .build()
}

fn switch(title: &str, subtitle: &str, name: &str) -> adw::SwitchRow {
    let s = adw::SwitchRow::builder()
        .title(title)
        .subtitle(subtitle)
        .build();
    s.set_widget_name(name);
    s
}

fn button_row(title: &str, name: &str) -> adw::ButtonRow {
    let b = adw::ButtonRow::builder().title(title).build();
    b.set_widget_name(name);
    b
}

/// Widget names use the address without colons.
fn key(address: &str) -> String {
    address.replace(':', "")
}

/// `bt`: the stand-in, kept; `None` with `connects` connects to BlueZ
/// whenever the page is shown.
pub fn build(bt: Option<Bluetooth>, connects: bool) -> Rc<BluetoothPage> {
    let prefs = adw::PreferencesPage::new();
    let status = adw::PreferencesGroup::new();
    status.set_visible(false);

    let radio_group = adw::PreferencesGroup::new();
    let power = switch("Bluetooth", "", "bt-power");
    let name = adw::EntryRow::builder()
        .title("This computer's name")
        .show_apply_button(true)
        .build();
    name.set_widget_name("bt-name");
    let adapters = adw::ComboRow::builder().title("Adapter").build();
    adapters.set_visible(false);
    radio_group.add(&power);
    radio_group.add(&name);
    radio_group.add(&adapters);

    let devices_group = adw::PreferencesGroup::builder().title("My devices").build();
    let actions_group = adw::PreferencesGroup::new();
    let add = button_row("Add a device…", "bt-add");
    let find = button_row("Let a phone or computer find this one…", "bt-find");
    actions_group.add(&add);
    actions_group.add(&find);

    prefs.add(&status);
    prefs.add(&radio_group);
    prefs.add(&devices_group);
    prefs.add(&actions_group);

    let main = adw::NavigationPage::builder()
        .title("Bluetooth")
        .tag("bluetooth-main")
        .child(&prefs)
        .build();
    let nav = adw::NavigationView::new();
    nav.add(&main);

    let page = Rc::new(BluetoothPage {
        root: nav.clone().upcast(),
        nav,
        bt: RefCell::new(None),
        connects,
        waited: Cell::new(false),
        status,
        radio_group,
        power,
        name,
        adapters,
        devices_group,
        device_rows: RefCell::default(),
        actions_group,
        add,
        find,
        adapter: RefCell::default(),
        adapter_paths: RefCell::default(),
        device_page: RefCell::default(),
        add_dialog: RefCell::default(),
        find_dialog: RefCell::default(),
        prompt: RefCell::default(),
        prompt_entry: RefCell::default(),
        forget_dialog: RefCell::default(),
        on_sound: RefCell::default(),
        filling: Cell::new(false),
        shape: RefCell::default(),
    });
    connect(&page);
    if let Some(b) = bt {
        attach(&page, b);
    }
    refresh(&page);
    page
}

/// Takes a connection: its changes refresh the page.
fn attach(page: &Rc<BluetoothPage>, b: Bluetooth) {
    let weak = Rc::downgrade(page);
    b.on_change(move || {
        if let Some(p) = weak.upgrade() {
            refresh(&p);
        }
    });
    page.bt.replace(Some(b));
}

/// Shown: connect (the real system), and give BlueZ a few seconds before
/// saying it isn't running.
fn shown(page: &Rc<BluetoothPage>) {
    if page.connects && page.bt.borrow().is_none() {
        page.waited.set(false);
        attach(page, Bluetooth::connect());
        let weak = Rc::downgrade(page);
        glib::timeout_add_seconds_local_once(3, move || {
            if let Some(p) = weak.upgrade() {
                p.waited.set(true);
                refresh(&p);
            }
        });
    }
    refresh(page);
}

/// Hidden: let go of the connection (the real system).
fn hidden(page: &Rc<BluetoothPage>) {
    if page.connects && page.add_dialog.borrow().is_none() && page.find_dialog.borrow().is_none() {
        page.bt.replace(None);
    }
}

impl BluetoothPage {
    /// The connection, if there is one now.
    pub fn handle(&self) -> Option<Bluetooth> {
        self.bt.borrow().clone()
    }

    fn adapter_path(&self) -> Option<String> {
        self.adapter.borrow().clone()
    }
}

fn state(page: &BluetoothPage) -> Option<State> {
    page.handle().map(|b| b.state())
}

/// Runs a call, then redraws. The page shows BlueZ's state, so a change
/// BlueZ refused simply doesn't appear (the switch goes back).
fn run<F, Fut>(page: &Rc<BluetoothPage>, f: F)
where
    F: FnOnce(Bluetooth) -> Fut + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + 'static,
{
    let Some(b) = page.handle() else { return };
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let _ = f(b).await;
        if let Some(p) = weak.upgrade() {
            refresh(&p);
        }
    });
}

fn connect(page: &Rc<BluetoothPage>) {
    let p = page.clone();
    page.power.connect_active_notify(move |s| {
        if p.filling.get() {
            return;
        }
        let Some(a) = p.adapter_path() else { return };
        let on = s.is_active();
        run(&p, move |b| async move { b.set_powered(&a, on).await });
    });
    let p = page.clone();
    page.name.connect_apply(move |e| {
        let Some(a) = p.adapter_path() else { return };
        let text = e.text().trim().to_string();
        if text.is_empty() {
            return;
        }
        run(
            &p,
            move |b| async move { b.set_adapter_name(&a, &text).await },
        );
    });
    let p = page.clone();
    page.adapters.connect_selected_notify(move |c| {
        if p.filling.get() {
            return;
        }
        let path = p.adapter_paths.borrow().get(c.selected() as usize).cloned();
        if path.is_some() {
            p.adapter.replace(path);
            p.shape.replace(String::new());
            refresh(&p);
        }
    });
    let p = page.clone();
    page.add.connect_activated(move |_| show_add(&p));
    let p = page.clone();
    page.find.connect_activated(move |_| show_find(&p));
    let p = page.clone();
    page.root.connect_map(move |_| shown(&p));
    let p = page.clone();
    page.root.connect_unmap(move |_| hidden(&p));
}

/// A key for the rows' shape: rebuilt only when it changes.
fn shape(st: &State, adapter: &str) -> String {
    let mut k = format!("{adapter};");
    for d in st.paired(adapter) {
        // Connected ones come first, so connecting reorders the rows.
        k.push_str(&format!(
            "{}:{}:{}:{};",
            d.path, d.alias, d.icon, d.connected
        ));
    }
    k
}

/// Reads the state again and redraws.
pub fn refresh(page: &Rc<BluetoothPage>) {
    let handle = page.handle();
    let live = handle.as_ref().is_some_and(Bluetooth::is_live);
    let failed = handle.as_ref().is_none_or(Bluetooth::has_failed);
    let st = handle.as_ref().map(Bluetooth::state).unwrap_or_default();
    // The adapter: the chosen one while it's there, else the first.
    let chosen = page
        .adapter_path()
        .filter(|a| st.adapter_by(a).is_some())
        .or_else(|| st.adapter().map(|a| a.path.clone()));
    page.adapter.replace(chosen.clone());
    let message = if !live {
        (failed || page.waited.get() || !page.connects)
            .then_some("Bluetooth isn't running on this computer.")
    } else if chosen.is_none() {
        Some("This computer has no Bluetooth.")
    } else {
        None
    };
    page.status.set_description(message);
    page.status.set_visible(message.is_some());
    page.radio_group.set_visible(live && chosen.is_some());
    let Some(adapter) = chosen.filter(|_| live) else {
        page.devices_group.set_visible(false);
        page.actions_group.set_visible(false);
        return;
    };
    let Some(a) = st.adapter_by(&adapter).cloned() else {
        return;
    };
    page.filling.set(true);
    // On/off and the radio switch (BT4).
    page.power.set_active(a.powered);
    page.power.set_sensitive(!st.radio.hard_blocked);
    page.power.set_subtitle(if st.radio.hard_blocked {
        "Turned off by a switch or key on this computer."
    } else if st.radio.soft_blocked && !a.powered {
        "Turned off by airplane mode or a key. Turning it on clears that."
    } else {
        ""
    });
    if page.name.text() != a.name && !page.name.has_focus() {
        page.name.set_text(&a.name);
    }
    page.name.set_sensitive(a.powered);
    // Several adapters: a choice.
    let paths: Vec<String> = {
        let mut v: Vec<&bt::Adapter> = st.adapters.iter().collect();
        v.sort_by(|x, y| x.path.cmp(&y.path));
        v.into_iter().map(|x| x.path.clone()).collect()
    };
    if *page.adapter_paths.borrow() != paths {
        let words: Vec<String> = paths
            .iter()
            .filter_map(|p| st.adapter_by(p))
            .map(|x| format!("{} ({})", x.name, x.address))
            .collect();
        let refs: Vec<&str> = words.iter().map(String::as_str).collect();
        page.adapters.set_model(Some(&gtk::StringList::new(&refs)));
        page.adapter_paths.replace(paths.clone());
    }
    page.adapters.set_visible(paths.len() > 1);
    if let Some(i) = paths.iter().position(|p| *p == adapter) {
        page.adapters.set_selected(i as u32);
    }
    page.filling.set(false);

    page.devices_group.set_visible(a.powered);
    page.actions_group.set_visible(a.powered);
    let key = shape(&st, &adapter);
    if *page.shape.borrow() != key {
        rebuild(page, &st, &adapter);
        page.shape.replace(key);
    }
    for (path, r, b) in page.device_rows.borrow().iter() {
        let Some(d) = st.device(path) else { continue };
        r.set_subtitle(&bt::status(d));
        b.set_label(if d.connected { "Disconnect" } else { "Connect" });
        b.set_sensitive(!d.blocked);
    }
    // Cloned out first: filling may clear them (a forgotten device).
    let dp = page.device_page.borrow().clone();
    if let Some(dp) = dp {
        fill_device(page, &dp, &st);
    }
    let ad = page.add_dialog.borrow().clone();
    if let Some(ad) = ad {
        fill_add(page, &ad, &st);
    }
}

fn rebuild(page: &Rc<BluetoothPage>, st: &State, adapter: &str) {
    for (_, r, _) in page.device_rows.take() {
        page.devices_group.remove(&r);
    }
    let mine = st.paired(adapter);
    page.devices_group.set_description(if mine.is_empty() {
        Some("No devices yet. Add one below.")
    } else {
        None
    });
    let mut rows = Vec::new();
    for d in mine {
        let r = row(&d.alias);
        r.set_widget_name(&format!("bt-device-{}", key(&d.address)));
        let icon = gtk::Image::from_icon_name(bt::kind(d).icon());
        r.add_prefix(&icon);
        let b = gtk::Button::builder()
            .label("Connect")
            .valign(gtk::Align::Center)
            .build();
        b.set_widget_name(&format!("bt-connect-{}", key(&d.address)));
        r.add_suffix(&b);
        r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        r.set_activatable(true);
        let (p, path) = (page.clone(), d.path.clone());
        b.connect_clicked(move |_| {
            let on = !state(&p)
                .and_then(|s| s.device(&path).map(|d| d.connected))
                .unwrap_or(false);
            let path = path.clone();
            run(&p, move |b| async move { b.set_connected(&path, on).await });
        });
        let (p, path) = (page.clone(), d.path.clone());
        r.connect_activated(move |_| show_device(&p, &path));
        page.devices_group.add(&r);
        rows.push((d.path.clone(), r, b));
    }
    page.device_rows.replace(rows);
}

/// A device's page (BT6).
pub fn show_device(page: &Rc<BluetoothPage>, path: &str) {
    let Some(st) = state(page) else { return };
    let Some(d) = st.device(path).cloned() else {
        return;
    };
    let prefs = adw::PreferencesPage::new();
    let main = adw::PreferencesGroup::new();
    let name = adw::EntryRow::builder()
        .title("Name")
        .show_apply_button(true)
        .build();
    name.set_widget_name("bt-device-name");
    let reset = button_row("Use the device's own name", "bt-device-reset");
    let kind = row("Type");
    let battery = row("Battery");
    main.add(&name);
    main.add(&reset);
    main.add(&kind);
    main.add(&battery);
    let settings = adw::PreferencesGroup::new();
    let connected = switch("Connected", "", "bt-device-connected");
    let trusted = switch(
        "Connect automatically",
        "Connects on its own when it's on and nearby.",
        "bt-device-trusted",
    );
    let blocked = switch(
        "Block",
        "Refuses its connections until it's unblocked.",
        "bt-device-blocked",
    );
    let sound = button_row("Sound settings…", "bt-device-sound");
    settings.add(&connected);
    settings.add(&trusted);
    settings.add(&blocked);
    settings.add(&sound);
    let details = adw::PreferencesGroup::new();
    let expander = adw::ExpanderRow::builder().title("Details").build();
    let address = row("Address");
    let services = row("What it does");
    expander.add_row(&address);
    expander.add_row(&services);
    details.add(&expander);
    let end = adw::PreferencesGroup::new();
    let forget = button_row("Forget this device", "bt-device-forget");
    forget.add_css_class("destructive-action");
    end.add(&forget);
    prefs.add(&main);
    prefs.add(&settings);
    prefs.add(&details);
    prefs.add(&end);
    let nav_page = adw::NavigationPage::builder()
        .title(d.alias.as_str())
        .tag("bt-device")
        .child(&prefs)
        .build();
    let dp = Rc::new(DevicePage {
        path: path.to_string(),
        nav_page: nav_page.clone(),
        name,
        reset,
        kind,
        battery,
        connected,
        trusted,
        blocked,
        sound,
        address,
        services,
        forget,
    });
    let (p, path) = (page.clone(), d.path.clone());
    dp.name.connect_apply(move |e| {
        let text = e.text().trim().to_string();
        let path = path.clone();
        run(&p, move |b| async move { b.set_alias(&path, &text).await });
    });
    let (p, path) = (page.clone(), d.path.clone());
    dp.reset.connect_activated(move |_| {
        let path = path.clone();
        run(&p, move |b| async move { b.set_alias(&path, "").await });
    });
    let (p, path) = (page.clone(), d.path.clone());
    dp.connected.connect_active_notify(move |s| {
        if p.filling.get() {
            return;
        }
        let (on, path) = (s.is_active(), path.clone());
        run(&p, move |b| async move { b.set_connected(&path, on).await });
    });
    let (p, path) = (page.clone(), d.path.clone());
    dp.trusted.connect_active_notify(move |s| {
        if p.filling.get() {
            return;
        }
        let (on, path) = (s.is_active(), path.clone());
        run(&p, move |b| async move { b.set_trusted(&path, on).await });
    });
    let (p, path) = (page.clone(), d.path.clone());
    dp.blocked.connect_active_notify(move |s| {
        if p.filling.get() {
            return;
        }
        let (on, path) = (s.is_active(), path.clone());
        run(&p, move |b| async move { b.set_blocked(&path, on).await });
    });
    let p = page.clone();
    dp.sound.connect_activated(move |_| {
        if let Some(f) = p.on_sound.borrow().as_ref() {
            f();
        }
    });
    let (p, path) = (page.clone(), d.path.clone());
    dp.forget.connect_activated(move |_| ask_forget(&p, &path));
    let p = page.clone();
    nav_page.connect_hidden(move |_| {
        p.device_page.replace(None);
    });
    page.device_page.replace(Some(dp.clone()));
    fill_device(page, &dp, &st);
    page.nav.push(&nav_page);
}

fn fill_device(page: &Rc<BluetoothPage>, dp: &DevicePage, st: &State) {
    let Some(d) = st.device(&dp.path) else {
        // Forgotten (here or elsewhere): back to the list.
        page.device_page.replace(None);
        page.nav.pop_to_tag("bluetooth-main");
        return;
    };
    page.filling.set(true);
    dp.nav_page.set_title(&d.alias);
    if dp.name.text() != d.alias && !dp.name.has_focus() {
        dp.name.set_text(&d.alias);
    }
    // "Use the device's own name": only when it has one and it differs.
    dp.reset
        .set_visible(d.name.as_deref().is_some_and(|n| n != d.alias));
    let kind = bt::kind(d);
    dp.kind.set_subtitle(kind.words());
    match d.battery {
        Some(b) => {
            dp.battery.set_subtitle(&format!("{b} %"));
            dp.battery.set_visible(true);
        }
        None => dp.battery.set_visible(false),
    }
    dp.connected.set_active(d.connected);
    dp.connected.set_sensitive(!d.blocked);
    dp.trusted.set_active(d.trusted);
    dp.blocked.set_active(d.blocked);
    dp.sound.set_visible(bt::is_audio(d));
    dp.address.set_subtitle(&d.address);
    let services = bt::services(&d.uuids);
    dp.services.set_subtitle(&if services.is_empty() {
        "Nothing it has told this computer about".to_string()
    } else {
        services.join(", ")
    });
    page.filling.set(false);
}

fn ask_forget(page: &Rc<BluetoothPage>, path: &str) {
    let name = state(page)
        .and_then(|s| s.device(path).map(|d| d.alias.clone()))
        .unwrap_or_default();
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Forget {name}?"))
        .body("You'll need to pair it again to use it.")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("forget", "Forget");
    dialog.set_response_appearance("forget", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let (p, path) = (page.clone(), path.to_string());
    dialog.connect_response(None, move |_, response| {
        p.forget_dialog.replace(None);
        if response == "forget" {
            let path = path.clone();
            run(&p, move |b| async move { b.forget(&path).await });
        }
    });
    page.forget_dialog.replace(Some(dialog.clone()));
    dialog.present(Some(&page.root));
}

/// A dialog's frame: a header bar and the content.
fn dialog(title: &str, content: &impl IsA<gtk::Widget>) -> adw::Dialog {
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(content));
    adw::Dialog::builder()
        .title(title)
        .content_width(440)
        .child(&view)
        .build()
}

/// The agent's events go to the page while `parent` is open; prompts
/// that arrive after it closed are turned down (dropped).
fn handler(page: &Rc<BluetoothPage>, parent: &adw::Dialog) -> impl Fn(AgentEvent) + 'static {
    let (p, d) = (Rc::downgrade(page), parent.downgrade());
    move |e| {
        let (Some(p), Some(d)) = (p.upgrade(), d.upgrade()) else {
            return;
        };
        match e {
            AgentEvent::Ask(prompt) => show_prompt(&p, d.upcast_ref(), prompt),
            AgentEvent::Cancel => close_prompt(&p),
        }
    }
}

/// "Add a device…" (BT5): scans while open, pairs the chosen device with
/// this app's own agent (not BlueZ's default).
pub fn show_add(page: &Rc<BluetoothPage>) {
    let Some(adapter) = page.adapter_path() else {
        return;
    };
    let status = gtk::Label::builder()
        .label("Looking for devices… Turn the device on and make it ready to pair: hold its pairing button, or open its Bluetooth menu.")
        .wrap(true)
        .xalign(0.0)
        .build();
    status.set_widget_name("bt-add-status");
    let list = adw::PreferencesGroup::builder()
        .title("Nearby devices")
        .build();
    let unnamed = switch("Show devices without names", "", "bt-add-unnamed");
    let more = adw::PreferencesGroup::new();
    more.add(&unnamed);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.set_margin_top(12);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.append(&status);
    content.append(&list);
    content.append(&more);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(520)
        .child(&content)
        .build();
    let d = dialog("Add a device", &scroll);
    let ad = Rc::new(AddDialog {
        dialog: d.clone(),
        status,
        list,
        unnamed,
        rows: RefCell::default(),
        adapter: adapter.clone(),
        shape: RefCell::default(),
        pairing: RefCell::default(),
        agent: RefCell::default(),
    });
    let p = page.clone();
    ad.unnamed.connect_active_notify(move |_| {
        let ad = p.add_dialog.borrow().clone();
        if let (Some(ad), Some(st)) = (ad, state(&p)) {
            fill_add(&p, &ad, &st);
        }
    });
    let (p, a2) = (page.clone(), ad.clone());
    d.connect_closed(move |_| {
        close_prompt(&p);
        p.add_dialog.replace(None);
        a2.agent.replace(None);
        let adapter = a2.adapter.clone();
        let pairing = a2.pairing.take();
        run(&p, move |b| async move {
            if let Some(dev) = pairing {
                let _ = b.cancel_pairing(&dev).await;
            }
            b.discover(&adapter, false).await
        });
    });
    page.add_dialog.replace(Some(ad.clone()));
    if let Some(st) = state(page) {
        fill_add(page, &ad, &st);
    }
    d.present(Some(&page.root));
    // The agent, then scanning.
    let Some(b) = page.handle() else { return };
    let h = handler(page, &d);
    let (weak, a3) = (Rc::downgrade(page), ad.clone());
    glib::spawn_future_local(async move {
        let agent = b.agent(false, h).await;
        if weak
            .upgrade()
            .and_then(|p| p.add_dialog.borrow().clone())
            .is_none()
        {
            return;
        }
        match agent {
            Ok(agent) => {
                a3.agent.replace(Some(agent));
            }
            Err(e) => a3
                .status
                .set_label(&format!("Pairing isn't possible now: {e}")),
        }
        let _ = b.discover(&adapter, true).await;
    });
}

fn fill_add(page: &Rc<BluetoothPage>, ad: &Rc<AddDialog>, st: &State) {
    let all = ad.unnamed.is_active();
    let near = st.nearby(&ad.adapter, all);
    let shape: String = near
        .iter()
        .map(|d| format!("{}:{};", d.path, d.alias))
        .collect::<String>()
        + if all { "all" } else { "" };
    if *ad.shape.borrow() == shape {
        return;
    }
    ad.shape.replace(shape);
    for (_, r) in ad.rows.take() {
        ad.list.remove(&r);
    }
    ad.list.set_description(if near.is_empty() {
        Some("Nothing found yet.")
    } else {
        None
    });
    let busy = ad.pairing.borrow().is_some();
    let mut rows = Vec::new();
    for d in near {
        let kind = bt::kind(d);
        let r = row(&d.alias);
        r.set_subtitle(kind.words());
        r.set_widget_name(&format!("bt-near-{}", key(&d.address)));
        r.add_prefix(&gtk::Image::from_icon_name(kind.icon()));
        r.set_activatable(true);
        r.set_sensitive(!busy);
        let (p, a, path) = (page.clone(), ad.clone(), d.path.clone());
        r.connect_activated(move |_| pair(&p, &a, &path));
        ad.list.add(&r);
        rows.push((d.path.clone(), r));
    }
    ad.rows.replace(rows);
}

fn pair(page: &Rc<BluetoothPage>, ad: &Rc<AddDialog>, path: &str) {
    let Some(b) = page.handle() else { return };
    let name = state(page)
        .and_then(|s| s.device(path).map(|d| d.alias.clone()))
        .unwrap_or_default();
    ad.pairing.replace(Some(path.to_string()));
    for (_, r) in ad.rows.borrow().iter() {
        r.set_sensitive(false);
    }
    ad.status.set_label(&format!("Pairing with {name}…"));
    let (p, a, path) = (page.clone(), ad.clone(), path.to_string());
    glib::spawn_future_local(async move {
        // Scanning slows pairing down; it's started again after a failure.
        let _ = b.discover(&a.adapter, false).await;
        let r = b.pair(&path).await;
        // The dialog was closed meanwhile: nothing to show.
        if a.pairing.take().is_none() {
            return;
        }
        close_prompt(&p);
        match r {
            Ok(None) => {
                a.dialog.close();
            }
            Ok(Some(note)) => {
                a.status.set_label(&format!("{name} is paired. {note}"));
            }
            Err(e) => {
                a.status
                    .set_label(&format!("Couldn't pair with {name}. {e}"));
                for (_, r) in a.rows.borrow().iter() {
                    r.set_sensitive(true);
                }
                let _ = b.discover(&a.adapter, true).await;
            }
        }
        refresh(&p);
    });
}

/// "Let a phone or computer find this one…" (BT3): discoverable for 3
/// minutes, with this app as BlueZ's default agent while it's open.
pub fn show_find(page: &Rc<BluetoothPage>) {
    let Some(adapter) = page.adapter_path() else {
        return;
    };
    let name = state(page)
        .and_then(|s| s.adapter_by(&adapter).map(|a| a.name.clone()))
        .unwrap_or_default();
    let text = gtk::Label::builder()
        .label(format!(
            "Nearby phones and computers can find this one as “{name}”. Start pairing on the other device; any question shows up here."
        ))
        .wrap(true)
        .xalign(0.0)
        .build();
    let left = gtk::Label::builder().xalign(0.0).build();
    left.add_css_class("dim-label");
    left.set_widget_name("bt-find-left");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(12);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.append(&text);
    content.append(&left);
    let d = dialog("Let a phone or computer find this one", &content);
    let fd = Rc::new(FindDialog {
        dialog: d.clone(),
        left,
        adapter: adapter.clone(),
        seconds: Cell::new(180),
        timer: RefCell::default(),
        agent: RefCell::default(),
    });
    show_left(&fd);
    let weak = Rc::downgrade(&fd);
    let timer = glib::timeout_add_seconds_local(1, move || {
        let Some(fd) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        fd.seconds.set(fd.seconds.get().saturating_sub(1));
        show_left(&fd);
        if fd.seconds.get() == 0 {
            fd.timer.replace(None);
            fd.dialog.close();
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
    fd.timer.replace(Some(timer));
    let (p, f2) = (page.clone(), fd.clone());
    d.connect_closed(move |_| {
        if let Some(t) = f2.timer.take() {
            t.remove();
        }
        close_prompt(&p);
        p.find_dialog.replace(None);
        // Unregistering gives BlueZ's default back to the agent before.
        f2.agent.replace(None);
        let adapter = f2.adapter.clone();
        run(&p, move |b| async move {
            b.set_discoverable(&adapter, false).await
        });
    });
    page.find_dialog.replace(Some(fd.clone()));
    d.present(Some(&page.root));
    let Some(b) = page.handle() else { return };
    let h = handler(page, &d);
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let agent = b.agent(true, h).await;
        if weak
            .upgrade()
            .and_then(|p| p.find_dialog.borrow().clone())
            .is_none()
        {
            return;
        }
        match agent {
            Ok(agent) => {
                fd.agent.replace(Some(agent));
                let _ = b.set_discoverable(&adapter, true).await;
            }
            Err(e) => fd
                .left
                .set_label(&format!("This computer can't be found now: {e}")),
        }
    });
}

fn show_left(fd: &FindDialog) {
    let s = fd.seconds.get();
    fd.left.set_label(&format!("{}:{:02} left", s / 60, s % 60));
}

/// The agent's question (BT5), over the dialog that asked for the agent.
fn show_prompt(page: &Rc<BluetoothPage>, parent: &gtk::Widget, prompt: Prompt) {
    close_prompt(page);
    let st = state(page).unwrap_or_default();
    let d = prompt.device_in(&st);
    let name = if d.alias.is_empty() {
        "The device".to_string()
    } else {
        d.alias.clone()
    };
    let (heading, body) = bt::prompt(&prompt.request, &name, bt::kind(&d));
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    let request = prompt.request.clone();
    let entry = match request {
        Request::PinCode | Request::Passkey => {
            let e = gtk::Entry::builder().activates_default(true).build();
            e.set_widget_name("bt-prompt-entry");
            if request == Request::Passkey {
                e.set_input_purpose(gtk::InputPurpose::Digits);
                e.set_max_length(6);
            }
            dialog.set_extra_child(Some(&e));
            Some(e)
        }
        _ => None,
    };
    match &request {
        Request::PinCode | Request::Passkey => {
            dialog.add_response("cancel", "Cancel");
            dialog.add_response("pair", "Pair");
            dialog.set_response_appearance("pair", adw::ResponseAppearance::Suggested);
            dialog.set_response_enabled("pair", false);
            dialog.set_default_response(Some("pair"));
            dialog.set_close_response("cancel");
            if let Some(e) = &entry {
                let (dl, r) = (dialog.clone(), request.clone());
                e.connect_changed(move |e| {
                    let t = e.text();
                    let ok = match r {
                        Request::PinCode => bt::pin_ok(&t),
                        _ => bt::passkey(&t).is_some(),
                    };
                    dl.set_response_enabled("pair", ok);
                });
            }
        }
        Request::Confirm(_) => {
            dialog.add_response("no", "No");
            dialog.add_response("yes", "Yes, it matches");
            dialog.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
            dialog.set_close_response("no");
        }
        Request::Authorize | Request::AuthorizeService(_) => {
            dialog.add_response("no", "Don't allow");
            dialog.add_response("yes", "Allow");
            dialog.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
            dialog.set_close_response("no");
        }
        Request::DisplayPinCode(_) | Request::DisplayPasskey(_) => {
            // Only shown: BlueZ isn't waiting. It closes when pairing ends.
            dialog.add_response("close", "Hide");
            dialog.set_close_response("close");
        }
    }
    let slot = RefCell::new(Some(prompt));
    let (p, e2) = (page.clone(), entry.clone());
    dialog.connect_response(None, move |_, response| {
        p.prompt.replace(None);
        p.prompt_entry.replace(None);
        let Some(prompt) = slot.take() else { return };
        let text = e2
            .as_ref()
            .map(|e| e.text().to_string())
            .unwrap_or_default();
        if let Some(e) = &e2 {
            e.set_text("");
        }
        let answer = match (response, &prompt.request) {
            ("pair", Request::PinCode) => Some(Answer::Pin(text)),
            ("pair", Request::Passkey) => bt::passkey(&text).map(Answer::Passkey),
            ("yes", _) => Some(Answer::Yes),
            _ => None,
        };
        match answer {
            Some(a) => prompt.answer(a),
            None => prompt.reject(),
        }
    });
    page.prompt.replace(Some(dialog.clone()));
    page.prompt_entry.replace(entry);
    dialog.present(Some(parent));
}

/// Closes the question on screen (BlueZ cancelled it, or pairing ended).
fn close_prompt(page: &BluetoothPage) {
    let d = page.prompt.take();
    page.prompt_entry.replace(None);
    if let Some(d) = d {
        d.force_close();
    }
}
