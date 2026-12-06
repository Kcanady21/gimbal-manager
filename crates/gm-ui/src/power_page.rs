// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Power (gimbal-manager-prompts/M9-power.md): the battery and
//! its health, the charge limit, the power mode, what closing the lid and
//! pressing the power button do, and Noctalia's idle timers.
//!
//! - The power mode and the charge limit change at once, as the user
//!   (power-profiles-daemon and UPower, PW3). Noctalia's bar uses the same
//!   services, so both show the same (D17).
//! - The lid, the power button and the hibernate delay go through gimbald
//!   (`SetPower`, a password, a rebuild, History: PW2). The page shows
//!   what logind says is in effect (PW6).
//! - The idle timers are Noctalia's: shown, never changed, with a button to
//!   Noctalia's Power settings (PW4).
//! - While the page is shown, changes from elsewhere (plugging in, the
//!   mode changed in the bar) show at once (PW8).
//!
//! The stand-in (`apps_page::Source::Fake`) reads its folder's
//! `power-state.json` (a `PowerState`), `noctalia-idle.json` (an `Idle`) and
//! `power.json`, and records what the page changed in them.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::power::{self as pw, Idle, KeyAction, LidAction, PowerFile, PowerState};
use gm_system::power::PowerWatch;

use crate::apps_page::{self, AppsPage, Job, Source};

pub struct PowerPage {
    pub root: gtk::Widget,
    pub apps: Rc<AppsPage>,
    file_path: PathBuf,
    fake: Option<PathBuf>,
    pub state: RefCell<PowerState>,
    pub idle: RefCell<Option<Idle>>,
    bus: RefCell<Option<gio::DBusConnection>>,
    watch: RefCell<Option<PowerWatch>>,
    soon: RefCell<Option<glib::SourceId>>,
    pub status: gtk::Label,
    top: adw::PreferencesGroup,
    pub battery_group: adw::PreferencesGroup,
    pub level_row: adw::ActionRow,
    level_bar: gtk::LevelBar,
    level_label: gtk::Label,
    pub health_row: adw::ActionRow,
    health_label: gtk::Label,
    pub limit: adw::SwitchRow,
    pub mode_group: adw::PreferencesGroup,
    pub mode_rows: RefCell<Vec<(String, adw::ActionRow, gtk::CheckButton)>>,
    pub lid_group: adw::PreferencesGroup,
    pub lid_battery: adw::ComboRow,
    pub lid_plugged: adw::ComboRow,
    pub delay: adw::ComboRow,
    pub key_group: adw::PreferencesGroup,
    pub key: adw::ComboRow,
    pub idle_group: adw::PreferencesGroup,
    pub idle_rows: Vec<adw::ActionRow>,
    pub idle_open: adw::ButtonRow,
    lid_choices: RefCell<Vec<LidAction>>,
    key_choices: RefCell<Vec<KeyAction>>,
    filling: Cell<bool>,
}

fn combo(title: &str, name: &str) -> adw::ComboRow {
    let c = adw::ComboRow::builder().title(title).build();
    c.set_widget_name(name);
    c
}

fn set_words(c: &adw::ComboRow, words: &[&str]) {
    c.set_model(Some(&gtk::StringList::new(words)));
}

pub fn build(apps: Rc<AppsPage>) -> Rc<PowerPage> {
    let (file_path, fake) = match &apps.source {
        Source::System => (PathBuf::from("/etc/nixos").join(pw::FILE_NAME), None),
        Source::Fake(dir) => (dir.join(pw::FILE_NAME), Some(dir.clone())),
    };
    let prefs = adw::PreferencesPage::new();

    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    status.set_widget_name("pw-status");
    let top = adw::PreferencesGroup::new();
    top.add(&status);
    top.set_visible(false);

    // The battery (PW1).
    let battery_group = adw::PreferencesGroup::builder().title("Battery").build();
    let level_row = adw::ActionRow::builder().title("Battery").build();
    level_row.set_widget_name("pw-level");
    let level_label = gtk::Label::new(None);
    level_label.add_css_class("title-4");
    let level_bar = gtk::LevelBar::builder()
        .min_value(0.0)
        .max_value(100.0)
        .width_request(140)
        .valign(gtk::Align::Center)
        .build();
    level_bar.add_offset_value(gtk::LEVEL_BAR_OFFSET_LOW, 20.0);
    level_bar.add_offset_value(gtk::LEVEL_BAR_OFFSET_HIGH, 50.0);
    level_row.add_suffix(&level_bar);
    level_row.add_suffix(&level_label);
    let health_row = adw::ActionRow::builder().title("Battery health").build();
    health_row.set_widget_name("pw-health");
    let health_label = gtk::Label::new(None);
    health_row.add_suffix(&health_label);
    let limit = adw::SwitchRow::builder()
        .title("Preserve battery health")
        .build();
    limit.set_widget_name("pw-limit");
    battery_group.add(&level_row);
    battery_group.add(&health_row);
    battery_group.add(&limit);

    // The power mode (PW1, PW3).
    let mode_group = adw::PreferencesGroup::builder().title("Power mode").build();

    // The lid (PW1, PW2).
    let lid_group = adw::PreferencesGroup::builder()
        .title("When the lid is closed")
        .description("Changing these asks for your password and rebuilds the system.")
        .build();
    let lid_battery = combo("On battery", "pw-lid");
    let lid_plugged = combo("When plugged in", "pw-lid-plugged");
    let delay = combo("Hibernate after sleeping for", "pw-delay");
    let delays: Vec<String> = pw::DELAYS.iter().map(|m| pw::delay_words(*m)).collect();
    let delays: Vec<&str> = delays.iter().map(String::as_str).collect();
    set_words(&delay, &delays);
    lid_group.add(&lid_battery);
    lid_group.add(&lid_plugged);
    lid_group.add(&delay);

    // The power button (PW1, PW5).
    let key_group = adw::PreferencesGroup::new();
    let key = combo("Power button", "pw-key");
    key.set_subtitle("Changing it asks for your password and rebuilds the system");
    key_group.add(&key);

    // Idle: Noctalia's (PW4).
    let idle_group = adw::PreferencesGroup::builder().title("When idle").build();
    let mut idle_rows = Vec::new();
    for (i, title) in ["Turn the screen off", "Lock the screen", "Lock and sleep"]
        .iter()
        .enumerate()
    {
        let r = adw::ActionRow::builder().title(*title).build();
        r.set_widget_name(&format!("pw-idle-{i}"));
        r.add_css_class("property");
        idle_group.add(&r);
        idle_rows.push(r);
    }
    let idle_open = adw::ButtonRow::builder()
        .title("Change these in Noctalia's settings")
        .end_icon_name("adw-external-link-symbolic")
        .build();
    idle_open.set_widget_name("pw-idle-open");
    idle_group.add(&idle_open);

    prefs.add(&top);
    prefs.add(&battery_group);
    prefs.add(&mode_group);
    prefs.add(&lid_group);
    prefs.add(&key_group);
    prefs.add(&idle_group);

    let page = Rc::new(PowerPage {
        root: prefs.upcast(),
        apps,
        file_path,
        fake,
        state: RefCell::default(),
        idle: RefCell::default(),
        bus: RefCell::default(),
        watch: RefCell::default(),
        soon: RefCell::default(),
        status,
        top,
        battery_group,
        level_row,
        level_bar,
        level_label,
        health_row,
        health_label,
        limit,
        mode_group,
        mode_rows: RefCell::default(),
        lid_group,
        lid_battery,
        lid_plugged,
        delay,
        key_group,
        key,
        idle_group,
        idle_rows,
        idle_open,
        lid_choices: RefCell::default(),
        key_choices: RefCell::default(),
        filling: Cell::new(false),
    });
    connect(&page);
    page
}

fn connect(page: &Rc<PowerPage>) {
    let p = page.clone();
    page.limit.connect_active_notify(move |s| {
        if !p.filling.get() {
            set_limit(&p, s.is_active());
        }
    });
    for c in [&page.lid_battery, &page.lid_plugged, &page.delay, &page.key] {
        let p = page.clone();
        c.connect_selected_notify(move |_| {
            if !p.filling.get() {
                changed(&p);
            }
        });
    }
    let p = page.clone();
    page.idle_open.connect_activated(move |_| match &p.fake {
        Some(dir) => {
            let _ = std::fs::write(dir.join("noctalia-opened"), "power");
        }
        None => gm_system::power::open_noctalia_power(),
    });
    let p = page.clone();
    page.root.connect_map(move |_| shown(&p));
    let p = page.clone();
    page.root.connect_unmap(move |_| {
        p.watch.replace(None);
    });
}

/// Shown: read everything, then follow changes while shown (PW8).
fn shown(page: &Rc<PowerPage>) {
    refresh(page);
    if page.fake.is_some() || page.watch.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let Some(bus) = gm_system::power::system_bus().await else {
            return;
        };
        let Some(p) = weak.upgrade() else { return };
        let w = weak.clone();
        let watch = gm_system::power::watch(&bus, move || {
            if let Some(p) = w.upgrade() {
                refresh_soon(&p);
            }
        });
        p.bus.replace(Some(bus));
        // Still shown?
        if p.root.is_mapped() {
            p.watch.replace(Some(watch));
            refresh(&p);
        }
    });
}

/// A burst of signals means one read.
fn refresh_soon(page: &Rc<PowerPage>) {
    if page.soon.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(page);
    let id = glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
        if let Some(p) = weak.upgrade() {
            p.soon.replace(None);
            refresh(&p);
        }
    });
    page.soon.replace(Some(id));
}

/// Reads the state again (the stand-in's files at once; the system's over
/// D-Bus, then fills).
pub fn refresh(page: &Rc<PowerPage>) {
    if let Some(dir) = &page.fake {
        let state = std::fs::read_to_string(dir.join("power-state.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<PowerState>(&t).ok())
            .unwrap_or_default();
        let idle = std::fs::read_to_string(dir.join("noctalia-idle.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Idle>(&t).ok());
        page.state.replace(state);
        page.idle.replace(idle);
        fill(page);
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let bus = match weak.upgrade().and_then(|p| p.bus.borrow().clone()) {
            Some(b) => Some(b),
            None => gm_system::power::system_bus().await,
        };
        let Some(bus) = bus else { return };
        let state = gm_system::power::read(&bus).await;
        let Some(p) = weak.upgrade() else { return };
        p.state.replace(state);
        p.idle.replace(gm_system::power::idle());
        fill(&p);
    });
}

fn file(page: &PowerPage) -> Option<PowerFile> {
    std::fs::read_to_string(&page.file_path)
        .ok()
        .and_then(|t| PowerFile::parse(&t).ok())
}

fn say(page: &PowerPage, text: &str, error: bool) {
    page.status.set_label(text);
    if error {
        page.status.add_css_class("error");
    } else {
        page.status.remove_css_class("error");
    }
    page.top.set_visible(!text.is_empty());
}

/// Sets every section from the state (PW1, PW6, PW7).
fn fill(page: &Rc<PowerPage>) {
    page.filling.set(true);
    let s = page.state.borrow().clone();

    // The battery.
    match &s.battery {
        Some(b) => {
            page.battery_group.set_visible(true);
            page.level_row.set_subtitle(&b.state_words());
            page.level_label.set_label(&b.level_words());
            page.level_bar.set_value(b.percent.clamp(0.0, 100.0));
            match b.health_words() {
                Some((title, sub)) => {
                    page.health_row.set_visible(true);
                    page.health_label.set_label(&title);
                    page.health_row.set_subtitle(&sub);
                }
                None => page.health_row.set_visible(false),
            }
            page.limit.set_visible(b.limit_supported);
            page.limit.set_subtitle(&b.limit_words());
            page.limit.set_active(b.limit_on);
        }
        None => page.battery_group.set_visible(false),
    }

    // The power mode.
    fill_modes(page, &s);

    // The lid, the power button.
    let now = s.in_effect(file(page).as_ref());
    let lids: Vec<LidAction> = LidAction::ALL
        .into_iter()
        .filter(|a| s.can_hibernate || !a.needs_hibernate())
        .collect();
    let words: Vec<&str> = lids.iter().map(|a| a.words()).collect();
    set_words(&page.lid_battery, &words);
    set_words(&page.lid_plugged, &words);
    let at = |v: LidAction| lids.iter().position(|a| *a == v).unwrap_or(0) as u32;
    page.lid_battery.set_selected(at(now.lid));
    page.lid_plugged.set_selected(at(now.lid_plugged_in));
    page.lid_group.set_visible(s.lid_present);
    page.lid_choices.replace(lids);
    page.delay.set_selected(
        pw::DELAYS
            .iter()
            .position(|m| *m == now.hibernate_delay_minutes)
            .unwrap_or(2) as u32,
    );
    page.delay.set_visible(
        s.can_hibernate && (now.lid.needs_hibernate() || now.lid_plugged_in.needs_hibernate()),
    );
    let keys: Vec<KeyAction> = KeyAction::ALL
        .into_iter()
        .filter(|a| s.can_hibernate || *a != KeyAction::Hibernate)
        .collect();
    let words: Vec<&str> = keys.iter().map(|a| a.words()).collect();
    set_words(&page.key, &words);
    page.key
        .set_selected(keys.iter().position(|a| *a == now.power_key).unwrap_or(0) as u32);
    page.key_group.set_visible(!s.power_key.is_empty());
    page.key_choices.replace(keys);

    // Idle (PW4).
    match page.idle.borrow().as_ref() {
        Some(idle) => {
            page.idle_group.set_description(Some(
                "Noctalia handles these. They're on the Idle tab of its Power settings.",
            ));
            for (row, (_, words)) in page.idle_rows.iter().zip(idle.lines()) {
                row.set_visible(true);
                row.set_subtitle(&words);
            }
            page.idle_open.set_visible(true);
        }
        None => {
            page.idle_group.set_description(Some(
                "Your desktop shell decides what happens when the computer is idle.",
            ));
            for row in &page.idle_rows {
                row.set_visible(false);
            }
            page.idle_open.set_visible(false);
        }
    }
    page.filling.set(false);
}

fn fill_modes(page: &Rc<PowerPage>, s: &PowerState) {
    let mut modes: Vec<String> = pw::MODE_ORDER
        .iter()
        .filter(|m| s.modes.iter().any(|x| x == *m))
        .map(|m| m.to_string())
        .collect();
    modes.extend(
        s.modes
            .iter()
            .filter(|m| !modes.contains(m))
            .cloned()
            .collect::<Vec<_>>(),
    );
    page.mode_group.set_visible(!modes.is_empty());
    page.mode_group
        .set_description(pw::degraded_words(&s.degraded).as_deref());
    let same = page
        .mode_rows
        .borrow()
        .iter()
        .map(|(m, ..)| m)
        .eq(modes.iter());
    if !same {
        for (_, row, _) in page.mode_rows.take() {
            page.mode_group.remove(&row);
        }
        let mut rows = Vec::new();
        let mut first: Option<gtk::CheckButton> = None;
        for m in &modes {
            let (title, sub) = pw::mode_words(m);
            let row = adw::ActionRow::builder().title(title).build();
            if !sub.is_empty() {
                row.set_subtitle(&sub);
            }
            row.set_widget_name(&format!("pw-mode-{m}"));
            let check = gtk::CheckButton::new();
            if let Some(f) = &first {
                check.set_group(Some(f));
            } else {
                first = Some(check.clone());
            }
            row.add_prefix(&check);
            row.set_activatable_widget(Some(&check));
            let (p, m2) = (page.clone(), m.clone());
            check.connect_toggled(move |c| {
                if c.is_active() && !p.filling.get() {
                    set_mode(&p, &m2);
                }
            });
            page.mode_group.add(&row);
            rows.push((m.clone(), row, check));
        }
        page.mode_rows.replace(rows);
    }
    for (m, _, check) in page.mode_rows.borrow().iter() {
        check.set_active(*m == s.active_mode);
    }
}

/// The power mode, at once (PW3).
pub fn set_mode(page: &Rc<PowerPage>, mode: &str) {
    if let Some(dir) = &page.fake {
        let path = dir.join("power-state.json");
        let mut s = page.state.borrow().clone();
        s.active_mode = mode.to_string();
        let _ = std::fs::write(&path, serde_json::to_string(&s).unwrap_or_default());
        refresh(page);
        return;
    }
    let weak = Rc::downgrade(page);
    let mode = mode.to_string();
    glib::spawn_future_local(async move {
        let Some(bus) = gm_system::power::system_bus().await else {
            return;
        };
        let r = gm_system::power::set_mode(&bus, &mode).await;
        if let Some(p) = weak.upgrade() {
            if let Err(e) = r {
                say(&p, &e, true);
            }
            refresh(&p);
        }
    });
}

/// The charge limit, at once (PW3).
pub fn set_limit(page: &Rc<PowerPage>, on: bool) {
    let path = page
        .state
        .borrow()
        .battery
        .as_ref()
        .map(|b| b.path.clone())
        .unwrap_or_default();
    if let Some(dir) = &page.fake {
        let mut s = page.state.borrow().clone();
        if let Some(b) = s.battery.as_mut() {
            b.limit_on = on;
        }
        let _ = std::fs::write(
            dir.join("power-state.json"),
            serde_json::to_string(&s).unwrap_or_default(),
        );
        refresh(page);
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let Some(bus) = gm_system::power::system_bus().await else {
            return;
        };
        let r = gm_system::power::set_charge_limit(&bus, &path, on).await;
        if let Some(p) = weak.upgrade() {
            if let Err(e) = r {
                say(&p, &e, true);
            }
            refresh(&p);
        }
    });
}

/// The settings the page shows now, as a `power.json`.
pub fn chosen(page: &PowerPage) -> PowerFile {
    let lids = page.lid_choices.borrow();
    let keys = page.key_choices.borrow();
    let s = page.state.borrow();
    let now = s.in_effect(file(page).as_ref());
    PowerFile {
        version: 1,
        lid: lids
            .get(page.lid_battery.selected() as usize)
            .copied()
            .unwrap_or(now.lid),
        lid_plugged_in: lids
            .get(page.lid_plugged.selected() as usize)
            .copied()
            .unwrap_or(now.lid_plugged_in),
        power_key: keys
            .get(page.key.selected() as usize)
            .copied()
            .unwrap_or(now.power_key),
        hibernate_delay_minutes: pw::DELAYS
            .get(page.delay.selected() as usize)
            .copied()
            .unwrap_or(now.hibernate_delay_minutes),
    }
}

/// The lid, the power button or the delay changed: gimbald (PW2). If it
/// fails or is cancelled, the page shows what's in effect again.
fn changed(page: &Rc<PowerPage>) {
    let new = chosen(page);
    let now = page.state.borrow().in_effect(file(page).as_ref());
    if new == now {
        return;
    }
    let p = page.clone();
    apps_page::run_then(
        &page.apps,
        Job::SetPower(new),
        Some(Box::new(move |apps: &Rc<AppsPage>, ok: bool| {
            let message = apps
                .last_outcome
                .borrow()
                .as_ref()
                .map(|o| o.message.clone())
                .unwrap_or_default();
            if ok {
                say(&p, "", false);
                crate::apps_page::confirm(apps, &message);
            } else {
                say(
                    &p,
                    &if message.is_empty() {
                        "Nothing was changed.".to_string()
                    } else {
                        message
                    },
                    true,
                );
            }
            refresh(&p);
        })),
    );
}
