// SPDX-License-Identifier: GPL-3.0-or-later
//! AI5: Local AI's **Use from other apps and devices** group: this
//! computer's addresses, the Tailscale switch (through the director's
//! `tailnet.get`/`tailnet.set`), the QR code, the optional key (in the
//! desktop keyring), and Connect / Update / Disconnect for OpenCode,
//! Claude Code and Hermes. Every widget is named `agent-local-other-…`
//! (D16).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gimbal_ai::client::Client as DirectorClient;
use gimbal_ai::protocol::{PORT, TailnetStatus};
use gm_core::other_apps::{self as core, ConnectModel};
use gm_system::other_apps::{self as apps, Env, Preview};

use crate::local_ai_page::{Backend, LocalAi};

pub const TAILNET_SUBTITLE: &str =
    "Through Tailscale, only for devices signed in to your Tailscale account. Never the internet.";
pub const LET_OTHERS_SUBTITLE: &str = "Anyone in your tailnet with the key can use this computer's AI, as well as your own devices. New key stops the old one working.";
pub const OTHER_APPS_SUBTITLE: &str =
    "They only need the address. Once added, they list every model themselves.";
pub const FOUND_TOOLS_SUBTITLE: &str = "Tools from other apps here, like ArtCraft, for your other devices and anyone with the key. Off: only Gimbal's own web tools.";

#[cfg_attr(not(test), allow(dead_code))]
pub struct DeviceRow {
    pub app: &'static str,
    pub title: &'static str,
    pub row: adw::ActionRow,
    pub connect: gtk::Button,
    pub update: gtk::Button,
    pub disconnect: gtk::Button,
}

#[cfg_attr(not(test), allow(dead_code))]
pub struct ConnectDialog {
    pub app: &'static str,
    pub dialog: adw::AlertDialog,
    pub preview: Preview,
    pub web_off: Option<gtk::CheckButton>,
    pub lines: gtk::Label,
    pub env: Env,
    pub models: Vec<ConnectModel>,
    pub base_url: String,
    pub tools_url: String,
}

#[cfg_attr(not(test), allow(dead_code))]
pub struct UpdateDialog {
    pub dialog: adw::AlertDialog,
    pub hand_edited: bool,
    pub changes_line: String,
    pub current_text: Option<String>,
    pub new_text: String,
    pub env: Env,
    pub models: Vec<ConnectModel>,
    pub base_url: String,
    pub tools_url: String,
}

#[cfg_attr(not(test), allow(dead_code))]
pub struct DisconnectDialog {
    pub dialog: adw::AlertDialog,
    pub app: &'static str,
    pub env: Env,
}

#[cfg_attr(not(test), allow(dead_code))]
pub struct Devices {
    pub group: adw::PreferencesGroup,
    pub local_address: adw::ActionRow,
    pub copy_local_address: gtk::Button,
    pub local_tools: adw::ActionRow,
    pub copy_local_tools: gtk::Button,
    pub tailnet_switch: adw::SwitchRow,
    pub tailnet_address: adw::ActionRow,
    pub copy_tailnet_address: gtk::Button,
    pub show_qr: gtk::Button,
    pub tailnet_tools: adw::ActionRow,
    pub copy_tailnet_tools: gtk::Button,
    pub found_tools: adw::SwitchRow,
    pub let_others: adw::SwitchRow,
    pub key_row: adw::ActionRow,
    pub copy_key: gtk::Button,
    pub new_key: gtk::Button,
    pub problem: gtk::Label,
    pub app_rows: Vec<DeviceRow>,
    pub other_row: adw::ActionRow,
    pub status: RefCell<TailnetStatus>,
    pub key: RefCell<Option<String>>,
    loading_key: Cell<bool>,
    key_tried: Cell<bool>,
    drawing: Cell<bool>,
    pub busy: Cell<bool>,
    pub qr_dialog: RefCell<Option<adw::AlertDialog>>,
    pub qr_text: RefCell<Option<String>>,
    pub connect_dialog: RefCell<Option<ConnectDialog>>,
    pub update_dialog: RefCell<Option<UpdateDialog>>,
    pub disconnect_dialog: RefCell<Option<DisconnectDialog>>,
}

fn action_row(title: &str, name: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder()
        .title(title)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    r.set_widget_name(name);
    r
}

fn copy_button(name: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name("edit-copy-symbolic");
    b.set_widget_name(name);
    b.set_tooltip_text(Some("Copy"));
    b.set_valign(gtk::Align::Center);
    b.add_css_class("flat");
    b
}

fn button(label: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.set_widget_name(name);
    b.set_valign(gtk::Align::Center);
    b
}

pub fn local_base_url() -> String {
    format!("http://127.0.0.1:{PORT}/v1")
}

pub fn local_tools_url(app: &str) -> String {
    format!("http://127.0.0.1:{PORT}/mcp/{app}")
}

pub fn tailnet_tools_address(address: &str) -> String {
    address
        .strip_suffix("/v1")
        .map(|b| format!("{b}/mcp"))
        .unwrap_or_else(|| format!("{}/mcp", address.trim_end_matches('/')))
}

fn app_title(app: &str) -> &'static str {
    match app {
        core::OPENCODE => "OpenCode",
        core::CLAUDE_CODE => "Claude Code",
        core::HERMES => "Hermes",
        _ => "Other apps",
    }
}

pub fn build() -> Devices {
    let group = adw::PreferencesGroup::builder()
        .title("Use from other apps and devices")
        .description("One address for every local model and one for Gimbal's tools.")
        .build();
    group.set_widget_name("agent-local-other");
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    list.set_widget_name("agent-local-other-list");

    let local_address = action_row("This computer", "agent-local-other-local-address");
    local_address.set_subtitle(&local_base_url());
    local_address.set_subtitle_selectable(true);
    let copy_local_address = copy_button("agent-local-other-copy-local");
    local_address.add_suffix(&copy_local_address);
    list.append(&local_address);

    let local_tools = action_row("Tools address", "agent-local-other-local-tools");
    local_tools.set_subtitle(&format!("http://127.0.0.1:{PORT}/mcp"));
    local_tools.set_subtitle_selectable(true);
    let copy_local_tools = copy_button("agent-local-other-copy-local-tools");
    local_tools.add_suffix(&copy_local_tools);
    list.append(&local_tools);

    let tailnet_switch = adw::SwitchRow::builder()
        .title("Use from my other devices")
        .subtitle(TAILNET_SUBTITLE)
        .build();
    tailnet_switch.set_widget_name("agent-local-other-tailnet");
    list.append(&tailnet_switch);

    let tailnet_address = action_row(
        "Address for other devices",
        "agent-local-other-tailnet-address",
    );
    tailnet_address.set_subtitle_selectable(true);
    let copy_tailnet_address = copy_button("agent-local-other-copy-tailnet");
    let show_qr = button("Show QR code", "agent-local-other-qr");
    tailnet_address.add_suffix(&copy_tailnet_address);
    tailnet_address.add_suffix(&show_qr);
    list.append(&tailnet_address);

    let tailnet_tools = action_row(
        "Tools address for other devices",
        "agent-local-other-tailnet-tools",
    );
    tailnet_tools.set_subtitle_selectable(true);
    let copy_tailnet_tools = copy_button("agent-local-other-copy-tailnet-tools");
    tailnet_tools.add_suffix(&copy_tailnet_tools);
    list.append(&tailnet_tools);

    let found_tools = adw::SwitchRow::builder()
        .title("Share tools found on this computer")
        .subtitle(FOUND_TOOLS_SUBTITLE)
        .build();
    found_tools.set_widget_name("agent-local-other-found-tools");
    found_tools.set_visible(false);
    list.append(&found_tools);

    let let_others = adw::SwitchRow::builder()
        .title("Also let others use it with a key")
        .subtitle(LET_OTHERS_SUBTITLE)
        .build();
    let_others.set_widget_name("agent-local-other-let-others");
    list.append(&let_others);

    let key_row = action_row("Key", "agent-local-other-key");
    key_row.set_subtitle_selectable(true);
    let copy_key = copy_button("agent-local-other-copy-key");
    let new_key = button("New key", "agent-local-other-new-key");
    key_row.add_suffix(&copy_key);
    key_row.add_suffix(&new_key);
    list.append(&key_row);

    let problem = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .use_markup(false)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(12)
        .margin_end(12)
        .css_classes(["error"])
        .build();
    problem.set_widget_name("agent-local-other-problem");
    list.append(&problem);

    let mut app_rows = Vec::new();
    for (app, title) in [
        (core::OPENCODE, "OpenCode"),
        (core::CLAUDE_CODE, "Claude Code"),
        (core::HERMES, "Hermes"),
    ] {
        let row = action_row(title, &format!("agent-local-other-app-{app}"));
        row.set_subtitle("Not connected");
        let connect = button("Connect…", &format!("agent-local-other-connect-{app}"));
        connect.add_css_class("suggested-action");
        let update = button("Update…", &format!("agent-local-other-update-{app}"));
        let disconnect = button(
            "Disconnect…",
            &format!("agent-local-other-disconnect-{app}"),
        );
        disconnect.add_css_class("destructive-action");
        row.add_suffix(&connect);
        row.add_suffix(&update);
        row.add_suffix(&disconnect);
        update.set_visible(false);
        disconnect.set_visible(false);
        list.append(&row);
        app_rows.push(DeviceRow {
            app,
            title,
            row,
            connect,
            update,
            disconnect,
        });
    }

    let other_row = action_row("Other apps and phones", "agent-local-other-other-apps");
    other_row.set_subtitle(OTHER_APPS_SUBTITLE);
    list.append(&other_row);

    group.add(&list);

    Devices {
        group,
        local_address,
        copy_local_address,
        local_tools,
        copy_local_tools,
        tailnet_switch,
        tailnet_address,
        copy_tailnet_address,
        show_qr,
        tailnet_tools,
        copy_tailnet_tools,
        found_tools,
        let_others,
        key_row,
        copy_key,
        new_key,
        problem,
        app_rows,
        other_row,
        status: RefCell::new(TailnetStatus::default()),
        key: RefCell::new(None),
        loading_key: Cell::new(false),
        key_tried: Cell::new(false),
        drawing: Cell::new(false),
        busy: Cell::new(false),
        qr_dialog: RefCell::new(None),
        qr_text: RefCell::new(None),
        connect_dialog: RefCell::new(None),
        update_dialog: RefCell::new(None),
        disconnect_dialog: RefCell::new(None),
    }
}

/// Wires the buttons and switches (after the page exists).
pub fn connect(page: &Rc<LocalAi>) {
    {
        let p = page.clone();
        page.devices.copy_local_address.connect_clicked(move |b| {
            b.clipboard().set_text(&local_base_url());
            crate::local_ai_page::note_pub(&p, "The address is copied.");
        });
    }
    {
        let p = page.clone();
        page.devices.copy_local_tools.connect_clicked(move |b| {
            b.clipboard()
                .set_text(&format!("http://127.0.0.1:{PORT}/mcp"));
            crate::local_ai_page::note_pub(&p, "The tools address is copied.");
        });
    }
    {
        let p = page.clone();
        page.devices.tailnet_switch.connect_active_notify(move |s| {
            if p.devices.drawing.get() || !crate::local_ai_page::ai_on_pub(&p) {
                return;
            }
            set_tailnet(&p, s.is_active());
        });
    }
    {
        let p = page.clone();
        page.devices.found_tools.connect_active_notify(move |s| {
            if p.devices.drawing.get() || !crate::local_ai_page::ai_on_pub(&p) {
                return;
            }
            set_found_tools(&p, s.is_active());
        });
    }
    {
        let p = page.clone();
        page.devices.let_others.connect_active_notify(move |s| {
            if p.devices.drawing.get() || !crate::local_ai_page::ai_on_pub(&p) {
                return;
            }
            set_let_others(&p, s.is_active());
        });
    }
    {
        let p = page.clone();
        page.devices.new_key.connect_clicked(move |_| new_key(&p));
    }
    {
        let p = page.clone();
        page.devices.copy_tailnet_address.connect_clicked(move |b| {
            let a = p
                .devices
                .status
                .borrow()
                .address
                .clone()
                .unwrap_or_default();
            b.clipboard().set_text(&a);
            crate::local_ai_page::note_pub(&p, "The address is copied.");
        });
    }
    {
        let p = page.clone();
        page.devices.copy_tailnet_tools.connect_clicked(move |b| {
            let a = p
                .devices
                .status
                .borrow()
                .address
                .as_deref()
                .map(tailnet_tools_address)
                .unwrap_or_default();
            b.clipboard().set_text(&a);
            crate::local_ai_page::note_pub(&p, "The tools address is copied.");
        });
    }
    {
        let p = page.clone();
        page.devices.copy_key.connect_clicked(move |b| {
            if let Some(k) = p.devices.key.borrow().clone() {
                b.clipboard().set_text(&k);
                crate::local_ai_page::note_pub(&p, "The key is copied.");
            } else {
                crate::local_ai_page::note_pub(&p, "The key is still loading.");
            }
        });
    }
    {
        let p = page.clone();
        page.devices.show_qr.connect_clicked(move |_| show_qr(&p));
    }
    for i in 0..page.devices.app_rows.len() {
        let app = page.devices.app_rows[i].app;
        {
            let p = page.clone();
            page.devices.app_rows[i].connect.connect_clicked(move |_| {
                open_connect(&p, app);
            });
        }
        {
            let p = page.clone();
            page.devices.app_rows[i].update.connect_clicked(move |_| {
                open_update(&p);
            });
        }
        {
            let p = page.clone();
            page.devices.app_rows[i]
                .disconnect
                .connect_clicked(move |_| {
                    open_disconnect(&p, app);
                });
        }
    }
}

fn ai_on(page: &LocalAi) -> bool {
    crate::local_ai_page::ai_on_pub(page)
}

/// The models Connect lists (the director's list when it's running, else
/// the scan's).
pub fn connect_models(page: &LocalAi) -> Vec<ConnectModel> {
    let infos = page.director.infos.borrow();
    if !infos.is_empty() {
        return infos
            .iter()
            .filter(|i| !i.offline)
            .map(|i| ConnectModel {
                name: i.name.clone(),
                title: i.title.clone(),
                context: i.context,
                attachment: i.projector,
            })
            .collect();
    }
    drop(infos);
    let found = page.found.borrow();
    let mut out = Vec::new();
    if let Some(f) = found.as_ref() {
        for m in &f.models {
            if m.offline {
                continue;
            }
            let attachment = m.files.iter().any(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_lowercase().contains("mmproj"))
            });
            out.push(ConnectModel {
                name: gimbal_ai::names::base_name(m),
                title: m.name.clone(),
                context: m.context.or(m.trained_context).unwrap_or(8192),
                attachment,
            });
        }
    }
    out
}

pub fn draw(page: &Rc<LocalAi>) {
    if !ai_on(page) {
        return;
    }
    let st = page.devices.status.borrow().clone();
    let d = &page.devices;
    d.drawing.set(true);
    d.tailnet_switch.set_active(st.on);
    let on = st.on;
    let address = st.address.clone().unwrap_or_default();
    d.tailnet_address.set_subtitle(&address);
    d.tailnet_tools.set_subtitle(&if on {
        tailnet_tools_address(&address)
    } else {
        String::new()
    });
    d.tailnet_address.set_visible(on);
    d.tailnet_tools.set_visible(on);
    d.found_tools.set_visible(on);
    d.found_tools.set_active(on && st.found_tools);
    d.let_others.set_visible(on);
    d.let_others.set_active(on && st.key);
    let show_key = on && st.key;
    d.key_row.set_visible(show_key);
    if !st.key {
        d.key.replace(None);
        d.key_tried.set(false);
    }
    let key_text = d.key.borrow().clone().unwrap_or_else(|| {
        if d.key_tried.get() {
            "Key not in the keyring. Press New key.".into()
        } else {
            "Loading…".into()
        }
    });
    d.key_row.set_subtitle(&key_text);
    d.problem.set_label(st.problem.as_deref().unwrap_or(""));
    d.problem
        .set_visible(st.problem.as_ref().is_some_and(|p| !p.is_empty()));
    d.drawing.set(false);

    // The connected apps.
    let env = page.connect_env();
    let connected = core::Connected::load(&env.connected_path());
    let models = connect_models(page);
    let base = local_base_url();
    for row in &d.app_rows {
        let rec = connected.apps.get(row.app);
        row.connect.set_visible(rec.is_none());
        row.disconnect.set_visible(rec.is_some());
        let mut sub = "Not connected".to_string();
        let mut update = false;
        if let Some(r) = rec {
            sub = "Connected".into();
            if row.app == core::OPENCODE {
                let new_local = core::opencode_local_block(&base, &models);
                if let Some(old) = r.block.as_ref().and_then(|b| b.pointer("/provider/local")) {
                    let changes = core::opencode_changes(old, &new_local);
                    if let Some(line) = changes.line("OpenCode") {
                        sub = line;
                        update = true;
                    }
                }
                if !update {
                    sub = format!(
                        "Connected · {} {}",
                        models.len(),
                        if models.len() == 1 { "model" } else { "models" }
                    );
                }
            }
        }
        row.row.set_subtitle(&sub);
        row.update.set_visible(update);
    }

    // The key from the keyring, once per on+key state.
    if show_key && d.key.borrow().is_none() && !d.loading_key.get() && !d.key_tried.get() {
        d.loading_key.set(true);
        d.key_tried.set(true);
        let keyring = page.keyring();
        let weak = Rc::downgrade(page);
        glib::spawn_future_local(async move {
            let k = keyring.load_tailnet().await;
            if let Some(p) = weak.upgrade() {
                p.devices.loading_key.set(false);
                if p.devices.key.borrow().is_none()
                    && let Some(k) = k
                {
                    p.devices.key.replace(Some(k));
                }
                draw(&p);
            }
        });
    }
}

fn director_call(
    backend: &Backend,
    method: &str,
    params: serde_json::Value,
) -> Result<TailnetStatus, String> {
    let mut c = DirectorClient::connect(&backend.socket(), Some(Duration::from_secs(60)))
        .map_err(|e| e.message)?;
    c.call::<TailnetStatus>(method, params)
        .map_err(|e| e.message)
}

fn note(page: &Rc<LocalAi>, text: &str) {
    crate::local_ai_page::note_pub(page, text);
}

fn set_tailnet(page: &Rc<LocalAi>, on: bool) {
    if !ai_on(page) || page.devices.busy.get() {
        return;
    }
    page.devices.busy.set(true);
    let backend = page.backend.clone();
    let p = page.clone();
    let keyring = page.keyring();
    let key = if on { "keep" } else { "off" }.to_string();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || {
            director_call(
                &backend,
                "tailnet.set",
                serde_json::json!({ "on": on, "key": key }),
            )
        })
        .await
        .unwrap_or_else(|_| Err("It stopped.".into()));
        if !on {
            let _ = keyring.forget_tailnet().await;
            p.devices.key.replace(None);
        }
        match res {
            Ok(st) => {
                if !st.on || st.problem.is_some() {
                    let _ = keyring.forget_tailnet().await;
                    p.devices.key.replace(None);
                }
                p.devices.status.replace(st);
            }
            Err(e) => note(&p, &format!("The tailnet door didn't answer: {e}")),
        }
        p.devices.busy.set(false);
        draw(&p);
    });
}

fn set_found_tools(page: &Rc<LocalAi>, on: bool) {
    if !ai_on(page) || page.devices.busy.get() {
        return;
    }
    page.devices.busy.set(true);
    let backend = page.backend.clone();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || {
            director_call(
                &backend,
                "tailnet.set",
                serde_json::json!({ "on": true, "key": "keep", "found_tools": on }),
            )
        })
        .await
        .unwrap_or_else(|_| Err("It stopped.".into()));
        match res {
            Ok(st) => {
                p.devices.status.replace(st);
            }
            Err(e) => note(&p, &format!("The found-tools switch didn't answer: {e}")),
        }
        p.devices.busy.set(false);
        draw(&p);
    });
}

fn set_let_others(page: &Rc<LocalAi>, on: bool) {
    if !ai_on(page) || page.devices.busy.get() {
        return;
    }
    page.devices.busy.set(true);
    let backend = page.backend.clone();
    let p = page.clone();
    let keyring = page.keyring();
    glib::spawn_future_local(async move {
        if on {
            let key = match core::new_tailnet_key() {
                Ok(k) => k,
                Err(e) => {
                    note(&p, &e);
                    p.devices.busy.set(false);
                    draw(&p);
                    return;
                }
            };
            if let Err(e) = keyring.store_tailnet(&key).await {
                note(&p, &e);
                p.devices.busy.set(false);
                draw(&p);
                return;
            }
            let sha = core::sha256_hex(&key);
            let res = {
                let backend = backend.clone();
                gio::spawn_blocking(move || {
                    director_call(
                        &backend,
                        "tailnet.set",
                        serde_json::json!({ "on": true, "key": sha }),
                    )
                })
                .await
                .unwrap_or_else(|_| Err("It stopped.".into()))
            };
            match res {
                Ok(st) if st.on && st.problem.is_none() => {
                    p.devices.key.replace(Some(key));
                    p.devices.key_tried.set(true);
                    p.devices.status.replace(st);
                }
                Ok(st) => {
                    let _ = keyring.forget_tailnet().await;
                    p.devices.key.replace(None);
                    p.devices.status.replace(st);
                }
                Err(e) => {
                    let _ = keyring.forget_tailnet().await;
                    p.devices.key.replace(None);
                    note(&p, &format!("The key couldn't be set: {e}"));
                }
            }
        } else {
            let res = gio::spawn_blocking(move || {
                director_call(
                    &backend,
                    "tailnet.set",
                    serde_json::json!({ "on": true, "key": "off" }),
                )
            })
            .await
            .unwrap_or_else(|_| Err("It stopped.".into()));
            let _ = keyring.forget_tailnet().await;
            p.devices.key.replace(None);
            match res {
                Ok(st) => {
                    p.devices.status.replace(st);
                }
                Err(e) => note(&p, &format!("The key couldn't be removed: {e}")),
            }
        }
        p.devices.busy.set(false);
        draw(&p);
    });
}

fn new_key(page: &Rc<LocalAi>) {
    if !ai_on(page) || page.devices.busy.get() {
        return;
    }
    page.devices.busy.set(true);
    let backend = page.backend.clone();
    let p = page.clone();
    let keyring = page.keyring();
    let old = page.devices.key.borrow().clone();
    glib::spawn_future_local(async move {
        let key = match core::new_tailnet_key() {
            Ok(k) => k,
            Err(e) => {
                note(&p, &e);
                p.devices.busy.set(false);
                draw(&p);
                return;
            }
        };
        if let Err(e) = keyring.store_tailnet(&key).await {
            note(&p, &e);
            p.devices.busy.set(false);
            draw(&p);
            return;
        }
        let sha = core::sha256_hex(&key);
        let res = gio::spawn_blocking(move || {
            director_call(
                &backend,
                "tailnet.set",
                serde_json::json!({ "on": true, "key": sha }),
            )
        })
        .await
        .unwrap_or_else(|_| Err("It stopped.".into()));
        match res {
            Ok(st) if st.on && st.problem.is_none() => {
                p.devices.key.replace(Some(key));
                p.devices.key_tried.set(true);
                p.devices.status.replace(st);
                note(&p, "A new key is made. The old one stops working.");
            }
            Ok(st) => {
                if let Some(old) = &old {
                    let _ = keyring.store_tailnet(old).await;
                }
                p.devices.status.replace(st);
            }
            Err(e) => {
                if let Some(old) = &old {
                    let _ = keyring.store_tailnet(old).await;
                }
                note(&p, &format!("The new key couldn't be set: {e}"));
            }
        }
        p.devices.busy.set(false);
        draw(&p);
    });
}

fn show_qr(page: &Rc<LocalAi>) {
    let Some(address) = page.devices.status.borrow().address.clone() else {
        return;
    };
    let d = adw::AlertDialog::builder()
        .heading("Scan with your phone")
        .body("The QR code holds the address only, never the key.")
        .build();
    d.set_widget_name("agent-local-other-qr-dialog");
    let qr = qrcodegen::QrCode::encode_text(&address, qrcodegen::QrCodeEcc::Medium);
    let area = gtk::DrawingArea::builder()
        .content_width(240)
        .content_height(240)
        .halign(gtk::Align::Center)
        .build();
    area.set_widget_name("agent-local-other-qr-image");
    if let Ok(qr) = qr {
        let n = qr.size();
        let mut modules = Vec::new();
        for y in 0..n {
            let mut row = Vec::new();
            for x in 0..n {
                row.push(qr.get_module(x, y));
            }
            modules.push(row);
        }
        area.set_draw_func(move |_, cr, w, h| {
            let w = f64::from(w);
            let h = f64::from(h);
            cr.set_source_rgb(1.0, 1.0, 1.0);
            let _ = cr.paint();
            let total = (modules.len() as f64) + 8.0;
            let scale = (w.min(h) / total).max(1.0);
            let quiet = 4.0 * scale;
            cr.set_source_rgb(0.0, 0.0, 0.0);
            for (y, row) in modules.iter().enumerate() {
                for (x, on) in row.iter().enumerate() {
                    if *on {
                        cr.rectangle(
                            quiet + x as f64 * scale,
                            quiet + y as f64 * scale,
                            scale,
                            scale,
                        );
                    }
                }
            }
            let _ = cr.fill();
        });
    }
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 12);
    box_.append(&area);
    let addr = gtk::Label::builder()
        .label(&address)
        .selectable(true)
        .wrap(true)
        .xalign(0.5)
        .css_classes(["monospace"])
        .build();
    addr.set_widget_name("agent-local-other-qr-address");
    box_.append(&addr);
    d.set_extra_child(Some(&box_));
    d.add_response("close", "Close");
    d.set_default_response(Some("close"));
    d.set_close_response("close");
    let p = page.clone();
    d.connect_response(None, move |_, _| {
        p.devices.qr_dialog.replace(None);
    });
    page.devices.qr_text.replace(Some(address));
    page.devices.qr_dialog.replace(Some(d.clone()));
    crate::local_ai_page::present_pub(page, &d);
}

fn log_action(page: &LocalAi, app: &str, action: &str, backup: Option<&std::path::Path>) {
    let dirs = page.backend.dirs();
    gimbal_ai::log::event(
        &dirs.log(),
        "connect",
        &[
            ("app", app.to_string()),
            ("action", action.to_string()),
            (
                "backup",
                backup
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "-".into()),
            ),
        ],
    );
}

/// The Connect dialog for one app, from Local AI or the Tools section.
pub fn open_connect(page: &Rc<LocalAi>, app: &'static str) {
    if !ai_on(page) {
        return;
    }
    let title = app_title(app);
    let env = page.connect_env();
    let models = connect_models(page);
    let base = local_base_url();
    let tools = local_tools_url(app);
    let Some(preview) = apps::preview(&env, app, &base, &tools, &models, false) else {
        return;
    };
    let d = adw::AlertDialog::builder()
        .heading(format!("Connect {title}"))
        .body({
            let mut b = if preview.fallback {
                format!(
                    "{} It goes in {}.",
                    preview.fallback_reason.as_deref().unwrap_or(""),
                    preview.path_text
                )
            } else {
                format!("Gimbal will add these entries to {}.", preview.path_text)
            };
            if !preview.conflicts.is_empty() {
                b.push_str(&format!(
                    "\n\n{title} already has {}. Connect replaces it.",
                    preview.conflicts.join(" and ")
                ));
            }
            b
        })
        .build();
    d.set_widget_name("agent-connect-dialog");
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let path = gtk::Label::builder()
        .label(&preview.path_text)
        .selectable(true)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    path.set_widget_name("agent-connect-path");
    box_.append(&path);
    let lines = gtk::Label::builder()
        .label(&preview.lines)
        .selectable(true)
        .wrap(false)
        .xalign(0.0)
        .css_classes(["monospace"])
        .build();
    lines.set_widget_name("agent-connect-lines");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&lines)
        .min_content_width(520)
        .min_content_height(200)
        .max_content_height(320)
        .height_request(200)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    box_.append(&scroll);
    let note_label = gtk::Label::builder()
        .label(&preview.note)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    note_label.set_widget_name("agent-connect-note");
    box_.append(&note_label);
    if let Some(extra) = &preview.extra_line {
        let ex = gtk::Label::builder()
            .label(extra)
            .wrap(true)
            .xalign(0.0)
            .css_classes(["caption"])
            .build();
        ex.set_widget_name("agent-connect-extra");
        box_.append(&ex);
    }
    let mut web_off: Option<gtk::CheckButton> = None;
    if preview.web_off_option {
        let c = gtk::CheckButton::with_label("Turn off Hermes's own web tools");
        c.set_widget_name("agent-connect-hermes-web-off");
        c.set_active(false);
        let (env2, base2, tools2, models2, lines2) = (
            env.clone(),
            base.clone(),
            tools.clone(),
            models.clone(),
            lines.clone(),
        );
        let app_id = preview.app;
        c.connect_toggled(move |c| {
            if let Some(p) = apps::preview(&env2, app_id, &base2, &tools2, &models2, c.is_active())
            {
                lines2.set_label(&p.lines);
            }
        });
        box_.append(&c);
        web_off = Some(c);
    }
    d.set_extra_child(Some(&box_));
    let replace = !preview.conflicts.is_empty();
    if preview.fallback {
        d.add_response("close", "Close");
        d.add_response("copy", "Copy");
        d.set_response_appearance("copy", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("close"));
        d.set_close_response("close");
        let copy_text = preview.lines.clone();
        let p = page.clone();
        d.connect_response(Some("copy"), move |_, _| {
            if let Some(display) = gtk::gdk::Display::default() {
                display.clipboard().set_text(&copy_text);
            }
        });
        d.connect_response(Some("close"), move |_, _| {
            p.devices.connect_dialog.replace(None);
        });
    } else {
        d.add_response("cancel", "Cancel");
        d.add_response("connect", "Connect");
        if replace {
            d.set_response_appearance("connect", adw::ResponseAppearance::Destructive);
        } else {
            d.set_response_appearance("connect", adw::ResponseAppearance::Suggested);
        }
        d.set_default_response(Some("cancel"));
        d.set_close_response("cancel");
        let (p, env2, models2, base2, tools2, title2) = (
            page.clone(),
            env.clone(),
            models.clone(),
            base.clone(),
            tools.clone(),
            title,
        );
        let checkbox = web_off.clone();
        d.connect_response(None, move |_, r| {
            p.devices.connect_dialog.replace(None);
            if r != "connect" {
                return;
            }
            let web = checkbox.as_ref().is_some_and(|c| c.is_active());
            let (env3, models3, base3, tools3, p2) = (
                env2.clone(),
                models2.clone(),
                base2.clone(),
                tools2.clone(),
                p.clone(),
            );
            glib::spawn_future_local(async move {
                let res = gio::spawn_blocking(move || {
                    apps::connect(&env3, app, &base3, &tools3, &models3, web, replace)
                })
                .await
                .unwrap_or_else(|_| Err("It stopped.".into()));
                match res {
                    Ok(rec) => {
                        log_action(
                            &p2,
                            app,
                            "connect",
                            rec.backup.as_deref().map(std::path::Path::new),
                        );
                        note(&p2, &format!("{title2} is connected."));
                    }
                    Err(e) => note(&p2, &format!("{title2} wasn't connected: {e}")),
                }
                draw(&p2);
            });
        });
    }
    page.devices.connect_dialog.replace(Some(ConnectDialog {
        app: preview.app,
        dialog: d.clone(),
        preview,
        web_off,
        lines,
        env,
        models,
        base_url: base,
        tools_url: tools,
    }));
    crate::local_ai_page::present_pub(page, &d);
}

/// Update… for OpenCode: shows the change and rewrites only Gimbal's
/// entries.
pub fn open_update(page: &Rc<LocalAi>) {
    if !ai_on(page) {
        return;
    }
    let env = page.connect_env();
    let connected = core::Connected::load(&env.connected_path());
    let Some(rec) = connected.apps.get(core::OPENCODE).cloned() else {
        note(page, "OpenCode isn't connected.");
        return;
    };
    let models = connect_models(page);
    let base = local_base_url();
    let tools = local_tools_url(core::OPENCODE);
    let path = env.opencode_path();
    let text = std::fs::read_to_string(&path).ok();
    let new_text = core::opencode_added_text(&base, &tools, &models);
    let changes_line = rec
        .block
        .as_ref()
        .and_then(|b| b.pointer("/provider/local"))
        .and_then(|old| {
            core::opencode_changes(old, &core::opencode_local_block(&base, &models))
                .line("OpenCode")
        })
        .unwrap_or_else(|| "OpenCode's list is changed.".into());
    let hand_edited = text
        .as_deref()
        .zip(rec.block.as_ref())
        .is_some_and(|(t, b)| core::opencode_hand_edited(t, b));
    let current_text = if hand_edited {
        text.as_deref().and_then(|t| {
            let v = core::parse_json(t)?;
            let mut out = serde_json::Map::new();
            let mut p = serde_json::Map::new();
            if let Some(l) = v.pointer("/provider/local") {
                p.insert("local".into(), l.clone());
            }
            if let Some(m) = v.pointer("/mcp/servers/gimbal") {
                let mut mm = serde_json::Map::new();
                mm.insert("gimbal".into(), m.clone());
                out.insert("mcp".into(), serde_json::Value::Object(mm));
            }
            if !p.is_empty() {
                out.insert("provider".into(), serde_json::Value::Object(p));
            }
            Some(core::pretty_json(&serde_json::Value::Object(out)))
        })
    } else {
        None
    };
    let backup_name = apps::backup_path(&path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let d = adw::AlertDialog::builder()
        .heading("Update OpenCode")
        .body(if hand_edited {
            format!("{changes_line} You changed Gimbal's entry by hand. Replace it? A copy of the file is kept as {backup_name} first.")
        } else {
            format!("{changes_line} Gimbal will rewrite only its own entries. A copy of the file is kept as {backup_name} first.")
        })
        .build();
    d.set_widget_name("agent-local-other-update-dialog");
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
    if let Some(cur) = &current_text {
        let h = gtk::Label::builder()
            .label("Now in OpenCode's file:")
            .xalign(0.0)
            .css_classes(["caption"])
            .build();
        box_.append(&h);
        let cl = gtk::Label::builder()
            .label(cur)
            .selectable(true)
            .wrap(true)
            .xalign(0.0)
            .css_classes(["monospace"])
            .build();
        cl.set_widget_name("agent-update-current");
        box_.append(&cl);
    }
    let h2 = gtk::Label::builder()
        .label("Gimbal will write:")
        .xalign(0.0)
        .css_classes(["caption"])
        .build();
    box_.append(&h2);
    let nl = gtk::Label::builder()
        .label(&new_text)
        .selectable(true)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["monospace"])
        .build();
    nl.set_widget_name("agent-update-lines");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&nl)
        .min_content_height(180)
        .max_content_height(300)
        .height_request(180)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    box_.append(&scroll);
    d.set_extra_child(Some(&box_));
    d.add_response("cancel", "Cancel");
    d.add_response("update", "Update");
    d.set_response_appearance("update", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let (p, env2, models2, base2, tools2) = (
        page.clone(),
        env.clone(),
        models.clone(),
        base.clone(),
        tools.clone(),
    );
    d.connect_response(None, move |_, r| {
        p.devices.update_dialog.replace(None);
        if r != "update" {
            return;
        }
        let (env3, models3, base3, tools3, p2) = (
            env2.clone(),
            models2.clone(),
            base2.clone(),
            tools2.clone(),
            p.clone(),
        );
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || {
                apps::update_opencode(&env3, &base3, &tools3, &models3, hand_edited)
            })
            .await
            .unwrap_or_else(|_| Err("It stopped.".into()));
            match res {
                Ok(rec) => {
                    log_action(
                        &p2,
                        core::OPENCODE,
                        "update",
                        rec.backup.as_deref().map(std::path::Path::new),
                    );
                    note(&p2, "OpenCode's list is updated.");
                }
                Err(e) => note(&p2, &format!("OpenCode wasn't updated: {e}")),
            }
            draw(&p2);
        });
    });
    page.devices.update_dialog.replace(Some(UpdateDialog {
        dialog: d.clone(),
        hand_edited,
        changes_line,
        current_text,
        new_text,
        env,
        models,
        base_url: base,
        tools_url: tools,
    }));
    crate::local_ai_page::present_pub(page, &d);
}

fn disconnect_lines(page: &Rc<LocalAi>, env: &Env, app: &str) -> (String, String) {
    let connected = core::Connected::load(&env.connected_path());
    let rec = connected.apps.get(app);
    let path = match app {
        core::OPENCODE => env.opencode_path(),
        core::CLAUDE_CODE => env.claude_path(),
        _ => env.hermes_path(),
    };
    let lines = match app {
        core::OPENCODE => {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let v = core::parse_json(&text);
            let mut out = serde_json::Map::new();
            let mut p = serde_json::Map::new();
            if let Some(l) = v.as_ref().and_then(|v| v.pointer("/provider/local")) {
                p.insert("local".into(), l.clone());
            }
            if let Some(m) = v.as_ref().and_then(|v| v.pointer("/mcp/servers/gimbal")) {
                let mut mm = serde_json::Map::new();
                mm.insert("gimbal".into(), m.clone());
                out.insert("mcp".into(), serde_json::Value::Object(mm));
            }
            if !p.is_empty() {
                out.insert("provider".into(), serde_json::Value::Object(p));
            }
            if out.is_empty() {
                "provider.local and mcp.servers.gimbal".into()
            } else {
                core::pretty_json(&serde_json::Value::Object(out))
            }
        }
        core::CLAUDE_CODE => core::command_line("claude", &core::claude_remove_args()),
        _ => {
            let mut s = format!(
                "{}\n{}",
                core::command_line("hermes", &core::hermes_mcp_remove_args()),
                core::command_line("hermes", &core::hermes_provider_unset_args())
            );
            if rec.and_then(|r| r.web_off).unwrap_or(false) {
                s.push_str("\nand Hermes's own web tools are turned back on.");
            }
            s
        }
    };
    let _ = page;
    (lines, path.display().to_string())
}

pub fn open_disconnect(page: &Rc<LocalAi>, app: &'static str) {
    if !ai_on(page) {
        return;
    }
    let title = app_title(app);
    let env = page.connect_env();
    let (lines, path) = disconnect_lines(page, &env, app);
    let existed = std::path::Path::new(&path).exists();
    let backup_note = if existed {
        let name = apps::backup_path(std::path::Path::new(&path))
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("A copy of the file is kept as {name} first.")
    } else {
        String::new()
    };
    let shown_path = match std::path::Path::new(&path).strip_prefix(&env.home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.clone(),
    };
    let d = adw::AlertDialog::builder()
        .heading(format!("Disconnect {title}?"))
        .body(format!(
            "Gimbal will take out only the entries it added to {shown_path}. {backup_note}"
        ))
        .build();
    d.set_widget_name("agent-local-other-disconnect-dialog");
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let lines_label = gtk::Label::builder()
        .label(&lines)
        .selectable(true)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["monospace"])
        .build();
    lines_label.set_widget_name("agent-disconnect-lines");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&lines_label)
        .min_content_height(60)
        .max_content_height(240)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    box_.append(&scroll);
    let note_label = gtk::Label::builder()
        .label(&backup_note)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    note_label.set_widget_name("agent-disconnect-note");
    box_.append(&note_label);
    d.set_extra_child(Some(&box_));
    d.add_response("cancel", "Cancel");
    d.add_response("disconnect", "Disconnect");
    d.set_response_appearance("disconnect", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let (p, env2, title2) = (page.clone(), env.clone(), title);
    d.connect_response(None, move |_, r| {
        p.devices.disconnect_dialog.replace(None);
        if r != "disconnect" {
            return;
        }
        let (env3, p2) = (env2.clone(), p.clone());
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || apps::disconnect(&env3, app))
                .await
                .unwrap_or_else(|_| Err("It stopped.".into()));
            match res {
                Ok(backup) => {
                    log_action(&p2, app, "disconnect", backup.as_deref());
                    note(&p2, &format!("{title2} is disconnected."));
                }
                Err(e) => note(&p2, &format!("{title2} wasn't disconnected: {e}")),
            }
            draw(&p2);
        });
    });
    page.devices
        .disconnect_dialog
        .replace(Some(DisconnectDialog {
            dialog: d.clone(),
            app,
            env,
        }));
    crate::local_ai_page::present_pub(page, &d);
}
