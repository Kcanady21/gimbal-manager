// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Printers (gimbal-manager-prompts/M13-printers.md): the
//! printers with their states, the default and ink; a printer's dialog
//! (default, test page, jobs, options, pause, remove); adding one from the
//! network or by address.
//!
//! - CUPS as the user (gm-system's printers.rs): the default and the
//!   options are this person's own (`lpoptions`, PR3), your own jobs are
//!   cancelled without a password (PR4); adding, removing, pausing and
//!   others' jobs go through cups-pk-helper and its polkit (PR2).
//! - Read every few seconds while shown (PR6).
//! - Driverless printers only (PR5): an address that needs a driver says so.
//!
//! The stand-in (`apps_page::Source::Fake`) reads its folder's
//! `printers-state.json` (a `PrintersState`), `found.json` ((name, address)
//! pairs), `probe.json` (address → (name, driverless)) and `lpoptions.json`
//! (printer → choices), changes them as CUPS would, and records each action
//! in `printers-calls`. `printers-fails` makes the administrator's actions
//! fail with its text.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::printers::{self as pr, Choices, Job, Printer, PrintersState};

use crate::apps_page::{AppsPage, Source};

pub struct PrintersPage {
    pub root: gtk::Widget,
    pub apps: Rc<AppsPage>,
    fake: Option<PathBuf>,
    pub me: String,
    pub state: RefCell<PrintersState>,
    pub status: gtk::Label,
    top: adw::PreferencesGroup,
    pub list: adw::PreferencesGroup,
    pub empty: adw::ActionRow,
    pub add: adw::ButtonRow,
    pub rows: RefCell<Vec<(String, adw::ActionRow)>>,
    pub dialog: RefCell<Option<Rc<PrinterDialog>>>,
    pub add_dialog: RefCell<Option<Rc<AddDialog>>>,
    tick: RefCell<Option<glib::SourceId>>,
}

pub struct PrinterDialog {
    pub dialog: adw::Dialog,
    pub name: String,
    pub default_row: adw::ButtonRow,
    pub default_note: adw::ActionRow,
    pub test: adw::ButtonRow,
    pub ink: adw::PreferencesGroup,
    pub ink_rows: RefCell<Vec<adw::ActionRow>>,
    pub jobs: adw::PreferencesGroup,
    pub job_rows: RefCell<Vec<(u32, adw::ActionRow, gtk::Button)>>,
    pub media: adw::ComboRow,
    pub sides: adw::ComboRow,
    pub color: adw::ComboRow,
    pub quality: adw::ComboRow,
    choices: RefCell<Choices>,
    keys: RefCell<HashMap<&'static str, Vec<String>>>,
    pub pause: adw::ButtonRow,
    pub remove: adw::ButtonRow,
    pub message: gtk::Label,
    filling: Cell<bool>,
}

pub struct AddDialog {
    pub dialog: adw::Dialog,
    pub found: adw::PreferencesGroup,
    pub found_rows: RefCell<Vec<(String, String, adw::ActionRow)>>,
    pub searching: adw::ActionRow,
    spinner: gtk::Spinner,
    pub address: adw::EntryRow,
    pub add_address: gtk::Button,
    pub message: gtk::Label,
}

fn label(name: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .css_classes(["dim-label"])
        .build();
    l.set_widget_name(name);
    l
}

fn tell(l: &gtk::Label, text: &str) {
    l.set_label(text);
    l.set_visible(!text.is_empty());
}

fn dialog(title: &str, content: &impl IsA<gtk::Widget>) -> adw::Dialog {
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(content));
    adw::Dialog::builder()
        .title(title)
        .content_width(520)
        .child(&view)
        .build()
}

pub fn build(apps: Rc<AppsPage>) -> Rc<PrintersPage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };
    let me = if fake.is_some() {
        "kyle".to_string()
    } else {
        glib::user_name().to_string_lossy().into_owned()
    };
    let prefs = adw::PreferencesPage::new();
    let status = label("pr-status");
    status.set_visible(true);
    let top = adw::PreferencesGroup::new();
    top.add(&status);
    top.set_visible(false);

    let list = adw::PreferencesGroup::builder()
        .title("Printers")
        .description("Printers on your network appear here by themselves.")
        .build();
    let empty = adw::ActionRow::builder()
        .title("No printers yet")
        .subtitle(
            "Turn the printer on and connect it to the same network, or add it by its address.",
        )
        .build();
    empty.set_widget_name("pr-empty");
    list.add(&empty);
    let add = adw::ButtonRow::builder()
        .title("Add a printer…")
        .start_icon_name("list-add-symbolic")
        .build();
    add.set_widget_name("pr-add");
    let add_group = adw::PreferencesGroup::new();
    add_group.add(&add);

    prefs.add(&top);
    prefs.add(&list);
    prefs.add(&add_group);

    let page = Rc::new(PrintersPage {
        root: prefs.upcast(),
        apps,
        fake,
        me,
        state: RefCell::default(),
        status,
        top,
        list,
        empty,
        add,
        rows: RefCell::default(),
        dialog: RefCell::default(),
        add_dialog: RefCell::default(),
        tick: RefCell::default(),
    });
    let p = page.clone();
    page.add.connect_activated(move |_| show_add(&p));
    let p = page.clone();
    page.root.connect_map(move |_| shown(&p));
    let p = page.clone();
    page.root.connect_unmap(move |_| {
        if let Some(id) = p.tick.take() {
            id.remove();
        }
    });
    page
}

/// Shown: read now, then every few seconds (PR6).
fn shown(page: &Rc<PrintersPage>) {
    refresh(page);
    if page.fake.is_some() || page.tick.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(page);
    let id = glib::timeout_add_local(std::time::Duration::from_secs(3), move || {
        match weak.upgrade() {
            Some(p) => {
                refresh(&p);
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        }
    });
    page.tick.replace(Some(id));
}

fn say(page: &PrintersPage, text: &str) {
    page.status.set_label(text);
    page.top.set_visible(!text.is_empty());
}

// The stand-in's files.

fn fake_read<T: serde::de::DeserializeOwned + Default>(page: &PrintersPage, f: &str) -> T {
    page.fake
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join(f)).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn fake_write<T: serde::Serialize>(page: &PrintersPage, f: &str, v: &T) {
    if let Some(d) = &page.fake {
        let _ = std::fs::write(d.join(f), serde_json::to_string(v).unwrap_or_default());
    }
}

fn fake_call(page: &PrintersPage, line: &str) {
    if let Some(d) = &page.fake {
        let p = d.join("printers-calls");
        let mut t = std::fs::read_to_string(&p).unwrap_or_default();
        t.push_str(line);
        t.push('\n');
        let _ = std::fs::write(p, t);
    }
}

/// The stand-in's answer for an administrator's action.
fn fake_admin(page: &PrintersPage) -> Result<(), String> {
    match page
        .fake
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join("printers-fails")).ok())
    {
        Some(t) => Err(t.trim().to_string()),
        None => Ok(()),
    }
}

/// Reads the printers again and fills the page (and an open dialog).
pub fn refresh(page: &Rc<PrintersPage>) {
    if page.fake.is_some() {
        let s: PrintersState = fake_read(page, "printers-state.json");
        page.state.replace(s);
        fill(page);
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let r = gm_system::printers::read().await;
        let Some(p) = weak.upgrade() else { return };
        match r {
            Ok(s) => {
                if p.status.label().starts_with("Printing isn't running")
                    || p.status.label().starts_with("Couldn't read the printers")
                {
                    say(&p, "");
                }
                p.state.replace(s);
            }
            Err(e) => say(&p, &e),
        }
        fill(&p);
    });
}

fn subtitle(page: &PrintersPage, p: &Printer) -> String {
    let mut s = p.state_words();
    if page.state.borrow().default.as_deref() == Some(p.name.as_str()) {
        s.push_str(" · Default");
    }
    let mine = page
        .state
        .borrow()
        .jobs
        .iter()
        .filter(|j| j.printer == p.name)
        .count();
    if mine > 0 {
        s.push_str(&format!(
            " · {mine} {} waiting",
            if mine == 1 { "document" } else { "documents" }
        ));
    }
    s
}

fn fill(page: &Rc<PrintersPage>) {
    let s = page.state.borrow().clone();
    let same = page
        .rows
        .borrow()
        .iter()
        .map(|(n, _)| n)
        .eq(s.printers.iter().map(|p| &p.name));
    if !same {
        for (_, r) in page.rows.take() {
            page.list.remove(&r);
        }
        let mut rows = Vec::new();
        for p in &s.printers {
            let r = adw::ActionRow::builder()
                .use_markup(false)
                .title(p.title())
                .activatable(true)
                .build();
            r.set_widget_name(&format!("pr-printer-{}", p.name));
            r.add_prefix(&gtk::Image::from_icon_name("printer-symbolic"));
            r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let (pg, name) = (page.clone(), p.name.clone());
            r.connect_activated(move |_| show_printer(&pg, &name));
            page.list.add(&r);
            rows.push((p.name.clone(), r));
        }
        page.rows.replace(rows);
    }
    for ((_, r), p) in page.rows.borrow().iter().zip(&s.printers) {
        r.set_title(&p.title());
        r.set_subtitle(&subtitle(page, p));
    }
    page.empty.set_visible(s.printers.is_empty());
    let open = page.dialog.borrow().clone();
    if let Some(d) = open {
        match s.printers.iter().find(|p| p.name == d.name) {
            Some(p) => fill_dialog(page, &d, p),
            None => {
                d.dialog.close();
            }
        }
    }
}

// A printer's dialog (PR1).

fn combo(title: &str, name: &str) -> adw::ComboRow {
    let c = adw::ComboRow::builder().title(title).build();
    c.set_widget_name(name);
    c
}

pub fn show_printer(page: &Rc<PrintersPage>, name: &str) {
    let Some(p) = page
        .state
        .borrow()
        .printers
        .iter()
        .find(|p| p.name == name)
        .cloned()
    else {
        return;
    };
    let prefs = adw::PreferencesPage::new();
    let g = adw::PreferencesGroup::new();
    let default_note = adw::ActionRow::builder()
        .title("Your default printer")
        .subtitle("Apps pick it unless you choose another")
        .build();
    default_note.add_prefix(&gtk::Image::from_icon_name("emblem-default-symbolic"));
    let default_row = adw::ButtonRow::builder().title("Use as default").build();
    default_row.set_widget_name("pr-default");
    let test = adw::ButtonRow::builder().title("Print a test page").build();
    test.set_widget_name("pr-test");
    g.add(&default_note);
    g.add(&default_row);
    g.add(&test);
    prefs.add(&g);

    let ink = adw::PreferencesGroup::builder()
        .title("Ink and toner")
        .build();
    prefs.add(&ink);
    let jobs = adw::PreferencesGroup::builder()
        .title("Waiting to print")
        .build();
    prefs.add(&jobs);

    let og = adw::PreferencesGroup::builder()
        .title("Your choices")
        .description("Apps use these unless you change them when printing. They're yours: other people choose their own.")
        .build();
    let media = combo("Paper size", "pr-media");
    let sides = combo("Sides", "pr-sides");
    let color = combo("Color", "pr-color");
    let quality = combo("Quality", "pr-quality");
    for c in [&media, &sides, &color, &quality] {
        og.add(c);
    }
    prefs.add(&og);

    let mg = adw::PreferencesGroup::builder()
        .title("This printer")
        .description("Pausing or removing it may ask for an administrator's password.")
        .build();
    let pause = adw::ButtonRow::builder().title("Pause").build();
    pause.set_widget_name("pr-pause");
    let remove = adw::ButtonRow::builder()
        .title("Remove this printer")
        .build();
    remove.add_css_class("destructive-action");
    remove.set_widget_name("pr-remove");
    mg.add(&pause);
    mg.add(&remove);
    prefs.add(&mg);
    let message = label("pr-message");
    let msg_group = adw::PreferencesGroup::new();
    msg_group.add(&message);
    prefs.add(&msg_group);

    let d = dialog(&p.title(), &prefs);
    let pd = Rc::new(PrinterDialog {
        dialog: d.clone(),
        name: name.to_string(),
        default_row,
        default_note,
        test,
        ink,
        ink_rows: RefCell::default(),
        jobs,
        job_rows: RefCell::default(),
        media,
        sides,
        color,
        quality,
        choices: RefCell::default(),
        keys: RefCell::default(),
        pause,
        remove,
        message,
        filling: Cell::new(false),
    });
    let (pg, x) = (page.clone(), pd.clone());
    pd.default_row
        .connect_activated(move |_| set_default(&pg, &x));
    let (pg, x) = (page.clone(), pd.clone());
    pd.test.connect_activated(move |_| test_page(&pg, &x));
    let (pg, x) = (page.clone(), pd.clone());
    pd.pause.connect_activated(move |_| toggle_pause(&pg, &x));
    let (pg, x) = (page.clone(), pd.clone());
    pd.remove.connect_activated(move |_| ask_remove(&pg, &x));
    for c in [&pd.media, &pd.sides, &pd.color, &pd.quality] {
        let (pg, x) = (page.clone(), pd.clone());
        c.connect_selected_notify(move |_| {
            if !x.filling.get() {
                choose(&pg, &x);
            }
        });
    }
    let pg = page.clone();
    d.connect_closed(move |_| {
        pg.dialog.replace(None);
    });
    page.dialog.replace(Some(pd.clone()));
    fill_dialog(page, &pd, &p);
    load_choices(page, &pd);
    d.present(Some(&page.root));
}

fn fill_dialog(page: &Rc<PrintersPage>, d: &Rc<PrinterDialog>, p: &Printer) {
    let s = page.state.borrow().clone();
    let is_default = s.default.as_deref() == Some(p.name.as_str());
    d.default_note.set_visible(is_default);
    d.default_row.set_visible(!is_default);
    d.pause
        .set_title(if p.paused() { "Resume" } else { "Pause" });

    // Ink (PR1).
    for r in d.ink_rows.take() {
        d.ink.remove(&r);
    }
    let mut rows = Vec::new();
    for m in &p.markers {
        let r = adw::ActionRow::builder()
            .use_markup(false)
            .title(&m.name)
            .subtitle(m.level_words())
            .build();
        if m.level >= 0 {
            let bar = gtk::LevelBar::builder()
                .min_value(0.0)
                .max_value(100.0)
                .value(f64::from(m.level.min(100)))
                .width_request(140)
                .valign(gtk::Align::Center)
                .build();
            r.add_suffix(&bar);
        }
        d.ink.add(&r);
        rows.push(r);
    }
    d.ink.set_visible(!rows.is_empty());
    d.ink_rows.replace(rows);

    // Jobs (PR1, PR4).
    for (_, r, _) in d.job_rows.take() {
        d.jobs.remove(&r);
    }
    let mut rows = Vec::new();
    for j in s.jobs.iter().filter(|j| j.printer == p.name) {
        let mine = j.mine(&page.me);
        let r = adw::ActionRow::builder()
            .use_markup(false)
            .title(j.name_words())
            .subtitle(if mine {
                j.state_words()
            } else {
                format!("{} · {}", j.state_words(), j.user)
            })
            .build();
        let b = gtk::Button::builder()
            .label("Cancel")
            .valign(gtk::Align::Center)
            .build();
        b.set_widget_name(&format!("pr-cancel-{}", j.id));
        let (pg, x, job) = (page.clone(), d.clone(), j.clone());
        b.connect_clicked(move |_| cancel(&pg, &x, &job));
        r.add_suffix(&b);
        d.jobs.add(&r);
        rows.push((j.id, r, b));
    }
    d.jobs.set_visible(!rows.is_empty());
    d.job_rows.replace(rows);

    // The choices' lists, from what the printer can do.
    d.filling.set(true);
    let mut keys = HashMap::new();
    let set = |c: &adw::ComboRow,
               list: Vec<(String, String)>,
               key: &'static str,
               keys: &mut HashMap<&'static str, Vec<String>>| {
        let words: Vec<&str> = list.iter().map(|(_, w)| w.as_str()).collect();
        c.set_model(Some(&gtk::StringList::new(&words)));
        c.set_visible(list.len() > 1);
        keys.insert(key, list.into_iter().map(|(k, _)| k).collect());
    };
    set(&d.media, p.media_choices(), "media", &mut keys);
    set(
        &d.sides,
        p.sides
            .iter()
            .map(|s| (s.clone(), pr::sides_words(s).to_string()))
            .collect(),
        "sides",
        &mut keys,
    );
    set(
        &d.color,
        p.color_modes
            .iter()
            .map(|s| (s.clone(), pr::color_words(s).to_string()))
            .collect(),
        "color",
        &mut keys,
    );
    set(
        &d.quality,
        p.qualities
            .iter()
            .map(|s| (s.clone(), pr::quality_words(s).to_string()))
            .collect(),
        "quality",
        &mut keys,
    );
    d.keys.replace(keys);
    select_choices(d);
    d.filling.set(false);
}

/// Shows the person's choices in the lists.
fn select_choices(d: &PrinterDialog) {
    let c = d.choices.borrow().clone();
    let keys = d.keys.borrow();
    let pick = |row: &adw::ComboRow, key: &str, value: &str| {
        if let Some(i) = keys
            .get(key)
            .and_then(|k| k.iter().position(|x| x == value))
        {
            row.set_selected(i as u32);
        }
    };
    d.filling.set(true);
    pick(&d.media, "media", &c.media);
    pick(&d.sides, "sides", &c.sides);
    pick(&d.color, "color", &c.color);
    pick(&d.quality, "quality", &c.quality);
    d.filling.set(false);
}

fn printer(page: &PrintersPage, name: &str) -> Option<Printer> {
    page.state
        .borrow()
        .printers
        .iter()
        .find(|p| p.name == name)
        .cloned()
}

fn load_choices(page: &Rc<PrintersPage>, d: &Rc<PrinterDialog>) {
    let Some(p) = printer(page, &d.name) else {
        return;
    };
    if page.fake.is_some() {
        let all: HashMap<String, HashMap<String, String>> = fake_read(page, "lpoptions.json");
        d.choices.replace(Choices::from(
            &p,
            &all.get(&d.name).cloned().unwrap_or_default(),
        ));
        select_choices(d);
        return;
    }
    let x = d.clone();
    glib::spawn_future_local(async move {
        let opts = gm_system::printers::options(&x.name).await;
        x.choices.replace(Choices::from(&p, &opts));
        select_choices(&x);
    });
}

/// What the lists show now.
fn chosen(d: &PrinterDialog) -> Choices {
    let keys = d.keys.borrow();
    let old = d.choices.borrow().clone();
    let get = |row: &adw::ComboRow, key: &str, was: &str| {
        keys.get(key)
            .and_then(|k| k.get(row.selected() as usize))
            .cloned()
            .unwrap_or_else(|| was.to_string())
    };
    Choices {
        media: get(&d.media, "media", &old.media),
        sides: get(&d.sides, "sides", &old.sides),
        color: get(&d.color, "color", &old.color),
        quality: get(&d.quality, "quality", &old.quality),
    }
}

/// A choice changed: this person's `lpoptions` (PR3), no password.
fn choose(page: &Rc<PrintersPage>, d: &Rc<PrinterDialog>) {
    let new = chosen(d);
    let old = d.choices.borrow().clone();
    let args = new.lpoptions_args(&old);
    if args.is_empty() {
        return;
    }
    if page.fake.is_some() {
        let mut all: HashMap<String, HashMap<String, String>> = fake_read(page, "lpoptions.json");
        let e = all.entry(d.name.clone()).or_default();
        for a in args.iter().filter(|a| *a != "-o") {
            if let Some((k, v)) = a.split_once('=') {
                e.insert(k.into(), v.into());
            }
        }
        fake_write(page, "lpoptions.json", &all);
        fake_call(page, &format!("options {} {}", d.name, args.join(" ")));
        d.choices.replace(new);
        return;
    }
    let x = d.clone();
    glib::spawn_future_local(async move {
        match gm_system::printers::set_options(&x.name, &args).await {
            Ok(()) => {
                x.choices.replace(new);
                tell(&x.message, "");
            }
            Err(e) => {
                tell(&x.message, &e);
                select_choices(&x);
            }
        }
    });
}

/// An action's result: the dialog says what went wrong, and the page is
/// read again.
fn after(page: &Rc<PrintersPage>, d: &PrinterDialog, r: Result<(), String>, done: &str) {
    match r {
        Ok(()) => tell(&d.message, done),
        Err(e) => tell(&d.message, &e),
    }
    refresh(page);
}

pub fn set_default(page: &Rc<PrintersPage>, d: &Rc<PrinterDialog>) {
    if page.fake.is_some() {
        let mut s: PrintersState = fake_read(page, "printers-state.json");
        s.default = Some(d.name.clone());
        fake_write(page, "printers-state.json", &s);
        fake_call(page, &format!("default {}", d.name));
        after(page, d, Ok(()), "");
        return;
    }
    let (pg, x) = (page.clone(), d.clone());
    glib::spawn_future_local(async move {
        let r = gm_system::printers::set_default(&x.name).await;
        after(&pg, &x, r, "");
    });
}

pub fn test_page(page: &Rc<PrintersPage>, d: &Rc<PrinterDialog>) {
    let done = "The test page is on its way.";
    if page.fake.is_some() {
        let mut s: PrintersState = fake_read(page, "printers-state.json");
        let id = s.jobs.iter().map(|j| j.id).max().unwrap_or(0) + 1;
        s.jobs.push(Job {
            id,
            name: "Test page".into(),
            user: page.me.clone(),
            state: "processing".into(),
            printer: d.name.clone(),
            pages_done: 0,
        });
        fake_write(page, "printers-state.json", &s);
        fake_call(page, &format!("test-page {}", d.name));
        after(page, d, Ok(()), done);
        return;
    }
    let (pg, x) = (page.clone(), d.clone());
    glib::spawn_future_local(async move {
        let r = gm_system::printers::test_page(&x.name).await;
        after(&pg, &x, r, done);
    });
}

/// Your own jobs without a password, others' through cups-pk-helper (PR4).
pub fn cancel(page: &Rc<PrintersPage>, d: &Rc<PrinterDialog>, job: &Job) {
    let mine = job.mine(&page.me);
    if page.fake.is_some() {
        let r = if mine { Ok(()) } else { fake_admin(page) };
        if r.is_ok() {
            let mut s: PrintersState = fake_read(page, "printers-state.json");
            s.jobs.retain(|j| j.id != job.id);
            fake_write(page, "printers-state.json", &s);
            fake_call(
                page,
                &format!("{} {}", if mine { "cancel" } else { "cancel-any" }, job.id),
            );
        }
        after(page, d, r, "");
        return;
    }
    let (pg, x, id) = (page.clone(), d.clone(), job.id);
    glib::spawn_future_local(async move {
        let r = if mine {
            gm_system::printers::cancel_mine(id).await
        } else {
            gm_system::printers::cancel_any(id).await
        };
        after(&pg, &x, r, "");
    });
}

pub fn toggle_pause(page: &Rc<PrintersPage>, d: &Rc<PrinterDialog>) {
    let Some(p) = printer(page, &d.name) else {
        return;
    };
    let pause = !p.paused();
    if page.fake.is_some() {
        let r = fake_admin(page);
        if r.is_ok() {
            let mut s: PrintersState = fake_read(page, "printers-state.json");
            if let Some(x) = s.printers.iter_mut().find(|x| x.name == d.name) {
                x.state = if pause { "stopped" } else { "idle" }.into();
            }
            fake_write(page, "printers-state.json", &s);
            fake_call(
                page,
                &format!("{} {}", if pause { "pause" } else { "resume" }, d.name),
            );
        }
        after(page, d, r, "");
        return;
    }
    let (pg, x) = (page.clone(), d.clone());
    glib::spawn_future_local(async move {
        let r = gm_system::printers::set_paused(&x.name, pause).await;
        after(&pg, &x, r, "");
    });
}

fn ask_remove(page: &Rc<PrintersPage>, d: &Rc<PrinterDialog>) {
    let title = printer(page, &d.name)
        .map(|p| p.title())
        .unwrap_or_else(|| d.name.clone());
    let a = adw::AlertDialog::builder()
        .heading(format!("Remove {title}?"))
        .body("Documents waiting for it are cancelled. A printer on your network may come back by itself while it's turned on.")
        .build();
    a.add_responses(&[("cancel", "Cancel"), ("remove", "Remove")]);
    a.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    a.set_default_response(Some("cancel"));
    let (pg, x) = (page.clone(), d.clone());
    a.connect_response(None, move |_, r| {
        if r == "remove" {
            remove(&pg, &x);
        }
    });
    a.present(Some(&d.dialog));
}

pub fn remove(page: &Rc<PrintersPage>, d: &Rc<PrinterDialog>) {
    if page.fake.is_some() {
        let r = fake_admin(page);
        if r.is_ok() {
            let mut s: PrintersState = fake_read(page, "printers-state.json");
            s.printers.retain(|p| p.name != d.name);
            s.jobs.retain(|j| j.printer != d.name);
            if s.default.as_deref() == Some(d.name.as_str()) {
                s.default = None;
            }
            fake_write(page, "printers-state.json", &s);
            fake_call(page, &format!("remove {}", d.name));
        }
        after(page, d, r, "");
        return;
    }
    let (pg, x) = (page.clone(), d.clone());
    glib::spawn_future_local(async move {
        let r = gm_system::printers::remove(&x.name).await;
        after(&pg, &x, r, "");
    });
}

// Adding a printer (PR1, PR5).

pub fn show_add(page: &Rc<PrintersPage>) {
    let prefs = adw::PreferencesPage::new();
    let found = adw::PreferencesGroup::builder()
        .title("On your network")
        .build();
    let searching = adw::ActionRow::builder()
        .title("Looking for printers…")
        .build();
    let spinner = gtk::Spinner::builder().spinning(true).build();
    searching.add_prefix(&spinner);
    found.add(&searching);
    prefs.add(&found);
    let ag = adw::PreferencesGroup::builder()
        .title("By address")
        .description("The printer's IP address or name, like 192.168.1.20. It needs to print without a driver (AirPrint, IPP Everywhere or Mopria), as most printers since about 2015 do.")
        .build();
    let address = adw::EntryRow::builder().title("Address").build();
    address.set_widget_name("pr-address");
    let add_address = gtk::Button::builder()
        .label("Add")
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    add_address.set_widget_name("pr-add-address");
    address.add_suffix(&add_address);
    ag.add(&address);
    prefs.add(&ag);
    let message = label("pr-add-message");
    let mg = adw::PreferencesGroup::new();
    mg.add(&message);
    prefs.add(&mg);
    let d = dialog("Add a printer", &prefs);
    let ad = Rc::new(AddDialog {
        dialog: d.clone(),
        found,
        found_rows: RefCell::default(),
        searching,
        spinner,
        address,
        add_address,
        message,
    });
    let (pg, x) = (page.clone(), ad.clone());
    ad.add_address
        .connect_clicked(move |_| add_by_address(&pg, &x));
    let (pg, x) = (page.clone(), ad.clone());
    ad.address
        .connect_entry_activated(move |_| add_by_address(&pg, &x));
    let pg = page.clone();
    d.connect_closed(move |_| {
        pg.add_dialog.replace(None);
    });
    page.add_dialog.replace(Some(ad.clone()));
    d.present(Some(&page.root));
    look_for(page, &ad);
}

/// Printers found on the network that aren't added yet.
fn look_for(page: &Rc<PrintersPage>, ad: &Rc<AddDialog>) {
    if page.fake.is_some() {
        let f: Vec<(String, String)> = fake_read(page, "found.json");
        fill_found(page, ad, f);
        return;
    }
    let (pg, x) = (page.clone(), ad.clone());
    glib::spawn_future_local(async move {
        let f = gm_system::printers::found().await;
        fill_found(&pg, &x, f);
    });
}

fn fill_found(page: &Rc<PrintersPage>, ad: &Rc<AddDialog>, found: Vec<(String, String)>) {
    let added: Vec<String> = page
        .state
        .borrow()
        .printers
        .iter()
        .flat_map(|p| [p.title(), p.info.clone(), p.name.replace('_', " ")])
        .collect();
    let found: Vec<_> = found
        .into_iter()
        .filter(|(n, u)| {
            !added.iter().any(|a| a.eq_ignore_ascii_case(n))
                && !page
                    .state
                    .borrow()
                    .printers
                    .iter()
                    .any(|p| p.device_uri == *u)
        })
        .collect();
    ad.spinner.set_spinning(false);
    ad.spinner.set_visible(false);
    ad.searching.set_title(if found.is_empty() {
        "No other printers found. The ones on your network are added already."
    } else {
        "Found on your network"
    });
    ad.searching.set_visible(found.is_empty());
    let mut rows = Vec::new();
    for (name, uri) in found {
        let r = adw::ActionRow::builder()
            .use_markup(false)
            .title(&name)
            .subtitle(&uri)
            .activatable(true)
            .build();
        r.add_suffix(&gtk::Image::from_icon_name("list-add-symbolic"));
        let (pg, x, n, u) = (page.clone(), ad.clone(), name.clone(), uri.clone());
        r.connect_activated(move |_| add_printer(&pg, &x, &n, &u));
        ad.found.add(&r);
        rows.push((name, uri, r));
    }
    ad.found_rows.replace(rows);
}

/// An address typed by hand: asked first, then added if it can print
/// without a driver (PR5).
pub fn add_by_address(page: &Rc<PrintersPage>, ad: &Rc<AddDialog>) {
    let uri = match pr::address_uri(&ad.address.text()) {
        Ok(u) => u,
        Err(e) => {
            tell(&ad.message, &e);
            return;
        }
    };
    tell(&ad.message, "Asking the printer what it is…");
    ad.add_address.set_sensitive(false);
    if page.fake.is_some() {
        let probes: HashMap<String, (String, bool)> = fake_read(page, "probe.json");
        let r = probes
            .get(&uri)
            .cloned()
            .ok_or_else(|| "Nothing answered at that address.".to_string());
        probed(page, ad, &uri, r);
        return;
    }
    let (pg, x) = (page.clone(), ad.clone());
    glib::spawn_future_local(async move {
        let r = gm_system::printers::probe(&uri).await;
        probed(&pg, &x, &uri, r);
    });
}

fn probed(
    page: &Rc<PrintersPage>,
    ad: &Rc<AddDialog>,
    uri: &str,
    r: Result<(String, bool), String>,
) {
    ad.add_address.set_sensitive(true);
    match r {
        Err(e) => tell(&ad.message, &e),
        Ok((_, false)) => tell(
            &ad.message,
            "This printer needs a driver that Gimbal doesn't include.",
        ),
        Ok((name, true)) => {
            let name = if name.is_empty() {
                ad.address.text().trim().to_string()
            } else {
                name
            };
            add_printer(page, ad, &name, uri);
        }
    }
}

/// Adds a printer through cups-pk-helper (PR2).
pub fn add_printer(page: &Rc<PrintersPage>, ad: &Rc<AddDialog>, words: &str, uri: &str) {
    let taken: Vec<String> = page
        .state
        .borrow()
        .printers
        .iter()
        .map(|p| p.name.clone())
        .collect();
    let queue = pr::queue_name(words, &taken);
    tell(&ad.message, &format!("Adding {words}…"));
    if page.fake.is_some() {
        let r = fake_admin(page);
        if r.is_ok() {
            let mut s: PrintersState = fake_read(page, "printers-state.json");
            s.printers.push(Printer {
                name: queue.clone(),
                info: words.to_string(),
                state: "idle".into(),
                device_uri: uri.to_string(),
                media: vec!["na_letter_8.5x11in".into(), "iso_a4_210x297mm".into()],
                media_default: "na_letter_8.5x11in".into(),
                ..Printer::default()
            });
            fake_write(page, "printers-state.json", &s);
            fake_call(page, &format!("add {queue} {uri}"));
        }
        added(page, ad, words, r);
        return;
    }
    let (pg, x, w, u) = (page.clone(), ad.clone(), words.to_string(), uri.to_string());
    glib::spawn_future_local(async move {
        let r = gm_system::printers::add(&queue, &u, &w).await;
        added(&pg, &x, &w, r);
    });
}

fn added(page: &Rc<PrintersPage>, ad: &Rc<AddDialog>, words: &str, r: Result<(), String>) {
    match r {
        Ok(()) => {
            ad.dialog.close();
            crate::apps_page::confirm(&page.apps, &format!("{words} was added."));
        }
        Err(e) => tell(&ad.message, &e),
    }
    refresh(page);
}
