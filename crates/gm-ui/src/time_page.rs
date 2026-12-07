// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Time & language (gimbal-manager-prompts/
//! M12-time-and-language.md): the time zone, how the clock is set, the
//! language and formats with a preview, and the computer's name.
//!
//! - The time zone changes at once through timedated, with an
//!   administrator's password (LT2).
//! - Setting the zone automatically, the language, the formats and the name
//!   go through gimbald (`SetComputer`: a password, a rebuild, History).
//!   The language and formats reach every app after a restart (logging out
//!   isn't enough: the lingering user manager keeps the old ones, seen in
//!   the build VM), so the page offers to restart (LT1).
//! - The lists come from glibc's locale sources and tzdata's tables (LT6);
//!   the preview from the chosen locale's own formats.
//! - The top bar's clock format is Noctalia's (LT7, D17): a button opens
//!   its settings.
//!
//! The stand-in (`apps_page::Source::Fake`) reads its folder's
//! `time-state.json` (a `TimeState`), `locale.conf`, `hostname`, and the
//! `i18n` and `zoneinfo` folders, and records what the page did:
//! `time-state.json`'s zone, `restarted`, `noctalia-opened`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::computer::{self as cm, ComputerFile, TimeState};
use gm_core::locales::{self, Formats, Locale, Moment, Reader};
use gm_core::zones::{self, Zone};

use crate::apps_page::{self, AppsPage, Job, Source};

pub struct TimePage {
    pub root: gtk::Widget,
    pub apps: Rc<AppsPage>,
    file_path: PathBuf,
    fake: Option<PathBuf>,
    i18n: PathBuf,
    zoneinfo: PathBuf,
    pub state: RefCell<TimeState>,
    pub status: gtk::Label,
    top: adw::PreferencesGroup,
    pub now_row: adw::ActionRow,
    pub automatic: adw::SwitchRow,
    pub zone_row: adw::ActionRow,
    pub clock_row: adw::ActionRow,
    pub language_row: adw::ActionRow,
    pub formats_row: adw::ActionRow,
    /// Date, time, numbers, money, paper, units, first day of the week.
    pub preview: Vec<adw::ActionRow>,
    pub restart: adw::ButtonRow,
    pub noctalia_clock: adw::ButtonRow,
    pub name: adw::EntryRow,
    pub locales: RefCell<Vec<Locale>>,
    pub zones: RefCell<Vec<Zone>>,
    pub chooser: RefCell<Option<Rc<Chooser>>>,
    bus: RefCell<Option<gio::DBusConnection>>,
    tick: RefCell<Option<glib::SourceId>>,
    filling: Cell<bool>,
    /// A name sent to gimbald and not answered yet: the page's refresh keeps
    /// showing it (seen in the build VM: the old name came back meanwhile).
    pending_name: RefCell<Option<String>>,
}

/// A searchable list (zones, languages, formats).
pub struct Chooser {
    pub dialog: adw::Dialog,
    pub search: gtk::SearchEntry,
    /// Each row's id and what the search looks through.
    pub rows: Vec<(String, adw::ActionRow)>,
}

impl Chooser {
    /// The ids of the rows the search leaves shown.
    pub fn shown(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|(_, r)| r.is_child_visible())
            .map(|(id, _)| id.clone())
            .collect()
    }
}

const PREVIEW: [&str; 7] = [
    "Date",
    "Time",
    "Numbers",
    "Money",
    "Paper",
    "Units",
    "Weeks start on",
];

pub fn build(apps: Rc<AppsPage>) -> Rc<TimePage> {
    let (file_path, fake, i18n, zoneinfo) = match &apps.source {
        Source::System => (
            PathBuf::from("/etc/nixos").join(cm::FILE_NAME),
            None,
            std::env::var("GIMBAL_I18N")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/run/current-system/sw/share/i18n")),
            std::env::var("GIMBAL_ZONEINFO")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/etc/zoneinfo")),
        ),
        Source::Fake(dir) => (
            dir.join(cm::FILE_NAME),
            Some(dir.clone()),
            dir.join("i18n"),
            dir.join("zoneinfo"),
        ),
    };
    let prefs = adw::PreferencesPage::new();

    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    status.set_widget_name("tm-status");
    let top = adw::PreferencesGroup::new();
    top.add(&status);
    top.set_visible(false);

    // Time (LT1).
    let time_group = adw::PreferencesGroup::builder().title("Time").build();
    let now_row = adw::ActionRow::builder().title(" ").build();
    now_row.set_widget_name("tm-now");
    let automatic = adw::SwitchRow::builder()
        .title("Set the time zone automatically")
        .subtitle(
            "Finds where you are from the Wi-Fi networks around you; without Wi-Fi the zone stays as it is. Changing this asks for an administrator's password and rebuilds the system.",
        )
        .build();
    automatic.set_widget_name("tm-automatic");
    let zone_row = adw::ActionRow::builder()
        .title("Time zone")
        .activatable(true)
        .build();
    zone_row.set_widget_name("tm-zone");
    zone_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let clock_row = adw::ActionRow::builder().title("Clock").build();
    clock_row.set_widget_name("tm-clock");
    time_group.add(&now_row);
    time_group.add(&automatic);
    time_group.add(&zone_row);
    time_group.add(&clock_row);

    // Language and formats (LT1, LT5, LT6).
    let lang_group = adw::PreferencesGroup::builder()
        .title("Language &amp; formats")
        .description(
            "For everyone on this computer. Apps use a new language and formats after the computer restarts. Gimbal's own apps are in English for now. Changing these asks for an administrator's password and rebuilds the system.",
        )
        .build();
    let language_row = adw::ActionRow::builder()
        .title("Language")
        .activatable(true)
        .build();
    language_row.set_widget_name("tm-language");
    language_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let formats_row = adw::ActionRow::builder()
        .title("Formats")
        .subtitle(" ")
        .activatable(true)
        .build();
    formats_row.set_widget_name("tm-formats");
    formats_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let restart = adw::ButtonRow::builder()
        .title("Restart now")
        .start_icon_name("system-reboot-symbolic")
        .visible(false)
        .build();
    restart.set_widget_name("tm-restart");
    lang_group.add(&language_row);
    lang_group.add(&formats_row);
    lang_group.add(&restart);
    let preview_group = adw::PreferencesGroup::builder()
        .title("How the formats look")
        .build();
    let mut preview = Vec::new();
    for (i, t) in PREVIEW.iter().enumerate() {
        let r = adw::ActionRow::builder().title(*t).build();
        r.add_css_class("property");
        r.set_widget_name(&format!("tm-preview-{i}"));
        preview_group.add(&r);
        preview.push(r);
    }
    let noctalia_clock = adw::ButtonRow::builder()
        .title("The top bar's clock has its own format in Noctalia's settings")
        .end_icon_name("adw-external-link-symbolic")
        .build();
    noctalia_clock.set_widget_name("tm-noctalia-clock");
    preview_group.add(&noctalia_clock);

    // The computer's name (LT8).
    let name_group = adw::PreferencesGroup::builder()
        .title("This computer")
        .description(
            "Its name on the network and for Bluetooth devices: lowercase letters, digits and hyphens. Changing it asks for an administrator's password and rebuilds the system.",
        )
        .build();
    let name = adw::EntryRow::builder()
        .title("Name")
        .show_apply_button(true)
        .build();
    name.set_widget_name("tm-name");
    name_group.add(&name);

    prefs.add(&top);
    prefs.add(&time_group);
    prefs.add(&lang_group);
    prefs.add(&preview_group);
    prefs.add(&name_group);

    let page = Rc::new(TimePage {
        root: prefs.upcast(),
        apps,
        file_path,
        fake,
        i18n,
        zoneinfo,
        state: RefCell::default(),
        status,
        top,
        now_row,
        automatic,
        zone_row,
        clock_row,
        language_row,
        formats_row,
        preview,
        restart,
        noctalia_clock,
        name,
        locales: RefCell::default(),
        zones: RefCell::default(),
        chooser: RefCell::default(),
        bus: RefCell::default(),
        tick: RefCell::default(),
        filling: Cell::new(false),
        pending_name: RefCell::default(),
    });
    connect(&page);
    page
}

fn connect(page: &Rc<TimePage>) {
    let p = page.clone();
    page.automatic.connect_active_notify(move |s| {
        if !p.filling.get() {
            set_automatic(&p, s.is_active());
        }
    });
    let p = page.clone();
    page.zone_row.connect_activated(move |_| show_zones(&p));
    let p = page.clone();
    page.language_row
        .connect_activated(move |_| show_locales(&p, false));
    let p = page.clone();
    page.formats_row
        .connect_activated(move |_| show_locales(&p, true));
    let p = page.clone();
    page.name.connect_apply(move |e| set_name(&p, &e.text()));
    let p = page.clone();
    page.restart.connect_activated(move |_| ask_restart(&p));
    let p = page.clone();
    page.noctalia_clock
        .connect_activated(move |_| match &p.fake {
            Some(dir) => {
                let _ = std::fs::write(dir.join("noctalia-opened"), "clock");
            }
            None => gm_system::timedate::open_noctalia_clock(),
        });
    let p = page.clone();
    page.root.connect_map(move |_| shown(&p));
    let p = page.clone();
    page.root.connect_unmap(move |_| {
        if let Some(id) = p.tick.take() {
            id.remove();
        }
    });
}

/// Shown: the lists once, the state, and the clock every second; the
/// state again every few seconds (an automatic zone may change).
fn shown(page: &Rc<TimePage>) {
    load_lists(page);
    refresh(page);
    if page.tick.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(page);
    let n = Cell::new(0u32);
    let id = glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
        let Some(p) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        n.set(n.get() + 1);
        if n.get().is_multiple_of(5) && p.fake.is_none() {
            refresh(&p);
        } else {
            fill_now(&p);
        }
        glib::ControlFlow::Continue
    });
    page.tick.replace(Some(id));
}

/// glibc's locales and tzdata's zones, with each country's names from the
/// locales for the zone search (tzdata says "Britain (UK)").
pub fn load_lists(page: &TimePage) {
    if !page.locales.borrow().is_empty() {
        return;
    }
    let list = Reader::new(&page.i18n).list();
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    for l in &list {
        let e = names.entry(l.country_code.clone()).or_default();
        for n in [&l.territory, &l.country_name] {
            if !n.is_empty() && !e.contains(n) {
                e.push(n.clone());
            }
        }
    }
    let read = |f: &str| std::fs::read_to_string(page.zoneinfo.join(f)).unwrap_or_default();
    let mut z = zones::parse(&read("zone.tab"), &read("iso3166.tab"));
    zones::add_names(&mut z, &names);
    page.zones.replace(z);
    page.locales.replace(list);
}

/// Reads the state again (the stand-in's files at once; timedated over
/// D-Bus, then fills).
pub fn refresh(page: &Rc<TimePage>) {
    if let Some(dir) = &page.fake {
        let s = std::fs::read_to_string(dir.join("time-state.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<TimeState>(&t).ok())
            .unwrap_or_default();
        page.state.replace(s);
        fill(page);
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        let bus = match weak.upgrade().and_then(|p| p.bus.borrow().clone()) {
            Some(b) => Some(b),
            None => gm_system::timedate::system_bus().await,
        };
        let Some(bus) = bus else { return };
        let s = gm_system::timedate::read(&bus).await;
        let Some(p) = weak.upgrade() else { return };
        p.bus.replace(Some(bus));
        p.state.replace(s);
        fill(&p);
    });
}

fn file(page: &TimePage) -> ComputerFile {
    std::fs::read_to_string(&page.file_path)
        .ok()
        .and_then(|t| ComputerFile::parse(&t).ok())
        .unwrap_or(ComputerFile {
            version: ComputerFile::VERSION,
            ..ComputerFile::default()
        })
}

fn say(page: &TimePage, text: &str, error: bool) {
    page.status.set_label(text);
    if error {
        page.status.add_css_class("error");
    } else {
        page.status.remove_css_class("error");
    }
    page.top.set_visible(!text.is_empty());
}

/// `/etc/locale.conf`'s value for a key.
fn conf_value(conf: &str, key: &str) -> Option<String> {
    conf.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
    })
}

fn locale_conf(page: &TimePage) -> String {
    match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("locale.conf")).unwrap_or_default(),
        None => gm_system::timedate::locale_conf(),
    }
}

/// The language and formats in use (or chosen, waiting for a new login).
pub fn current(page: &TimePage) -> (String, String) {
    let f = file(page);
    let conf = locale_conf(page);
    let lang = f
        .language
        .clone()
        .or_else(|| conf_value(&conf, "LANG"))
        .unwrap_or_else(|| "en_US.UTF-8".into());
    let formats = f
        .formats
        .clone()
        .or_else(|| conf_value(&conf, "LC_TIME"))
        .unwrap_or_else(|| lang.clone());
    (lang, formats)
}

fn hostname(page: &TimePage) -> String {
    match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("hostname"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        None => gm_system::timedate::hostname(),
    }
}

fn find_locale(page: &TimePage, id: &str) -> Option<Locale> {
    let base = locales::base(id);
    page.locales
        .borrow()
        .iter()
        .find(|l| l.name == base)
        .cloned()
}

/// "German (Germany)", or the id.
fn locale_words(page: &TimePage, id: &str) -> String {
    match find_locale(page, id) {
        Some(l) if !l.territory.is_empty() => format!("{} ({})", l.language, l.territory),
        Some(l) => l.language,
        None => id.to_string(),
    }
}

/// "Paris, France · UTC+1".
fn zone_words(page: &TimePage, id: &str) -> String {
    let offset = glib::TimeZone::from_identifier(Some(id))
        .and_then(|tz| glib::DateTime::now(&tz).ok())
        .map(|d| zones::offset_words((d.utc_offset().as_seconds()) as i32));
    let place = page
        .zones
        .borrow()
        .iter()
        .find(|z| z.id == id)
        .map(|z| {
            if z.country.is_empty() || z.id == "UTC" {
                z.city.clone()
            } else {
                format!("{}, {}", z.city, z.country)
            }
        })
        .unwrap_or_else(|| id.to_string());
    match offset {
        Some(o) if id != "UTC" => format!("{place} · {o}"),
        _ => place,
    }
}

/// Now, in the zone timedated says, as a `Moment`.
fn now(zone: &str) -> Option<Moment> {
    let tz = glib::TimeZone::from_identifier(Some(zone)).unwrap_or_else(glib::TimeZone::local);
    let d = glib::DateTime::now(&tz).ok()?;
    Some(Moment {
        year: d.year(),
        month: d.month() as u32,
        day: d.day_of_month() as u32,
        weekday: (d.day_of_week() % 7) as u32,
        hour: d.hour() as u32,
        minute: d.minute() as u32,
        second: d.second() as u32,
    })
}

fn formats_of(page: &TimePage, id: &str) -> Option<Formats> {
    Reader::new(&page.i18n).formats(locales::base(id))
}

/// The clock row: the date and time in the formats in use.
fn fill_now(page: &TimePage) {
    let zone = page.state.borrow().zone.clone();
    let (_, formats) = current(page);
    let (Some(m), Some(f)) = (now(&zone), formats_of(page, &formats)) else {
        return;
    };
    let weekday = f.day.get(m.weekday as usize).cloned().unwrap_or_default();
    page.now_row
        .set_title(&format!("{weekday}, {} · {}", f.date(&m), f.time(&m)));
}

/// Sets every section from the state and the files (LT1).
fn fill(page: &Rc<TimePage>) {
    page.filling.set(true);
    let s = page.state.borrow().clone();
    let f = file(page);
    let automatic = f.automatic_time_zone.unwrap_or(s.automatic);
    page.automatic.set_active(automatic);
    let zone = if s.zone.is_empty() {
        "UTC".to_string()
    } else {
        s.zone.clone()
    };
    let words = zone_words(page, &zone);
    page.zone_row.set_subtitle(&if automatic {
        format!("{words} · set automatically")
    } else {
        words
    });
    page.zone_row.set_sensitive(!automatic);
    page.clock_row.set_subtitle(s.clock_words());

    let (lang, formats) = current(page);
    page.language_row.set_subtitle(&locale_words(page, &lang));
    page.formats_row.set_subtitle(&locale_words(page, &formats));
    let fm = formats_of(page, &formats);
    let m = now(&zone);
    for (i, row) in page.preview.iter().enumerate() {
        let text = match (&fm, &m) {
            (Some(f), Some(m)) => match i {
                0 => f.date(m),
                1 => f.time(m),
                2 => f.number(1_234_567, 89),
                3 => f.money(1_234, 56),
                4 => f.paper_words(),
                5 => f.units_words().to_string(),
                _ => f.week_starts(),
            },
            _ => String::new(),
        };
        row.set_subtitle(&text);
        row.set_visible(!text.is_empty());
    }
    // The page's own refresh isn't an edit (M11: the apply button stayed).
    let name = page
        .pending_name
        .borrow()
        .clone()
        .or_else(|| f.name.clone())
        .unwrap_or_else(|| hostname(page));
    if page.name.text() != name {
        page.name.set_show_apply_button(false);
        page.name.set_text(&name);
        page.name.set_show_apply_button(true);
    }
    page.filling.set(false);
    fill_now(page);
}

/// A change for gimbald (an administrator's password, a rebuild). Then the
/// page shows what's in effect, and offers to log out when the language or
/// formats changed.
fn send(page: &Rc<TimePage>, new: ComputerFile) {
    let old = file(page);
    if new == old {
        return;
    }
    let login = ComputerFile::needs_login(&old, &new);
    if new.name != old.name {
        page.pending_name.replace(new.name.clone());
    }
    let p = page.clone();
    apps_page::run_then(
        &page.apps,
        Job::SetComputer(new),
        Some(Box::new(move |apps: &Rc<AppsPage>, ok: bool| {
            let message = apps
                .last_outcome
                .borrow()
                .as_ref()
                .map(|o| o.message.clone())
                .unwrap_or_default();
            if ok {
                say(&p, "", false);
                if login {
                    p.restart.set_visible(true);
                }
                apps_page::confirm(apps, &message);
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
            p.pending_name.replace(None);
            refresh(&p);
        })),
    );
}

pub fn set_automatic(page: &Rc<TimePage>, on: bool) {
    let mut f = file(page);
    f.automatic_time_zone = Some(on);
    send(page, f);
}

fn close_chooser(page: &TimePage) {
    if let Some(c) = page.chooser.take() {
        c.dialog.close();
    }
}

pub fn pick_language(page: &Rc<TimePage>, id: &str) {
    close_chooser(page);
    let mut f = file(page);
    f.language = Some(locales::id(id));
    send(page, f);
}

pub fn pick_formats(page: &Rc<TimePage>, id: &str) {
    close_chooser(page);
    let mut f = file(page);
    f.formats = Some(locales::id(id));
    send(page, f);
}

/// The name as typed, made into one the system takes (LT8).
pub fn set_name(page: &Rc<TimePage>, typed: &str) {
    let typed = typed.trim();
    let name = if cm::name_ok(typed).is_ok() {
        typed.to_string()
    } else {
        cm::suggest_name(typed)
    };
    if let Err(e) = cm::name_ok(&name) {
        say(page, &e, true);
        return;
    }
    if name != typed {
        page.name.set_show_apply_button(false);
        page.name.set_text(&name);
        page.name.set_show_apply_button(true);
    }
    let mut f = file(page);
    f.name = Some(name);
    send(page, f);
}

/// The time zone, at once through timedated (LT2).
pub fn pick_zone(page: &Rc<TimePage>, id: &str) {
    close_chooser(page);
    if let Some(dir) = &page.fake {
        let mut s = page.state.borrow().clone();
        s.zone = id.to_string();
        let _ = std::fs::write(
            dir.join("time-state.json"),
            serde_json::to_string(&s).unwrap_or_default(),
        );
        say(page, "", false);
        refresh(page);
        return;
    }
    let weak = Rc::downgrade(page);
    let id = id.to_string();
    glib::spawn_future_local(async move {
        let Some(bus) = gm_system::timedate::system_bus().await else {
            return;
        };
        let r = gm_system::timedate::set_zone(&bus, &id).await;
        if let Some(p) = weak.upgrade() {
            match r {
                Ok(()) => say(&p, "", false),
                Err(e) => say(&p, &e, true),
            }
            refresh(&p);
        }
    });
}

/// A searchable list in a dialog; `pick` gets the chosen row's id.
fn chooser(
    page: &Rc<TimePage>,
    title: &str,
    name: &str,
    items: Vec<(String, String, String, String)>,
    selected: &str,
    pick: impl Fn(&Rc<TimePage>, &str) + 'static,
) {
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search")
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    search.set_widget_name(&format!("{name}-search"));
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(12)
        .build();
    let pick = Rc::new(pick);
    let mut rows = Vec::new();
    let mut haystacks = Vec::new();
    for (id, title, subtitle, hay) in items {
        let r = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&title).as_str())
            .subtitle(glib::markup_escape_text(&subtitle).as_str())
            .activatable(true)
            .build();
        if id == selected {
            r.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
        }
        let (p, pk, id2) = (page.clone(), pick.clone(), id.clone());
        r.connect_activated(move |_| pk(&p, &id2));
        list.append(&r);
        haystacks.push(hay);
        rows.push((id, r));
    }
    let query = Rc::new(RefCell::new(String::new()));
    let (q, h) = (query.clone(), Rc::new(haystacks));
    list.set_filter_func(move |row| {
        let q = q.borrow();
        q.is_empty()
            || h.get(row.index() as usize)
                .is_some_and(|hay| hay.contains(q.as_str()))
    });
    let l = list.clone();
    search.connect_search_changed(move |s| {
        query.replace(locales::fold(s.text().trim()));
        l.invalidate_filter();
    });
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&search);
    body.append(&scroll);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&body));
    let d = adw::Dialog::builder()
        .title(title)
        .content_width(460)
        .content_height(560)
        .child(&view)
        .build();
    d.set_widget_name(name);
    let p = page.clone();
    d.connect_closed(move |_| {
        p.chooser.replace(None);
    });
    let c = Rc::new(Chooser {
        dialog: d.clone(),
        search: search.clone(),
        rows,
    });
    // Enter picks the first match.
    let (weak, p) = (Rc::downgrade(&c), page.clone());
    c.search.connect_activate(move |_| {
        if let Some(c) = weak.upgrade()
            && let Some(id) = c.shown().into_iter().next()
        {
            pick(&p, &id);
        }
    });
    page.chooser.replace(Some(c));
    d.present(Some(&page.root));
    search.grab_focus();
}

/// The time zone list (LT6).
pub fn show_zones(page: &Rc<TimePage>) {
    load_lists(page);
    let items: Vec<_> = page
        .zones
        .borrow()
        .iter()
        .map(|z| {
            let (t, s) = z.row();
            let hay = locales::fold(&format!(
                "{} {} {} {} {} {}",
                z.id,
                z.city,
                z.country,
                z.code,
                z.comment,
                z.also.join(" ")
            ));
            (z.id.clone(), t, s, hay)
        })
        .collect();
    let selected = page.state.borrow().zone.clone();
    chooser(page, "Time zone", "tm-zones", items, &selected, |p, id| {
        pick_zone(p, id)
    });
}

/// The language or formats list (LT6).
pub fn show_locales(page: &Rc<TimePage>, formats: bool) {
    load_lists(page);
    let mut items: Vec<_> = page
        .locales
        .borrow()
        .iter()
        .map(|l| {
            let (t, s) = if formats {
                l.formats_row()
            } else {
                l.language_row()
            };
            let hay = locales::fold(&format!(
                "{} {} {} {} {}",
                l.name, l.language, l.territory, l.lang_name, l.country_name
            ));
            (l.name.clone(), t, s, hay)
        })
        .collect();
    if formats {
        items.sort_by(|a, b| {
            locales::fold(&a.1)
                .cmp(&locales::fold(&b.1))
                .then(a.2.cmp(&b.2))
        });
    }
    let (lang, fmt) = current(page);
    let selected = locales::base(if formats { &fmt } else { &lang }).to_string();
    let (title, name) = if formats {
        ("Formats", "tm-formats-list")
    } else {
        ("Language", "tm-languages")
    };
    chooser(page, title, name, items, &selected, move |p, id| {
        if formats {
            pick_formats(p, id)
        } else {
            pick_language(p, id)
        }
    });
}

/// Restarting ends every open app, so it asks first.
fn ask_restart(page: &Rc<TimePage>) {
    let a = adw::AlertDialog::builder()
        .heading("Restart now?")
        .body("Open apps close. Save your work in them first.")
        .build();
    a.add_responses(&[("cancel", "Cancel"), ("restart", "Restart")]);
    a.set_response_appearance("restart", adw::ResponseAppearance::Destructive);
    a.set_default_response(Some("cancel"));
    let p = page.clone();
    a.connect_response(None, move |_, r| {
        if r == "restart" {
            restart(&p);
        }
    });
    a.present(Some(&page.root));
}

pub fn restart(page: &Rc<TimePage>) {
    if let Some(dir) = &page.fake {
        let _ = std::fs::write(dir.join("restarted"), "yes");
        return;
    }
    let weak = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        if let Err(e) = gm_system::timedate::restart().await
            && let Some(p) = weak.upgrade()
        {
            say(&p, &e, true);
        }
    });
}
