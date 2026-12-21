// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Privacy (gimbal-manager-prompts/M18-privacy.md): sandboxed
//! apps' permissions, history, the Trash cleanup and location. Everything
//! is the person's own; no password (PR2–PR5).
//!
//! The stand-in (`apps_page::Source::Fake`) reads its folder's
//! `privacy-apps.json` (each Flatpak app's id, name and `--show-permissions`
//! text), `privacy-overrides.json` (the person's overrides, app → switch →
//! on), `privacy-store.json` (table → app → values), `privacy-keys.json`
//! (GNOME's keys), `recently-used.xbel` and `user-tmpfiles.d/`; it records
//! every change in `privacy-calls`. `privacy-location-off` means geoclue
//! isn't set up; `privacy-fails` makes the next change fail with its text.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::privacy::{self as pv, Permissions};
use gm_system::privacy::Keys;

use crate::apps_page::{AppsPage, Source};

/// One Flatpak app, as the stand-in keeps it.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FakeApp {
    pub id: String,
    pub name: String,
    pub permissions: String,
}

#[derive(Debug, Clone)]
pub struct App {
    pub id: String,
    pub name: String,
    pub permissions: Permissions,
}

pub struct PrivacyPage {
    pub root: gtk::Widget,
    fake: Option<PathBuf>,
    library: Rc<AppsPage>,
    /// M51 F3.
    pub rooms: Rc<crate::room_ui::RoomsGroup>,
    pub apps_group: adw::PreferencesGroup,
    pub app_rows: RefCell<Vec<(String, adw::ActionRow)>>,
    pub apps: RefCell<Vec<App>>,
    pub dialog: RefCell<Option<Rc<AppDialog>>>,
    pub remember: adw::SwitchRow,
    pub keep: adw::ComboRow,
    pub clear: adw::ButtonRow,
    pub trash: adw::SwitchRow,
    pub trash_days: adw::ComboRow,
    pub location: adw::ActionRow,
    pub status: gtk::Label,
    filling: Cell<bool>,
    reads: Cell<u64>,
}

/// An app's permissions dialog.
pub struct AppDialog {
    pub app: String,
    pub dialog: adw::Dialog,
    pub switches: Vec<(&'static str, adw::SwitchRow)>,
    pub reset: adw::ButtonRow,
    filling: Cell<bool>,
}

fn combo(title: &str, words: &[&str], name: &str) -> adw::ComboRow {
    let r = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(words))
        .build();
    r.set_widget_name(name);
    r
}

pub fn build(apps: Rc<AppsPage>) -> Rc<PrivacyPage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };
    let apps_group = adw::PreferencesGroup::builder()
        .title("Sandboxed apps")
        .description(pv::SANDBOX_NOTE)
        .build();

    let remember = adw::SwitchRow::builder()
        .title("Remember recently used files")
        .build();
    remember.set_widget_name("pv-remember");
    let ages: Vec<&str> = pv::HISTORY_AGES.iter().map(|(_, w)| *w).collect();
    let keep = combo("Keep them for", &ages, "pv-keep");
    let clear = adw::ButtonRow::builder().title("Clear history…").build();
    clear.set_widget_name("pv-clear");
    let history = adw::PreferencesGroup::builder()
        .title("History")
        .description("For apps that use the desktop's list of recent files. Browsers keep their own history.")
        .build();
    history.add(&remember);
    history.add(&keep);
    history.add(&clear);

    let trash = adw::SwitchRow::builder()
        .title("Empty the Trash automatically")
        .build();
    trash.set_widget_name("pv-trash");
    let day_words: Vec<String> = pv::TRASH_DAYS.iter().map(|d| format!("{d} days")).collect();
    let day_refs: Vec<&str> = day_words.iter().map(String::as_str).collect();
    let trash_days = combo("Of things trashed more than", &day_refs, "pv-trash-days");
    let cleanup = adw::PreferencesGroup::builder()
        .title("Clean up automatically")
        .description("Temporary files are cleared by the system after 10 days.")
        .build();
    cleanup.add(&trash);
    cleanup.add(&trash_days);

    let location = adw::ActionRow::builder()
        .title("")
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    location.set_widget_name("pv-location");
    location.add_prefix(&gtk::Image::from_icon_name("find-location-symbolic"));
    let loc_group = adw::PreferencesGroup::builder().title("Location").build();
    loc_group.add(&location);

    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.add_css_class("error");
    status.set_widget_name("pv-status");
    loc_group.add(&status);

    let rooms = crate::room_ui::group(&apps);
    let page = adw::PreferencesPage::new();
    for g in [&rooms.group, &apps_group, &history, &cleanup, &loc_group] {
        page.add(g);
    }
    let pp = Rc::new(PrivacyPage {
        root: page.upcast(),
        fake,
        library: apps,
        rooms,
        apps_group,
        app_rows: RefCell::default(),
        apps: RefCell::default(),
        dialog: RefCell::default(),
        remember,
        keep,
        clear,
        trash,
        trash_days,
        location,
        status,
        filling: Cell::new(false),
        reads: Cell::new(0),
    });
    let p = pp.clone();
    pp.remember.connect_active_notify(move |_| keys_changed(&p));
    let p = pp.clone();
    pp.keep.connect_selected_notify(move |_| keys_changed(&p));
    let p = pp.clone();
    pp.clear.connect_activated(move |_| ask_clear(&p));
    let p = pp.clone();
    pp.trash.connect_active_notify(move |_| trash_changed(&p));
    let p = pp.clone();
    pp.trash_days
        .connect_selected_notify(move |_| trash_changed(&p));
    let p = pp.clone();
    pp.root.connect_map(move |_| refresh(&p));
    pp
}

fn record(page: &PrivacyPage, line: &str) {
    if let Some(dir) = &page.fake {
        let _ = crate::apps_page::append_line(&dir.join("privacy-calls"), line);
    }
}

fn say(page: &PrivacyPage, text: &str) {
    page.status.set_label(text);
    page.status.set_visible(!text.is_empty());
}

fn fake_fail(page: &PrivacyPage) -> Result<(), String> {
    if let Some(dir) = &page.fake
        && let Ok(t) = std::fs::read_to_string(dir.join("privacy-fails"))
    {
        let _ = std::fs::remove_file(dir.join("privacy-fails"));
        return Err(t.trim().to_string());
    }
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

type Store = BTreeMap<String, BTreeMap<String, Vec<String>>>;

fn recent_path(page: &PrivacyPage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("recently-used.xbel"),
        None => gm_system::privacy::recent_path(),
    }
}

fn trash_path(page: &PrivacyPage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("user-tmpfiles.d").join(pv::TRASH_RULES),
        None => gm_system::privacy::trash_rules_path(),
    }
}

fn read_keys(page: &PrivacyPage) -> Keys {
    match &page.fake {
        Some(dir) => {
            let k: Option<Keys> = std::fs::read_to_string(dir.join("privacy-keys.json"))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok());
            k.unwrap_or_default()
        }
        None => gm_system::privacy::read_keys(),
    }
}

/// The stand-in's effective permissions: the app's own with the overrides.
fn fake_permissions(dir: &Path, app: &FakeApp, store: &Store) -> Permissions {
    let st = |t: &str| {
        pv::stored(
            t,
            store.get(t).and_then(|m| m.get(&app.id)).map(Vec::as_slice),
        )
    };
    let mut p = Permissions::read(&app.permissions, st("location"), st("background"));
    let overrides: BTreeMap<String, BTreeMap<String, bool>> =
        read_json(&dir.join("privacy-overrides.json"));
    for (k, on) in overrides.get(&app.id).cloned().unwrap_or_default() {
        match k.as_str() {
            "devices" => p.devices = on,
            "sound" => p.sound = on,
            "network" => p.network = on,
            "files" => p.files = on,
            _ => {}
        }
    }
    p
}

/// Reads everything again.
pub fn refresh(page: &Rc<PrivacyPage>) {
    let n = page.reads.get() + 1;
    page.reads.set(n);
    crate::room_ui::fill(&page.library, &page.rooms);
    let keys = read_keys(page);
    let recent = std::fs::read_to_string(recent_path(page)).unwrap_or_default();
    let days = std::fs::read_to_string(trash_path(page))
        .ok()
        .and_then(|t| pv::trash_days(&t));
    let loc_on = match &page.fake {
        Some(dir) => !dir.join("privacy-location-off").exists(),
        None => gm_system::privacy::location_on(),
    };
    page.filling.set(true);
    page.remember.set_active(keys.remember_recent);
    page.remember
        .set_subtitle(&pv::recent_words(pv::recent_count(&recent)));
    page.keep
        .set_selected(pv::history_index(keys.recent_age) as u32);
    page.keep.set_sensitive(keys.remember_recent);
    page.trash.set_active(days.is_some());
    let d = days.unwrap_or(pv::TRASH_DEFAULT);
    page.trash_days
        .set_selected(pv::TRASH_DAYS.iter().position(|x| *x == d).unwrap_or(1) as u32);
    page.trash_days.set_sensitive(days.is_some());
    page.filling.set(false);
    let (t, s) = pv::location_words(loc_on);
    page.location.set_title(t);
    page.location.set_subtitle(s);

    let p = page.clone();
    glib::spawn_future_local(async move {
        let apps = read_apps(&p).await;
        if p.reads.get() != n {
            return;
        }
        p.apps.replace(apps);
        draw_apps(&p);
    });
}

async fn read_apps(page: &PrivacyPage) -> Vec<App> {
    if let Some(dir) = &page.fake {
        let store: Store = read_json(&dir.join("privacy-store.json"));
        let apps: Vec<FakeApp> = read_json(&dir.join("privacy-apps.json"));
        return apps
            .iter()
            .map(|a| App {
                id: a.id.clone(),
                name: a.name.clone(),
                permissions: fake_permissions(dir, a, &store),
            })
            .collect();
    }
    let listed = gio::spawn_blocking(|| {
        let installed = gm_system::flatpak::Flatpak::system()
            .installed()
            .unwrap_or_default();
        installed
            .iter()
            .map(|a| {
                (
                    a.id.clone(),
                    a.display_name().to_string(),
                    gm_system::privacy::permissions(&a.id).unwrap_or_default(),
                )
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let loc = gm_system::privacy::store_lookup("location", "location").await;
    let bg = gm_system::privacy::store_lookup("background", "background").await;
    listed
        .into_iter()
        .map(|(id, name, perms)| {
            let l = pv::stored("location", loc.get(&id).map(Vec::as_slice));
            let b = pv::stored("background", bg.get(&id).map(Vec::as_slice));
            App {
                permissions: Permissions::read(&perms, l, b),
                id,
                name,
            }
        })
        .collect()
}

fn draw_apps(page: &Rc<PrivacyPage>) {
    for (_, r) in page.app_rows.borrow_mut().drain(..) {
        page.apps_group.remove(&r);
    }
    let mut rows = Vec::new();
    for a in page.apps.borrow().iter() {
        let r = adw::ActionRow::builder()
            .title(&a.name)
            .subtitle(a.permissions.summary())
            .activatable(true)
            .use_markup(false)
            .build();
        r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        r.set_widget_name(&format!("pv-app-{}", a.id));
        let (p, id) = (page.clone(), a.id.clone());
        r.connect_activated(move |_| open_app(&p, &id));
        page.apps_group.add(&r);
        rows.push((a.id.clone(), r));
    }
    if rows.is_empty() {
        let r = adw::ActionRow::builder()
            .title("No Flathub apps are installed")
            .build();
        page.apps_group.add(&r);
        rows.push((String::new(), r));
    }
    page.app_rows.replace(rows);
    // An open dialog shows the new state.
    let open = page.dialog.borrow().clone();
    if let Some(d) = open {
        fill_dialog(page, &d);
    }
}

/// An app's dialog of switches.
pub fn open_app(page: &Rc<PrivacyPage>, id: &str) {
    let Some(app) = page.apps.borrow().iter().find(|a| a.id == id).cloned() else {
        return;
    };
    let group = adw::PreferencesGroup::new();
    let mut switches = Vec::new();
    for (sid, title, sub) in pv::SWITCHES {
        let s = adw::SwitchRow::builder().title(title).subtitle(sub).build();
        s.set_widget_name(&format!("pv-switch-{sid}"));
        group.add(&s);
        switches.push((sid, s));
    }
    let reset = adw::ButtonRow::builder()
        .title("Back to the app's own permissions")
        .build();
    reset.set_widget_name("pv-reset");
    let reset_group = adw::PreferencesGroup::new();
    reset_group.add(&reset);
    let prefs = adw::PreferencesPage::new();
    prefs.add(&group);
    prefs.add(&reset_group);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&prefs));
    let dialog = adw::Dialog::builder()
        .title(&app.name)
        .content_width(460)
        .content_height(560)
        .child(&view)
        .build();
    let d = Rc::new(AppDialog {
        app: app.id.clone(),
        dialog,
        switches,
        reset,
        filling: Cell::new(false),
    });
    fill_dialog(page, &d);
    for (sid, s) in &d.switches {
        let (p, dd, sid) = (page.clone(), d.clone(), *sid);
        s.connect_active_notify(move |s| {
            if !dd.filling.get() {
                set_switch(&p, &dd.app, sid, s.is_active());
            }
        });
    }
    let (p, dd) = (page.clone(), d.clone());
    d.reset.connect_activated(move |_| reset_app(&p, &dd.app));
    let p = page.clone();
    d.dialog.connect_closed(move |_| {
        p.dialog.replace(None);
    });
    page.dialog.replace(Some(d.clone()));
    d.dialog.present(Some(&page.root));
}

fn fill_dialog(page: &PrivacyPage, d: &AppDialog) {
    let Some(app) = page.apps.borrow().iter().find(|a| a.id == d.app).cloned() else {
        return;
    };
    d.filling.set(true);
    for (sid, s) in &d.switches {
        s.set_active(app.permissions.get(sid));
    }
    d.filling.set(false);
}

/// A switch changed: an override or a store entry, then read again.
pub fn set_switch(page: &Rc<PrivacyPage>, app: &str, id: &'static str, on: bool) {
    if let Err(e) = fake_fail(page) {
        say(page, &e);
        refresh(page);
        return;
    }
    let (p, app) = (page.clone(), app.to_string());
    glib::spawn_future_local(async move {
        let result: Result<(), String> = if let Some(args) = pv::override_args(id, on) {
            match &p.fake {
                Some(dir) => {
                    record(&p, &format!("override {} {app}", args.join(" ")));
                    let path = dir.join("privacy-overrides.json");
                    let mut o: BTreeMap<String, BTreeMap<String, bool>> = read_json(&path);
                    o.entry(app.clone()).or_default().insert(id.to_string(), on);
                    std::fs::write(&path, serde_json::to_string(&o).unwrap_or_default())
                        .map_err(|e| e.to_string())
                }
                None => {
                    let a = app.clone();
                    gio::spawn_blocking(move || gm_system::privacy::set_override(&a, &args))
                        .await
                        .unwrap_or_else(|_| Err("Flatpak failed.".into()))
                }
            }
        } else if let Some((table, sid, value)) = pv::store_entry(id, on) {
            match &p.fake {
                Some(dir) => {
                    record(&p, &format!("store-set {table} {app} {}", value.join(",")));
                    let path = dir.join("privacy-store.json");
                    let mut s: Store = read_json(&path);
                    s.entry(table.to_string())
                        .or_default()
                        .insert(app.clone(), value);
                    std::fs::write(&path, serde_json::to_string(&s).unwrap_or_default())
                        .map_err(|e| e.to_string())
                }
                None => gm_system::privacy::store_set(table, sid, &app, &value).await,
            }
        } else {
            Ok(())
        };
        match result {
            Ok(()) => say(&p, ""),
            Err(e) => say(&p, &e),
        }
        refresh(&p);
    });
}

/// Back to the app's own permissions: the overrides and store entries go.
pub fn reset_app(page: &Rc<PrivacyPage>, app: &str) {
    let (p, app) = (page.clone(), app.to_string());
    glib::spawn_future_local(async move {
        let result = match &p.fake {
            Some(dir) => {
                record(&p, &format!("reset {app}"));
                let path = dir.join("privacy-overrides.json");
                let mut o: BTreeMap<String, BTreeMap<String, bool>> = read_json(&path);
                o.remove(&app);
                let _ = std::fs::write(&path, serde_json::to_string(&o).unwrap_or_default());
                let path = dir.join("privacy-store.json");
                let mut s: Store = read_json(&path);
                for t in s.values_mut() {
                    t.remove(&app);
                }
                let _ = std::fs::write(&path, serde_json::to_string(&s).unwrap_or_default());
                Ok(())
            }
            None => {
                let a = app.clone();
                let r = gio::spawn_blocking(move || gm_system::privacy::reset_overrides(&a))
                    .await
                    .unwrap_or_else(|_| Err("Flatpak failed.".into()));
                gm_system::privacy::store_delete("location", "location", &app).await;
                gm_system::privacy::store_delete("background", "background", &app).await;
                r
            }
        };
        match result {
            Ok(()) => say(&p, ""),
            Err(e) => say(&p, &e),
        }
        refresh(&p);
    });
}

// History (PR3).

fn keys_changed(page: &Rc<PrivacyPage>) {
    if page.filling.get() {
        return;
    }
    let k = Keys {
        remember_recent: page.remember.is_active(),
        recent_age: pv::HISTORY_AGES[page.keep.selected() as usize % pv::HISTORY_AGES.len()].0,
    };
    if k == read_keys(page) {
        return;
    }
    let r = fake_fail(page).and_then(|()| match &page.fake {
        Some(dir) => std::fs::write(
            dir.join("privacy-keys.json"),
            serde_json::to_string(&k).unwrap_or_default(),
        )
        .map_err(|e| e.to_string()),
        None => gm_system::privacy::write_keys(&k),
    });
    match r {
        Ok(()) => say(page, ""),
        Err(e) => say(page, &e),
    }
    refresh(page);
}

fn ask_clear(page: &Rc<PrivacyPage>) {
    let a = adw::AlertDialog::builder()
        .heading("Clear the history?")
        .body("The list of recently used files is emptied. The files themselves stay.")
        .build();
    a.add_responses(&[("cancel", "Cancel"), ("clear", "Clear history")]);
    a.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
    a.set_default_response(Some("cancel"));
    let p = page.clone();
    a.connect_response(None, move |_, r| {
        if r == "clear" {
            clear_history(&p);
        }
    });
    a.present(Some(&page.root));
}

pub fn clear_history(page: &Rc<PrivacyPage>) {
    record(page, "clear-recent");
    match gm_system::privacy::clear_recent(&recent_path(page)) {
        Ok(()) => say(page, ""),
        Err(e) => say(page, &e),
    }
    refresh(page);
}

// The Trash cleanup (PR4).

fn trash_changed(page: &Rc<PrivacyPage>) {
    if page.filling.get() {
        return;
    }
    let days = page
        .trash
        .is_active()
        .then(|| pv::TRASH_DAYS[page.trash_days.selected() as usize % pv::TRASH_DAYS.len()]);
    // The switch can report its state again as the page sets it back: only
    // a real change is saved.
    let now = std::fs::read_to_string(trash_path(page))
        .ok()
        .and_then(|t| pv::trash_days(&t));
    if days == now {
        return;
    }
    let r = fake_fail(page)
        .and_then(|()| gm_system::privacy::set_trash_cleanup(&trash_path(page), days));
    match r {
        Ok(()) => {
            if page.fake.is_none() {
                gm_system::privacy::write_trash_keys(days);
            }
            say(page, "");
        }
        Err(e) => say(page, &e),
    }
    refresh(page);
}
