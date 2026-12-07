// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Startup apps (gimbal-manager-prompts/M19-startup-apps.md):
//! the apps that start at login, each with a switch, Start later and (for
//! the person's own) Remove; Add an app…. The person's own files only; no
//! password.
//!
//! - Off is `Hidden=true` (systemd's autostart ignores GNOME's
//!   `X-GNOME-Autostart-enabled=false`, seen in the build VM): an override
//!   file for a system entry, the key in the person's own.
//! - Start later is a drop-in on the entry's `app-…@autostart.service`.
//! - Each change ends with `systemctl --user daemon-reload`.
//!
//! The stand-in (`apps_page::Source::Fake`) uses its folder's
//! `startup-person/`, `startup-system/` and `startup-units/`, lists running
//! units in `startup-running`, the apps for Add in `startup-apps.json`, and
//! records reloads in `startup-calls`. `startup-fails` makes the next change
//! fail with its text.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::startup::{self as su, Entry};
use gm_system::startup::{self as ss, App, Folders};

use crate::apps_page::{AppsPage, Source};

pub struct StartupPage {
    pub root: gtk::Widget,
    fake: Option<PathBuf>,
    folders: Folders,
    pub group: adw::PreferencesGroup,
    pub rows: RefCell<Vec<Rc<StartRow>>>,
    pub entries: RefCell<Vec<Entry>>,
    pub add: adw::ButtonRow,
    pub adding: RefCell<Option<Rc<AddDialog>>>,
    pub status: gtk::Label,
    reads: std::cell::Cell<u64>,
}

/// One app's row.
pub struct StartRow {
    pub row: adw::ActionRow,
    pub switch: gtk::Switch,
    pub delays: Vec<(u32, gtk::Button)>,
    pub remove: Option<gtk::Button>,
}

/// Add an app…'s dialog.
pub struct AddDialog {
    pub dialog: adw::Dialog,
    pub search: gtk::SearchEntry,
    pub rows: RefCell<Vec<(String, adw::ActionRow)>>,
    pub apps: Vec<App>,
}

pub fn build(apps: Rc<AppsPage>) -> Rc<StartupPage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };
    let folders = match &fake {
        Some(dir) => Folders {
            person: dir.join("startup-person"),
            system: vec![dir.join("startup-system")],
            units: dir.join("startup-units"),
        },
        None => Folders::real(),
    };
    let group = adw::PreferencesGroup::builder()
        .title("Your startup apps")
        .description("Apps that start when you log in.")
        .build();
    let add = adw::ButtonRow::builder()
        .title("Add an app…")
        .start_icon_name("list-add-symbolic")
        .build();
    add.set_widget_name("su-add");
    let add_group = adw::PreferencesGroup::new();
    add_group.add(&add);
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.add_css_class("error");
    status.set_widget_name("su-status");
    add_group.add(&status);
    let page = adw::PreferencesPage::new();
    page.add(&group);
    page.add(&add_group);
    let sp = Rc::new(StartupPage {
        root: page.upcast(),
        fake,
        folders,
        group,
        rows: RefCell::default(),
        entries: RefCell::default(),
        add,
        adding: RefCell::default(),
        status,
        reads: std::cell::Cell::new(0),
    });
    let p = sp.clone();
    sp.add.connect_activated(move |_| open_add(&p));
    let p = sp.clone();
    sp.root.connect_map(move |_| refresh(&p));
    sp
}

fn say(page: &StartupPage, text: &str) {
    page.status.set_label(text);
    page.status.set_visible(!text.is_empty());
}

fn fake_fail(page: &StartupPage) -> Result<(), String> {
    if let Some(dir) = &page.fake
        && let Ok(t) = std::fs::read_to_string(dir.join("startup-fails"))
    {
        let _ = std::fs::remove_file(dir.join("startup-fails"));
        return Err(t.trim().to_string());
    }
    Ok(())
}

fn reload(page: &StartupPage) {
    match &page.fake {
        Some(dir) => {
            let _ = crate::apps_page::append_line(&dir.join("startup-calls"), "daemon-reload");
        }
        None => ss::reload(),
    }
}

fn running(page: &StartupPage, units: &[String]) -> Vec<String> {
    match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("startup-running"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .filter(|u| units.contains(u))
            .collect(),
        None => ss::running(units),
    }
}

/// Reads the folders again and redraws.
pub fn refresh(page: &Rc<StartupPage>) {
    let n = page.reads.get() + 1;
    page.reads.set(n);
    let (person, system) = ss::read(&page.folders);
    let entries = su::entries(&person, &system);
    let units: Vec<String> = entries.iter().map(|e| su::unit(&e.file)).collect();
    let run = running(page, &units);
    page.entries.replace(entries.clone());
    for r in page.rows.borrow_mut().drain(..) {
        page.group.remove(&r.row);
    }
    let mut rows = Vec::new();
    for e in &entries {
        let delay = ss::delay(&page.folders, &e.file);
        let is_running = run.contains(&su::unit(&e.file));
        rows.push(row(page, e, delay, is_running));
    }
    if rows.is_empty() {
        let r = adw::ActionRow::builder()
            .title("No apps start at login")
            .build();
        page.group.add(&r);
        rows.push(Rc::new(StartRow {
            row: r,
            switch: gtk::Switch::new(),
            delays: Vec::new(),
            remove: None,
        }));
    }
    page.rows.replace(rows);
}

fn subtitle(e: &Entry, delay: u32, running: bool) -> String {
    if e.gnome_disabled {
        return su::GNOME_DISABLED_NOTE.to_string();
    }
    if !e.on {
        return "Doesn't start at login".to_string();
    }
    let mut s = su::delay_words(delay);
    if running {
        s.push_str(" · Running");
    }
    if e.flatpak.is_some() {
        s = format!("{} · {s}", gm_core::background::ADDED_BY_APP);
    }
    s
}

/// A portal-written entry is named after the app's id: its real name and
/// icon from the app's own `.desktop` file, when it's installed (M23).
fn shown(e: &Entry) -> (String, String) {
    let wanted = e.flatpak.as_ref().map(|id| format!("{id}.desktop"));
    if let Some(wanted) = wanted
        && let Some(info) = gio::AppInfo::all()
            .into_iter()
            .find(|a| a.id().is_some_and(|i| i == wanted.as_str()))
    {
        let icon = info
            .icon()
            .and_then(|i| gio::prelude::IconExt::to_string(&i))
            .map(|s| s.to_string())
            .unwrap_or_else(|| e.icon.clone());
        return (info.display_name().to_string(), icon);
    }
    (e.name.clone(), e.icon.clone())
}

fn row(page: &Rc<StartupPage>, e: &Entry, delay: u32, running: bool) -> Rc<StartRow> {
    let (name, icon_name) = shown(e);
    let r = adw::ActionRow::builder()
        .title(&name)
        .subtitle(subtitle(e, delay, running))
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    r.set_widget_name(&format!("su-{}", e.file));
    let icon = if icon_name.is_empty() {
        "application-x-executable"
    } else {
        &icon_name
    };
    let img = gtk::Image::from_icon_name(icon);
    img.set_pixel_size(32);
    r.add_prefix(&img);
    let switch = gtk::Switch::builder()
        .active(e.on)
        .valign(gtk::Align::Center)
        .build();
    // The menu: Start later, and Remove for the person's own.
    let menu_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let heading = gtk::Label::builder()
        .label("Start")
        .xalign(0.0)
        .margin_start(8)
        .margin_top(4)
        .build();
    heading.add_css_class("heading");
    menu_box.append(&heading);
    let mut delays = Vec::new();
    for s in su::DELAYS {
        let label = if s == delay {
            format!("{} ✓", su::delay_choice(s))
        } else {
            su::delay_choice(s)
        };
        let b = gtk::Button::builder().label(label).build();
        b.add_css_class("flat");
        menu_box.append(&b);
        delays.push((s, b));
    }
    let remove = e.removable().then(|| {
        let b = gtk::Button::builder().label("Remove").build();
        b.add_css_class("flat");
        b.add_css_class("error");
        menu_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        menu_box.append(&b);
        b
    });
    let popover = gtk::Popover::builder().child(&menu_box).build();
    let menu = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .popover(&popover)
        .valign(gtk::Align::Center)
        .build();
    menu.add_css_class("flat");
    menu.set_sensitive(e.on);
    r.add_suffix(&switch);
    r.add_suffix(&menu);
    page.group.add(&r);
    let sr = Rc::new(StartRow {
        row: r,
        switch,
        delays,
        remove,
    });
    let (p, file) = (page.clone(), e.file.clone());
    sr.switch.connect_active_notify(move |s| {
        let on = s.is_active();
        let now = p
            .entries
            .borrow()
            .iter()
            .find(|x| x.file == file)
            .map(|x| x.on);
        if now != Some(on) {
            let (p, file) = (p.clone(), file.clone());
            glib::idle_add_local_once(move || set_on(&p, &file, on));
        }
    });
    for (s, b) in &sr.delays {
        let (p, file, s, pop) = (page.clone(), e.file.clone(), *s, popover.clone());
        b.connect_clicked(move |_| {
            pop.popdown();
            set_delay(&p, &file, s);
        });
    }
    if let Some(b) = &sr.remove {
        let (p, file, pop) = (page.clone(), e.file.clone(), popover.clone());
        b.connect_clicked(move |_| {
            pop.popdown();
            remove_app(&p, &file);
        });
    }
    sr
}

fn finish(page: &Rc<StartupPage>, r: Result<(), String>) {
    match r {
        Ok(()) => {
            reload(page);
            say(page, "");
        }
        Err(e) => say(page, &e),
    }
    refresh(page);
}

/// The switch: off writes `Hidden=true` (an override, or the key in the
/// person's own file); on takes it away.
pub fn set_on(page: &Rc<StartupPage>, file: &str, on: bool) {
    let Some(e) = page
        .entries
        .borrow()
        .iter()
        .find(|x| x.file == file)
        .cloned()
    else {
        return;
    };
    let r = fake_fail(page).and_then(|()| {
        let own = std::fs::read_to_string(page.folders.person.join(file)).ok();
        match (on, own) {
            (false, Some(text)) => {
                ss::write_person(&page.folders, file, &su::with_hidden(&text, true))
            }
            (false, None) => ss::write_person(&page.folders, file, &su::override_off(&e.name)),
            (true, Some(text)) if e.system && text.contains("Turned off in Gimbal Manager") => {
                ss::remove_person(&page.folders, file)
            }
            // The app's own switch said off: on here means it stays on, and
            // the GNOME key is left for the app.
            (true, Some(text)) => {
                ss::write_person(&page.folders, file, &su::with_hidden(&text, false))
            }
            (true, None) => Ok(()),
        }
    });
    finish(page, r);
}

/// Start later.
pub fn set_delay(page: &Rc<StartupPage>, file: &str, seconds: u32) {
    let r = fake_fail(page).and_then(|()| ss::set_delay(&page.folders, file, seconds));
    finish(page, r);
}

/// Remove: the person's own entry and its delay.
pub fn remove_app(page: &Rc<StartupPage>, file: &str) {
    let r = fake_fail(page).and_then(|()| {
        let _ = ss::set_delay(&page.folders, file, 0);
        ss::remove_person(&page.folders, file)
    });
    finish(page, r);
}

fn read_apps(page: &StartupPage) -> Vec<App> {
    match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("startup-apps.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default(),
        None => ss::apps(),
    }
}

/// Add an app…: a searchable list of installed apps.
pub fn open_add(page: &Rc<StartupPage>) {
    let apps = read_apps(page);
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search apps")
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    search.set_widget_name("su-search");
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(12)
        .build();
    list.add_css_class("boxed-list");
    let mut rows = Vec::new();
    for a in &apps {
        let r = adw::ActionRow::builder()
            .title(&a.name)
            .activatable(true)
            .use_markup(false)
            .build();
        let icon = su::parse(&a.text).icon;
        if !icon.is_empty() {
            let img = gtk::Image::from_icon_name(&icon);
            img.set_pixel_size(32);
            r.add_prefix(&img);
        }
        let (p, id) = (page.clone(), a.id.clone());
        r.connect_activated(move |_| add_app(&p, &id));
        list.append(&r);
        rows.push((a.id.clone(), r));
    }
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&search);
    content.append(&scroller);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title("Add a startup app")
        .content_width(420)
        .content_height(560)
        .child(&view)
        .build();
    let d = Rc::new(AddDialog {
        dialog,
        search,
        rows: RefCell::new(rows),
        apps,
    });
    let dd = d.clone();
    d.search.connect_search_changed(move |s| {
        let q = s.text().to_lowercase();
        for (id, r) in dd.rows.borrow().iter() {
            let name = r.title().to_lowercase();
            r.set_visible(q.is_empty() || name.contains(&q) || id.to_lowercase().contains(&q));
        }
    });
    let p = page.clone();
    d.dialog.connect_closed(move |_| {
        p.adding.replace(None);
    });
    page.adding.replace(Some(d.clone()));
    d.dialog.present(Some(&page.root));
}

/// Adds an app: its `.desktop` copied to the person's folder.
pub fn add_app(page: &Rc<StartupPage>, id: &str) {
    let app = page
        .adding
        .borrow()
        .as_ref()
        .and_then(|d| d.apps.iter().find(|a| a.id == id).cloned())
        .or_else(|| read_apps(page).into_iter().find(|a| a.id == id));
    let Some(app) = app else {
        return;
    };
    let r = fake_fail(page).and_then(|()| {
        ss::write_person(&page.folders, &app.id, &su::with_hidden(&app.text, false))
    });
    let open = page.adding.borrow().clone();
    if let Some(d) = open {
        d.dialog.close();
    }
    finish(page, r);
}
