// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Network (gimbal-manager-prompts/M10-network.md): what Wi-Fi
//! (M1) left out.
//! - **Connections:** each wired port and the Wi-Fi network in use, with
//!   Details and IP settings (automatic or manual).
//! - **VPN:** each VPN with a switch; added from a file (WireGuard `.conf`,
//!   OpenVPN `.ovpn` through NetworkManager's own import) or typed in
//!   (IPsec, OpenConnect); a VPN's own dialog (details, all traffic or only
//!   its networks, Forget).
//! - **Tailscale** (NE10): on or off, the exit node (your devices, Mullvad's
//!   servers by region and country; a country's fastest server or a city,
//!   M35), the local network while connected, and Gimbal's exit-node tile on
//!   Noctalia's bar (M35 EN4, through `noctalia msg` only). Not a
//!   NetworkManager VPN: the `tailscale` command, as its operator.
//!
//! No root (NE5). Passwords are asked by Noctalia, NetworkManager's secret
//! agent on Gimbal (step 0); the group key of an IPsec VPN is saved, its
//! password asked every time unless "Save the password" (NE3).
//!
//! The stand-in (`apps_page::Source::Fake`) uses its folder: `network.json`
//! (an `Overview`), `network-details.json`, `network-ip4.json` (settings
//! path → `Ip4`), `tailscale.json` (Tailscale's status), `tailscale-lan`,
//! and records what the page did in `network-calls` and `tailscale-calls`.
//! M35: `ping-times.json` (Tailscale IP → ms; a server not in it doesn't
//! answer; each timed server is recorded as `ping <ip>`), `tailscale-suggest`
//! (`tailscale exit-node suggest`'s answer), `noctalia-bar` ("true" or
//! "false"; absent: Noctalia isn't running), `noctalia-fails`, and the
//! switch's changes in `noctalia-calls`. Never the real `noctalia` or
//! `ping`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::exit_nodes::{self as en, Fallback};
use gm_core::ipconfig::{Details, Ip4};
use gm_core::tailscale::{self as ts, Backend, Status};
use gm_core::vpn::{self, Ipsec, OpenConnect, Overview, State, Vpn, WireGuard};
use gm_network::net::Watch;

use crate::apps_page::Source;

pub struct NetworkPage {
    pub root: gtk::Widget,
    fake: Option<PathBuf>,
    pub overview: RefCell<Overview>,
    pub tailscale: RefCell<Option<Status>>,
    pub lan: Cell<Option<bool>>,
    pub status: gtk::Label,
    top: adw::PreferencesGroup,
    pub conn_group: adw::PreferencesGroup,
    pub conn_rows: RefCell<Vec<adw::ActionRow>>,
    pub vpn_group: adw::PreferencesGroup,
    pub vpn_rows: RefCell<Vec<(Vpn, adw::ActionRow, gtk::Switch)>>,
    pub add_vpn: adw::ButtonRow,
    pub ts_group: adw::PreferencesGroup,
    pub ts_on: adw::SwitchRow,
    pub ts_sign_in: adw::ButtonRow,
    pub ts_exit: adw::ActionRow,
    /// Gimbal's exit-node tile on Noctalia's bar (M35 EN4).
    pub ts_bar: adw::SwitchRow,
    pub ts_lan: adw::SwitchRow,
    /// Whether the tile is on the bar; `None`: Noctalia isn't running.
    pub on_bar: Cell<Option<bool>>,
    /// The country whose fastest server is being found (its code).
    pub finding: RefCell<Option<String>>,
    /// The last country pick: (server, ms, fallback), for the Exit node
    /// row's words.
    last_pick: RefCell<Option<LastPick>>,
    /// `--exit-nodes`: open the list once Tailscale has been read.
    open_exits_soon: Cell<bool>,
    /// The open dialogs, for the tests.
    pub details: RefCell<Option<Rc<DetailsDialog>>>,
    pub adding: RefCell<Option<Rc<AddDialog>>>,
    pub exits: RefCell<Option<Rc<ExitDialog>>>,
    watch: RefCell<Option<Watch>>,
    soon: RefCell<Option<glib::SourceId>>,
    poll: RefCell<Option<glib::SourceId>>,
    filling: Cell<bool>,
}

/// A country pick's server, time and fallback (M35).
type LastPick = (String, Option<f64>, Option<Fallback>);

/// A connection's Details and IP settings (and a VPN's own settings).
pub struct DetailsDialog {
    pub dialog: adw::Dialog,
    pub settings: String,
    pub lines: adw::PreferencesGroup,
    pub method: adw::ComboRow,
    pub address: adw::EntryRow,
    pub router: adw::EntryRow,
    pub dns: adw::EntryRow,
    pub save: gtk::Button,
    pub message: gtk::Label,
    /// VPNs only.
    pub all_traffic: Option<adw::SwitchRow>,
    pub forget: Option<adw::ButtonRow>,
}

/// "Add a VPN".
pub struct AddDialog {
    pub dialog: adw::Dialog,
    pub kind: adw::ComboRow,
    pub name: adw::EntryRow,
    pub gateway: adw::EntryRow,
    pub ike: adw::ComboRow,
    pub aggressive: adw::SwitchRow,
    pub group: adw::EntryRow,
    pub gateway_id: adw::EntryRow,
    pub user: adw::EntryRow,
    pub group_key: adw::PasswordEntryRow,
    pub save_password: adw::SwitchRow,
    pub password: adw::PasswordEntryRow,
    pub proposals: adw::EntryRow,
    pub protocol: adw::ComboRow,
    pub ipsec_group: adw::PreferencesGroup,
    pub oc_group: adw::PreferencesGroup,
    pub add: gtk::Button,
    pub message: gtk::Label,
}

/// "Exit node".
pub struct ExitDialog {
    pub dialog: adw::Dialog,
    pub search: gtk::SearchEntry,
    /// Why a country's pick failed.
    pub message: gtk::Label,
    pub list: adw::PreferencesPage,
    groups: RefCell<Vec<adw::PreferencesGroup>>,
    /// The country or state whose cities are shown (its code: "SE",
    /// "US-TX").
    pub open_cities: RefCell<Option<String>>,
    /// The country whose states are shown ("US").
    pub open_states: RefCell<Option<String>>,
}

fn present_dialog(page: &NetworkPage, d: &adw::Dialog) {
    d.present(Some(&page.root));
}

fn dialog(
    title: &str,
    content: &impl IsA<gtk::Widget>,
    bottom: Option<&gtk::Widget>,
) -> adw::Dialog {
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(content));
    if let Some(b) = bottom {
        view.add_bottom_bar(b);
    }
    adw::Dialog::builder()
        .title(title)
        .content_width(500)
        .content_height(620)
        .child(&view)
        .build()
}

fn message_label(name: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["error"])
        .visible(false)
        .build();
    l.set_widget_name(name);
    l
}

fn tell(l: &gtk::Label, text: &str) {
    l.set_label(text);
    l.set_visible(!text.is_empty());
}

pub fn build(source: &Source) -> Rc<NetworkPage> {
    let fake = match source {
        Source::Fake(dir) => Some(dir.clone()),
        Source::System => None,
    };
    let prefs = adw::PreferencesPage::new();
    let status = message_label("net-status");
    status.set_visible(true);
    let top = adw::PreferencesGroup::new();
    top.add(&status);
    top.set_visible(false);

    let conn_group = adw::PreferencesGroup::builder()
        .title("Connections")
        .build();

    let vpn_group = adw::PreferencesGroup::builder()
        .title("VPN")
        .description("Passwords are asked when you connect; Noctalia asks on its panel.")
        .build();
    let add_vpn = adw::ButtonRow::builder()
        .title("Add a VPN…")
        .start_icon_name("list-add-symbolic")
        .build();
    add_vpn.set_widget_name("net-add-vpn");
    vpn_group.add(&add_vpn);

    let ts_group = adw::PreferencesGroup::builder().title("Tailscale").build();
    let ts_on = adw::SwitchRow::builder().title("Tailscale").build();
    ts_on.set_widget_name("net-ts-on");
    let ts_sign_in = adw::ButtonRow::builder()
        .title("Sign in…")
        .end_icon_name("adw-external-link-symbolic")
        .build();
    ts_sign_in.set_widget_name("net-ts-sign-in");
    let ts_exit = adw::ActionRow::builder()
        .title("Exit node")
        .activatable(true)
        .build();
    ts_exit.set_widget_name("net-ts-exit");
    ts_exit.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let ts_bar = adw::SwitchRow::builder()
        .title("Show on the top bar")
        .subtitle("Pick an exit node from the top bar")
        .build();
    ts_bar.set_widget_name("net-ts-bar");
    let ts_lan = adw::SwitchRow::builder()
        .title("Use the local network while connected")
        .subtitle("Printers and your router stay reachable")
        .build();
    ts_lan.set_widget_name("net-ts-lan");
    ts_group.add(&ts_on);
    ts_group.add(&ts_sign_in);
    ts_group.add(&ts_exit);
    ts_group.add(&ts_bar);
    ts_group.add(&ts_lan);
    ts_group.set_visible(false);

    prefs.add(&top);
    prefs.add(&conn_group);
    prefs.add(&vpn_group);
    prefs.add(&ts_group);

    let page = Rc::new(NetworkPage {
        root: prefs.upcast(),
        fake,
        overview: RefCell::default(),
        tailscale: RefCell::default(),
        lan: Cell::new(None),
        status,
        top,
        conn_group,
        conn_rows: RefCell::default(),
        vpn_group,
        vpn_rows: RefCell::default(),
        add_vpn,
        ts_group,
        ts_on,
        ts_sign_in,
        ts_exit,
        ts_bar,
        ts_lan,
        on_bar: Cell::new(None),
        finding: RefCell::default(),
        last_pick: RefCell::default(),
        open_exits_soon: Cell::new(false),
        details: RefCell::default(),
        adding: RefCell::default(),
        exits: RefCell::default(),
        watch: RefCell::default(),
        soon: RefCell::default(),
        poll: RefCell::default(),
        filling: Cell::new(false),
    });
    connect(&page);
    page
}

fn connect(page: &Rc<NetworkPage>) {
    let p = page.clone();
    page.add_vpn.connect_activated(move |_| show_add(&p));
    let p = page.clone();
    page.ts_on.connect_active_notify(move |r| {
        if !p.filling.get() {
            let args = if r.is_active() { ts::up() } else { ts::down() };
            tailscale(&p, args);
        }
    });
    let p = page.clone();
    page.ts_lan.connect_active_notify(move |r| {
        if !p.filling.get() {
            tailscale(&p, ts::set_lan(r.is_active()));
        }
    });
    let p = page.clone();
    page.ts_exit.connect_activated(move |_| show_exits(&p));
    let p = page.clone();
    page.ts_bar.connect_active_notify(move |r| {
        if !p.filling.get() {
            set_bar(&p, r.is_active());
        }
    });
    let p = page.clone();
    page.ts_sign_in.connect_activated(move |_| sign_in(&p));
    let p = page.clone();
    page.root.connect_map(move |_| shown(&p));
    let p = page.clone();
    page.root.connect_unmap(move |_| {
        p.watch.replace(None);
        if let Some(id) = p.poll.take() {
            id.remove();
        }
    });
}

fn say(page: &NetworkPage, text: &str) {
    page.status.set_label(text);
    page.top.set_visible(!text.is_empty());
}

/// Shown: read, then follow NetworkManager (NE8) and Tailscale (every
/// three seconds) while shown.
fn shown(page: &Rc<NetworkPage>) {
    refresh(page);
    if page.fake.is_some() {
        return;
    }
    refresh_bar(page);
    if page.poll.borrow().is_none() {
        let weak = Rc::downgrade(page);
        let id = glib::timeout_add_local(std::time::Duration::from_secs(3), move || {
            match weak.upgrade() {
                Some(p) => {
                    refresh_tailscale(&p);
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            }
        });
        page.poll.replace(Some(id));
    }
    if page.watch.borrow().is_none() {
        let weak = Rc::downgrade(page);
        glib::spawn_future_local(async move {
            let w = weak.clone();
            let watch = gm_network::net::watch(move || {
                if let Some(p) = w.upgrade() {
                    refresh_soon(&p);
                }
            })
            .await;
            if let Some(p) = weak.upgrade()
                && p.root.is_mapped()
            {
                p.watch.replace(watch);
            }
        });
    }
}

fn refresh_soon(page: &Rc<NetworkPage>) {
    if page.soon.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(page);
    let id = glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
        if let Some(p) = weak.upgrade() {
            p.soon.replace(None);
            refresh(&p);
        }
    });
    page.soon.replace(Some(id));
}

fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn record(dir: &Path, file: &str, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(file))
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Reads NetworkManager and Tailscale again.
pub fn refresh(page: &Rc<NetworkPage>) {
    if let Some(dir) = &page.fake {
        page.overview.replace(read_json(&dir.join("network.json")));
        fill(page);
        refresh_tailscale(page);
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let o = gm_network::net::overview().await;
        let Some(p) = weak.upgrade() else { return };
        match o {
            Ok(o) => {
                p.overview.replace(o);
                fill(&p);
            }
            Err(e) => say(&p, &format!("Couldn't read NetworkManager ({e}).")),
        }
    });
    refresh_tailscale(page);
}

fn refresh_tailscale(page: &Rc<NetworkPage>) {
    if let Some(dir) = &page.fake {
        let s = std::fs::read_to_string(dir.join("tailscale.json"))
            .ok()
            .and_then(|t| Status::parse(&t).ok());
        page.tailscale.replace(s);
        page.lan.set(
            std::fs::read_to_string(dir.join("tailscale-lan"))
                .ok()
                .map(|t| t.trim() == "true"),
        );
        page.on_bar.set(
            std::fs::read_to_string(dir.join("noctalia-bar"))
                .ok()
                .map(|t| t.trim() == "true"),
        );
        fill_tailscale(page);
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let s = gm_system::tailscale::status().await;
        let lan = if s.is_some() {
            gm_system::tailscale::lan_access().await
        } else {
            None
        };
        if let Some(p) = weak.upgrade() {
            p.tailscale.replace(s);
            p.lan.set(lan);
            fill_tailscale(&p);
        }
    });
}

fn fill(page: &Rc<NetworkPage>) {
    page.filling.set(true);
    let o = page.overview.borrow().clone();
    // Connections: wired ports, then the Wi-Fi network in use.
    for r in page.conn_rows.take() {
        page.conn_group.remove(&r);
    }
    let mut rows = Vec::new();
    for (i, w) in o.wired.iter().enumerate() {
        let title = if o.wired.len() > 1 {
            format!("Wired ({})", w.interface)
        } else {
            "Wired".to_string()
        };
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(w.subtitle())
            .build();
        row.set_widget_name(&format!("net-wired-{i}"));
        if !w.settings.is_empty() {
            details_button(
                page,
                &row,
                &w.connection,
                Some(&w.device),
                None,
                &w.settings,
                false,
            );
        }
        page.conn_group.add(&row);
        rows.push(row);
    }
    if let Some(wifi) = &o.wifi {
        let row = adw::ActionRow::builder()
            .title("Wi-Fi")
            .subtitle(format!("Connected · {}", wifi.name))
            .build();
        row.set_widget_name("net-wifi");
        details_button(
            page,
            &row,
            &wifi.name,
            Some(&wifi.device),
            None,
            &wifi.settings,
            false,
        );
        page.conn_group.add(&row);
        rows.push(row);
    }
    page.conn_group.set_visible(!rows.is_empty());
    page.conn_rows.replace(rows);
    // VPNs.
    for (_, r, _) in page.vpn_rows.take() {
        page.vpn_group.remove(&r);
    }
    let mut rows = Vec::new();
    for (i, v) in o.vpns.iter().enumerate() {
        let row = adw::ActionRow::builder()
            .title(v.name.as_str())
            .subtitle(v.subtitle())
            .use_markup(false)
            .build();
        row.set_widget_name(&format!("net-vpn-{i}"));
        let sw = gtk::Switch::builder().valign(gtk::Align::Center).build();
        sw.set_widget_name(&format!("net-vpn-{i}-switch"));
        sw.set_active(matches!(v.state, State::On | State::Connecting));
        let (p, vv) = (page.clone(), v.clone());
        sw.connect_state_set(move |_, on| {
            if !p.filling.get() {
                switch_vpn(&p, &vv, on);
            }
            glib::Propagation::Proceed
        });
        row.add_suffix(&sw);
        details_button(
            page,
            &row,
            &v.name,
            None,
            v.active.as_deref(),
            &v.path,
            true,
        );
        page.vpn_group.remove(&page.add_vpn);
        page.vpn_group.add(&row);
        page.vpn_group.add(&page.add_vpn);
        rows.push((v.clone(), row, sw));
    }
    page.vpn_rows.replace(rows);
    page.filling.set(false);
}

fn fill_tailscale(page: &Rc<NetworkPage>) {
    page.filling.set(true);
    let s = page.tailscale.borrow().clone();
    match s {
        None => page.ts_group.set_visible(false),
        Some(s) => {
            page.ts_group.set_visible(true);
            let running = s.backend == Backend::Running;
            let signed_out = s.backend == Backend::NeedsLogin;
            page.ts_on.set_active(running);
            page.ts_on.set_sensitive(!signed_out);
            let mut sub = s.backend.words().to_string();
            if running && !s.self_name.is_empty() {
                sub = format!("{sub} · {} · {}", s.self_name, s.self_ip);
            }
            if signed_out {
                sub = format!("{sub} · Sign in to turn it on");
            }
            page.ts_on.set_subtitle(&sub);
            page.ts_group
                .set_description((!s.tailnet.is_empty()).then_some(s.tailnet.as_str()));
            page.ts_sign_in.set_visible(signed_out);
            page.ts_exit.set_visible(running && !s.nodes.is_empty());
            let words = match (s.current(), page.last_pick.borrow().as_ref()) {
                (Some(c), Some((ip, ms, fb))) if &c.ip == ip => en::pick_words(c, *ms, *fb),
                _ => s.exit_words(),
            };
            page.ts_exit.set_subtitle(&words);
            page.ts_bar
                .set_visible(running && page.on_bar.get().is_some());
            page.ts_bar.set_active(page.on_bar.get().unwrap_or(false));
            page.ts_lan.set_visible(running && s.current().is_some());
            page.ts_lan.set_active(page.lan.get().unwrap_or(false));
        }
    }
    page.filling.set(false);
    if page.open_exits_soon.get() && page.ts_exit.is_visible() && page.exits.borrow().is_none() {
        page.open_exits_soon.set(false);
        let weak = Rc::downgrade(page);
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                show_exits(&p);
            }
        });
    }
}

/// `--exit-nodes`: the Exit node list, as soon as Tailscale has been read.
pub fn open_exits(page: &Rc<NetworkPage>) {
    page.open_exits_soon.set(true);
    refresh_tailscale(page);
}

/// Whether Gimbal's tile is on Noctalia's bar (asked only while the page is
/// shown and after the switch: each ask is a few `noctalia msg` calls).
fn refresh_bar(page: &Rc<NetworkPage>) {
    if page.fake.is_some() {
        refresh_tailscale(page);
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let on = gio::spawn_blocking(|| gm_system::exit_nodes::on_bar(&Default::default()))
            .await
            .ok()
            .flatten();
        if let Some(p) = weak.upgrade() {
            p.on_bar.set(on);
            fill_tailscale(&p);
        }
    });
}

/// EN4: puts Gimbal's tile on Noctalia's bar or takes it off, through
/// Noctalia's own commands.
fn set_bar(page: &Rc<NetworkPage>, on: bool) {
    if let Some(dir) = &page.fake {
        record(dir, "noctalia-calls", if on { "on" } else { "off" });
        match std::fs::read_to_string(dir.join("noctalia-fails")) {
            Ok(text) => say(
                page,
                &format!("The top bar didn't take the change. {}", text.trim()),
            ),
            Err(_) => {
                say(page, "");
                let _ = std::fs::write(dir.join("noctalia-bar"), on.to_string());
            }
        }
        let weak = Rc::downgrade(page);
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                refresh_tailscale(&p);
            }
        });
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let r =
            gio::spawn_blocking(move || gm_system::exit_nodes::set_on_bar(&Default::default(), on))
                .await
                .unwrap_or_else(|_| Err("The top bar didn't take the change.".into()));
        if let Some(p) = weak.upgrade() {
            say(&p, r.err().as_deref().unwrap_or(""));
            refresh_bar(&p);
        }
    });
}

/// EN2/EN3: a country's fastest server, set as the exit node. The list stays
/// open, its row spinning, until it's done.
pub fn find_fastest(page: &Rc<NetworkPage>, code: &str) {
    if page.finding.borrow().is_some() {
        return;
    }
    page.finding.replace(Some(code.to_string()));
    if let Some(d) = page.exits.borrow().as_ref() {
        d.message.set_visible(false);
    }
    refill_exits(page);
    if let Some(dir) = page.fake.clone() {
        let pick = fake_fastest(page, &dir, code);
        let weak = Rc::downgrade(page);
        let code = code.to_string();
        // After the spinner has been seen, as the real pings take a moment.
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                picked(&p, &code, pick);
            }
        });
        return;
    }
    let weak = Rc::downgrade(page);
    let code = code.to_string();
    glib::spawn_future_local(async move {
        let c = code.clone();
        let r = gio::spawn_blocking(move || {
            let t = gm_system::exit_nodes::Tools::default();
            gm_system::exit_nodes::fastest(&t, &gm_system::exit_nodes::cache_path(), &c)
        })
        .await
        .unwrap_or_else(|_| Err("Couldn't find the fastest server.".into()));
        if let Some(p) = weak.upgrade() {
            picked(&p, &code, r);
        }
    });
}

/// The stand-in's EN2: gm-core's choice with `ping-times.json`'s times and
/// `tailscale-suggest`'s server, then `set` through the Tailscale stand-in.
fn fake_fastest(page: &Rc<NetworkPage>, dir: &Path, code: &str) -> Result<en::Pick, String> {
    let s = page
        .tailscale
        .borrow()
        .clone()
        .ok_or("Tailscale isn't running.")?;
    let country = en::country(&s, code)
        .ok_or_else(|| format!("Mullvad has no servers in “{code}” on this tailnet."))?;
    let candidates = en::candidates(&country);
    let all: std::collections::HashMap<String, f64> = read_json(&dir.join("ping-times.json"));
    let mut times = std::collections::HashMap::new();
    for n in &candidates {
        record(dir, "tailscale-calls", &format!("ping {}", n.ip));
        if let Some(ms) = all.get(&n.ip) {
            times.insert(n.ip.clone(), *ms);
        }
    }
    let from = if times.is_empty() {
        std::fs::read_to_string(dir.join("tailscale-suggest"))
            .ok()
            .and_then(|t| en::suggested(&t))
            .and_then(|name| en::place_of(&s, &name))
    } else {
        None
    };
    en::decide(&country, &candidates, &times, from)
        .ok_or_else(|| format!("No server in {} is online.", country.name))
}

fn picked(page: &Rc<NetworkPage>, code: &str, r: Result<en::Pick, String>) {
    page.finding.replace(None);
    match r {
        Ok(p) => {
            page.last_pick
                .replace(Some((p.node.ip.clone(), p.ms, p.fallback)));
            if page.fake.is_some() {
                // The stand-in sets it here; the real `fastest` already did.
                set_exit(page, Some(&p.node.ip));
            } else {
                if let Some(d) = page.exits.take() {
                    d.dialog.close();
                }
                say(page, "");
                refresh_tailscale(page);
            }
        }
        Err(e) => {
            say(page, &e);
            if let Some(d) = page.exits.borrow().as_ref() {
                d.message.set_label(&format!("{code}: {e}"));
                d.message.set_visible(true);
            }
            refill_exits(page);
        }
    }
}

fn refill_exits(page: &Rc<NetworkPage>) {
    let d = page.exits.borrow().clone();
    if let Some(d) = d {
        fill_exits(page, &d);
    }
}

/// Runs a `tailscale` command (as the operator), then reads it again.
pub fn tailscale(page: &Rc<NetworkPage>, args: Vec<String>) {
    if let Some(dir) = &page.fake {
        record(dir, "tailscale-calls", &args.join(" "));
        if let Ok(text) = std::fs::read_to_string(dir.join("tailscale-fails")) {
            say(page, &ts::error_words(&text));
        } else {
            say(page, "");
            fake_tailscale(dir, &args);
        }
        // After the switch's own change, as the real command's answer is.
        let weak = Rc::downgrade(page);
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                refresh_tailscale(&p);
            }
        });
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let r = gm_system::tailscale::command(&args).await;
        if let Some(p) = weak.upgrade() {
            say(&p, r.err().as_deref().unwrap_or(""));
            refresh_tailscale(&p);
        }
    });
}

/// The stand-in does what Tailscale would to its status.
fn fake_tailscale(dir: &Path, args: &[String]) {
    let path = dir.join("tailscale.json");
    let Some(mut v) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    else {
        return;
    };
    match args.first().map(String::as_str) {
        Some("down") => v["BackendState"] = "Stopped".into(),
        Some("up") if v["BackendState"] == "Stopped" => v["BackendState"] = "Running".into(),
        Some("set") => {
            let a = args.get(1).cloned().unwrap_or_default();
            if let Some(ip) = a.strip_prefix("--exit-node=") {
                if let Some(peers) = v["Peer"].as_object_mut() {
                    for p in peers.values_mut() {
                        let mine = p["TailscaleIPs"]
                            .as_array()
                            .is_some_and(|l| l.iter().any(|x| x == ip));
                        p["ExitNode"] = (mine && !ip.is_empty()).into();
                    }
                }
            } else if let Some(on) = a.strip_prefix("--exit-node-allow-lan-access=") {
                let _ = std::fs::write(dir.join("tailscale-lan"), on);
            }
        }
        _ => {}
    }
    let _ = std::fs::write(&path, v.to_string());
}

/// Signed out: the sign-in page Tailscale already has opens in the browser;
/// with none, `tailscale up` starts the sign-in and its page opens once
/// Tailscale gives one (another `up` would only make a new page and leave
/// one more `tailscale up` waiting).
fn sign_in(page: &Rc<NetworkPage>) {
    let known = page
        .tailscale
        .borrow()
        .as_ref()
        .map(|s| s.auth_url.clone())
        .filter(|u| !u.is_empty());
    if let Some(dir) = &page.fake {
        match known {
            Some(url) => {
                record(dir, "tailscale-calls", &format!("open {url}"));
                say(page, OPENING);
            }
            None => tailscale(page, ts::up()),
        }
        return;
    }
    if let Some(url) = known {
        open_sign_in(page, &url);
        return;
    }
    say(page, "Starting Tailscale's sign-in…");
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let _ = gio::Subprocess::newv(
            &["tailscale".as_ref(), "up".as_ref()],
            gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
        );
        let mut url = None;
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(500)).await;
            if let Some(s) = gm_system::tailscale::status().await
                && !s.auth_url.is_empty()
            {
                url = Some(s.auth_url);
                break;
            }
        }
        if let Some(p) = weak.upgrade() {
            match url {
                Some(url) => open_sign_in(&p, &url),
                None => say(
                    &p,
                    "Tailscale didn't give a sign-in page. Try again in a moment.",
                ),
            }
            refresh_tailscale(&p);
        }
    });
}

const OPENING: &str = "Tailscale's sign-in page is opening in your browser.";

/// Opens the sign-in page with this window's launch context, so the
/// compositor gets an activation token and brings the browser forward (with
/// none, a browser that's already open only gets a new tab, out of sight).
fn open_sign_in(page: &Rc<NetworkPage>, url: &str) {
    say(page, OPENING);
    let window = page.root.root().and_downcast::<gtk::Window>();
    let weak = Rc::downgrade(page);
    gtk::UriLauncher::new(url).launch(window.as_ref(), gio::Cancellable::NONE, move |r| {
        if let (Err(e), Some(p)) = (r, weak.upgrade()) {
            say(&p, &format!("Couldn't open the browser: {e}"));
        }
    });
}

/// An exit node (`None`: no exit node).
pub fn set_exit(page: &Rc<NetworkPage>, ip: Option<&str>) {
    if let Some(d) = page.exits.take() {
        d.dialog.close();
    }
    tailscale(page, ts::set_exit(ip));
}

fn show_exits(page: &Rc<NetworkPage>) {
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search countries and cities")
        .build();
    search.set_widget_name("net-exit-search");
    let list = adw::PreferencesPage::new();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    search.set_margin_start(12);
    search.set_margin_end(12);
    content.append(&search);
    let message = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .css_classes(["error"])
        .build();
    message.set_margin_start(12);
    message.set_margin_end(12);
    message.set_widget_name("net-exit-message");
    content.append(&message);
    list.set_vexpand(true);
    content.append(&list);
    let d = dialog("Exit node", &content, None);
    let ed = Rc::new(ExitDialog {
        dialog: d.clone(),
        search: search.clone(),
        message,
        list,
        groups: RefCell::default(),
        open_cities: RefCell::default(),
        open_states: RefCell::default(),
    });
    let (p, e) = (page.clone(), ed.clone());
    search.connect_search_changed(move |_| fill_exits(&p, &e));
    let p = page.clone();
    d.connect_closed(move |_| {
        p.exits.replace(None);
    });
    fill_exits(page, &ed);
    page.exits.replace(Some(ed));
    present_dialog(page, &d);
}

fn exit_row(
    page: &Rc<NetworkPage>,
    title: &str,
    sub: &str,
    ip: Option<String>,
    current: bool,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .activatable(true)
        .build();
    if !sub.is_empty() {
        row.set_subtitle(sub);
    }
    if current {
        row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
    }
    row.set_widget_name(&format!("net-exit-{}", ip.as_deref().unwrap_or("none")));
    let p = page.clone();
    row.connect_activated(move |_| set_exit(&p, ip.as_deref()));
    row
}

fn fill_exits(page: &Rc<NetworkPage>, d: &Rc<ExitDialog>) {
    for g in d.groups.take() {
        d.list.remove(&g);
    }
    let Some(s) = page.tailscale.borrow().clone() else {
        return;
    };
    let text = d.search.text().to_string();
    let searching = !text.trim().is_empty();
    let mut groups = Vec::new();
    if !searching {
        let g = adw::PreferencesGroup::new();
        g.add(&exit_row(
            page,
            "None",
            "Your own connection",
            None,
            s.current().is_none(),
        ));
        d.list.add(&g);
        groups.push(g);
        let own = s.own();
        if !own.is_empty() {
            let mine = adw::PreferencesGroup::builder()
                .title("Your devices")
                .build();
            for n in own {
                let sub = if n.online { "" } else { "Offline" };
                mine.add(&exit_row(page, &n.name, sub, Some(n.ip.clone()), n.current));
            }
            d.list.add(&mine);
            groups.push(mine);
        }
    }
    // Mullvad by region (M35 EN3): a country picks its fastest server;
    // "Choose a city" shows its cities, each with its best server. The USA
    // opens its states instead, each picking its own fastest server.
    let finding = page.finding.borrow().clone();
    let mut first = true;
    for region in en::by_region(&s) {
        let mut rows: Vec<gtk::Widget> = Vec::new();
        for c in &region.countries {
            if !c.cities.iter().any(|city| en::city_matches(city, &text)) {
                continue;
            }
            let states = c.states();
            if states.is_empty() {
                rows.push(area_row(page, d, c, finding.as_deref(), 0).upcast());
                rows.extend(city_rows(page, d, c, &text, 24));
                continue;
            }
            rows.push(states_row(page, d, c, states.len()).upcast());
            if !searching && d.open_states.borrow().as_deref() != Some(c.code.as_str()) {
                continue;
            }
            if !searching {
                rows.push(anywhere_row(page, c, finding.as_deref()).upcast());
            }
            for st in &states {
                if st.cities.iter().any(|city| en::city_matches(city, &text)) {
                    rows.push(area_row(page, d, st, finding.as_deref(), 24).upcast());
                    rows.extend(city_rows(page, d, st, &text, 48));
                }
            }
        }
        if rows.is_empty() {
            continue;
        }
        // Group titles are markup: "Central & South America".
        let g = adw::PreferencesGroup::builder()
            .title(glib::markup_escape_text(region.region.name()).as_str())
            .build();
        if first {
            g.set_description(Some(
                "Mullvad, through Tailscale's add-on. Click a country, or a state in the USA, to use its fastest server.",
            ));
            first = false;
        }
        g.set_widget_name(&format!("net-exit-region-{}", region.region.name()));
        for r in rows {
            g.add(&r);
        }
        d.list.add(&g);
        groups.push(g);
    }
    d.groups.replace(groups);
}

/// A country or a US state: click for its fastest server; "Choose a city"
/// when it has more than one.
fn area_row(
    page: &Rc<NetworkPage>,
    d: &Rc<ExitDialog>,
    c: &en::Country,
    finding: Option<&str>,
    indent: i32,
) -> adw::ActionRow {
    let busy = finding == Some(c.code.as_str());
    let sub = if busy {
        "Finding the fastest server…".to_string()
    } else if let Some(city) = c.current_city() {
        format!("In use: {}", city.name)
    } else if c.cities.len() == 1 {
        c.cities[0].name.clone()
    } else {
        format!("{} cities", c.cities.len())
    };
    let row = adw::ActionRow::builder()
        .title(c.name.as_str())
        .subtitle(sub)
        .use_markup(false)
        .activatable(finding.is_none())
        .build();
    row.set_widget_name(&format!("net-exit-country-{}", c.code));
    row.set_margin_start(indent);
    if busy {
        let spinner = adw::Spinner::new();
        spinner.set_widget_name("net-exit-finding");
        row.add_suffix(&spinner);
    } else if c.current {
        row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
    }
    if c.cities.len() > 1 {
        let open = d.open_cities.borrow().as_deref() == Some(c.code.as_str());
        let cities = gtk::ToggleButton::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text("Choose a city")
            .valign(gtk::Align::Center)
            .active(open)
            .css_classes(["flat"])
            .build();
        cities.set_widget_name(&format!("net-exit-cities-{}", c.code));
        cities.update_property(&[gtk::accessible::Property::Label("Choose a city")]);
        let (p, dd, code) = (page.clone(), d.clone(), c.code.clone());
        cities.connect_clicked(move |b| {
            dd.open_cities.replace(b.is_active().then(|| code.clone()));
            let (p, dd) = (p.clone(), dd.clone());
            // Not while the button is still handling its own click.
            glib::idle_add_local_once(move || fill_exits(&p, &dd));
        });
        row.add_suffix(&cities);
    }
    let (p, code) = (page.clone(), c.code.clone());
    row.connect_activated(move |_| find_fastest(&p, &code));
    row
}

/// A country with states (the USA): click to show or hide them. It never
/// connects by itself.
fn states_row(
    page: &Rc<NetworkPage>,
    d: &Rc<ExitDialog>,
    c: &en::Country,
    states: usize,
) -> adw::ActionRow {
    let open = d.open_states.borrow().as_deref() == Some(c.code.as_str());
    let sub = match c.current_city() {
        Some(city) => format!("In use: {}", city.name),
        None => format!("{states} states"),
    };
    let row = adw::ActionRow::builder()
        .title(c.name.as_str())
        .subtitle(sub)
        .use_markup(false)
        .activatable(true)
        .build();
    row.set_widget_name(&format!("net-exit-country-{}", c.code));
    if c.current {
        row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
    }
    row.add_suffix(&gtk::Image::from_icon_name(if open {
        "pan-down-symbolic"
    } else {
        "pan-end-symbolic"
    }));
    let (p, dd, code) = (page.clone(), d.clone(), c.code.clone());
    row.connect_activated(move |_| {
        let now = dd.open_states.borrow().as_deref() == Some(code.as_str());
        dd.open_states.replace((!now).then(|| code.clone()));
        let (p, dd) = (p.clone(), dd.clone());
        glib::idle_add_local_once(move || fill_exits(&p, &dd));
    });
    row
}

/// "Fastest anywhere in the USA": the whole country, only when picked.
fn anywhere_row(page: &Rc<NetworkPage>, c: &en::Country, finding: Option<&str>) -> adw::ActionRow {
    let busy = finding == Some(c.code.as_str());
    let row = adw::ActionRow::builder()
        .title(format!("Fastest anywhere in the {}", c.name))
        .use_markup(false)
        .activatable(finding.is_none())
        .build();
    if busy {
        row.set_subtitle("Finding the fastest server…");
        let spinner = adw::Spinner::new();
        spinner.set_widget_name("net-exit-finding");
        row.add_suffix(&spinner);
    }
    row.set_widget_name(&format!("net-exit-fastest-{}", c.code));
    row.set_margin_start(24);
    let (p, code) = (page.clone(), c.code.clone());
    row.connect_activated(move |_| find_fastest(&p, &code));
    row
}

/// The area's cities, when they're shown (its "Choose a city", or a
/// search); each uses its best server (Tailscale's ranking).
fn city_rows(
    page: &Rc<NetworkPage>,
    d: &Rc<ExitDialog>,
    c: &en::Country,
    text: &str,
    indent: i32,
) -> Vec<gtk::Widget> {
    let searching = !text.trim().is_empty();
    if !searching && d.open_cities.borrow().as_deref() != Some(c.code.as_str()) {
        return Vec::new();
    }
    c.cities
        .iter()
        .filter(|city| en::city_matches(city, text))
        .map(|city| {
            let current = city.servers.iter().any(|n| n.current);
            let best = city.servers.iter().find(|n| n.online);
            let sub = match best {
                Some(b) => format!("{} servers · {}", city.servers.len(), b.name),
                None => "Offline".to_string(),
            };
            let row = exit_row(page, &city.name, &sub, best.map(|b| b.ip.clone()), current);
            row.set_sensitive(best.is_some());
            row.set_margin_start(indent);
            row.upcast()
        })
        .collect()
}

fn details_button(
    page: &Rc<NetworkPage>,
    row: &adw::ActionRow,
    name: &str,
    device: Option<&str>,
    active: Option<&str>,
    settings: &str,
    is_vpn: bool,
) {
    let b = gtk::Button::builder()
        .icon_name("emblem-system-symbolic")
        .tooltip_text("Details and settings")
        .valign(gtk::Align::Center)
        .build();
    b.add_css_class("flat");
    b.set_widget_name(&format!("{}-details", row.widget_name()));
    let (p, name, device, active, settings) = (
        page.clone(),
        name.to_string(),
        device.map(str::to_string),
        active.map(str::to_string),
        settings.to_string(),
    );
    b.connect_clicked(move |_| {
        show_details(
            &p,
            &name,
            device.as_deref(),
            active.as_deref(),
            &settings,
            is_vpn,
        )
    });
    row.add_suffix(&b);
}

/// A connection's Details, IP settings, and a VPN's own settings.
pub fn show_details(
    page: &Rc<NetworkPage>,
    name: &str,
    device: Option<&str>,
    active: Option<&str>,
    settings: &str,
    is_vpn: bool,
) {
    let prefs = adw::PreferencesPage::new();
    let lines = adw::PreferencesGroup::builder().title("Now").build();
    prefs.add(&lines);
    let ipg = adw::PreferencesGroup::builder()
        .title("IP settings")
        .description("IPv4. IPv6 stays automatic.")
        .build();
    let method = adw::ComboRow::builder()
        .title("Addresses")
        .model(&gtk::StringList::new(&["Automatic (DHCP)", "Manual"]))
        .build();
    method.set_widget_name("net-ip-method");
    let address = adw::EntryRow::builder()
        .title("Address (like 192.168.1.50/24)")
        .build();
    address.set_widget_name("net-ip-address");
    let router = adw::EntryRow::builder().title("Router").build();
    router.set_widget_name("net-ip-router");
    let dns = adw::EntryRow::builder()
        .title("DNS servers (commas between)")
        .build();
    dns.set_widget_name("net-ip-dns");
    for w in [
        &method.clone().upcast::<gtk::Widget>(),
        address.upcast_ref(),
        router.upcast_ref(),
        dns.upcast_ref(),
    ] {
        ipg.add(w);
    }
    let save = gtk::Button::builder()
        .label("Save")
        .halign(gtk::Align::End)
        .css_classes(["suggested-action", "pill"])
        .build();
    save.set_widget_name("net-ip-save");
    let message = message_label("net-ip-message");
    let foot = gtk::Box::new(gtk::Orientation::Vertical, 6);
    foot.append(&message);
    foot.append(&save);
    ipg.add(&foot);
    let (all_traffic, forget) = if is_vpn {
        let g = adw::PreferencesGroup::builder().title("This VPN").build();
        let at = adw::SwitchRow::builder()
            .title("Use this VPN for all traffic")
            .subtitle("Off: only its own networks go through it")
            .build();
        at.set_widget_name("net-vpn-all-traffic");
        let fg = adw::ButtonRow::builder().title("Forget this VPN").build();
        fg.add_css_class("destructive-action");
        fg.set_widget_name("net-vpn-forget");
        g.add(&at);
        g.add(&fg);
        prefs.add(&g);
        (Some(at), Some(fg))
    } else {
        prefs.add(&ipg);
        (None, None)
    };
    let d = dialog(name, &prefs, None);
    let dd = Rc::new(DetailsDialog {
        dialog: d.clone(),
        settings: settings.to_string(),
        lines,
        method,
        address,
        router,
        dns,
        save,
        message,
        all_traffic,
        forget,
    });
    // Details now.
    load_details(page, &dd, device, active);
    // IP settings, and a VPN's own.
    load_ip(page, &dd);
    let (p, x) = (page.clone(), dd.clone());
    dd.method.connect_selected_notify(move |_| ip_fields(&x));
    let x = dd.clone();
    dd.save.connect_clicked(move |_| save_ip(&p, &x));
    if let Some(at) = &dd.all_traffic {
        let vpn = page
            .overview
            .borrow()
            .vpns
            .iter()
            .find(|v| v.path == settings)
            .cloned();
        at.set_active(vpn.as_ref().is_some_and(|v| !v.only_own_networks));
        let (p, path) = (page.clone(), settings.to_string());
        at.connect_active_notify(move |s| set_all_traffic(&p, &path, s.is_active()));
    }
    if let Some(fg) = &dd.forget {
        let (p, path, d2) = (page.clone(), settings.to_string(), d.clone());
        fg.connect_activated(move |_| {
            forget_vpn(&p, &path);
            d2.close();
        });
    }
    let p = page.clone();
    d.connect_closed(move |_| {
        p.details.replace(None);
    });
    page.details.replace(Some(dd));
    present_dialog(page, &d);
}

fn fill_lines(dd: &DetailsDialog, d: &Details) {
    let lines = d.lines();
    if lines.is_empty() {
        dd.lines
            .add(&adw::ActionRow::builder().title("Not connected").build());
    }
    for (t, v) in lines {
        let r = adw::ActionRow::builder()
            .title(t)
            .subtitle(v)
            .subtitle_selectable(true)
            .use_markup(false)
            .build();
        r.add_css_class("property");
        dd.lines.add(&r);
    }
}

fn load_details(
    page: &Rc<NetworkPage>,
    dd: &Rc<DetailsDialog>,
    device: Option<&str>,
    active: Option<&str>,
) {
    if let Some(dir) = &page.fake {
        let d: Details = read_json(&dir.join("network-details.json"));
        fill_lines(dd, &d);
        return;
    }
    let (dd, device, active) = (
        dd.clone(),
        device.map(str::to_string),
        active.map(str::to_string),
    );
    glib::spawn_future_local(async move {
        let d = gm_network::net::details(device.as_deref(), active.as_deref())
            .await
            .unwrap_or_default();
        fill_lines(&dd, &d);
    });
}

fn ip_fields(dd: &DetailsDialog) {
    let manual = dd.method.selected() == 1;
    dd.address.set_visible(manual);
    dd.router.set_visible(manual);
}

fn show_ip(dd: &DetailsDialog, ip: &Ip4) {
    dd.method.set_selected(u32::from(ip.manual));
    dd.address.set_text(&ip.address);
    dd.router.set_text(&ip.router);
    dd.dns.set_text(&ip.dns.join(", "));
    ip_fields(dd);
}

fn load_ip(page: &Rc<NetworkPage>, dd: &Rc<DetailsDialog>) {
    if let Some(dir) = &page.fake {
        let all: HashMap<String, Ip4> = read_json(&dir.join("network-ip4.json"));
        show_ip(dd, &all.get(&dd.settings).cloned().unwrap_or_default());
        return;
    }
    let dd = dd.clone();
    glib::spawn_future_local(async move {
        if let Ok(ip) = gm_network::net::ip4(&dd.settings).await {
            show_ip(&dd, &ip);
        }
    });
}

fn read_ip(dd: &DetailsDialog) -> Ip4 {
    Ip4 {
        manual: dd.method.selected() == 1,
        address: dd.address.text().trim().to_string(),
        router: dd.router.text().trim().to_string(),
        dns: Ip4::parse_dns(&dd.dns.text()),
    }
}

pub fn save_ip(page: &Rc<NetworkPage>, dd: &Rc<DetailsDialog>) {
    let ip = read_ip(dd);
    if let Err(e) = ip.check() {
        tell(&dd.message, &e);
        return;
    }
    tell(&dd.message, "");
    if let Some(dir) = &page.fake {
        let path = dir.join("network-ip4.json");
        let mut all: HashMap<String, Ip4> = read_json(&path);
        all.insert(dd.settings.clone(), ip);
        let _ = std::fs::write(&path, serde_json::to_string(&all).unwrap_or_default());
        dd.dialog.close();
        refresh(page);
        return;
    }
    let (p, dd) = (page.clone(), dd.clone());
    glib::spawn_future_local(async move {
        match gm_network::net::set_ip4(&dd.settings, &ip).await {
            Ok(()) => {
                dd.dialog.close();
                refresh(&p);
            }
            Err(e) => tell(&dd.message, &e),
        }
    });
}

fn set_all_traffic(page: &Rc<NetworkPage>, settings: &str, all: bool) {
    if let Some(dir) = &page.fake {
        let path = dir.join("network.json");
        let mut o: Overview = read_json(&path);
        if let Some(v) = o.vpns.iter_mut().find(|v| v.path == settings) {
            v.only_own_networks = !all;
        }
        let _ = std::fs::write(&path, serde_json::to_string(&o).unwrap_or_default());
        refresh(page);
        return;
    }
    let (p, s) = (page.clone(), settings.to_string());
    glib::spawn_future_local(async move {
        if let Err(e) = gm_network::net::set_only_own_networks(&s, !all).await {
            say(&p, &format!("Couldn't change the VPN ({e})."));
        }
        refresh(&p);
    });
}

fn forget_vpn(page: &Rc<NetworkPage>, settings: &str) {
    if let Some(dir) = &page.fake {
        let path = dir.join("network.json");
        let mut o: Overview = read_json(&path);
        o.vpns.retain(|v| v.path != settings);
        let _ = std::fs::write(&path, serde_json::to_string(&o).unwrap_or_default());
        record(dir, "network-calls", &format!("delete {settings}"));
        refresh(page);
        return;
    }
    let (p, s) = (page.clone(), settings.to_string());
    glib::spawn_future_local(async move {
        if let Err(e) = gm_network::net::delete(&s).await {
            say(&p, &format!("Couldn't forget the VPN ({e})."));
        }
        refresh(&p);
    });
}

/// A VPN on or off.
pub fn switch_vpn(page: &Rc<NetworkPage>, v: &Vpn, on: bool) {
    if let Some(dir) = &page.fake {
        let path = dir.join("network.json");
        let mut o: Overview = read_json(&path);
        if let Some(x) = o.vpns.iter_mut().find(|x| x.path == v.path) {
            x.state = if on { State::On } else { State::Off };
            x.active = on.then(|| format!("{}/active", v.path));
        }
        let _ = std::fs::write(&path, serde_json::to_string(&o).unwrap_or_default());
        record(
            dir,
            "network-calls",
            &format!("{} {}", if on { "up" } else { "down" }, v.path),
        );
        refresh(page);
        return;
    }
    let (p, v) = (page.clone(), v.clone());
    glib::spawn_future_local(async move {
        let r = if on {
            gm_network::net::activate(&v.path).await.map(|_| ())
        } else {
            match &v.active {
                Some(a) => gm_network::net::deactivate(a).await,
                None => Ok(()),
            }
        };
        if let Err(e) = r {
            say(
                &p,
                &format!(
                    "Couldn't {} {} ({e}).",
                    if on { "connect" } else { "disconnect" },
                    v.name
                ),
            );
        } else {
            say(&p, "");
        }
        refresh(&p);
    });
}

/// Adds a VPN from its settings (typed in, or a WireGuard file).
fn add_settings(
    page: &Rc<NetworkPage>,
    name: &str,
    kind_words: &str,
    settings: gm_core::settings::Settings,
    done: impl Fn(Result<(), String>) + 'static,
) {
    if let Some(dir) = &page.fake {
        let path = dir.join("network.json");
        let mut o: Overview = read_json(&path);
        let conn_type = match &settings["connection"]["type"] {
            gm_core::settings::Value::Str(s) => s.clone(),
            _ => String::new(),
        };
        let service = match settings.get("vpn").and_then(|v| v.get("service-type")) {
            Some(gm_core::settings::Value::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let p = format!("/fake/{}", o.vpns.len() + 1);
        o.vpns.push(Vpn {
            path: p.clone(),
            name: name.to_string(),
            conn_type,
            service,
            ..Vpn::default()
        });
        let _ = std::fs::write(&path, serde_json::to_string(&o).unwrap_or_default());
        // What would go to NetworkManager, secrets left out of the record.
        let mut shown = settings.clone();
        if let Some(v) = shown.get_mut("vpn") {
            v.remove("secrets");
        }
        if let Some(w) = shown.get_mut("wireguard") {
            w.remove("private-key");
        }
        record(
            dir,
            "network-calls",
            &format!("add {kind_words} {name} {shown:?}"),
        );
        refresh(page);
        done(Ok(()));
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        let r = gm_network::net::add(&settings).await.map(|_| ());
        refresh(&p);
        done(r.map_err(|e| format!("NetworkManager didn't add it ({e}).")));
    });
}

/// A WireGuard or OpenVPN file (NE6).
pub fn add_file(page: &Rc<NetworkPage>, file: &Path) {
    let name = file
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "VPN".into());
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let close = |p: &Rc<NetworkPage>| {
        if let Some(a) = p.adding.take() {
            a.dialog.close();
        }
    };
    match ext.as_str() {
        "conf" => {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            match WireGuard::parse(&text) {
                Ok(wg) => {
                    let p = page.clone();
                    add_settings(
                        page,
                        &name,
                        "WireGuard",
                        wg.settings(&name),
                        move |r| match r {
                            Ok(()) => close(&p),
                            Err(e) => say(&p, &e),
                        },
                    );
                }
                Err(e) => say(page, &e),
            }
        }
        "ovpn" => {
            if let Some(dir) = &page.fake {
                if let Ok(e) = std::fs::read_to_string(dir.join("openvpn-import-fails")) {
                    say(page, e.trim());
                    return;
                }
                let s = vpn::Kind::OpenVpn;
                let mut st = gm_core::settings::Settings::new();
                let mut c = std::collections::BTreeMap::new();
                c.insert("type".into(), gm_core::settings::Value::Str("vpn".into()));
                st.insert("connection".into(), c);
                let mut v = std::collections::BTreeMap::new();
                v.insert(
                    "service-type".into(),
                    gm_core::settings::Value::Str(vpn::OPENVPN.into()),
                );
                st.insert("vpn".into(), v);
                let p = page.clone();
                add_settings(page, &name, s.words(), st, move |_| close(&p));
                return;
            }
            match gm_network::net::import_openvpn(file) {
                Ok(_) => {
                    close(page);
                    refresh(page);
                }
                Err(e) => say(page, &e),
            }
        }
        _ => say(
            page,
            "Choose a WireGuard file (.conf) or an OpenVPN file (.ovpn).",
        ),
    }
}

fn show_add(page: &Rc<NetworkPage>) {
    let prefs = adw::PreferencesPage::new();
    let file_group = adw::PreferencesGroup::builder()
        .title("From a file")
        .description("WireGuard (.conf) or OpenVPN (.ovpn), as your provider gives it.")
        .build();
    let from_file = adw::ButtonRow::builder()
        .title("Choose a file…")
        .start_icon_name("document-open-symbolic")
        .build();
    from_file.set_widget_name("net-add-file");
    file_group.add(&from_file);
    prefs.add(&file_group);

    let typed = adw::PreferencesGroup::builder()
        .title("Or type it in")
        .build();
    let kind = adw::ComboRow::builder()
        .title("Kind")
        .model(&gtk::StringList::new(&[
            "IPsec",
            "Cisco, Fortinet or GlobalProtect",
        ]))
        .build();
    kind.set_widget_name("net-add-kind");
    let name = adw::EntryRow::builder().title("Name").build();
    name.set_widget_name("net-add-name");
    let gateway = adw::EntryRow::builder().title("Gateway").build();
    gateway.set_widget_name("net-add-gateway");
    typed.add(&kind);
    typed.add(&name);
    typed.add(&gateway);
    prefs.add(&typed);

    let ipsec_group = adw::PreferencesGroup::builder().title("IPsec").build();
    let ike = adw::ComboRow::builder()
        .title("Version")
        .subtitle("School and work gateways often use IKEv1")
        .model(&gtk::StringList::new(&["IKEv1", "IKEv2"]))
        .build();
    ike.set_widget_name("net-add-ike");
    let aggressive = adw::SwitchRow::builder()
        .title("Aggressive mode")
        .subtitle("Gateways with a group name and key use it")
        .active(true)
        .build();
    aggressive.set_widget_name("net-add-aggressive");
    let group = adw::EntryRow::builder().title("Group name").build();
    group.set_widget_name("net-add-group");
    let group_key = adw::PasswordEntryRow::builder().title("Group key").build();
    group_key.set_widget_name("net-add-group-key");
    let user = adw::EntryRow::builder().title("Username").build();
    user.set_widget_name("net-add-user");
    let save_password = adw::SwitchRow::builder()
        .title("Save the password")
        .subtitle("Off: it's asked every time you connect")
        .build();
    save_password.set_widget_name("net-add-save-password");
    let password = adw::PasswordEntryRow::builder()
        .title("Password")
        .visible(false)
        .build();
    password.set_widget_name("net-add-password");
    let gateway_id = adw::EntryRow::builder()
        .title("Gateway's identity (if given)")
        .build();
    gateway_id.set_widget_name("net-add-gateway-id");
    let proposals = adw::EntryRow::builder()
        .title("Algorithms (if needed: ike, esp)")
        .build();
    proposals.set_widget_name("net-add-proposals");
    for w in [
        ike.upcast_ref::<gtk::Widget>(),
        aggressive.upcast_ref(),
        group.upcast_ref(),
        group_key.upcast_ref(),
        user.upcast_ref(),
        save_password.upcast_ref(),
        password.upcast_ref(),
        gateway_id.upcast_ref(),
        proposals.upcast_ref(),
    ] {
        ipsec_group.add(w);
    }
    prefs.add(&ipsec_group);
    let oc_group = adw::PreferencesGroup::builder()
        .title("Sign-in")
        .description("Its own sign-in is asked when you connect.")
        .visible(false)
        .build();
    let words: Vec<&str> = vpn::OPENCONNECT_PROTOCOLS.iter().map(|(_, w)| *w).collect();
    let protocol = adw::ComboRow::builder()
        .title("Gateway kind")
        .model(&gtk::StringList::new(&words))
        .build();
    protocol.set_widget_name("net-add-protocol");
    oc_group.add(&protocol);
    prefs.add(&oc_group);

    let add = gtk::Button::builder()
        .label("Add")
        .halign(gtk::Align::End)
        .css_classes(["suggested-action", "pill"])
        .build();
    add.set_widget_name("net-add-add");
    let message = message_label("net-add-message");
    let foot = adw::PreferencesGroup::new();
    let fb = gtk::Box::new(gtk::Orientation::Vertical, 6);
    fb.append(&message);
    fb.append(&add);
    foot.add(&fb);
    prefs.add(&foot);

    let d = dialog("Add a VPN", &prefs, None);
    let ad = Rc::new(AddDialog {
        dialog: d.clone(),
        kind,
        name,
        gateway,
        ike,
        aggressive,
        group,
        gateway_id,
        user,
        group_key,
        save_password,
        password,
        proposals,
        protocol,
        ipsec_group,
        oc_group,
        add,
        message,
    });
    let a = ad.clone();
    ad.kind.connect_selected_notify(move |_| add_fields(&a));
    let a = ad.clone();
    ad.ike.connect_selected_notify(move |_| add_fields(&a));
    let a = ad.clone();
    ad.save_password
        .connect_active_notify(move |_| add_fields(&a));
    let (p, a) = (page.clone(), ad.clone());
    ad.add.connect_clicked(move |_| add_typed(&p, &a));
    let p = page.clone();
    from_file.connect_activated(move |b| {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("VPN files"));
        for pattern in ["*.conf", "*.ovpn"] {
            filter.add_pattern(pattern);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title("Choose the VPN's file")
            .filters(&filters)
            .build();
        let parent = b.root().and_downcast::<gtk::Window>();
        let p = p.clone();
        glib::spawn_future_local(async move {
            if let Ok(file) = chooser.open_future(parent.as_ref()).await
                && let Some(path) = file.path()
            {
                add_file(&p, &path);
            }
        });
    });
    let p = page.clone();
    d.connect_closed(move |_| {
        p.adding.replace(None);
    });
    add_fields(&ad);
    page.adding.replace(Some(ad));
    present_dialog(page, &d);
}

fn add_fields(a: &AddDialog) {
    let ipsec = a.kind.selected() == 0;
    a.ipsec_group.set_visible(ipsec);
    a.oc_group.set_visible(!ipsec);
    let v1 = a.ike.selected() == 0;
    a.aggressive.set_visible(v1);
    a.group_key.set_visible(v1);
    a.user.set_visible(v1);
    a.save_password.set_visible(v1);
    a.password.set_visible(v1 && a.save_password.is_active());
}

/// The typed-in form, checked, then added.
pub fn add_typed(page: &Rc<NetworkPage>, a: &Rc<AddDialog>) {
    let name = a.name.text().trim().to_string();
    let (settings, words) = if a.kind.selected() == 0 {
        let props = a.proposals.text().to_string();
        let mut parts = props.split(',').map(str::trim);
        let f = Ipsec {
            name: name.clone(),
            gateway: a.gateway.text().trim().to_string(),
            ikev1: a.ike.selected() == 0,
            aggressive: a.ike.selected() == 0 && a.aggressive.is_active(),
            group: a.group.text().trim().to_string(),
            gateway_id: a.gateway_id.text().trim().to_string(),
            user: a.user.text().trim().to_string(),
            group_key: a.group_key.text().to_string(),
            save_password: a.save_password.is_active(),
            password: a.password.text().to_string(),
            ike: parts.next().unwrap_or("").to_string(),
            esp: parts.next().unwrap_or("").to_string(),
        };
        if let Err(e) = f.check() {
            tell(&a.message, &e);
            return;
        }
        (f.settings(), "IPsec")
    } else {
        let f = OpenConnect {
            name: name.clone(),
            protocol: vpn::OPENCONNECT_PROTOCOLS
                .get(a.protocol.selected() as usize)
                .map(|(p, _)| p.to_string())
                .unwrap_or_default(),
            gateway: a.gateway.text().trim().to_string(),
        };
        if let Err(e) = f.check() {
            tell(&a.message, &e);
            return;
        }
        (f.settings(), "OpenConnect")
    };
    // Only the D-Bus call keeps the secrets from here on.
    a.group_key.set_text("");
    a.password.set_text("");
    tell(&a.message, "");
    let (p, a2) = (page.clone(), a.clone());
    add_settings(page, &name, words, settings, move |r| match r {
        Ok(()) => {
            a2.dialog.close();
            p.adding.replace(None);
        }
        Err(e) => tell(&a2.message, &e),
    });
}
