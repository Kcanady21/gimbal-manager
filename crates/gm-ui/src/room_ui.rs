// SPDX-License-Identifier: GPL-3.0-or-later
//! Rooms on screen (gimbal-manager-prompts/M51-rooms.md, Parts D, F and
//! G): an app's room dialog (On, Recording or Off; what's waiting for an
//! answer; what the app reached; what it's allowed), opened from the
//! Library, the app's page, a notice (`--room APP`) and Settings → Privacy,
//! and Privacy's Rooms group.
//!
//! gimbald keeps the modes and asks for a password (`Client::set_rooms`);
//! answers to caught changes are the person's own files (gm-system
//! `room::answer`). The stand-in's folder has `rooms.json` and `home/`;
//! `rooms-fails` makes the next change fail with its text, `rooms-running`
//! and `rooms-paused` stand for the slice.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::rooms::{self, Change, Event, Mode, Rooms};
use gm_core::search::Thing;
use gm_system::room::{self, Dirs};

use crate::apps_page::{AppsPage, Source, present, set_note};

impl Source {
    pub fn rooms(&self) -> Dirs {
        match self {
            Source::System => Dirs::user(),
            Source::Fake(dir) => Dirs::at(dir),
        }
    }
}

/// An app's room, open. The tests reach it through `AppsPage::room`.
pub struct RoomDialog {
    pub app: String,
    pub name: String,
    pub dialog: adw::Dialog,
    pub mode: RefCell<Option<adw::ComboRow>>,
    /// "Turn on …?" or "Turn off …?", while it's open.
    pub question: RefCell<Option<adw::AlertDialog>>,
    view: adw::ToolbarView,
    status: gtk::Label,
    busy: Cell<bool>,
}

/// The room of one installed thing: the id it runs under.
pub fn room_of(t: &Thing) -> Option<&str> {
    match t {
        Thing::Deb(id) | Thing::AppImage(id) | Thing::Tar(id) | Thing::Flake(id) => Some(id),
        _ => None,
    }
}

/// The modes offered: a command app's folder of its own has nothing to
/// watch first.
fn modes(app: &str) -> &'static [Mode] {
    if app.starts_with("command-") {
        &[Mode::On, Mode::Off]
    } else {
        &[Mode::On, Mode::Recording, Mode::Off]
    }
}

fn day(at: u64) -> String {
    glib::DateTime::from_unix_local(at as i64)
        .and_then(|t| t.format("%-d %b, %H:%M"))
        .map(|t| t.to_string())
        .unwrap_or_default()
}

/// What a Library row says about the app's room, or `None` when there's
/// nothing to say: it's on, or it's a tool that stays outside by itself.
fn mark(d: &Dirs, all: &Rooms, app: &str) -> Option<(&'static str, bool)> {
    let s = room::read_state(d, app);
    if s.caught.iter().any(|c| !c.denied) {
        return Some(("Wants an answer", true));
    }
    let mode = all.mode(app);
    if rooms::ready_to_turn_on(mode, s.first_run, room::now()) {
        return Some(("Room ready to turn on", true));
    }
    match mode {
        Mode::Recording => Some(("Room: recording", false)),
        Mode::Off if all.chosen(app) => Some(("Room: off", false)),
        _ => None,
    }
}

/// The Library row's mark (F1): pressed, it opens the room.
pub fn add_mark(page: &Rc<AppsPage>, row: &adw::ActionRow, app: &str, name: &str) {
    let d = page.source.rooms();
    let Some((text, asks)) = mark(&d, &d.read_rooms(), app) else {
        return;
    };
    let b = gtk::Button::builder()
        .label(text)
        .valign(gtk::Align::Center)
        .build();
    b.add_css_class("flat");
    b.add_css_class("caption");
    b.add_css_class(if asks { "accent" } else { "dim-label" });
    b.set_widget_name(&format!("room-mark-{app}"));
    let (p, app, name) = (page.clone(), app.to_string(), name.to_string());
    b.connect_clicked(move |_| open(&p, &app, &name));
    row.add_suffix(&b);
    // Before the row's own buttons, so those stay in line with other rows'.
    if let Some(side) = b.parent().and_downcast::<gtk::Box>() {
        side.reorder_child_after(&b, None::<&gtk::Widget>);
    }
}

/// Whether Mango offers the room security-context manager. The real page
/// asks the protocol; the fake uses a marker so UI tests never connect to
/// Kyle's desktop Mango.
fn mango_offers(page: &AppsPage) -> bool {
    match &page.source {
        Source::System => gm_system::room_wayland::manager_offered(),
        Source::Fake(dir) => {
            dir.join("rooms-wayland-manager").exists() || dir.join("wayland-manager").exists()
        }
    }
}

/// The app page's Room row.
pub fn page_row(page: &Rc<AppsPage>, app: &str, name: &str) -> adw::ActionRow {
    let d = page.source.rooms();
    let all = d.read_rooms();
    let mode = all.mode(app);
    let mango = mango_offers(page);
    let mut description = rooms::mode_line_with(name, app, mode, &all, mango);
    if mode == Mode::On && !mango {
        description.push_str(
            " Typing, the screen and reading the clipboard in the background are blocked after you log out and in.",
        );
    }
    let r = adw::ActionRow::builder()
        .title("Room")
        .subtitle(format!("{} · {}", mode.title(), description))
        .subtitle_lines(0)
        .use_markup(false)
        .activatable(true)
        .build();
    r.set_widget_name(&format!("room-{app}"));
    r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let (p, app, name) = (page.clone(), app.to_string(), name.to_string());
    r.connect_activated(move |_| open(&p, &app, &name));
    r
}

/// The app's name as the Library has it, else as its room noted it.
fn name_of(page: &AppsPage, app: &str) -> String {
    if let Some(id) = app.strip_prefix("command-")
        && let Ok(r) = gm_system::sandbox::read_record(&page.source.places())
        && let Some(a) = r.get(id)
    {
        return a.name.clone();
    }
    let s = room::read_state(&page.source.rooms(), app);
    if s.name.is_empty() {
        app.to_string()
    } else {
        s.name
    }
}

/// `gimbal-manager --room APP`, from a notice's button.
pub fn open_by_id(page: &Rc<AppsPage>, app: &str) {
    if !rooms::id_ok(app) {
        return;
    }
    let name = name_of(page, app);
    open(page, app, &name);
}

pub fn open(page: &Rc<AppsPage>, app: &str, name: &str) {
    if let Some(old) = page.room.take() {
        old.dialog.force_close();
    }
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .margin_start(18)
        .margin_end(18)
        .margin_bottom(12)
        .visible(false)
        .build();
    status.set_widget_name("room-status");
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.add_bottom_bar(&status);
    let dialog = adw::Dialog::builder()
        .title(name)
        .content_width(560)
        .content_height(620)
        .child(&view)
        .build();
    let r = Rc::new(RoomDialog {
        app: app.to_string(),
        name: name.to_string(),
        dialog: dialog.clone(),
        mode: RefCell::default(),
        question: RefCell::default(),
        view,
        status,
        busy: Cell::new(false),
    });
    draw(page, &r);
    page.room.replace(Some(r));
    let p = page.clone();
    dialog.connect_closed(move |d| {
        let ours = p.room.borrow().as_ref().is_some_and(|r| r.dialog == *d);
        if ours {
            p.room.replace(None);
        }
        crate::apps_page::refresh(&p);
    });
    let top = page.root.root().and_downcast::<gtk::Window>();
    dialog.present(top.as_ref());
}

fn small_button(label: &str, name: String) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(label)
        .valign(gtk::Align::Center)
        .build();
    b.set_widget_name(&name);
    b
}

fn plain_row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .title_lines(0)
        .subtitle_lines(0)
        .use_markup(false)
        .build()
}

fn desktop_use_note(word: &str) -> &'static str {
    match word {
        rooms::TYPING => "Typing and clicking in its own windows still work.",
        rooms::SCREEN => "Screen sharing in a call works without this.",
        rooms::CLIPBOARD => "Copy and paste work without this.",
        _ => "",
    }
}

fn draw(page: &Rc<AppsPage>, r: &Rc<RoomDialog>) {
    let d = page.source.rooms();
    let all = d.read_rooms();
    let state = room::read_state(&d, &r.app);
    let log = room::read_log(&d, &r.app);
    let mode = all.mode(&r.app);
    let mango = mango_offers(page);
    let content = adw::PreferencesPage::new();

    let group = adw::PreferencesGroup::builder()
        .title("Room")
        .description(rooms::mode_line_with(&r.name, &r.app, mode, &all, mango))
        .build();
    let list = modes(&r.app);
    let words: Vec<&str> = list.iter().map(|m| m.title()).collect();
    let combo = adw::ComboRow::builder()
        .title("Room")
        .subtitle(format!("Counts from the next time {} starts", r.name))
        .use_markup(false)
        .model(&gtk::StringList::new(&words))
        .selected(list.iter().position(|m| *m == mode).unwrap_or(0) as u32)
        .build();
    combo.set_widget_name("room-mode");
    let (p, r2) = (page.clone(), Rc::downgrade(r));
    combo.connect_selected_notify(move |c| {
        let Some(r) = r2.upgrade() else { return };
        match modes(&r.app).get(c.selected() as usize) {
            Some(m) if *m == mode => {}
            Some(Mode::On) => ask_on(&p, &r),
            Some(Mode::Off) => ask_off(&p, &r),
            Some(m) => set_mode(&p, &r, *m, &[]),
            None => {}
        }
    });
    group.add(&combo);
    if mode == Mode::Recording {
        let ready = rooms::ready_to_turn_on(mode, state.first_run, room::now());
        let b = adw::ButtonRow::builder()
            .title(format!("Turn on {}'s room…", r.name))
            .build();
        if ready {
            b.add_css_class("suggested-action");
        }
        b.set_widget_name("room-turn-on");
        let (p, r2) = (page.clone(), Rc::downgrade(r));
        b.connect_activated(move |_| {
            if let Some(r) = r2.upgrade() {
                ask_on(&p, &r);
            }
        });
        group.add(&b);
    }
    content.add(&group);
    r.mode.replace(Some(combo));

    if mode == Mode::On {
        let blocks = adw::PreferencesGroup::builder()
            .title("What its room blocks")
            .build();
        if mango {
            for word in rooms::DESKTOP {
                let allowed = all.allows(&r.app, word);
                let row = plain_row(&rooms::allowed_words(word), desktop_use_note(word));
                row.set_widget_name(&format!("room-block-{word}"));
                if allowed {
                    let label = gtk::Label::builder()
                        .label("Allowed")
                        .valign(gtk::Align::Center)
                        .build();
                    label.add_css_class("dim-label");
                    row.add_suffix(&label);
                } else {
                    let b = small_button("Allow…", format!("room-block-allow-{word}"));
                    let (p, r2, word) = (page.clone(), Rc::downgrade(r), (*word).to_string());
                    b.connect_clicked(move |_| {
                        if let Some(r) = r2.upgrade() {
                            ask_desktop_allow(&p, &r, &word);
                        }
                    });
                    row.add_suffix(&b);
                }
                blocks.add(&row);
            }
        } else {
            blocks.add(&plain_row(
                "Typing, the screen and reading the clipboard in the background are blocked after you log out and in.",
                "",
            ));
        }
        content.add(&blocks);
    }

    // Part D: caught, and not running until it's allowed.
    let waiting: Vec<_> = state.caught.iter().filter(|c| !c.denied).collect();
    if !waiting.is_empty() {
        let g = adw::PreferencesGroup::builder()
            .title("Waiting for your answer")
            .description("Nothing here runs unless you allow it.")
            .build();
        for c in waiting {
            let links = gm_core::wanted::and_list(&c.links());
            let row = plain_row(
                &rooms::caught_words(&r.name, &c.path, &links),
                &format!("~/{}", c.path),
            );
            row.set_widget_name("room-caught");
            for (label, allow) in [("Allow", true), ("Don't allow", false)] {
                let b = small_button(
                    label,
                    format!("room-answer-{}", if allow { "yes" } else { "no" }),
                );
                let (p, r2, path) = (page.clone(), Rc::downgrade(r), c.path.clone());
                b.connect_clicked(move |_| {
                    let Some(r) = r2.upgrade() else { return };
                    match room::answer(&p.source.rooms(), &r.app, &path, allow) {
                        Ok(()) => draw(&p, &r),
                        Err(e) => say(&r, &e, true),
                    }
                });
                row.add_suffix(&b);
            }
            g.add(&row);
            let text = gtk::Label::builder()
                .label(&c.text)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .selectable(true)
                .margin_start(12)
                .margin_end(12)
                .margin_top(8)
                .margin_bottom(8)
                .build();
            text.add_css_class("monospace");
            text.add_css_class("caption");
            let shown = adw::ExpanderRow::builder().title("What it wrote").build();
            shown.add_row(&text);
            g.add(&shown);
        }
        content.add(&g);
    }

    let g = adw::PreferencesGroup::builder()
        .title(format!(
            "What {} reached",
            glib::markup_escape_text(&r.name)
        ))
        .build();
    if log.is_empty() {
        g.add(&plain_row(
            match (mode, state.first_run) {
                (Mode::Off, _) => "Nothing is noted while its room is off",
                (_, None) => "It hasn't started in its room yet",
                _ => "Nothing it shouldn't",
            },
            "",
        ));
    }
    for e in log.iter().take(100) {
        let mut under = day(e.at);
        if !e.detail.is_empty() {
            under.push_str(&format!(" · {}", e.detail));
        }
        let row = plain_row(&rooms::log_line(e), &under);
        row.set_widget_name("room-event");
        if let Some(what) = e
            .allow()
            .filter(|w| !all.allows(&r.app, w) && mode == Mode::On)
        {
            let b = small_button("Allow…", format!("room-allow-{what}"));
            let (p, r2, e) = (page.clone(), Rc::downgrade(r), e.clone());
            b.connect_clicked(move |_| {
                if let Some(r) = r2.upgrade() {
                    if e.kind == gm_core::rooms::EventKind::Desktop {
                        ask_desktop_allow(&p, &r, &e.what);
                    } else {
                        ask_allow(&p, &r, &e);
                    }
                }
            });
            row.add_suffix(&b);
        }
        g.add(&row);
    }
    content.add(&g);

    let allowed = all
        .apps
        .get(&r.app)
        .map(|a| a.allow.clone())
        .unwrap_or_default();
    if !allowed.is_empty() {
        let g = adw::PreferencesGroup::builder()
            .title("What it's allowed")
            .build();
        for what in allowed {
            let row = plain_row(&rooms::allowed_words(&what), "");
            let b = small_button("Remove", format!("room-forbid-{what}"));
            let (p, r2) = (page.clone(), Rc::downgrade(r));
            b.connect_clicked(move |_| {
                if let Some(r) = r2.upgrade() {
                    let c = Change::Forbid {
                        app: r.app.clone(),
                        what: what.clone(),
                    };
                    save(&p, &r, vec![c]);
                }
            });
            row.add_suffix(&b);
            g.add(&row);
        }
        content.add(&g);
    }
    r.view.set_content(Some(&content));
}

fn say(r: &RoomDialog, text: &str, bad: bool) {
    r.status.set_label(text);
    r.status.set_visible(!text.is_empty());
    if bad {
        r.status.add_css_class("error");
    } else {
        r.status.remove_css_class("error");
    }
}

fn set_mode(page: &Rc<AppsPage>, r: &Rc<RoomDialog>, mode: Mode, allow: &[String]) {
    let mut c: Vec<Change> = allow
        .iter()
        .map(|w| Change::Allow {
            app: r.app.clone(),
            what: w.clone(),
        })
        .collect();
    c.push(Change::Mode {
        app: r.app.clone(),
        mode,
    });
    save(page, r, c);
}

/// Saves through gimbald, which asks for the password, then draws the
/// dialog as things are: a cancelled password puts the choice back.
fn save(page: &Rc<AppsPage>, r: &Rc<RoomDialog>, changes: Vec<Change>) {
    if r.busy.replace(true) {
        return;
    }
    say(r, "", false);
    r.view.set_sensitive(false);
    let (p, r) = (page.clone(), r.clone());
    glib::spawn_future_local(async move {
        let done = change(&p.source, &changes).await;
        r.busy.set(false);
        r.view.set_sensitive(true);
        draw(&p, &r);
        match done {
            Ok(m) => say(&r, &m, false),
            Err(e) => say(&r, &e, true),
        }
    });
}

pub async fn change(source: &Source, changes: &[Change]) -> Result<String, String> {
    match source {
        Source::System => {
            let c = gm_system::Client::system().await?;
            let o = c.set_rooms(changes, |_| {}).await?;
            if o.ok { Ok(o.message) } else { Err(o.message) }
        }
        Source::Fake(dir) => {
            if let Ok(e) = std::fs::read_to_string(dir.join("rooms-fails")) {
                return Err(e.trim().to_string());
            }
            let path = dir.join(rooms::FILE_NAME);
            let mut r = Rooms::parse(std::fs::read_to_string(&path).ok().as_deref())?;
            for c in changes {
                r.apply(c)?;
            }
            std::fs::write(path, r.to_json()).map_err(|e| e.to_string())?;
            Ok("Saved.".into())
        }
    }
}

/// A removed app's choices go with it, or another app of the same name
/// would get them. Only when it had any: gimbald asks for the password.
pub fn forget(page: &Rc<AppsPage>, app: &str) {
    if !page.source.rooms().read_rooms().apps.contains_key(app) {
        return;
    }
    let (p, app) = (page.clone(), app.to_string());
    glib::spawn_future_local(async move {
        if let Err(e) = change(&p.source, &[Change::Forget { app }]).await {
            set_note(
                &p,
                &format!("Its room's settings are still there: {e}"),
                true,
            );
        }
    });
}

fn ask(
    page: &Rc<AppsPage>,
    r: &Rc<RoomDialog>,
    dialog: adw::AlertDialog,
    yes: impl Fn() + 'static,
) {
    let (p, r2) = (page.clone(), r.clone());
    dialog.connect_response(None, move |_, response| {
        r2.question.replace(None);
        if response == "yes" {
            yes();
        } else {
            // The row goes back to what's saved.
            draw(&p, &r2);
        }
    });
    r.question.replace(Some(dialog.clone()));
    present(page, &dialog);
}

fn question(heading: &str, body: &str, yes: &str, bad: bool) -> adw::AlertDialog {
    let d = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .default_response("cancel")
        .close_response("cancel")
        .build();
    d.add_response("cancel", "Cancel");
    d.add_response("yes", yes);
    d.set_response_appearance(
        "yes",
        if bad {
            adw::ResponseAppearance::Destructive
        } else {
            adw::ResponseAppearance::Suggested
        },
    );
    d
}

/// Part G2: with nothing reached, a plain yes; else each thing it reached,
/// with Allow beside it.
fn ask_on(page: &Rc<AppsPage>, r: &Rc<RoomDialog>) {
    let d = page.source.rooms();
    let all = d.read_rooms();
    let mut reached: Vec<(String, Event)> = Vec::new();
    for e in room::read_log(&d, &r.app) {
        if let Some(w) = e.allow().map(str::to_string)
            && !all.allows(&r.app, &w)
            && !reached.iter().any(|(x, _)| *x == w)
        {
            reached.push((w, e));
        }
    }
    let name = &r.name;
    let q = question(
        &format!("Turn on {name}'s room?"),
        &if reached.is_empty() {
            format!(
                "While it was watched, {name} reached none of your passwords or keys. With its room on, it can't, and it can't start by itself at login without asking you."
            )
        } else {
            format!(
                "{name} reached these while it was watched. With its room on, they're blocked, unless you allow them here. If something in {name} stops working, you can allow it later."
            )
        },
        "Turn on",
        false,
    );
    let mut checks: Vec<(String, gtk::CheckButton)> = Vec::new();
    if !reached.is_empty() {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        list.add_css_class("boxed-list");
        for (w, e) in reached {
            let c = gtk::CheckButton::builder()
                .valign(gtk::Align::Center)
                .build();
            c.set_widget_name(&format!("room-let-{w}"));
            let row = plain_row(
                &rooms::log_line(&e).replace(" · Allowed", ""),
                "Tick to allow it",
            );
            row.add_prefix(&c);
            row.set_activatable_widget(Some(&c));
            list.append(&row);
            checks.push((w, c));
        }
        q.set_extra_child(Some(&list));
    }
    let (p, r2) = (page.clone(), r.clone());
    ask(page, r, q, move || {
        let allow: Vec<String> = checks
            .iter()
            .filter(|(_, c)| c.is_active())
            .map(|(w, _)| w.clone())
            .collect();
        set_mode(&p, &r2, Mode::On, &allow);
    });
}

fn ask_off(page: &Rc<AppsPage>, r: &Rc<RoomDialog>) {
    let name = &r.name;
    let q = question(
        &format!("Turn off {name}'s room?"),
        &format!(
            "{name} will be able to read your SSH keys, saved passwords and browser logins, and to start when you log in without asking. Nothing it does is noted."
        ),
        "Turn off",
        true,
    );
    let (p, r2) = (page.clone(), r.clone());
    ask(page, r, q, move || set_mode(&p, &r2, Mode::Off, &[]));
}

fn ask_allow(page: &Rc<AppsPage>, r: &Rc<RoomDialog>, e: &Event) {
    let Some(what) = e.allow().map(str::to_string) else {
        return;
    };
    let q = question(
        &format!("Let {} read {}?", r.name, e.thing()),
        &format!(
            "Only allow this if {} needs it for something you use. It counts from the next time it starts.",
            r.name
        ),
        "Allow",
        true,
    );
    let (p, r2) = (page.clone(), r.clone());
    ask(page, r, q, move || {
        let c = Change::Allow {
            app: r2.app.clone(),
            what: what.clone(),
        };
        save(&p, &r2, vec![c]);
    });
}

/// The three desktop abilities have their own questions: a clipboard read is
/// not the same kind of request as opening a saved password.
fn ask_desktop_allow(page: &Rc<AppsPage>, r: &Rc<RoomDialog>, word: &str) {
    let heading = match word {
        rooms::TYPING => format!("Let {} type and click in your other windows?", r.name),
        rooms::SCREEN => format!("Let {} see your screen at any time?", r.name),
        rooms::CLIPBOARD => format!(
            "Let {} read everything you copy, also while you use other apps?",
            r.name
        ),
        _ => return,
    };
    let q = question(
        &heading,
        &format!(
            "Only allow this if {} needs it for something you use. It counts from the next time it starts.",
            r.name
        ),
        "Allow",
        true,
    );
    let (p, r2) = (page.clone(), r.clone());
    let word = word.to_string();
    ask(page, r, q, move || {
        let c = Change::Allow {
            app: r2.app.clone(),
            what: word.clone(),
        };
        save(&p, &r2, vec![c]);
    });
}

// ---- Settings → Privacy: Rooms (F3) ----------------------------------------

pub struct RoomsGroup {
    pub group: adw::PreferencesGroup,
    pub default: adw::ComboRow,
    pub pause: adw::SwitchRow,
    pub apps: RefCell<Vec<(String, adw::ActionRow)>>,
    filling: Cell<bool>,
}

const DEFAULTS: &[Mode] = &[Mode::Recording, Mode::On];

pub fn group(page: &Rc<AppsPage>) -> Rc<RoomsGroup> {
    let group = adw::PreferencesGroup::builder()
        .title("Rooms")
        .description("Apps you download run in a room. With it on, an app can't reach your passwords and keys, or start at login without asking. While it's recording, nothing is blocked: Gimbal notes what the app reaches.")
        .build();
    let default = adw::ComboRow::builder()
        .title("Apps you haven't set")
        .subtitle("On also covers editors and terminals, where sudo then stops working")
        .subtitle_lines(0)
        .model(&gtk::StringList::new(&["Recording first", "On"]))
        .build();
    default.set_widget_name("pv-rooms-default");
    let pause = adw::SwitchRow::builder().title("Pause room apps").build();
    pause.set_widget_name("pv-rooms-pause");
    group.add(&default);
    group.add(&pause);
    let g = Rc::new(RoomsGroup {
        group,
        default,
        pause,
        apps: RefCell::default(),
        filling: Cell::new(false),
    });
    let (p, g2) = (page.clone(), Rc::downgrade(&g));
    g.default.connect_selected_notify(move |c| {
        let Some(g) = g2.upgrade().filter(|g| !g.filling.get()) else {
            return;
        };
        let mode = DEFAULTS[(c.selected() as usize).min(1)];
        let p = p.clone();
        glib::spawn_future_local(async move {
            if let Err(e) = change(&p.source, &[Change::Default { mode }]).await {
                g.default.set_subtitle(&e);
                set_note(&p, &e, true);
            }
            fill(&p, &g);
        });
    });
    let (p, g2) = (page.clone(), Rc::downgrade(&g));
    g.pause.connect_active_notify(move |s| {
        let Some(g) = g2.upgrade().filter(|g| !g.filling.get()) else {
            return;
        };
        let on = s.is_active();
        let source = p.source.clone();
        let p = p.clone();
        glib::spawn_future_local(async move {
            let done = match source {
                Source::System => gio::spawn_blocking(move || room::pause(on))
                    .await
                    .unwrap_or_else(|_| Err("That didn't work.".into())),
                Source::Fake(dir) => if on {
                    std::fs::write(dir.join("rooms-paused"), "")
                } else {
                    std::fs::remove_file(dir.join("rooms-paused"))
                }
                .map_err(|e| e.to_string()),
            };
            if let Err(e) = done {
                set_note(&p, &e, true);
            }
            fill(&p, &g);
        });
    });
    g
}

/// The apps with a mode or an exception of their own, and those waiting.
pub fn fill(page: &Rc<AppsPage>, g: &Rc<RoomsGroup>) {
    let d = page.source.rooms();
    let all = d.read_rooms();
    g.filling.set(true);
    g.default
        .set_selected(DEFAULTS.iter().position(|m| *m == all.default).unwrap_or(0) as u32);
    g.filling.set(false);
    for (_, r) in g.apps.take() {
        g.group.remove(&r);
    }
    let mut ids: Vec<String> = std::fs::read_dir(&d.state)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|i| rooms::id_ok(i))
        .chain(all.apps.keys().cloned())
        .collect();
    ids.sort();
    ids.dedup();
    let mut rows = Vec::new();
    for id in ids {
        let name = name_of(page, &id);
        let mode = all.mode(&id);
        let allowed: Vec<String> = all
            .apps
            .get(&id)
            .map(|a| a.allow.iter().map(|w| rooms::allowed_words(w)).collect())
            .unwrap_or_default();
        let mut under = mode.title().to_string();
        if !allowed.is_empty() {
            under.push_str(&format!(
                " · allowed: {}",
                gm_core::wanted::and_list(&allowed)
            ));
        }
        let row = plain_row(&name, &under);
        row.set_activatable(true);
        row.set_widget_name(&format!("pv-room-{id}"));
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (p, id2) = (page.clone(), id.clone());
        row.connect_activated(move |_| open(&p, &id2, &name));
        g.group.add(&row);
        rows.push((id, row));
    }
    g.apps.replace(rows);
    let (source, g) = (page.source.clone(), g.clone());
    glib::spawn_future_local(async move {
        let (running, paused) = match source {
            Source::System => gio::spawn_blocking(room::running).await.unwrap_or_default(),
            Source::Fake(dir) => (
                dir.join("rooms-running").exists(),
                dir.join("rooms-paused").exists(),
            ),
        };
        g.filling.set(true);
        g.pause.set_active(paused);
        g.pause.set_sensitive(running || paused);
        g.pause.set_subtitle(match (running, paused) {
            (_, true) => "They're stopped where they are until you turn this off",
            (true, _) => "Stops every one at once, where it is",
            _ => "None is running",
        });
        g.filling.set(false);
    });
}
