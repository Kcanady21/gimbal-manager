// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Mouse & touchpad (gimbal-manager-prompts/M8-mouse-and-touchpad.md):
//! the touchpad's settings and its swipes, the mouse's settings, each mouse's
//! own speed and acceleration, middle-click paste, and an area to try them.
//!
//! - Every setting goes to `~/.config/mango/pointer.conf` (MT2), which Mango
//!   sources last and re-applies at once when it reloads. No password, no
//!   rebuild.
//! - The swipes are bindings: they go through `shortcuts.json` and
//!   `shortcuts.conf` like the Keyboard shortcuts page's (MT4).
//! - The sections follow the devices Mango lists, read again every two
//!   seconds while the page is shown (MT7). If the list can't be read, every
//!   section shows.
//!
//! The stand-in (`apps_page::Source::Fake`) uses its folder for
//! `mango-config.conf` (the generated config), `pointer.conf`,
//! `devices.json` (Mango's list) and the shortcuts files.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::pointer::{
    self as pt, Device, MouseRule, PointerSettings, RightClick, ScrollWith, TouchpadMode,
};
use gm_core::shortcuts::{self as sc, Changes, Combo};

use crate::apps_page::Source;
use crate::shortcuts_page;

/// Where the page reads and writes.
pub struct Paths {
    /// Mango's generated config (what the system set).
    pub main_config: PathBuf,
    /// The page's own file, sourced last.
    pub own: PathBuf,
    /// The stand-in's device list.
    pub devices: Option<PathBuf>,
}

impl Paths {
    fn of(source: &Source) -> Paths {
        match source {
            Source::System => {
                let mango = glib::user_config_dir().join("mango");
                Paths {
                    main_config: mango.join("config.conf"),
                    own: mango.join(pt::CONF_NAME),
                    devices: None,
                }
            }
            Source::Fake(dir) => Paths {
                main_config: dir.join("mango-config.conf"),
                own: dir.join(pt::CONF_NAME),
                devices: Some(dir.join("devices.json")),
            },
        }
    }
}

/// One mouse's row: its own speed and acceleration, or the Mouse settings.
pub struct MouseRow {
    pub name: String,
    pub row: adw::ExpanderRow,
    pub speed: gtk::Scale,
    pub accel: adw::SwitchRow,
}

/// One swipe's row and what its choices mean (`None`: nothing).
#[cfg_attr(not(test), allow(dead_code))]
pub struct SwipeRow {
    pub swipe: Combo,
    pub choices: Vec<Option<String>>,
    pub row: adw::ComboRow,
}

pub struct PointerPage {
    pub root: gtk::Widget,
    source: Source,
    paths: Paths,
    shortcuts: shortcuts_page::Paths,
    pub settings: RefCell<PointerSettings>,
    /// Mango's devices (`None`: couldn't be read, so every section shows).
    pub devices: RefCell<Option<Vec<Device>>>,
    pub status: gtk::Label,
    top: adw::PreferencesGroup,
    pub touchpad_group: adw::PreferencesGroup,
    pub tp_mode: adw::ComboRow,
    pub tp_speed: gtk::Scale,
    pub tap: adw::SwitchRow,
    pub tap_drag: adw::SwitchRow,
    pub drag_lock: adw::SwitchRow,
    pub tp_natural: adw::SwitchRow,
    pub tp_scroll: adw::ComboRow,
    pub tp_scroll_speed: gtk::Scale,
    pub right_click: adw::ComboRow,
    pub typing: adw::SwitchRow,
    pub gestures_group: adw::PreferencesGroup,
    pub swipes: RefCell<Vec<SwipeRow>>,
    pub mouse_group: adw::PreferencesGroup,
    pub mouse_speed: gtk::Scale,
    pub mouse_accel: adw::SwitchRow,
    pub mouse_natural: adw::SwitchRow,
    pub mouse_scroll_speed: gtk::Scale,
    pub left_handed: adw::SwitchRow,
    pub mice_group: adw::PreferencesGroup,
    pub mice: RefCell<Vec<MouseRow>>,
    pub middle_paste: adw::SwitchRow,
    pub try_label: gtk::Label,
    /// The scrolls counted in a row, by direction.
    scrolled: Cell<(i32, i32)>,
    filling: Cell<bool>,
    /// A slider's change waits a moment, so Mango reloads once.
    pending: RefCell<Option<glib::SourceId>>,
    poll: RefCell<Option<glib::SourceId>>,
}

fn combo(title: &str, words: &[&str], name: &str) -> adw::ComboRow {
    let c = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(words))
        .build();
    c.set_widget_name(name);
    c
}

fn switch(title: &str, subtitle: &str, name: &str) -> adw::SwitchRow {
    let s = adw::SwitchRow::builder().title(title).build();
    if !subtitle.is_empty() {
        s.set_subtitle(subtitle);
    }
    s.set_widget_name(name);
    s
}

/// A speed slider: slower to faster, Mango's -1 to 1.
fn speed_slider(name: &str) -> gtk::Scale {
    let (lo, hi) = pt::SPEED_RANGE;
    let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, lo, hi, 0.05);
    s.add_mark(lo, gtk::PositionType::Bottom, Some("Slower"));
    s.add_mark(0.0, gtk::PositionType::Bottom, Some("Usual"));
    s.add_mark(hi, gtk::PositionType::Bottom, Some("Faster"));
    finish_slider(s, name)
}

/// A scroll speed slider: Mango's factor, shown as "1.0×".
fn scroll_slider(name: &str) -> gtk::Scale {
    let (lo, hi) = pt::SCROLL_RANGE;
    let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, lo, hi, 0.1);
    s.set_draw_value(true);
    s.set_value_pos(gtk::PositionType::Right);
    s.set_format_value_func(|_, v| format!("{v:.1}×"));
    s.add_mark(1.0, gtk::PositionType::Bottom, None);
    finish_slider(s, name)
}

fn finish_slider(s: gtk::Scale, name: &str) -> gtk::Scale {
    s.set_hexpand(true);
    s.set_width_request(260);
    s.set_valign(gtk::Align::Center);
    s.set_widget_name(name);
    wheel_scrolls_the_page(&s);
    s
}

/// The wheel over a slider that hasn't been clicked or tabbed to scrolls
/// the page instead (seen in the build VM: scrolling down this page moved
/// a mouse's speed under the pointer).
pub(crate) fn wheel_scrolls_the_page(s: &gtk::Scale) {
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    let scale = s.clone();
    wheel.connect_scroll(move |e, _, dy| {
        if scale.has_focus() {
            return glib::Propagation::Proceed;
        }
        if let Some(sw) = scale
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_then(|w| w.downcast::<gtk::ScrolledWindow>().ok())
        {
            let adj = sw.vadjustment();
            // As GTK's own scrolled window does: a wheel step is the page
            // size to the power 2/3; a touchpad's delta is in pixels.
            let step = if e.unit() == gtk::gdk::ScrollUnit::Wheel {
                adj.page_size().powf(2.0 / 3.0)
            } else {
                1.0
            };
            adj.set_value(adj.value() + dy * step);
        }
        glib::Propagation::Stop
    });
    s.add_controller(wheel);
}

fn slider_row(title: &str, scale: &gtk::Scale) -> adw::ActionRow {
    let r = adw::ActionRow::builder().title(title).build();
    r.add_suffix(scale);
    r
}

pub fn build(source: &Source) -> Rc<PointerPage> {
    let prefs = adw::PreferencesPage::new();

    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    status.set_widget_name("pt-status");
    let top = adw::PreferencesGroup::new();
    top.add(&status);
    top.set_visible(false);

    // The touchpad (MT1).
    let touchpad_group = adw::PreferencesGroup::builder().title("Touchpad").build();
    let modes: Vec<&str> = TouchpadMode::ALL.iter().map(|m| m.words()).collect();
    let tp_mode = combo("Touchpad", &modes, "pt-touchpad");
    let tp_speed = speed_slider("pt-tp-speed");
    let tap = switch("Tap to click", "", "pt-tap");
    let tap_drag = switch(
        "Tap and drag",
        "Tap, then touch again and move to drag",
        "pt-tap-drag",
    );
    let drag_lock = switch(
        "Keep dragging after lifting your finger",
        "Tap again to let go",
        "pt-drag-lock",
    );
    let tp_natural = switch(
        "Natural scrolling",
        "The page moves with your fingers",
        "pt-tp-natural",
    );
    let scrolls: Vec<&str> = ScrollWith::ALL.iter().map(|m| m.words()).collect();
    let tp_scroll = combo("Scroll with", &scrolls, "pt-tp-scroll");
    let tp_scroll_speed = scroll_slider("pt-tp-scroll-speed");
    let rights: Vec<&str> = RightClick::ALL.iter().map(|m| m.words()).collect();
    let right_click = combo("Right-click", &rights, "pt-right-click");
    let typing = switch("Off while typing", "", "pt-typing");
    touchpad_group.add(&tp_mode);
    touchpad_group.add(&slider_row("Speed", &tp_speed));
    touchpad_group.add(&tap);
    touchpad_group.add(&tap_drag);
    touchpad_group.add(&drag_lock);
    touchpad_group.add(&tp_natural);
    touchpad_group.add(&tp_scroll);
    touchpad_group.add(&slider_row("Scroll speed", &tp_scroll_speed));
    touchpad_group.add(&right_click);
    touchpad_group.add(&typing);

    // The swipes (MT4).
    let gestures_group = adw::PreferencesGroup::builder()
        .title("Touchpad swipes")
        .description("What swiping with three or four fingers does.")
        .build();

    // The mouse (MT1).
    let mouse_group = adw::PreferencesGroup::builder().title("Mouse").build();
    let mouse_speed = speed_slider("pt-mouse-speed");
    let mouse_accel = switch(
        "Pointer acceleration",
        "Faster moves go further. Off is often better for games.",
        "pt-mouse-accel",
    );
    let mouse_natural = switch(
        "Natural scrolling",
        "The page moves the way the wheel turns",
        "pt-mouse-natural",
    );
    let mouse_scroll_speed = scroll_slider("pt-mouse-scroll-speed");
    let left_handed = switch(
        "Left-handed",
        "Swap the left and right buttons (the touchpad's too)",
        "pt-left-handed",
    );
    mouse_group.add(&slider_row("Speed", &mouse_speed));
    mouse_group.add(&mouse_accel);
    mouse_group.add(&mouse_natural);
    mouse_group.add(&slider_row("Scroll speed", &mouse_scroll_speed));
    mouse_group.add(&left_handed);

    // Each mouse (MT3).
    let mice_group = adw::PreferencesGroup::builder()
        .title("Each mouse")
        .description(
            "A mouse can have its own speed and acceleration, or follow the Mouse settings above.",
        )
        .build();

    // Middle click (MT1).
    let paste_group = adw::PreferencesGroup::new();
    let middle_paste = switch(
        "Middle click pastes",
        "Select text, then middle-click to paste it. Apps opened before turning it back on need a restart.",
        "pt-middle-paste",
    );
    paste_group.add(&middle_paste);

    // Try it (MT1).
    let try_group = adw::PreferencesGroup::builder().title("Try it").build();
    let try_label = gtk::Label::builder()
        .label("Click, double-click, right-click or scroll here")
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    try_label.set_widget_name("pt-try-label");
    try_label.add_css_class("title-4");
    let area = gtk::Box::builder()
        .height_request(140)
        .halign(gtk::Align::Fill)
        .valign(gtk::Align::Fill)
        .build();
    try_label.set_hexpand(true);
    try_label.set_vexpand(true);
    area.append(&try_label);
    area.add_css_class("card");
    area.set_widget_name("pt-try");
    try_group.add(&area);

    prefs.add(&top);
    prefs.add(&touchpad_group);
    prefs.add(&gestures_group);
    prefs.add(&mouse_group);
    prefs.add(&mice_group);
    prefs.add(&paste_group);
    prefs.add(&try_group);

    let page = Rc::new(PointerPage {
        root: prefs.clone().upcast(),
        source: source.clone(),
        paths: Paths::of(source),
        shortcuts: shortcuts_page::Paths::of(source),
        settings: RefCell::new(PointerSettings::default()),
        devices: RefCell::default(),
        status,
        top,
        touchpad_group,
        tp_mode,
        tp_speed,
        tap,
        tap_drag,
        drag_lock,
        tp_natural,
        tp_scroll,
        tp_scroll_speed,
        right_click,
        typing,
        gestures_group,
        swipes: RefCell::default(),
        mouse_group,
        mouse_speed,
        mouse_accel,
        mouse_natural,
        mouse_scroll_speed,
        left_handed,
        mice_group,
        mice: RefCell::default(),
        middle_paste,
        try_label,
        scrolled: Cell::new((0, 0)),
        filling: Cell::new(false),
        pending: RefCell::default(),
        poll: RefCell::default(),
    });
    connect(&page, &area);
    page
}

fn connect(page: &Rc<PointerPage>, area: &gtk::Box) {
    let p = page.clone();
    page.tp_mode.connect_selected_notify(move |c| {
        let v = TouchpadMode::ALL[c.selected() as usize % TouchpadMode::ALL.len()];
        change(&p, |s| s.touchpad = v);
    });
    let p = page.clone();
    page.tp_speed.connect_value_changed(move |sc| {
        let v = sc.value();
        change_later(&p, move |s| s.tp_speed = v);
    });
    let p = page.clone();
    page.tap.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.tap = on);
    });
    let p = page.clone();
    page.tap_drag.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.tap_drag = on);
    });
    let p = page.clone();
    page.drag_lock.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.drag_lock = on);
    });
    let p = page.clone();
    page.tp_natural.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.tp_natural = on);
    });
    let p = page.clone();
    page.tp_scroll.connect_selected_notify(move |c| {
        let v = ScrollWith::ALL[c.selected() as usize % ScrollWith::ALL.len()];
        change(&p, |s| s.tp_scroll = v);
    });
    let p = page.clone();
    page.tp_scroll_speed.connect_value_changed(move |sc| {
        let v = sc.value();
        change_later(&p, move |s| s.tp_scroll_speed = v);
    });
    let p = page.clone();
    page.right_click.connect_selected_notify(move |c| {
        let v = RightClick::ALL[c.selected() as usize % RightClick::ALL.len()];
        change(&p, |s| s.right_click = v);
    });
    let p = page.clone();
    page.typing.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.off_while_typing = on);
    });
    let p = page.clone();
    page.mouse_speed.connect_value_changed(move |sc| {
        let v = sc.value();
        change_later(&p, move |s| s.mouse_speed = v);
    });
    let p = page.clone();
    page.mouse_accel.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.mouse_accel = on);
    });
    let p = page.clone();
    page.mouse_natural.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.mouse_natural = on);
    });
    let p = page.clone();
    page.mouse_scroll_speed.connect_value_changed(move |sc| {
        let v = sc.value();
        change_later(&p, move |s| s.mouse_scroll_speed = v);
    });
    let p = page.clone();
    page.left_handed.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.left_handed = on);
    });
    let p = page.clone();
    page.middle_paste.connect_active_notify(move |r| {
        let on = r.is_active();
        change(&p, |s| s.middle_paste = on);
    });

    // Try it: what the area got, in words.
    let click = gtk::GestureClick::new();
    click.set_button(0);
    let p = page.clone();
    click.connect_pressed(move |g, n, _, _| {
        tried_click(&p, g.current_button(), n);
    });
    area.add_controller(click);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    let p = page.clone();
    scroll.connect_scroll(move |e, dx, dy| {
        tried_scroll(&p, dx, dy, e.unit() == gtk::gdk::ScrollUnit::Wheel);
        glib::Propagation::Stop
    });
    area.add_controller(scroll);

    let p = page.clone();
    page.root.connect_map(move |_| shown(&p));
    let p = page.clone();
    page.root.connect_unmap(move |_| {
        if let Some(id) = p.poll.take() {
            id.remove();
        }
        flush(&p);
    });
}

/// Shown: read the files and the devices again, and keep reading the
/// devices while shown (MT7).
fn shown(page: &Rc<PointerPage>) {
    load(page);
    refresh_devices(page);
    if matches!(page.source, Source::System) && page.poll.borrow().is_none() {
        let weak = Rc::downgrade(page);
        let id = glib::timeout_add_local(std::time::Duration::from_secs(2), move || {
            match weak.upgrade() {
                Some(p) => {
                    refresh_devices(&p);
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            }
        });
        page.poll.replace(Some(id));
    }
}

/// Reads `pointer.conf` over the main config, and the swipes.
pub fn load(page: &Rc<PointerPage>) {
    let main = std::fs::read_to_string(&page.paths.main_config).ok();
    let own = std::fs::read_to_string(&page.paths.own).ok();
    page.settings
        .replace(PointerSettings::from_files(main.as_deref(), own.as_deref()));
    fill(page);
    fill_swipes(page);
}

/// Mango's device list again: the stand-in's file, or `mmsg`.
pub fn refresh_devices(page: &Rc<PointerPage>) {
    match &page.paths.devices {
        Some(path) => {
            let json = std::fs::read_to_string(path).ok();
            set_devices(page, json.as_deref());
        }
        None => {
            let weak = Rc::downgrade(page);
            glib::spawn_future_local(async move {
                let json = gm_system::pointer::devices().await;
                if let Some(p) = weak.upgrade() {
                    set_devices(&p, json.as_deref());
                }
            });
        }
    }
}

/// The devices changed (or were read the first time): the sections follow.
pub fn set_devices(page: &Rc<PointerPage>, json: Option<&str>) {
    let devices = json.map(pt::parse_devices);
    if *page.devices.borrow() == devices {
        return;
    }
    page.devices.replace(devices);
    show_sections(page);
}

fn show_sections(page: &Rc<PointerPage>) {
    let devices = page.devices.borrow().clone();
    let (touchpad, mice): (bool, Vec<Device>) = match &devices {
        None => (true, Vec::new()),
        Some(d) => (
            d.iter().any(Device::is_touchpad),
            pt::mice(d).into_iter().cloned().collect(),
        ),
    };
    let any_mouse = devices.is_none() || !mice.is_empty();
    page.touchpad_group.set_visible(touchpad);
    page.gestures_group
        .set_visible(touchpad && !page.swipes.borrow().is_empty());
    page.mouse_group.set_visible(any_mouse);
    let names: Vec<String> = mice.iter().map(|m| m.name.clone()).collect();
    let same = page.mice.borrow().iter().map(|m| &m.name).eq(names.iter());
    if !same {
        fill_mice(page, &names);
    }
    page.mice_group.set_visible(!names.is_empty());
    if devices
        .as_ref()
        .is_some_and(|d| !touchpad && mice.is_empty() && !d.is_empty())
    {
        say(page, "No mouse or touchpad is connected.");
    } else {
        say(page, "");
    }
}

fn say(page: &PointerPage, text: &str) {
    page.status.set_label(text);
    page.top.set_visible(!text.is_empty());
}

fn at<T: PartialEq>(all: &[T], v: T) -> u32 {
    all.iter().position(|x| *x == v).unwrap_or(0) as u32
}

/// Sets every widget from the settings.
fn fill(page: &Rc<PointerPage>) {
    page.filling.set(true);
    let s = page.settings.borrow().clone();
    page.tp_mode
        .set_selected(at(&TouchpadMode::ALL, s.touchpad));
    page.tp_speed.set_value(s.tp_speed);
    page.tap.set_active(s.tap);
    page.tap_drag.set_active(s.tap_drag);
    page.drag_lock.set_active(s.drag_lock);
    page.drag_lock.set_sensitive(s.tap_drag);
    page.tp_natural.set_active(s.tp_natural);
    page.tp_scroll
        .set_selected(at(&ScrollWith::ALL, s.tp_scroll));
    page.tp_scroll_speed.set_value(s.tp_scroll_speed);
    page.right_click
        .set_selected(at(&RightClick::ALL, s.right_click));
    page.typing.set_active(s.off_while_typing);
    page.mouse_speed.set_value(s.mouse_speed);
    page.mouse_accel.set_active(s.mouse_accel);
    page.mouse_natural.set_active(s.mouse_natural);
    page.mouse_scroll_speed.set_value(s.mouse_scroll_speed);
    page.left_handed.set_active(s.left_handed);
    page.middle_paste.set_active(s.middle_paste);
    for m in page.mice.borrow().iter() {
        fill_mouse(m, s.rule(&m.name));
    }
    page.filling.set(false);
}

fn fill_mouse(m: &MouseRow, rule: Option<&MouseRule>) {
    m.row.set_enable_expansion(rule.is_some());
    m.row.set_subtitle(if rule.is_some() {
        "Its own speed and acceleration"
    } else {
        "Follows the Mouse settings"
    });
    if let Some(r) = rule {
        m.speed.set_value(r.speed);
        m.accel.set_active(r.accel);
    }
}

/// One row per mouse connected now.
fn fill_mice(page: &Rc<PointerPage>, names: &[String]) {
    for m in page.mice.take() {
        page.mice_group.remove(&m.row);
    }
    let mut rows = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let row = adw::ExpanderRow::builder()
            .title(pt::mouse_words(name))
            .show_enable_switch(true)
            .build();
        row.set_title_selectable(false);
        row.set_widget_name(&format!("pt-mouse-{i}"));
        let speed = speed_slider(&format!("pt-mouse-{i}-speed"));
        row.add_row(&slider_row("Speed", &speed));
        let accel = switch("Pointer acceleration", "", &format!("pt-mouse-{i}-accel"));
        row.add_row(&accel);
        page.mice_group.add(&row);
        let n = name.clone();
        let p = page.clone();
        row.connect_enable_expansion_notify(move |r| {
            let on = r.enables_expansion();
            let n = n.clone();
            change(&p, move |s| {
                s.mice.retain(|m| m.name != n);
                if on {
                    s.mice.push(MouseRule {
                        name: n,
                        speed: s.mouse_speed,
                        accel: s.mouse_accel,
                    });
                }
            });
        });
        let (n, p) = (name.clone(), page.clone());
        speed.connect_value_changed(move |sc| {
            let (v, n) = (sc.value(), n.clone());
            change_later(&p, move |s| {
                if let Some(m) = s.mice.iter_mut().find(|m| m.name == n) {
                    m.speed = v;
                }
            });
        });
        let (n, p) = (name.clone(), page.clone());
        accel.connect_active_notify(move |a| {
            let (on, n) = (a.is_active(), n.clone());
            change(&p, move |s| {
                if let Some(m) = s.mice.iter_mut().find(|m| m.name == n) {
                    m.accel = on;
                }
            });
        });
        rows.push(MouseRow {
            name: name.clone(),
            row,
            speed,
            accel,
        });
    }
    page.mice.replace(rows);
    fill(page);
}

/// The swipes from Gimbal's defaults and the user's changes (MT4).
fn fill_swipes(page: &Rc<PointerPage>) {
    for s in page.swipes.take() {
        page.gestures_group.remove(&s.row);
    }
    let defaults = std::fs::read_to_string(&page.shortcuts.defaults).unwrap_or_default();
    let changes = shortcut_changes(page);
    let mut rows = Vec::new();
    for (swipe, now) in sc::gestures(&defaults, &changes) {
        let mut choices: Vec<Option<String>> = vec![None];
        choices.extend(sc::GESTURE_ACTIONS.iter().map(|a| Some(a.to_string())));
        if !choices.contains(&now) {
            choices.push(now.clone());
        }
        let words: Vec<String> = choices
            .iter()
            .map(|c| match c {
                None => "Nothing".to_string(),
                Some(a) => sc::describe(a).0,
            })
            .collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let row = combo(
            &sc::gesture_words(&swipe),
            &words,
            &format!("pt-swipe-{}", swipe.key.replace(' ', "-")),
        );
        page.filling.set(true);
        row.set_selected(choices.iter().position(|c| *c == now).unwrap_or(0) as u32);
        page.filling.set(false);
        let p = page.clone();
        let (sw, ch) = (swipe.clone(), choices.clone());
        row.connect_selected_notify(move |c| {
            if p.filling.get() {
                return;
            }
            let action = ch.get(c.selected() as usize).cloned().flatten();
            set_swipe(&p, &sw, action.as_deref());
        });
        page.gestures_group.add(&row);
        rows.push(SwipeRow {
            swipe,
            choices,
            row,
        });
    }
    page.swipes.replace(rows);
    show_sections(page);
}

fn shortcut_changes(page: &PointerPage) -> Changes {
    Changes::parse(
        std::fs::read_to_string(&page.shortcuts.changes)
            .ok()
            .as_deref(),
    )
}

/// A swipe now does `action` (`None`: nothing).
pub fn set_swipe(page: &Rc<PointerPage>, swipe: &Combo, action: Option<&str>) {
    let defaults = std::fs::read_to_string(&page.shortcuts.defaults).unwrap_or_default();
    let mut c = shortcut_changes(page);
    c.set_gesture(&defaults, swipe, action);
    if let Err(e) = shortcuts_page::write_changes(&page.shortcuts, &c) {
        say(page, &e);
    }
}

fn save(page: &PointerPage) -> Result<(), String> {
    let text = page.settings.borrow().to_conf();
    gm_system::pointer::write_conf(&page.paths.own, &text)
}

/// A change made on the page: saved at once.
fn change(page: &Rc<PointerPage>, f: impl FnOnce(&mut PointerSettings)) {
    if page.filling.get() {
        return;
    }
    let before = page.settings.borrow().clone();
    let mut after = before.clone();
    f(&mut after);
    if after == before {
        return;
    }
    page.settings.replace(after);
    if let Some(id) = page.pending.take() {
        id.remove();
    }
    if let Err(e) = save(page) {
        page.settings.replace(before);
        say(page, &e);
    }
    fill(page);
}

/// A slider's change, saved once it rests for a moment.
fn change_later(page: &Rc<PointerPage>, f: impl FnOnce(&mut PointerSettings) + 'static) {
    if page.filling.get() {
        return;
    }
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
                say(&p, &e);
            }
        }
    });
    page.pending.replace(Some(id));
}

/// Writes any slider change that's still waiting (leaving the page, and
/// the tests).
pub fn flush(page: &PointerPage) {
    if let Some(id) = page.pending.take() {
        id.remove();
        if let Err(e) = save(page) {
            say(page, &e);
        }
    }
}

/// Try it: a click in words.
pub fn tried_click(page: &PointerPage, button: u32, presses: i32) {
    page.scrolled.set((0, 0));
    let which = match button {
        1 => "Left",
        2 => "Middle",
        3 => "Right",
        8 => "Back button",
        9 => "Forward button",
        _ => "Button",
    };
    let text = match (which, presses) {
        ("Left", 2) => "Double click".to_string(),
        ("Left", 3) => "Triple click".to_string(),
        (w, 1) if button <= 3 => format!("{w} click"),
        (w, 1) => w.to_string(),
        (w, n) => format!("{w} × {n}"),
    };
    page.try_label.set_label(&text);
}

/// Try it: a scroll in words, counted while it goes the same way ("Scrolled
/// down 3"). A touchpad's smooth scroll has no steps to count.
pub fn tried_scroll(page: &PointerPage, dx: f64, dy: f64, steps: bool) {
    let (dir, sign) = if dy.abs() >= dx.abs() {
        (
            if dy < 0.0 { "up" } else { "down" },
            (0, dy.signum() as i32),
        )
    } else {
        (
            if dx < 0.0 { "left" } else { "right" },
            (dx.signum() as i32, 0),
        )
    };
    if !steps {
        page.scrolled.set((0, 0));
        page.try_label.set_label(&format!("Scrolled {dir}"));
        return;
    }
    let (sx, sy) = page.scrolled.get();
    let same = (sign.0 != 0 && sx.signum() == sign.0) || (sign.1 != 0 && sy.signum() == sign.1);
    let next = if same {
        (sx + sign.0, sy + sign.1)
    } else {
        sign
    };
    page.scrolled.set(next);
    let n = next.0.abs().max(next.1.abs());
    page.try_label.set_label(&format!("Scrolled {dir} {n}"));
}
