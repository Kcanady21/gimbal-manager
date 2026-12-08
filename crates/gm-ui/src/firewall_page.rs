// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Firewall (gimbal-manager-prompts/M26-firewall.md, FW1):
//!
//! - **This network:** the connected network and "Treat as a home network";
//! - **Open on this computer:** what Gimbal's own pieces opened, in words,
//!   from `/etc/gimbal/firewall-open.json` (FW6), read only;
//! - **Your openings:** presets and custom ports, each on every network or
//!   home networks only, through gimbald's `SetFirewall` (FW3, FW4);
//! - **Home networks:** each saved network's switch, NetworkManager's
//!   `connection.zone` set as the person, no password (FW5).
//!
//! The stand-in (`Source::Fake`) reads `firewall.json`, `firewall-open.json`,
//! `sharing.json` and `firewall-places.json` from its folder and records
//! zone changes in `firewall-zone-calls`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::firewall::{self as fw, FirewallFile, Opening, Where};

use gm_network::zones::Place;

use crate::apps_page::{self, AppsPage, Job, Source};

const WHERE_WORDS: [&str; 2] = ["Home networks only", "Every network"];

pub struct FirewallPage {
    pub root: gtk::Widget,
    apps: Rc<AppsPage>,
    fake: Option<PathBuf>,
    pub status: gtk::Label,
    /// "Treat as a home network", for the connected network.
    pub this_home: adw::SwitchRow,
    pub system_group: adw::PreferencesGroup,
    pub system_rows: RefCell<Vec<adw::ActionRow>>,
    pub own_group: adw::PreferencesGroup,
    /// Each opening's row, where drop-down and Remove button.
    pub own_rows: RefCell<Vec<(adw::ActionRow, gtk::DropDown, gtk::Button)>>,
    pub add: adw::ButtonRow,
    pub homes_group: adw::PreferencesGroup,
    /// Each saved network: its settings object and switch.
    pub home_rows: RefCell<Vec<(String, adw::SwitchRow)>>,
    places: RefCell<Vec<Place>>,
    filling: Cell<bool>,
}

fn group(title: &str, description: &str) -> adw::PreferencesGroup {
    adw::PreferencesGroup::builder()
        .title(title)
        .description(description)
        .build()
}

pub fn build(apps: Rc<AppsPage>) -> Rc<FirewallPage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.add_css_class("error");
    status.set_widget_name("fw-status");
    let status_group = adw::PreferencesGroup::new();
    status_group.add(&status);

    let this_group = group(
        "This network",
        "Home networks get your home-only openings. Any other network gets only what's open on every network.",
    );
    let this_home = adw::SwitchRow::builder()
        .title("Treat as a home network")
        .use_markup(false)
        .build();
    this_home.set_widget_name("fw-this-home");
    this_group.add(&this_home);

    let system_group = group(
        "Open on this computer",
        "Opened by Gimbal for things you turned on elsewhere.",
    );
    let own_group = group(
        "Your openings",
        "Ports you opened yourself, for apps that need other devices to reach this computer.",
    );
    let add = adw::ButtonRow::builder()
        .title("Open a port…")
        .start_icon_name("list-add-symbolic")
        .build();
    add.set_widget_name("fw-add");
    own_group.add(&add);
    let homes_group = group(
        "Home networks",
        "Networks you've joined. Home-only openings work only on the ones switched on.",
    );

    let page = adw::PreferencesPage::new();
    for g in [
        &status_group,
        &this_group,
        &system_group,
        &own_group,
        &homes_group,
    ] {
        page.add(g);
    }
    let fp = Rc::new(FirewallPage {
        root: page.upcast(),
        apps,
        fake,
        status,
        this_home,
        system_group,
        system_rows: RefCell::default(),
        own_group,
        own_rows: RefCell::default(),
        add,
        homes_group,
        home_rows: RefCell::default(),
        places: RefCell::default(),
        filling: Cell::new(false),
    });
    let p = fp.clone();
    fp.this_home.connect_active_notify(move |row| {
        if p.filling.get() {
            return;
        }
        let active = p.places.borrow().iter().find(|pl| pl.active).cloned();
        if let Some(place) = active {
            set_home(&p, &place, row.is_active());
        }
    });
    let p = fp.clone();
    fp.add.connect_activated(move |_| {
        let d = add_dialog(&p);
        d.present(Some(&p.root));
    });
    let p = fp.clone();
    fp.root.connect_map(move |_| refresh(&p));
    fp
}

fn say(page: &FirewallPage, text: &str) {
    page.status.set_label(text);
    page.status.set_visible(!text.is_empty());
}

fn config_path(page: &FirewallPage, name: &str) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join(name),
        None => PathBuf::from("/etc/nixos").join(name),
    }
}

/// The person's openings now (none when there's no file yet).
pub fn firewall_file(page: &FirewallPage) -> FirewallFile {
    std::fs::read_to_string(config_path(page, fw::FILE_NAME))
        .ok()
        .and_then(|t| FirewallFile::parse(&t).ok())
        .unwrap_or_default()
}

fn ssh_in_sharing(page: &FirewallPage) -> bool {
    std::fs::read_to_string(config_path(page, gm_core::sharing::FILE_NAME))
        .ok()
        .and_then(|t| gm_core::sharing::SharingFile::parse(&t).ok())
        .and_then(|f| f.ssh)
        == Some(true)
}

fn open_text(page: &FirewallPage) -> String {
    let path = match &page.fake {
        Some(dir) => dir.join("firewall-open.json"),
        None => PathBuf::from(fw::OPEN_FILE),
    };
    std::fs::read_to_string(path).unwrap_or_default()
}

#[derive(serde::Deserialize)]
struct FakePlace {
    settings: String,
    name: String,
    wifi: bool,
    #[serde(default)]
    zone: String,
    #[serde(default)]
    active: bool,
}

fn fake_places(dir: &std::path::Path) -> Vec<Place> {
    std::fs::read_to_string(dir.join("firewall-places.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<FakePlace>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|f| Place {
            settings: f.settings,
            name: f.name,
            wifi: f.wifi,
            zone: f.zone,
            active: f.active,
        })
        .collect()
}

/// Shows what's in effect (read again each time the page is shown).
pub fn refresh(page: &Rc<FirewallPage>) {
    fill_system(page);
    fill_own(page);
    match &page.fake {
        Some(dir) => {
            let places = fake_places(dir);
            fill_places(page, places);
        }
        None => {
            let p = page.clone();
            glib::spawn_future_local(async move {
                match gm_network::zones::places().await {
                    Ok(places) => fill_places(&p, places),
                    Err(e) => say(&p, &format!("Couldn't read your networks ({e}).")),
                }
            });
        }
    }
}

fn fill_system(page: &Rc<FirewallPage>) {
    for r in page.system_rows.borrow_mut().drain(..) {
        page.system_group.remove(&r);
    }
    let rows = fw::system_rows(&open_text(page), ssh_in_sharing(page));
    let mut kept = Vec::new();
    if rows.is_empty() {
        let r = adw::ActionRow::builder()
            .title("Nothing is open")
            .subtitle("Other devices can't start a connection to this computer.")
            .use_markup(false)
            .build();
        page.system_group.add(&r);
        kept.push(r);
    }
    for row in rows {
        let r = adw::ActionRow::builder()
            .title(&row.title)
            .subtitle(format!("{} · {}", row.ports, row.note))
            .use_markup(false)
            .build();
        if let Some(place) = row.change_in {
            let b = gtk::Button::builder()
                .label(format!("Open {place}"))
                .valign(gtk::Align::Center)
                .build();
            let action = format!("app.{}", place.to_lowercase());
            b.connect_clicked(move |b| {
                let _ = b.activate_action(&action, None);
            });
            r.add_suffix(&b);
        }
        page.system_group.add(&r);
        kept.push(r);
    }
    page.system_rows.replace(kept);
}

fn fill_own(page: &Rc<FirewallPage>) {
    for (r, _, _) in page.own_rows.borrow_mut().drain(..) {
        page.own_group.remove(&r);
    }
    let file = firewall_file(page);
    let mut kept = Vec::new();
    for (i, o) in file.openings.iter().enumerate() {
        let r = adw::ActionRow::builder()
            .title(o.name.trim())
            .subtitle(o.ports_words())
            .use_markup(false)
            .build();
        let place = gtk::DropDown::from_strings(&WHERE_WORDS);
        place.set_valign(gtk::Align::Center);
        place.set_selected(u32::from(o.place == Where::Everywhere));
        place.set_widget_name(&format!("fw-own-{i}-where"));
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Close these ports")
            .valign(gtk::Align::Center)
            .build();
        remove.add_css_class("flat");
        remove.set_widget_name(&format!("fw-own-{i}-remove"));
        r.add_suffix(&place);
        r.add_suffix(&remove);
        let p = page.clone();
        place.connect_selected_notify(move |d| {
            let mut f = firewall_file(&p);
            let Some(o) = f.openings.get_mut(i) else {
                return;
            };
            let wanted = if d.selected() == 1 {
                Where::Everywhere
            } else {
                Where::Home
            };
            if o.place == wanted {
                return;
            }
            o.place = wanted;
            save(&p, f);
        });
        let p = page.clone();
        remove.connect_clicked(move |_| {
            let mut f = firewall_file(&p);
            if i < f.openings.len() {
                f.openings.remove(i);
                save(&p, f);
            }
        });
        // Before "Open a port…".
        page.own_group.remove(&page.add);
        page.own_group.add(&r);
        page.own_group.add(&page.add);
        kept.push((r, place, remove));
    }
    page.own_rows.replace(kept);
}

fn fill_places(page: &Rc<FirewallPage>, places: Vec<Place>) {
    page.filling.set(true);
    for (_, r) in page.home_rows.borrow_mut().drain(..) {
        page.homes_group.remove(&r);
    }
    let active = places.iter().find(|p| p.active).cloned();
    match &active {
        Some(a) => {
            page.this_home.set_sensitive(true);
            page.this_home.set_subtitle(&format!(
                "{} ({})",
                a.name,
                if a.wifi { "Wi-Fi" } else { "wired" }
            ));
            page.this_home.set_active(fw::is_home(&a.zone));
        }
        None => {
            page.this_home.set_sensitive(false);
            page.this_home.set_subtitle("Not connected to a network");
            page.this_home.set_active(false);
        }
    }
    let mut kept = Vec::new();
    for (i, pl) in places.iter().enumerate() {
        let r = adw::SwitchRow::builder()
            .title(&pl.name)
            .subtitle(match (pl.wifi, pl.active) {
                (true, true) => "Wi-Fi · connected",
                (true, false) => "Wi-Fi",
                (false, true) => "Wired · connected",
                (false, false) => "Wired",
            })
            .use_markup(false)
            .active(fw::is_home(&pl.zone))
            .build();
        r.set_widget_name(&format!("fw-home-{i}"));
        let p = page.clone();
        let place = pl.clone();
        r.connect_active_notify(move |row| {
            if !p.filling.get() {
                set_home(&p, &place, row.is_active());
            }
        });
        page.homes_group.add(&r);
        kept.push((pl.settings.clone(), r));
    }
    page.homes_group.set_visible(!places.is_empty());
    page.home_rows.replace(kept);
    page.places.replace(places);
    page.filling.set(false);
}

/// A network in or out of the home zone, as the person (FW5).
fn set_home(page: &Rc<FirewallPage>, place: &Place, home: bool) {
    let zone = if home { fw::HOME_ZONE } else { "" };
    if place.zone == zone {
        return;
    }
    match &page.fake {
        Some(dir) => {
            let _ = apps_page::append_line(
                &dir.join("firewall-zone-calls"),
                &format!("{} {}", place.name, if home { "home" } else { "other" }),
            );
            if let Ok(t) = std::fs::read_to_string(dir.join("firewall-zone-fails")) {
                say(page, t.trim());
            } else {
                let path = dir.join("firewall-places.json");
                if let Ok(mut v) = std::fs::read_to_string(&path)
                    .map_err(|_| ())
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).map_err(|_| ()))
                {
                    if let Some(list) = v.as_array_mut() {
                        for item in list {
                            if item["settings"] == place.settings.as_str() {
                                item["zone"] = zone.into();
                            }
                        }
                    }
                    let _ = std::fs::write(&path, v.to_string());
                }
                say(page, "");
            }
            refresh(page);
        }
        None => {
            let p = page.clone();
            let settings = place.settings.clone();
            glib::spawn_future_local(async move {
                match gm_network::zones::set_zone(&settings, zone).await {
                    Ok(()) => say(&p, ""),
                    Err(e) => say(&p, &e),
                }
                refresh(&p);
            });
        }
    }
}

/// Saves the openings through gimbald (one password prompt, one rebuild).
fn save(page: &Rc<FirewallPage>, file: FirewallFile) {
    let p = page.clone();
    apps_page::run_then(
        &page.apps,
        Job::SetFirewall(file),
        Some(Box::new(move |apps: &Rc<AppsPage>, ok: bool| {
            let message = apps
                .last_outcome
                .borrow()
                .as_ref()
                .map(|o| o.message.clone())
                .unwrap_or_default();
            if ok {
                say(&p, "");
                apps_page::confirm(apps, &message);
            } else {
                say(
                    &p,
                    &if message.is_empty() {
                        "Nothing was changed.".to_string()
                    } else {
                        message
                    },
                );
            }
            refresh(&p);
        })),
    );
}

/// Adds an opening (from the dialog).
pub fn open(page: &Rc<FirewallPage>, opening: Opening) {
    let mut f = firewall_file(page);
    if f.openings.len() >= fw::MAX_OPENINGS {
        say(
            page,
            "You have the most openings Gimbal allows; remove one first.",
        );
        return;
    }
    f.openings.push(opening);
    save(page, f);
}

/// "Open a port…": where, the presets not open yet, and your own.
pub fn add_dialog(page: &Rc<FirewallPage>) -> adw::Dialog {
    let dialog = adw::Dialog::builder()
        .title("Open a port")
        .content_width(520)
        .content_height(640)
        .build();
    let prefs = adw::PreferencesPage::new();

    let where_group = adw::PreferencesGroup::new();
    let place = adw::ComboRow::builder()
        .title("Where")
        .model(&gtk::StringList::new(&WHERE_WORDS))
        .build();
    place.set_widget_name("fw-dialog-where");
    where_group.add(&place);
    prefs.add(&where_group);

    let have = firewall_file(page);
    let presets = adw::PreferencesGroup::builder().title("Ready-made").build();
    let mut shown = 0;
    for pr in fw::PRESETS {
        if have
            .openings
            .iter()
            .any(|o| o.preset.as_deref() == Some(pr.id))
        {
            continue;
        }
        let r = adw::ActionRow::builder()
            .title(pr.name)
            .subtitle(format!("{} {}", pr.why, pr.ports_words()))
            .use_markup(false)
            .build();
        let b = gtk::Button::builder()
            .label("Open")
            .valign(gtk::Align::Center)
            .build();
        b.set_widget_name(&format!("fw-preset-{}", pr.id));
        let (p, d, pl) = (page.clone(), dialog.clone(), place.clone());
        b.connect_clicked(move |_| {
            let wh = if pl.selected() == 1 {
                Where::Everywhere
            } else {
                Where::Home
            };
            d.close();
            open(&p, pr.opening(wh));
        });
        r.add_suffix(&b);
        presets.add(&r);
        shown += 1;
    }
    if shown > 0 {
        prefs.add(&presets);
    }

    let own = adw::PreferencesGroup::builder()
        .title("Your own")
        .description("Ports as numbers or ranges, like 8080 or 3000-3010, separated by commas.")
        .build();
    let name = adw::EntryRow::builder().title("Name").build();
    name.set_widget_name("fw-dialog-name");
    let tcp = adw::EntryRow::builder().title("TCP ports").build();
    tcp.set_widget_name("fw-dialog-tcp");
    tcp.set_input_purpose(gtk::InputPurpose::Digits);
    let udp = adw::EntryRow::builder().title("UDP ports").build();
    udp.set_widget_name("fw-dialog-udp");
    udp.set_input_purpose(gtk::InputPurpose::Digits);
    let error = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .margin_top(6)
        .build();
    error.add_css_class("error");
    error.set_widget_name("fw-dialog-error");
    let go = adw::ButtonRow::builder().title("Open these ports").build();
    go.set_widget_name("fw-dialog-open");
    go.add_css_class("suggested-action");
    for r in [
        name.upcast_ref::<gtk::Widget>(),
        tcp.upcast_ref(),
        udp.upcast_ref(),
        go.upcast_ref(),
    ] {
        own.add(r);
    }
    own.add(&error);
    prefs.add(&own);
    let (p, d) = (page.clone(), dialog.clone());
    go.connect_activated(move |_| {
        let wh = if place.selected() == 1 {
            Where::Everywhere
        } else {
            Where::Home
        };
        match fw::custom_opening(&name.text(), &tcp.text(), &udp.text(), wh) {
            Ok(o) => {
                d.close();
                open(&p, o);
            }
            Err(e) => {
                error.set_label(&e);
                error.set_visible(true);
            }
        }
    });

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&prefs));
    dialog.set_child(Some(&view));
    dialog
}
