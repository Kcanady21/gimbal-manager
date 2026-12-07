// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Default apps (gimbal-manager-prompts/M14-default-apps.md):
//! one drop-down per kind of file or link, Other file types… for single
//! types, and Back to Gimbal's choices.
//!
//! - The person's own choices, no password (DA2): gm-system's defaults.rs
//!   sets and resets them through GIO; Gimbal's choices stay in gimbal-nix.
//! - Picking an app for a kind moves the types of it the app opens (DA3).
//! - Live while shown (DA6): the folder holding the person's list is
//!   watched, and so are installed apps.
//!
//! The stand-in (`apps_page::Source::Fake`) reads its folder's
//! `defaults-apps.json` (the apps, with the types each opens),
//! `defaults-system.list` (Gimbal's choices), `mimeapps.list` and
//! `mango-mimeapps.list` (the person's and the desktop's) and
//! `defaults-descriptions.json`, edits the person's list as GIO would, and
//! records each action in `defaults-calls`. `defaults-fails` makes saving
//! fail with its text.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gm_core::defaults::{self as df, App, Kind, MimeApps, Snapshot};

use crate::apps_page::{AppsPage, Source};

pub struct DefaultsPage {
    pub root: gtk::Widget,
    fake: Option<PathBuf>,
    pub snap: RefCell<Snapshot>,
    pub status: gtk::Label,
    top: adw::PreferencesGroup,
    pub kinds: Vec<Rc<KindRow>>,
    pub other: adw::ButtonRow,
    pub reset: adw::ButtonRow,
    pub types: RefCell<Option<Rc<TypesDialog>>>,
    watch: RefCell<Vec<glib::Object>>,
    handlers: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>,
    pending: RefCell<Option<glib::SourceId>>,
}

/// A kind's row: a drop-down, or "No app installed can open these".
pub struct KindRow {
    pub kind: &'static Kind,
    pub combo: adw::ComboRow,
    pub none: adw::ActionRow,
    ids: RefCell<Vec<String>>,
    filling: Cell<bool>,
}

// `dialog` is closed by the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub struct TypesDialog {
    pub dialog: adw::Dialog,
    pub search: gtk::SearchEntry,
    pub list: adw::PreferencesGroup,
    pub empty: adw::ActionRow,
    pub rows: RefCell<Vec<Rc<TypeRow>>>,
}

pub struct TypeRow {
    pub t: String,
    pub combo: adw::ComboRow,
    pub reset: gtk::Button,
    ids: RefCell<Vec<String>>,
    filling: Cell<bool>,
}

/// The drop-down's rows: in the open list, the words as they are; in the
/// closed row, without "(Gimbal's choice)".
fn factory(closed: bool) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    f.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let l = gtk::Label::builder().xalign(0.0).hexpand(true).build();
        if closed {
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            item.set_child(Some(&l));
            return;
        }
        // The open list marks the chosen app, as libadwaita's own does.
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        b.append(&l);
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        b.append(&check);
        item.set_child(Some(&b));
        // The row is drawn once; the selection moves under it.
        item.connect_selected_notify(move |it| {
            check.set_opacity(if it.is_selected() { 1.0 } else { 0.0 });
        });
    });
    f.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let words = item
            .item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string())
            .unwrap_or_default();
        if closed {
            if let Some(l) = item.child().and_downcast::<gtk::Label>() {
                l.set_label(df::shown_words(&words));
            }
            return;
        }
        let Some(b) = item.child() else { return };
        if let Some(l) = b.first_child().and_downcast::<gtk::Label>() {
            l.set_label(&words);
        }
        if let Some(check) = b.last_child() {
            check.set_opacity(if item.is_selected() { 1.0 } else { 0.0 });
        }
    });
    f
}

fn drop_down(c: &adw::ComboRow) {
    c.set_factory(Some(&factory(true)));
    c.set_list_factory(Some(&factory(false)));
}

fn label(name: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    l.set_widget_name(name);
    l
}

pub fn build(apps: Rc<AppsPage>) -> Rc<DefaultsPage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };
    let prefs = adw::PreferencesPage::new();
    let status = label("da-status");
    let top = adw::PreferencesGroup::new();
    top.add(&status);
    top.set_visible(false);
    prefs.add(&top);

    let group = adw::PreferencesGroup::builder()
        .title("Open with")
        .description("Your choices. Other people on this computer choose their own.")
        .build();
    let mut kinds = Vec::new();
    for k in df::KINDS {
        let combo = adw::ComboRow::builder()
            .title(k.title)
            .use_subtitle(false)
            .build();
        combo.set_widget_name(&format!("da-kind-{}", k.id));
        drop_down(&combo);
        let none = adw::ActionRow::builder()
            .title(k.title)
            .subtitle("No app installed can open these")
            .visible(false)
            .build();
        none.set_widget_name(&format!("da-none-{}", k.id));
        group.add(&combo);
        group.add(&none);
        kinds.push(Rc::new(KindRow {
            kind: k,
            combo,
            none,
            ids: RefCell::default(),
            filling: Cell::new(false),
        }));
    }
    prefs.add(&group);

    let more = adw::PreferencesGroup::new();
    let other = adw::ButtonRow::builder()
        .title("Other file types…")
        .end_icon_name("go-next-symbolic")
        .build();
    other.set_widget_name("da-other");
    let reset = adw::ButtonRow::builder()
        .title("Back to Gimbal's choices")
        .visible(false)
        .build();
    reset.set_widget_name("da-reset");
    more.add(&other);
    more.add(&reset);
    prefs.add(&more);

    let page = Rc::new(DefaultsPage {
        root: prefs.upcast(),
        fake,
        snap: RefCell::default(),
        status,
        top,
        kinds,
        other,
        reset,
        types: RefCell::default(),
        watch: RefCell::default(),
        handlers: RefCell::default(),
        pending: RefCell::default(),
    });
    for row in &page.kinds {
        let (p, r) = (page.clone(), row.clone());
        row.combo.connect_selected_notify(move |c| {
            if r.filling.get() {
                return;
            }
            // After the drop-down has finished its own change: filling the
            // page again replaces its list.
            let id = r.ids.borrow().get(c.selected() as usize).cloned();
            if let Some(id) = id {
                let (p, k) = (p.clone(), r.kind);
                glib::idle_add_local_once(move || pick(&p, k, &id));
            }
        });
    }
    let p = page.clone();
    page.other.connect_activated(move |_| show_types(&p));
    let p = page.clone();
    page.reset.connect_activated(move |_| ask_reset(&p));
    let p = page.clone();
    page.root.connect_map(move |_| shown(&p));
    let p = page.clone();
    page.root.connect_unmap(move |_| hidden(&p));
    page
}

fn say(page: &DefaultsPage, text: &str) {
    page.status.set_label(text);
    page.top.set_visible(!text.is_empty());
}

// The stand-in's files.

fn fake_text(page: &DefaultsPage, f: &str) -> String {
    page.fake
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join(f)).ok())
        .unwrap_or_default()
}

fn fake_call(page: &DefaultsPage, line: &str) {
    if let Some(d) = &page.fake {
        let p = d.join("defaults-calls");
        let mut t = std::fs::read_to_string(&p).unwrap_or_default();
        t.push_str(line);
        t.push('\n');
        let _ = std::fs::write(p, t);
    }
}

fn read(page: &DefaultsPage) -> Snapshot {
    if page.fake.is_none() {
        return gm_system::defaults::read();
    }
    let apps: Vec<App> =
        serde_json::from_str(&fake_text(page, "defaults-apps.json")).unwrap_or_default();
    let descriptions: BTreeMap<String, String> =
        serde_json::from_str(&fake_text(page, "defaults-descriptions.json")).unwrap_or_default();
    Snapshot::stand_in(
        apps,
        MimeApps::parse(&fake_text(page, "defaults-system.list")),
        MimeApps::parse(&fake_text(page, gm_system::defaults::PERSON_FILE)),
        MimeApps::parse(&fake_text(page, gm_system::defaults::DESKTOP_FILE)),
        descriptions,
    )
}

/// The folder holding the person's list.
fn folder(page: &DefaultsPage) -> PathBuf {
    page.fake
        .clone()
        .unwrap_or_else(gm_system::defaults::config_dir)
}

/// Shown: read now, and watch for changes made elsewhere (DA6).
fn shown(page: &Rc<DefaultsPage>) {
    refresh(page);
    if !page.watch.borrow().is_empty() {
        return;
    }
    let dir = gio::File::for_path(folder(page));
    if let Ok(m) = dir.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
    {
        let weak = Rc::downgrade(page);
        m.connect_changed(move |_, f, _, _| {
            let name = f.basename().map(|b| b.to_string_lossy().into_owned());
            let ours = matches!(
                name.as_deref(),
                Some(
                    "mimeapps.list"
                        | "mango-mimeapps.list"
                        | "defaults-apps.json"
                        | "defaults-system.list"
                )
            );
            if ours && let Some(p) = weak.upgrade() {
                soon(&p);
            }
        });
        page.watch.borrow_mut().push(m.upcast());
    }
    if page.fake.is_none() {
        let mon = gio::AppInfoMonitor::get();
        let weak = Rc::downgrade(page);
        let h = mon.connect_changed(move |_| {
            if let Some(p) = weak.upgrade() {
                soon(&p);
            }
        });
        page.handlers.borrow_mut().push((mon.upcast(), h));
    }
}

fn hidden(page: &Rc<DefaultsPage>) {
    for m in page.watch.take() {
        if let Ok(m) = m.downcast::<gio::FileMonitor>() {
            m.cancel();
        }
    }
    for (o, h) in page.handlers.take() {
        o.disconnect(h);
    }
    if let Some(id) = page.pending.take() {
        id.remove();
    }
}

/// Reads again a moment after a change, once for a burst of them: GIO
/// notices the same file a little later.
fn soon(page: &Rc<DefaultsPage>) {
    if let Some(id) = page.pending.take() {
        id.remove();
    }
    let weak = Rc::downgrade(page);
    let id = glib::timeout_add_local_once(Duration::from_millis(300), move || {
        if let Some(p) = weak.upgrade() {
            p.pending.replace(None);
            refresh(&p);
        }
    });
    page.pending.replace(Some(id));
}

/// Reads everything again and fills the page (and an open dialog).
pub fn refresh(page: &Rc<DefaultsPage>) {
    let s = read(page);
    page.snap.replace(s);
    fill(page);
}

fn words_for(s: &Snapshot, id: &str, t: &str) -> String {
    df::choice_words(&s.name(id), s.gimbals_choice(t) == Some(id))
}

fn fill(page: &Rc<DefaultsPage>) {
    let s = page.snap.borrow().clone();
    for row in &page.kinds {
        let ids = s.offered(row.kind);
        let has = !ids.is_empty();
        row.combo.set_visible(has);
        row.none.set_visible(!has);
        row.filling.set(true);
        let words: Vec<String> = ids
            .iter()
            .map(|i| words_for(&s, i, row.kind.main))
            .collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        if *row.ids.borrow() != ids || row.combo.model().is_none() {
            row.combo.set_model(Some(&gtk::StringList::new(&words)));
        }
        let st = s.kind_state(row.kind);
        if let Some(i) = st
            .app
            .as_ref()
            .and_then(|a| ids.iter().position(|x| x == a))
        {
            row.combo.set_selected(i as u32);
        }
        row.ids.replace(ids);
        row.filling.set(false);
        let w = st.words();
        row.combo.set_subtitle(&w);
    }
    page.reset.set_visible(!s.changed_types().is_empty());
    let open = page.types.borrow().clone();
    if let Some(d) = open {
        fill_types(page, &d);
    }
}

/// The stand-in's answer for saving.
fn fake_fails(page: &DefaultsPage) -> Result<(), String> {
    let t = fake_text(page, "defaults-fails");
    if t.trim().is_empty() {
        Ok(())
    } else {
        Err(t.trim().to_string())
    }
}

/// Sets `app` for these types, then reads again.
fn set_types(page: &Rc<DefaultsPage>, app: &str, types: &[String]) {
    let r = if let Some(dir) = &page.fake {
        fake_fails(page).map(|()| {
            let p = dir.join(gm_system::defaults::PERSON_FILE);
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            let _ = std::fs::write(&p, df::set_defaults(&text, app, types));
            let d = dir.join(gm_system::defaults::DESKTOP_FILE);
            if let Ok(text) = std::fs::read_to_string(&d) {
                let _ = std::fs::write(&d, df::remove_defaults(&text, types));
            }
            fake_call(page, &format!("set {app} {}", types.join(" ")));
        })
    } else {
        gm_system::defaults::set(app, types)
    };
    say(page, r.err().as_deref().unwrap_or(""));
    refresh(page);
}

fn reset_types(page: &Rc<DefaultsPage>, types: &[String]) {
    let r = if let Some(dir) = &page.fake {
        fake_fails(page).map(|()| {
            for f in [
                gm_system::defaults::PERSON_FILE,
                gm_system::defaults::DESKTOP_FILE,
            ] {
                let p = dir.join(f);
                if let Ok(text) = std::fs::read_to_string(&p) {
                    let _ = std::fs::write(&p, df::remove_defaults(&text, types));
                }
            }
            fake_call(page, &format!("reset {}", types.join(" ")));
        })
    } else {
        gm_system::defaults::reset(types)
    };
    say(page, r.err().as_deref().unwrap_or(""));
    refresh(page);
}

/// An app picked for a kind (DA3).
pub fn pick(page: &Rc<DefaultsPage>, k: &Kind, app: &str) {
    let types = page.snap.borrow().to_set(k, app);
    if types.is_empty() {
        return;
    }
    // Already so: nothing to save.
    let same = {
        let s = page.snap.borrow();
        types
            .iter()
            .all(|t| s.current.get(t).is_some_and(|c| c == app))
    };
    if same {
        return;
    }
    choose(page, app, &types);
}

/// Sets `app` for these types, except where it's Gimbal's own choice:
/// there the person's line goes instead.
fn choose(page: &Rc<DefaultsPage>, app: &str, types: &[String]) {
    let (set, back) = page.snap.borrow().split_pick(app, types);
    if !back.is_empty() {
        reset_types(page, &back);
    }
    if !set.is_empty() {
        set_types(page, app, &set);
    }
}

fn ask_reset(page: &Rc<DefaultsPage>) {
    let a = adw::AlertDialog::builder()
        .heading("Go back to Gimbal's choices?")
        .body("Every kind of file and link opens in the app Gimbal picked again. Your other settings stay as they are.")
        .build();
    a.add_responses(&[("cancel", "Cancel"), ("reset", "Go back")]);
    a.set_default_response(Some("cancel"));
    let p = page.clone();
    a.connect_response(None, move |_, r| {
        if r == "reset" {
            reset_all(&p);
        }
    });
    a.present(Some(&page.root));
}

/// Back to Gimbal's choices for everything the person changed.
pub fn reset_all(page: &Rc<DefaultsPage>) {
    let types = page.snap.borrow().changed_types();
    if !types.is_empty() {
        reset_types(page, &types);
    }
}

// Other file types… (DA5).

pub fn show_types(page: &Rc<DefaultsPage>) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search file types")
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    search.set_widget_name("da-search");
    content.append(&search);
    let prefs = adw::PreferencesPage::new();
    prefs.set_vexpand(true);
    let list = adw::PreferencesGroup::builder()
        .description("Each kind of file on its own. The type's name is under its description.")
        .build();
    let empty = adw::ActionRow::builder()
        .title("No file type matches")
        .visible(false)
        .build();
    empty.set_widget_name("da-types-empty");
    list.add(&empty);
    prefs.add(&list);
    content.append(&prefs);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title("Other file types")
        .content_width(560)
        .content_height(640)
        .child(&view)
        .build();
    let d = Rc::new(TypesDialog {
        dialog: dialog.clone(),
        search,
        list,
        empty,
        rows: RefCell::default(),
    });
    let (p, x) = (page.clone(), d.clone());
    d.search
        .connect_search_changed(move |_| filter_types(&p, &x));
    let p = page.clone();
    dialog.connect_closed(move |_| {
        p.types.replace(None);
    });
    page.types.replace(Some(d.clone()));
    fill_types(page, &d);
    dialog.present(Some(&page.root));
}

fn fill_types(page: &Rc<DefaultsPage>, d: &Rc<TypesDialog>) {
    let s = page.snap.borrow().clone();
    let all = s.type_list("");
    let same = d.rows.borrow().iter().map(|r| &r.t).eq(all.iter());
    if !same {
        for r in d.rows.take() {
            d.list.remove(&r.combo);
        }
        let mut rows = Vec::new();
        for t in &all {
            let combo = adw::ComboRow::builder()
                .use_markup(false)
                .title(s.describe(t))
                .subtitle(t)
                .use_subtitle(false)
                .build();
            combo.set_widget_name(&format!("da-type-{t}"));
            drop_down(&combo);
            let reset = gtk::Button::builder()
                .icon_name("edit-undo-symbolic")
                .tooltip_text("Back to Gimbal's choice")
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            reset.set_widget_name(&format!("da-type-reset-{t}"));
            combo.add_suffix(&reset);
            d.list.add(&combo);
            let row = Rc::new(TypeRow {
                t: t.clone(),
                combo,
                reset,
                ids: RefCell::default(),
                filling: Cell::new(false),
            });
            let (p, r) = (page.clone(), row.clone());
            row.combo.connect_selected_notify(move |c| {
                if r.filling.get() {
                    return;
                }
                let id = r.ids.borrow().get(c.selected() as usize).cloned();
                let now = p.snap.borrow().current.get(&r.t).cloned();
                if let Some(id) = id
                    && Some(&id) != now.as_ref()
                {
                    let (p, t) = (p.clone(), r.t.clone());
                    glib::idle_add_local_once(move || choose(&p, &id, &[t]));
                }
            });
            let (p, r) = (page.clone(), row.clone());
            row.reset
                .connect_clicked(move |_| reset_types(&p, std::slice::from_ref(&r.t)));
            rows.push(row);
        }
        d.rows.replace(rows);
    }
    for r in d.rows.borrow().iter() {
        let ids = s.offered_for_type(&r.t);
        r.filling.set(true);
        if *r.ids.borrow() != ids || r.combo.model().is_none() {
            let words: Vec<String> = ids.iter().map(|i| words_for(&s, i, &r.t)).collect();
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            r.combo.set_model(Some(&gtk::StringList::new(&words)));
        }
        if let Some(i) = s
            .current
            .get(&r.t)
            .and_then(|a| ids.iter().position(|x| x == a))
        {
            r.combo.set_selected(i as u32);
        }
        r.ids.replace(ids);
        r.filling.set(false);
        r.reset.set_visible(s.changed(&r.t));
    }
    filter_types(page, d);
}

fn filter_types(page: &Rc<DefaultsPage>, d: &Rc<TypesDialog>) {
    let q = d.search.text().to_string();
    let s = page.snap.borrow();
    let mut any = false;
    for r in d.rows.borrow().iter() {
        let show = df::matches(&q, &s.describe(&r.t), &r.t);
        r.combo.set_visible(show);
        any |= show;
    }
    d.empty.set_visible(!any);
}
