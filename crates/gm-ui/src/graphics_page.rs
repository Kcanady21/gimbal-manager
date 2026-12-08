// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Graphics & gaming (gimbal-manager-prompts/M28-graphics-and-gaming.md):
//!
//! - **Graphics cards** (GG2, GG3): each card's name, screens and drivers,
//!   hardware video, and live readings every 2 s while the page is shown;
//! - **Desktop** (GG10–GG12; two or more cards): "Draw the desktop with",
//!   the card it draws with now, and **Switch cards**. A popup comes first,
//!   and it says apps close and the computer keeps running (Kyle: never
//!   "restart");
//! - **Gaming** (GG4, GG5): GameMode, the Steam overlay, GE-Proton,
//!   Gamescope, Steam at the login screen, through gimbald's `SetGaming`.
//!
//! The stand-in (`Source::Fake`) reads `drm/`, `proc/`, `lspci.txt`,
//! `vainfo-<renderD>.txt`, `opengl-driver/`, `apps.json` and `gaming.json`
//! from its folder, keeps `gimbal/graphics.json` there, and records switch
//! requests in `switch-calls`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::graphics::{self as gr, Card, GamingFile, GraphicsFile};
use gm_system::graphics as sg;

use crate::apps_page::{self, AppsPage, Job, Source};

/// A card's rows.
pub struct CardRows {
    pub card: Card,
    pub expander: adw::ExpanderRow,
    pub now: adw::ActionRow,
}

pub struct GraphicsPage {
    pub root: gtk::Widget,
    apps: Rc<AppsPage>,
    fake: Option<PathBuf>,
    pub status: gtk::Label,
    pub cards_group: adw::PreferencesGroup,
    pub cards: RefCell<Vec<CardRows>>,
    pub desktop_group: adw::PreferencesGroup,
    /// "Draw the desktop with": 0 = the card the screens are on, then cards.
    pub choice: adw::ComboRow,
    choice_pcis: RefCell<Vec<Option<String>>>,
    pub drawing: adw::ActionRow,
    pub switch_cards: gtk::Button,
    pub gamemode: adw::SwitchRow,
    pub overlay: adw::SwitchRow,
    pub ge_proton: adw::SwitchRow,
    pub gamescope: adw::SwitchRow,
    pub steam_session: adw::SwitchRow,
    pub gamemode_launch: adw::ActionRow,
    pub gamescope_launch: adw::ActionRow,
    /// The open switch popup, for tests.
    pub dialog: RefCell<Option<adw::AlertDialog>>,
    labels: RefCell<Vec<(String, String)>>,
    totals: RefCell<Vec<(String, u64)>>,
    timer: RefCell<Option<glib::SourceId>>,
    filling: Cell<bool>,
}

fn path(page: &GraphicsPage, fake_name: &str, real: &str) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join(fake_name),
        None => PathBuf::from(real),
    }
}

fn graphics_file_path(page: &GraphicsPage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("gimbal").join(gr::GRAPHICS_FILE),
        None => sg::graphics_path(),
    }
}

fn gaming_file(page: &GraphicsPage) -> GamingFile {
    std::fs::read_to_string(path(page, gr::GAMING_FILE, "/etc/nixos/gaming.json"))
        .ok()
        .and_then(|t| GamingFile::parse(&t).ok())
        .unwrap_or(GamingFile {
            version: GamingFile::VERSION,
            ..GamingFile::default()
        })
}

fn launch_row(title: &str, text: &'static str, name: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(text)
        .subtitle_selectable(true)
        .use_markup(false)
        .build();
    let copy = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text("Copy")
        .valign(gtk::Align::Center)
        .build();
    copy.add_css_class("flat");
    copy.set_widget_name(name);
    copy.connect_clicked(move |b| b.clipboard().set_text(text));
    row.add_suffix(&copy);
    row
}

fn switch_row(title: &str, subtitle: &str, name: &str) -> adw::SwitchRow {
    let r = adw::SwitchRow::builder()
        .title(title)
        .subtitle(subtitle)
        .use_markup(false)
        .build();
    r.set_widget_name(name);
    r
}

pub fn build(apps: Rc<AppsPage>) -> Rc<GraphicsPage> {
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
    status.set_widget_name("gr-status");
    let status_group = adw::PreferencesGroup::new();
    status_group.add(&status);

    let cards_group = adw::PreferencesGroup::builder()
        .title("Graphics cards")
        .description("Readings change every 2 seconds while this page is open.")
        .build();

    let desktop_group = adw::PreferencesGroup::builder()
        .title("Desktop")
        .description("The card the desktop and most apps and games draw with.")
        .build();
    let choice = adw::ComboRow::builder()
        .title("Draw the desktop with")
        .use_markup(false)
        .build();
    choice.set_widget_name("gr-desktop-card");
    // The open list shows whole names (the default cuts them short, and two
    // cards of one model then look the same; build VM).
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_child(Some(&gtk::Label::builder().xalign(0.0).build()));
        }
    });
    factory.connect_bind(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>()
            && let (Some(l), Some(s)) = (
                item.child().and_downcast::<gtk::Label>(),
                item.item().and_downcast::<gtk::StringObject>(),
            )
        {
            l.set_label(&s.string());
        }
    });
    choice.set_list_factory(Some(&factory));
    let drawing = adw::ActionRow::builder()
        .title("Drawing with now")
        .use_markup(false)
        .build();
    let switch_cards = gtk::Button::builder()
        .label("Switch cards…")
        .valign(gtk::Align::Center)
        .build();
    switch_cards.set_widget_name("gr-switch-cards");
    drawing.add_suffix(&switch_cards);
    desktop_group.add(&choice);
    desktop_group.add(&drawing);

    let gaming = adw::PreferencesGroup::builder()
        .title("Gaming")
        .description("Changing these asks for your password and updates the system.")
        .build();
    let gamemode = switch_row(
        "GameMode",
        "Games that ask for it get full processor and graphics speed while they run.",
        "gr-gamemode",
    );
    let gamemode_launch = launch_row(
        "In Steam, add to a game's launch options",
        gr::GAMEMODE_LAUNCH,
        "gr-copy-gamemode",
    );
    let overlay = switch_row(
        "Frame rate overlay in Steam games",
        "MangoHud shows the frame rate and the card's load in games started from Steam. Shift+F12 hides it.",
        "gr-overlay",
    );
    let ge_proton = switch_row(
        "GE-Proton in Steam",
        "A community build of Proton with extra fixes, to pick in a game's compatibility settings.",
        "gr-ge-proton",
    );
    let gamescope = switch_row(
        "Gamescope",
        "Runs a game in its own small compositor, for full-screen scaling and frame limits.",
        "gr-gamescope",
    );
    let gamescope_launch = launch_row(
        "In Steam, add to a game's launch options",
        gr::GAMESCOPE_LAUNCH,
        "gr-copy-gamescope",
    );
    let steam_session = switch_row(
        "Steam at the login screen",
        "A Steam Big Picture session to pick at the login screen, for a couch or a TV.",
        "gr-steam-session",
    );
    for w in [
        gamemode.upcast_ref::<gtk::Widget>(),
        gamemode_launch.upcast_ref(),
        overlay.upcast_ref(),
        ge_proton.upcast_ref(),
        gamescope.upcast_ref(),
        gamescope_launch.upcast_ref(),
        steam_session.upcast_ref(),
    ] {
        gaming.add(w);
    }

    let page = adw::PreferencesPage::new();
    for g in [&status_group, &desktop_group, &cards_group, &gaming] {
        page.add(g);
    }
    let gp = Rc::new(GraphicsPage {
        root: page.upcast(),
        apps,
        fake,
        status,
        cards_group,
        cards: RefCell::default(),
        desktop_group,
        choice,
        choice_pcis: RefCell::default(),
        drawing,
        switch_cards,
        gamemode,
        overlay,
        ge_proton,
        gamescope,
        steam_session,
        gamemode_launch,
        gamescope_launch,
        dialog: RefCell::default(),
        labels: RefCell::default(),
        totals: RefCell::default(),
        timer: RefCell::default(),
        filling: Cell::new(false),
    });
    let p = gp.clone();
    gp.choice.connect_selected_notify(move |_| {
        if !p.filling.get() {
            choice_changed(&p);
        }
    });
    let p = gp.clone();
    gp.switch_cards.connect_clicked(move |_| {
        let file = sg::read_graphics(&graphics_file_path(&p));
        ask_switch(&p, file, false);
    });
    for s in [
        &gp.gamemode,
        &gp.overlay,
        &gp.ge_proton,
        &gp.gamescope,
        &gp.steam_session,
    ] {
        let p = gp.clone();
        s.connect_active_notify(move |_| {
            if !p.filling.get() {
                gaming_changed(&p);
            }
        });
    }
    let p = gp.clone();
    gp.root.connect_map(move |_| {
        refresh(&p);
        start_timer(&p);
    });
    let p = gp.clone();
    gp.root.connect_unmap(move |_| {
        if let Some(id) = p.timer.borrow_mut().take() {
            id.remove();
        }
    });
    gp
}

fn say(page: &GraphicsPage, text: &str) {
    page.status.set_label(text);
    page.status.set_visible(!text.is_empty());
}

fn names(page: &GraphicsPage) -> Vec<(String, String)> {
    match &page.fake {
        Some(dir) => gm_core::about::graphics_by_slot(
            &std::fs::read_to_string(dir.join("lspci.txt")).unwrap_or_default(),
        ),
        None => sg::names("lspci"),
    }
}

fn video(page: &GraphicsPage, render: &str) -> Option<String> {
    match &page.fake {
        Some(dir) => gr::video_words(
            &std::fs::read_to_string(dir.join(format!("vainfo-{render}.txt"))).unwrap_or_default(),
        ),
        None => sg::video("vainfo", render),
    }
}

fn name_and_twin(page: &GraphicsPage, pci: &str) -> (String, bool) {
    let labels = page.labels.borrow();
    let name = labels
        .iter()
        .find(|(p, _)| p == pci)
        .map(|(_, n)| n.clone())
        .unwrap_or_else(|| "Graphics card".into());
    let twin = labels.iter().filter(|(_, n)| *n == name).count() > 1;
    (name, twin)
}

/// A card's name in lists and titles.
fn label(page: &GraphicsPage, pci: &str) -> String {
    let (name, twin) = name_and_twin(page, pci);
    gr::card_label(&name, pci, twin)
}

/// A card in a sentence (the popup, the switch row).
fn phrase(page: &GraphicsPage, pci: &str) -> String {
    let (name, twin) = name_and_twin(page, pci);
    gr::card_phrase(&name, pci, twin)
}

/// Shows what's there (read again each time the page is shown).
pub fn refresh(page: &Rc<GraphicsPage>) {
    page.filling.set(true);
    let drm = path(page, "drm", "/sys/class/drm");
    let cards = sg::cards(&drm);
    let by_slot = names(page);
    page.labels.replace(
        cards
            .iter()
            .map(|c| {
                let name = by_slot
                    .iter()
                    .find(|(s, _)| *s == c.pci)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| format!("{} graphics", gr::maker(c.vendor)));
                (c.pci.clone(), name)
            })
            .collect(),
    );
    let mesa = sg::mesa(&path(page, "opengl-driver", "/run/opengl-driver"));
    for rows in page.cards.borrow_mut().drain(..) {
        page.cards_group.remove(&rows.expander);
    }
    let mut kept = Vec::new();
    for (i, c) in cards.iter().enumerate() {
        let expander = adw::ExpanderRow::builder()
            .title(label(page, &c.pci))
            .subtitle(gr::screens_words(c))
            .use_markup(false)
            .expanded(true)
            .build();
        expander.set_widget_name(&format!("gr-card-{i}"));
        let now = adw::ActionRow::builder()
            .title("Now")
            .subtitle(gr::reading_words(&sg::reading(&drm, c)))
            .use_markup(false)
            .build();
        let drivers = adw::ActionRow::builder()
            .title("Drivers")
            .subtitle(match &mesa {
                Some(v) if c.vendor != 0x10de || c.driver != "nvidia" => {
                    format!("Mesa {v} · {}", gr::driver_words(c.vendor, &c.driver))
                }
                _ => gr::driver_words(c.vendor, &c.driver),
            })
            .use_markup(false)
            .build();
        expander.add_row(&now);
        expander.add_row(&drivers);
        if let Some(words) = c.render.as_deref().and_then(|r| video(page, r)) {
            let v = adw::ActionRow::builder()
                .title("Hardware video")
                .subtitle(words)
                .use_markup(false)
                .build();
            expander.add_row(&v);
        }
        page.cards_group.add(&expander);
        kept.push(CardRows {
            card: c.clone(),
            expander,
            now,
        });
    }
    if cards.is_empty() {
        page.cards_group
            .set_description(Some("No graphics card was found."));
    }
    page.cards.replace(kept);

    // The desktop's card (two or more cards).
    page.desktop_group.set_visible(cards.len() > 1);
    let file = sg::read_graphics(&graphics_file_path(page));
    let mut pcis = vec![None];
    let mut words = vec!["The card your screens are on".to_string()];
    for c in &cards {
        pcis.push(Some(c.pci.clone()));
        words.push(label(page, &c.pci));
    }
    let strs: Vec<&str> = words.iter().map(String::as_str).collect();
    page.choice.set_model(Some(&gtk::StringList::new(&strs)));
    let selected = file
        .pci()
        .and_then(|p| pcis.iter().position(|x| x.as_deref() == Some(p)))
        .unwrap_or(0);
    page.choice.set_selected(selected as u32);
    page.choice_pcis.replace(pcis);
    update_drawing(page, &cards, &file);

    // Gaming.
    let g = gaming_file(page);
    let steam = sg::steam_set_up(&path(page, "apps.json", "/etc/nixos/apps.json"));
    page.gamemode.set_active(g.gamemode);
    page.gamemode_launch.set_visible(g.gamemode);
    page.gamescope.set_active(g.gamescope);
    page.gamescope_launch.set_visible(g.gamescope);
    for (row, on, words) in [
        (
            &page.overlay,
            g.overlay,
            "MangoHud shows the frame rate and the card's load in games started from Steam. Shift+F12 hides it.",
        ),
        (
            &page.ge_proton,
            g.ge_proton,
            "A community build of Proton with extra fixes, to pick in a game's compatibility settings.",
        ),
        (
            &page.steam_session,
            g.steam_session,
            "A Steam Big Picture session to pick at the login screen, for a couch or a TV.",
        ),
    ] {
        row.set_active(on);
        // Off and no Steam: set up Steam first (never installs Steam itself).
        row.set_sensitive(steam || on);
        row.set_subtitle(if steam || on {
            words
        } else {
            "Set up Steam first, from the Store."
        });
    }
    page.filling.set(false);
}

/// The "Drawing with now" row, from Mango's fdinfo between two readings.
fn update_drawing(page: &GraphicsPage, cards: &[Card], file: &GraphicsFile) {
    let after = sg::mango_totals(&path(page, "proc", "/proc"));
    let before = page.totals.replace(after.clone());
    let now = gr::drawing_card(&before, &after);
    let wanted = gr::wanted(cards, file);
    page.drawing.set_subtitle(&match &now {
        Some(p) => label(page, p),
        None => "Can't tell".to_string(),
    });
    let differs = matches!((&now, wanted), (Some(n), Some(w)) if *n != w.pci);
    page.switch_cards.set_visible(differs);
    if differs && let Some(w) = wanted {
        page.drawing
            .set_title(&gr::mismatch_words(&phrase(page, &w.pci)));
    } else {
        page.drawing.set_title("Drawing with now");
    }
}

fn start_timer(page: &Rc<GraphicsPage>) {
    if let Some(id) = page.timer.borrow_mut().take() {
        id.remove();
    }
    let weak = Rc::downgrade(page);
    let id = glib::timeout_add_seconds_local(2, move || {
        let Some(p) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        tick(&p);
        glib::ControlFlow::Continue
    });
    page.timer.replace(Some(id));
}

/// The live values: each card's "Now" row and the drawing card.
pub fn tick(page: &Rc<GraphicsPage>) {
    let drm = path(page, "drm", "/sys/class/drm");
    let cards: Vec<Card> = page.cards.borrow().iter().map(|r| r.card.clone()).collect();
    for rows in page.cards.borrow().iter() {
        rows.now
            .set_subtitle(&gr::reading_words(&sg::reading(&drm, &rows.card)));
    }
    let file = sg::read_graphics(&graphics_file_path(page));
    update_drawing(page, &cards, &file);
}

/// The choice moved: ask first (GG11).
fn choice_changed(page: &Rc<GraphicsPage>) {
    let pci = page
        .choice_pcis
        .borrow()
        .get(page.choice.selected() as usize)
        .cloned()
        .flatten();
    let file = GraphicsFile {
        desktop_card: pci.map_or_else(|| "auto".to_string(), |p| format!("pci-{p}")),
    };
    ask_switch(page, file, true);
}

/// The popup (GG11): Cancel, Next time I log in, Close apps and switch.
pub fn ask_switch(page: &Rc<GraphicsPage>, file: GraphicsFile, from_choice: bool) {
    let drm = path(page, "drm", "/sys/class/drm");
    let cards = sg::cards(&drm);
    let card = gr::wanted(&cards, &file)
        .map(|c| phrase(page, &c.pci))
        .unwrap_or_else(|| "the other card".into());
    let d = adw::AlertDialog::builder()
        .heading(gr::switch_heading(&card))
        .body(gr::SWITCH_BODY)
        .build();
    d.add_response("cancel", "Cancel");
    d.add_response("later", "Next time I log in");
    d.add_response("switch", "Close apps and switch");
    d.set_response_appearance("switch", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let p = page.clone();
    d.connect_response(None, move |_, response| {
        p.dialog.replace(None);
        match response {
            "later" | "switch" => {
                if let Err(e) = sg::write_graphics(&graphics_file_path(&p), &file) {
                    say(&p, &e);
                    refresh(&p);
                    return;
                }
                if response == "switch" {
                    let r = match &p.fake {
                        Some(dir) => {
                            let _ = apps_page::append_line(
                                &dir.join("switch-calls"),
                                &file.desktop_card,
                            );
                            std::fs::read_to_string(dir.join("switch-fails"))
                                .map_or(Ok(()), |t| Err(t.trim().to_string()))
                        }
                        None => sg::switch_card("gimbal-session"),
                    };
                    match r {
                        Ok(()) => say(&p, ""),
                        Err(e) => say(&p, &e),
                    }
                } else {
                    say(&p, "");
                }
                refresh(&p);
            }
            _ => {
                if from_choice {
                    refresh(&p);
                }
            }
        }
    });
    page.dialog.replace(Some(d.clone()));
    d.present(Some(&page.root));
}

/// A gaming switch moved: the whole file through gimbald (one rebuild).
fn gaming_changed(page: &Rc<GraphicsPage>) {
    let f = GamingFile {
        version: GamingFile::VERSION,
        gamemode: page.gamemode.is_active(),
        overlay: page.overlay.is_active(),
        ge_proton: page.ge_proton.is_active(),
        gamescope: page.gamescope.is_active(),
        steam_session: page.steam_session.is_active(),
    };
    if f == gaming_file(page) {
        return;
    }
    let p = page.clone();
    apps_page::run_then(
        &page.apps,
        Job::SetGaming(f),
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
