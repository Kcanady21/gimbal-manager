// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Keyboard (gimbal-manager-prompts/M6-keyboard.md): the layouts
//! in order (the first is the main one), the key that switches them, key
//! repeat, Caps Lock, Compose and Num Lock, and a field to try them in.
//!
//! Where each setting lives (KB2):
//! - everything but the main layout is the desktop's: written to
//!   `~/.config/mango/keyboard.conf`, which Mango sources last and reloads
//!   at once. No password, no rebuild;
//! - the main layout is also the disk password's at start, the console's
//!   and the login screen's: a change writes `keyboard.conf` at once (the
//!   desktop switches straight away) and asks gimbald (`SetKeyboard`, the
//!   admin password, a rebuild). If that fails, the page goes back to what
//!   it had.
//!
//! The layout in use comes from Mango's IPC while the page is shown (KB7):
//! a switch made with the shortcut or Noctalia's widget shows here.
//!
//! The stand-in (`apps_page::Source::Fake`) uses its folder for
//! `mango-config.conf` (the generated config) and `keyboard.conf`, and gm-core's
//! test list of layouts.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::accents::AccentsSettings;
use gm_core::keyboard::{self as kb, CapsLock, Compose, KeyboardSettings, Layout, SwitchKey};
use gm_system::keyboard::LayoutWatch;

use crate::apps_page::{self, AppsPage, Job, Source};

/// Where the page reads and writes.
pub struct Paths {
    /// Mango's generated config (what the system set).
    pub main_config: PathBuf,
    /// The page's own file, sourced last.
    pub own: PathBuf,
}

impl Paths {
    fn of(source: &Source) -> Paths {
        match source {
            Source::System => {
                let mango = glib::user_config_dir().join("mango");
                Paths {
                    main_config: mango.join("config.conf"),
                    own: mango.join(kb::CONF_NAME),
                }
            }
            Source::Fake(dir) => Paths {
                main_config: dir.join("mango-config.conf"),
                own: dir.join(kb::CONF_NAME),
            },
        }
    }
}

/// The layout list: `GIMBAL_EVDEV_LST` (the package's wrapper sets it),
/// else the usual places; the stand-in's own short list.
fn layouts(source: &Source) -> Vec<Layout> {
    let text = match source {
        Source::Fake(_) => kb::testing::EVDEV.to_string(),
        Source::System => std::env::var("GIMBAL_EVDEV_LST")
            .ok()
            .into_iter()
            .chain(kb::EVDEV_PATHS.iter().map(|s| s.to_string()))
            .find_map(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default(),
    };
    kb::parse_evdev(&text)
}

pub struct KeyboardPage {
    pub root: gtk::Widget,
    /// The Keyboard page, then Keyboard shortcuts on top (M6b).
    pub nav: adw::NavigationView,
    pub shortcuts_row: adw::ActionRow,
    pub shortcuts: RefCell<Option<Rc<crate::shortcuts_page::ShortcutsPage>>>,
    pub apps: Rc<AppsPage>,
    paths: Paths,
    pub list: Vec<Layout>,
    pub settings: RefCell<KeyboardSettings>,
    pub status: gtk::Label,
    /// The status line's group: hidden while it has nothing to say (an
    /// empty group left a gap at the top, seen in the build VM).
    top: adw::PreferencesGroup,
    pub layouts_group: adw::PreferencesGroup,
    pub layout_rows: RefCell<Vec<adw::ActionRow>>,
    pub add: gtk::Button,
    pub switch: adw::ComboRow,
    pub repeat: adw::SwitchRow,
    pub delay: gtk::Scale,
    pub rate: gtk::Scale,
    pub delay_row: adw::ActionRow,
    pub rate_row: adw::ActionRow,
    pub caps: adw::ComboRow,
    pub compose: adw::ComboRow,
    pub numlock: adw::SwitchRow,
    #[cfg_attr(not(test), allow(dead_code))]
    pub try_it: gtk::Entry,
    /// Hold a key for accents (M7).
    pub accents: adw::SwitchRow,
    pub accents_note: gtk::Label,
    pub accents_apps: adw::ExpanderRow,
    pub accents_rows: RefCell<Vec<adw::ActionRow>>,
    pub accents_add: gtk::Button,
    pub apps_dialog: RefCell<Option<adw::Dialog>>,
    accents_file: PathBuf,
    /// "Add a layout", for the tests.
    pub add_dialog: RefCell<Option<AddDialog>>,
    /// Mango's name for the layout in use.
    pub active: RefCell<Option<String>>,
    watch: RefCell<Option<LayoutWatch>>,
    filling: Cell<bool>,
    /// A slider's change waits a moment, so Mango reloads once.
    pending: RefCell<Option<glib::SourceId>>,
}

#[derive(Clone)]
pub struct AddDialog {
    pub dialog: adw::Dialog,
    #[cfg_attr(not(test), allow(dead_code))]
    pub search: gtk::SearchEntry,
    pub results: gtk::ListBox,
}

fn combo(title: &str, words: &[&str], name: &str) -> adw::ComboRow {
    let c = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(words))
        .build();
    c.set_widget_name(name);
    c
}

fn slider(name: &str, (lo, hi): (u32, u32), unit: &'static str) -> gtk::Scale {
    let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, lo as f64, hi as f64, 10.0);
    s.set_hexpand(true);
    s.set_width_request(240);
    s.set_draw_value(true);
    s.set_value_pos(gtk::PositionType::Right);
    s.set_digits(0);
    s.set_valign(gtk::Align::Center);
    s.set_widget_name(name);
    s.set_format_value_func(move |_, v| format!("{v:.0} {unit}"));
    s
}

fn icon_button(icon: &str, tip: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tip)
        .valign(gtk::Align::Center)
        .build();
    b.add_css_class("flat");
    b.set_widget_name(name);
    b
}

pub fn build(apps: Rc<AppsPage>) -> Rc<KeyboardPage> {
    let source = apps.source.clone();
    let paths = Paths::of(&source);
    let prefs = adw::PreferencesPage::new();

    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    status.set_widget_name("kb-status");
    status.set_visible(false);
    let add = gtk::Button::builder()
        .label("Add…")
        .valign(gtk::Align::Center)
        .build();
    add.set_widget_name("kb-add");
    let layouts_group = adw::PreferencesGroup::builder()
        .title("Layouts")
        .description("The first is the main layout. The disk password at start and the login screen use it too.")
        .header_suffix(&add)
        .build();
    let switch_words: Vec<&str> = SwitchKey::ALL.iter().map(|k| k.words()).collect();
    let switch = combo("Switch layouts with", &switch_words, "kb-switch");
    let layouts_end = adw::PreferencesGroup::new();
    layouts_end.add(&switch);

    let repeat_group = adw::PreferencesGroup::builder().title("Key repeat").build();
    let repeat = adw::SwitchRow::builder()
        .title("Repeat a key that's held down")
        .build();
    repeat.set_widget_name("kb-repeat");
    let delay = slider("kb-delay", kb::DELAY_RANGE, "ms");
    let rate = slider("kb-rate", kb::RATE_RANGE, "per second");
    let delay_row = adw::ActionRow::builder()
        .title("Delay")
        .subtitle("How long to hold before it repeats")
        .build();
    delay_row.add_suffix(&delay);
    let rate_row = adw::ActionRow::builder().title("Speed").build();
    rate_row.add_suffix(&rate);
    repeat_group.add(&repeat);
    repeat_group.add(&delay_row);
    repeat_group.add(&rate_row);

    let special = adw::PreferencesGroup::builder()
        .title("Special keys")
        .build();
    let caps_words: Vec<&str> = CapsLock::ALL.iter().map(|c| c.words()).collect();
    let caps = combo("Caps Lock key", &caps_words, "kb-caps");
    let compose_words: Vec<&str> = Compose::ALL.iter().map(|c| c.words()).collect();
    let compose = combo("Compose key", &compose_words, "kb-compose");
    compose.set_subtitle("Press it, then two keys, to type a character like é or ß");
    let numlock = adw::SwitchRow::builder()
        .title("Num Lock on at start")
        .build();
    numlock.set_widget_name("kb-numlock");
    special.add(&caps);
    special.add(&compose);
    special.add(&numlock);

    // M7: hold a key for accents.
    let accents_group = adw::PreferencesGroup::builder().title("Accents").build();
    let accents = adw::SwitchRow::builder()
        .title("Hold a key for accents")
        .subtitle("Hold a letter, then Tab and Space (or 1–9) to type é, ñ, ß… Always off in terminals and password fields.")
        .build();
    accents.set_widget_name("kb-accents");
    let accents_note = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .margin_top(6)
        .build();
    accents_note.set_widget_name("kb-accents-note");
    accents_note.set_visible(false);
    let accents_apps = adw::ExpanderRow::builder()
        .title("Off in these apps")
        .subtitle("For a game or an app where it gets in the way")
        .build();
    accents_apps.set_widget_name("kb-accents-apps");
    let accents_add = gtk::Button::builder()
        .label("Add an open app…")
        .valign(gtk::Align::Center)
        .build();
    accents_add.add_css_class("flat");
    accents_add.set_widget_name("kb-accents-add");
    accents_apps.add_suffix(&accents_add);
    accents_group.add(&accents);
    accents_group.add(&accents_apps);
    accents_group.add(&accents_note);

    let try_group = adw::PreferencesGroup::builder().title("Try it").build();
    let try_it = gtk::Entry::builder()
        .placeholder_text("Type here to try your settings")
        .build();
    try_it.set_widget_name("kb-try");
    try_group.add(&try_it);

    let top = adw::PreferencesGroup::new();
    top.add(&status);
    top.set_visible(false);
    // M6b: what every key combination does, and changing them.
    let shortcuts_row = adw::ActionRow::builder()
        .title("Keyboard shortcuts")
        .subtitle("What every key combination does, and changing them")
        .activatable(true)
        .build();
    shortcuts_row.set_widget_name("kb-shortcuts");
    shortcuts_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let shortcuts_group = adw::PreferencesGroup::new();
    shortcuts_group.add(&shortcuts_row);
    prefs.add(&top);
    prefs.add(&shortcuts_group);
    prefs.add(&layouts_group);
    prefs.add(&layouts_end);
    prefs.add(&repeat_group);
    prefs.add(&special);
    prefs.add(&accents_group);
    prefs.add(&try_group);

    let main = adw::NavigationPage::builder()
        .title("Keyboard")
        .tag("keyboard-main")
        .child(&prefs)
        .build();
    let nav = adw::NavigationView::new();
    nav.add(&main);
    let page = Rc::new(KeyboardPage {
        root: nav.clone().upcast(),
        nav,
        shortcuts_row,
        shortcuts: RefCell::default(),
        list: layouts(&source),
        apps,
        paths,
        settings: RefCell::new(KeyboardSettings::default()),
        status,
        top,
        layouts_group,
        layout_rows: RefCell::default(),
        add,
        switch,
        repeat,
        delay,
        rate,
        delay_row,
        rate_row,
        caps,
        compose,
        numlock,
        try_it,
        accents,
        accents_note,
        accents_apps,
        accents_rows: RefCell::default(),
        accents_add,
        apps_dialog: RefCell::default(),
        accents_file: match &source {
            Source::System => glib::user_config_dir()
                .join("gimbal")
                .join(AccentsSettings::FILE_NAME),
            Source::Fake(dir) => dir.join(AccentsSettings::FILE_NAME),
        },
        add_dialog: RefCell::default(),
        active: RefCell::default(),
        watch: RefCell::default(),
        filling: Cell::new(false),
        pending: RefCell::default(),
    });
    load(&page);
    connect(&page);
    page
}

fn accents_settings(page: &KeyboardPage) -> AccentsSettings {
    AccentsSettings::parse(std::fs::read_to_string(&page.accents_file).ok().as_deref())
}

fn save_accents(page: &Rc<KeyboardPage>, s: &AccentsSettings) {
    if let Some(dir) = page.accents_file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&page.accents_file, s.to_json()) {
        say(
            page,
            &format!("couldn't save the accents setting: {e}"),
            true,
        );
    }
    fill_accents(page);
}

/// The accents switch, the per-app list and the note (HA6, HA8).
pub fn fill_accents(page: &Rc<KeyboardPage>) {
    let s = accents_settings(page);
    page.filling.set(true);
    page.accents.set_active(s.on);
    page.filling.set(false);
    page.accents_apps.set_sensitive(s.on);
    for r in page.accents_rows.take() {
        page.accents_apps.remove(&r);
    }
    let mut rows = Vec::new();
    for (i, app) in s.off_in.iter().enumerate() {
        let r = adw::ActionRow::builder()
            .title(app.as_str())
            .use_markup(false)
            .build();
        let rm = icon_button(
            "list-remove-symbolic",
            "Remove",
            &format!("kb-accents-remove-{i}"),
        );
        let (p, a) = (page.clone(), app.clone());
        rm.connect_clicked(move |_| {
            let mut s = accents_settings(&p);
            s.off_in.retain(|x| *x != a);
            save_accents(&p, &s);
        });
        r.add_suffix(&rm);
        page.accents_apps.add_row(&r);
        rows.push(r);
    }
    page.accents_rows.replace(rows);
    let status = match &page.apps.source {
        Source::System => gm_system::keyboard::accents_status(),
        Source::Fake(dir) => std::fs::read_to_string(dir.join("accents.status"))
            .ok()
            .map(|t| t.trim().to_string()),
    };
    let note = match (s.on, status.as_deref()) {
        (false, _) => "",
        (true, Some("unavailable")) => {
            "Another input method is running (like Fcitx or IBus), so this can't work now."
        }
        (true, Some("unsupported")) => "This desktop doesn't support it.",
        (true, Some("running")) => "",
        (true, _) => "It isn't running right now. It starts at the next login.",
    };
    page.accents_note.set_label(note);
    page.accents_note.set_visible(!note.is_empty());
}

/// "Add an open app…": the apps open now (from Mango), not the terminals.
fn show_open_apps(page: &Rc<KeyboardPage>) {
    let apps: Vec<(String, String)> = match &page.apps.source {
        Source::System => gm_system::keyboard::open_apps(),
        Source::Fake(dir) => std::fs::read_to_string(dir.join("clients.txt"))
            .unwrap_or_default()
            .lines()
            .map(|l| (l.to_string(), l.to_string()))
            .collect(),
    };
    let have = accents_settings(page).off_in;
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    let dialog = adw::Dialog::builder()
        .title("Turn off accents in…")
        .content_width(420)
        .child(&view)
        .build();
    let mut any = false;
    for (id, title) in apps {
        let lower = id.to_lowercase();
        if gm_core::accents::TERMINALS.contains(&lower.as_str()) || have.contains(&id) {
            continue;
        }
        any = true;
        let r = adw::ActionRow::builder()
            .title(title.as_str())
            .subtitle(id.as_str())
            .use_markup(false)
            .activatable(true)
            .build();
        r.set_widget_name(&format!("kb-accents-app-{id}"));
        let (p, d, id) = (page.clone(), dialog.clone(), id.clone());
        r.connect_activated(move |_| {
            let mut s = accents_settings(&p);
            if !s.off_in.contains(&id) {
                s.off_in.push(id.clone());
            }
            save_accents(&p, &s);
            d.close();
        });
        list.append(&r);
    }
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(12);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    if any {
        content.append(&list);
    } else {
        content.append(&gtk::Label::new(Some(
            "No other app is open. Open it, then come back here.",
        )));
    }
    view.set_content(Some(&content));
    let p = page.clone();
    dialog.connect_closed(move |_| {
        p.apps_dialog.replace(None);
    });
    page.apps_dialog.replace(Some(dialog.clone()));
    dialog.present(Some(&page.root));
}

/// Reads Mango's config and the page's own file.
pub fn load(page: &Rc<KeyboardPage>) {
    let main = std::fs::read_to_string(&page.paths.main_config).ok();
    let own = std::fs::read_to_string(&page.paths.own).ok();
    page.settings.replace(KeyboardSettings::from_files(
        main.as_deref(),
        own.as_deref(),
    ));
    fill(page);
    fill_accents(page);
}

/// Keyboard shortcuts (M6b): read afresh each time it opens.
pub fn show_shortcuts(page: &Rc<KeyboardPage>) {
    if page.nav.visible_page().and_then(|v| v.tag()).as_deref() == Some("shortcuts") {
        return;
    }
    let sp = crate::shortcuts_page::build(&page.apps.source);
    let p = page.clone();
    sp.nav_page.connect_hidden(move |_| {
        p.shortcuts.replace(None);
    });
    page.nav.push(&sp.nav_page);
    page.shortcuts.replace(Some(sp));
}

fn connect(page: &Rc<KeyboardPage>) {
    let p = page.clone();
    page.accents.connect_active_notify(move |sw| {
        if p.filling.get() {
            return;
        }
        let mut s = accents_settings(&p);
        s.on = sw.is_active();
        save_accents(&p, &s);
        // Switched on: start it now (switched off, it ends by itself).
        if s.on {
            match &p.apps.source {
                Source::System => gm_system::keyboard::start_accents(),
                Source::Fake(dir) => {
                    let _ = std::fs::write(dir.join("accents.started"), "");
                }
            }
        }
    });
    let p = page.clone();
    page.accents_add
        .connect_clicked(move |_| show_open_apps(&p));
    let p = page.clone();
    page.shortcuts_row
        .connect_activated(move |_| show_shortcuts(&p));
    let p = page.clone();
    page.add.connect_clicked(move |_| show_add(&p));
    let p = page.clone();
    page.switch.connect_selected_notify(move |c| {
        let key = SwitchKey::ALL[c.selected() as usize % SwitchKey::ALL.len()];
        change(&p, |s| s.switch = key);
    });
    let p = page.clone();
    page.repeat.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.repeat = on);
    });
    let p = page.clone();
    page.delay.connect_value_changed(move |sc| {
        let v = sc.value().round() as u32;
        change_later(&p, move |s| s.delay = v);
    });
    let p = page.clone();
    page.rate.connect_value_changed(move |sc| {
        let v = sc.value().round() as u32;
        change_later(&p, move |s| s.rate = v);
    });
    let p = page.clone();
    page.caps.connect_selected_notify(move |c| {
        let v = CapsLock::ALL[c.selected() as usize % CapsLock::ALL.len()];
        change(&p, |s| s.caps = v);
    });
    let p = page.clone();
    page.compose.connect_selected_notify(move |c| {
        let v = Compose::ALL[c.selected() as usize % Compose::ALL.len()];
        change(&p, |s| s.compose = v);
    });
    let p = page.clone();
    page.numlock.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.numlock = on);
    });
    let p = page.clone();
    page.root.connect_map(move |_| shown(&p));
    let p = page.clone();
    page.root.connect_unmap(move |_| {
        p.watch.replace(None);
    });
}

/// Shown: read the files again, and follow the layout in use (KB7).
fn shown(page: &Rc<KeyboardPage>) {
    load(page);
    if matches!(page.apps.source, Source::System) && page.watch.borrow().is_none() {
        let weak = Rc::downgrade(page);
        let w = gm_system::keyboard::watch_layout(move |name| {
            if let Some(p) = weak.upgrade() {
                set_active(&p, &name);
            }
        });
        page.watch.replace(w);
    }
}

/// The layout Mango says is in use (its xkeyboard-config name).
pub fn set_active(page: &Rc<KeyboardPage>, name: &str) {
    page.active.replace(Some(name.to_string()));
    fill(page);
}

fn describe(page: &KeyboardPage, layout: &(String, String)) -> String {
    kb::describe(&page.list, &layout.0, &layout.1)
}

/// Sets every widget from the settings.
fn fill(page: &Rc<KeyboardPage>) {
    page.filling.set(true);
    let s = page.settings.borrow().clone();
    for r in page.layout_rows.take() {
        page.layouts_group.remove(&r);
    }
    let n = s.layouts.len();
    let active = page.active.borrow().clone();
    let mut rows = Vec::new();
    for (i, l) in s.layouts.iter().enumerate() {
        let name = describe(page, l);
        let r = adw::ActionRow::builder()
            .title(name.as_str())
            .use_markup(false)
            .build();
        r.set_widget_name(&format!("kb-layout-{i}"));
        let in_use = active.as_deref() == Some(name.as_str());
        let mut sub = Vec::new();
        if i == 0 {
            sub.push("Main layout");
        }
        if in_use {
            sub.push("In use now");
        }
        r.set_subtitle(&sub.join(" · "));
        if i > 0 {
            let up = icon_button("go-up-symbolic", "Move up", &format!("kb-up-{i}"));
            let p = page.clone();
            up.connect_clicked(move |_| move_layout(&p, i, i - 1));
            r.add_suffix(&up);
        }
        if i + 1 < n {
            let down = icon_button("go-down-symbolic", "Move down", &format!("kb-down-{i}"));
            let p = page.clone();
            down.connect_clicked(move |_| move_layout(&p, i, i + 1));
            r.add_suffix(&down);
        }
        if n > 1 {
            let rm = icon_button("list-remove-symbolic", "Remove", &format!("kb-remove-{i}"));
            let p = page.clone();
            rm.connect_clicked(move |_| remove_layout(&p, i));
            r.add_suffix(&rm);
        }
        page.layouts_group.add(&r);
        rows.push(r);
    }
    page.layout_rows.replace(rows);
    page.switch.set_visible(n > 1);
    page.switch.set_selected(
        SwitchKey::ALL
            .iter()
            .position(|k| *k == s.switch)
            .unwrap_or(0) as u32,
    );
    page.repeat.set_active(s.repeat);
    page.delay.set_value(s.delay as f64);
    page.rate.set_value(s.rate as f64);
    page.delay_row.set_sensitive(s.repeat);
    page.rate_row.set_sensitive(s.repeat);
    page.caps
        .set_selected(CapsLock::ALL.iter().position(|c| *c == s.caps).unwrap_or(0) as u32);
    // Caps Lock can't both switch layouts and do something else (KB6).
    let caps_switches = n > 1 && s.switch == SwitchKey::CapsLock;
    page.caps.set_sensitive(!caps_switches);
    page.caps.set_subtitle(if caps_switches {
        "It switches layouts now (Switch layouts with)."
    } else {
        ""
    });
    page.compose.set_selected(
        Compose::ALL
            .iter()
            .position(|c| *c == s.compose)
            .unwrap_or(0) as u32,
    );
    page.numlock.set_active(s.numlock);
    page.filling.set(false);
}

fn say(page: &KeyboardPage, text: &str, error: bool) {
    page.status.set_label(text);
    page.status.set_visible(!text.is_empty());
    page.top.set_visible(!text.is_empty());
    if error {
        page.status.add_css_class("error");
    } else {
        page.status.remove_css_class("error");
    }
}

/// Saves `keyboard.conf` (Mango reloads at once).
fn save(page: &KeyboardPage) -> Result<(), String> {
    let text = page.settings.borrow().to_conf();
    gm_system::keyboard::write_conf(&page.paths.own, &text)
}

/// A change made on the page: saved at once; a new main layout also goes
/// to gimbald (KB2).
fn change(page: &Rc<KeyboardPage>, f: impl FnOnce(&mut KeyboardSettings)) {
    if page.filling.get() {
        return;
    }
    let before = page.settings.borrow().clone();
    let mut after = before.clone();
    f(&mut after);
    if after == before {
        return;
    }
    page.settings.replace(after.clone());
    if let Err(e) = save(page) {
        page.settings.replace(before);
        say(page, &e, true);
        fill(page);
        return;
    }
    fill(page);
    if after.main() != before.main() {
        set_main(page, before);
    }
}

/// A slider's change, saved once it rests for a moment.
fn change_later(page: &Rc<KeyboardPage>, f: impl FnOnce(&mut KeyboardSettings) + 'static) {
    if page.filling.get() {
        return;
    }
    // The settings follow the slider at once; the file a moment later.
    let mut s = page.settings.borrow().clone();
    f(&mut s);
    page.settings.replace(s);
    if let Some(id) = page.pending.take() {
        id.remove();
    }
    let weak = Rc::downgrade(page);
    let id = glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
        if let Some(p) = weak.upgrade() {
            p.pending.replace(None);
            if let Err(e) = save(&p) {
                say(&p, &e, true);
            }
        }
    });
    page.pending.replace(Some(id));
}

/// Writes any slider change that's still waiting (for the tests).
#[cfg_attr(not(test), allow(dead_code))]
pub fn flush(page: &KeyboardPage) {
    if let Some(id) = page.pending.take() {
        id.remove();
        if let Err(e) = save(page) {
            say(page, &e, true);
        }
    }
}

/// The main layout changed: gimbald and a rebuild. If that fails, the page
/// goes back to `before`.
fn set_main(page: &Rc<KeyboardPage>, before: KeyboardSettings) {
    let (layout, variant) = page.settings.borrow().main();
    let name = kb::describe(&page.list, &layout, &variant);
    let p = page.clone();
    apps_page::run_then(
        &page.apps,
        Job::SetKeyboard {
            layout,
            variant,
            name,
        },
        Some(Box::new(move |apps: &Rc<AppsPage>, ok: bool| {
            let message = apps
                .last_outcome
                .borrow()
                .as_ref()
                .map(|o| o.message.clone())
                .unwrap_or_default();
            if ok {
                say(&p, &message, false);
                crate::apps_page::confirm(apps, &message);
            } else {
                p.settings.replace(before.clone());
                let _ = save(&p);
                fill(&p);
                say(
                    &p,
                    &if message.is_empty() {
                        "The main layout wasn't changed.".to_string()
                    } else {
                        message
                    },
                    true,
                );
            }
        })),
    );
}

fn move_layout(page: &Rc<KeyboardPage>, from: usize, to: usize) {
    change(page, |s| {
        if from < s.layouts.len() && to < s.layouts.len() {
            let l = s.layouts.remove(from);
            s.layouts.insert(to, l);
        }
    });
}

fn remove_layout(page: &Rc<KeyboardPage>, i: usize) {
    change(page, |s| {
        if s.layouts.len() > 1 && i < s.layouts.len() {
            s.layouts.remove(i);
        }
    });
}

/// Adds a layout at the end (not the main one, so no password).
pub fn add_layout(page: &Rc<KeyboardPage>, layout: &str, variant: &str) {
    let l = (layout.to_string(), variant.to_string());
    change(page, |s| {
        if !s.layouts.contains(&l) {
            s.layouts.push(l);
        }
    });
}

/// "Add a layout": a search over every layout.
fn show_add(page: &Rc<KeyboardPage>) {
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search for a language or layout")
        .build();
    search.set_widget_name("kb-add-search");
    let results = gtk::ListBox::new();
    results.add_css_class("boxed-list");
    results.set_selection_mode(gtk::SelectionMode::None);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(360)
        .vexpand(true)
        .child(&results)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(12);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.append(&search);
    content.append(&scroll);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title("Add a layout")
        .content_width(460)
        .content_height(560)
        .child(&view)
        .build();
    let ad = AddDialog {
        dialog: dialog.clone(),
        search: search.clone(),
        results: results.clone(),
    };
    let p = page.clone();
    search.connect_search_changed(move |e| show_results(&p, &e.text()));
    let p = page.clone();
    dialog.connect_closed(move |_| {
        p.add_dialog.replace(None);
    });
    page.add_dialog.replace(Some(ad));
    show_results(page, "");
    dialog.present(Some(&page.root));
    search.grab_focus();
}

/// At most this many results; the search narrows them.
const SHOWN: usize = 200;

fn show_results(page: &Rc<KeyboardPage>, text: &str) {
    let Some(ad) = page.add_dialog.borrow().clone() else {
        return;
    };
    while let Some(c) = ad.results.first_child() {
        ad.results.remove(&c);
    }
    let have = page.settings.borrow().layouts.clone();
    for l in kb::search(&page.list, text).into_iter().take(SHOWN) {
        if have.contains(&(l.layout.clone(), l.variant.clone())) {
            continue;
        }
        let r = adw::ActionRow::builder()
            .title(l.description.as_str())
            .use_markup(false)
            .activatable(true)
            .build();
        r.set_widget_name(&format!("kb-add-{}-{}", l.layout, l.variant));
        let (p, layout, variant) = (page.clone(), l.layout.clone(), l.variant.clone());
        let d = ad.dialog.clone();
        r.connect_activated(move |_| {
            add_layout(&p, &layout, &variant);
            d.close();
        });
        ad.results.append(&r);
    }
}
