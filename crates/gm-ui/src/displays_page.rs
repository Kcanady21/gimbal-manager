// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Displays (M2): the arrangement (drag, snap), each screen's
//! settings, More options (variable refresh rate, mirroring, custom
//! resolutions), Identify, and
//! Apply with "Keep these display settings?" that goes back by itself after
//! 15 seconds. Only Keep saves (`~/.config/mango/monitors.conf`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gm_core::displays::{self, CustomResolution, CustomResolutions, Mirror, Rect, Screen};
use gm_system::displays::{Displays, Paths};

/// What the page talks to.
#[derive(Clone)]
pub enum Source {
    /// The desktop, if it offers output management (DS11), and the user's
    /// own files.
    Desktop,
    /// A stand-in (tests, `GIMBAL_MANAGER_FAKE_APPS`), saving under a
    /// scratch folder.
    Fake(Displays, Paths),
    /// A desktop without output management (DS11), for the tests.
    #[cfg_attr(not(test), allow(dead_code))]
    Unsupported,
}

/// The stand-in's screens: a laptop panel and a monitor to its right.
pub fn fake_screens() -> Vec<Screen> {
    use gm_core::displays::Mode;
    let m = |width, height, refresh_mhz, preferred| Mode {
        width,
        height,
        refresh_mhz,
        preferred,
    };
    let mut laptop = Screen::new("eDP-1");
    laptop.make = "BOE".into();
    laptop.model = "NE135FBM-N41".into();
    laptop.modes = vec![m(2256, 1504, 59999, true), m(1920, 1280, 59999, false)];
    laptop.current = Some((2256, 1504, 59999));
    laptop.scale = 1.5;
    let mut lg = Screen::new("DP-1");
    lg.make = "LG Electronics".into();
    lg.model = "LG ULTRAGEAR".into();
    lg.serial = "123".into();
    lg.modes = vec![
        m(2560, 1440, 143_856, true),
        m(2560, 1440, 59951, false),
        m(1920, 1080, 60000, false),
    ];
    lg.current = Some((2560, 1440, 143_856));
    lg.x = 1504;
    lg.vrr_supported = true;
    vec![laptop, lg]
}

pub struct DisplaysPage {
    pub root: gtk::Widget,
    pub displays: Option<Displays>,
    pub paths: Paths,
    /// The layout being edited.
    pub wanted: RefCell<Vec<Screen>>,
    /// The screen whose settings show (its connector).
    pub selected: RefCell<String>,
    pub arrangement: adw::PreferencesGroup,
    pub area: gtk::DrawingArea,
    pub picker: adw::ComboRow,
    pub on: adw::SwitchRow,
    pub resolution: adw::ComboRow,
    pub refresh: adw::ComboRow,
    pub scale: adw::ComboRow,
    pub rotation: adw::ComboRow,
    pub more: adw::ExpanderRow,
    pub vrr: adw::SwitchRow,
    pub mirror: adw::ComboRow,
    /// "Custom resolutions"' Add… button; the added ones follow its row.
    pub custom_add: gtk::Button,
    /// The rows for the selected screen's custom resolutions.
    pub custom_rows: RefCell<Vec<(CustomResolution, adw::ActionRow)>>,
    /// custom-resolutions.json as read.
    pub custom: RefCell<CustomResolutions>,
    /// The open "Add a custom resolution" dialog, for the tests.
    pub custom_dialog: RefCell<Option<adw::AlertDialog>>,
    pub identify: gtk::Button,
    pub apply: gtk::Button,
    pub status: gtk::Label,
    /// The open "Keep these display settings?" question, for the tests.
    pub keep: RefCell<Option<adw::AlertDialog>>,
    /// How long the question waits before going back (tests shorten it).
    pub keep_seconds: Cell<u32>,
    // The choices behind each combo row, in order.
    res_choices: RefCell<Vec<(i32, i32)>>,
    rate_choices: RefCell<Vec<i32>>,
    scale_choices: RefCell<Vec<f64>>,
    mirror_choices: RefCell<Vec<Option<String>>>,
    /// Filling the rows: their change handlers do nothing.
    filling: Cell<bool>,
    /// A screen being dragged: its index, where it started, its offset.
    drag: Cell<Option<(usize, i32, i32)>>,
    /// The arrangement's drawing scale and origin, from the last draw.
    pub view: Cell<(f64, f64, f64, i32, i32)>,
    /// How many times the arrangement was drawn, for the tests.
    pub draws: Cell<u32>,
    dirty: Cell<bool>,
}

fn combo(title: &str) -> adw::ComboRow {
    adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&[]))
        .build()
}

/// Sets a row's choices and selection. The model is replaced only when the
/// choices changed: a new model makes the row report a selection change
/// later, after the page finished filling (found by the UI tests: the page
/// refilled itself forever).
fn set_items(row: &adw::ComboRow, items: &[String], selected: usize) {
    let same = row.model().is_some_and(|m| {
        m.n_items() as usize == items.len()
            && items.iter().enumerate().all(|(i, l)| {
                m.item(i as u32)
                    .and_downcast::<gtk::StringObject>()
                    .is_some_and(|o| o.string() == *l)
            })
    });
    if !same {
        let refs: Vec<&str> = items.iter().map(String::as_str).collect();
        row.set_model(Some(&gtk::StringList::new(&refs)));
    }
    let want = selected.min(items.len().saturating_sub(1)) as u32;
    if row.selected() != want {
        row.set_selected(want);
    }
}

pub fn build(source: Source) -> Rc<DisplaysPage> {
    let (displays, paths) = match source {
        Source::Desktop => (Displays::connect(), Paths::of_user()),
        Source::Fake(d, p) => (Some(d), p),
        Source::Unsupported => (None, Paths::under(&std::env::temp_dir())),
    };

    let area = gtk::DrawingArea::builder()
        .content_height(220)
        .hexpand(true)
        .build();
    area.set_widget_name("displays-arrangement");
    let identify = gtk::Button::builder()
        .label("Identify")
        .halign(gtk::Align::End)
        .margin_top(6)
        .build();
    let frame = gtk::Frame::builder().child(&area).build();
    let arrangement_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    arrangement_box.append(&frame);
    arrangement_box.append(&identify);
    let arrangement = adw::PreferencesGroup::builder()
        .title("Arrangement")
        .description("Drag the screens to match your desk.")
        .build();
    arrangement.add(&arrangement_box);

    let picker = combo("Screen");
    let on = adw::SwitchRow::builder().title("Use this screen").build();
    let resolution = combo("Resolution");
    let refresh = combo("Refresh rate");
    let scale = combo("Scale");
    let rotation = combo("Rotation");
    let vrr = adw::SwitchRow::builder()
        .title("Variable refresh rate")
        .subtitle(
            "Can cause flicker or freezes on some screens. If the screen goes black, it \
             switches back in 15 seconds.",
        )
        .build();
    let mirror = combo("Show the same picture on");
    let custom_add = gtk::Button::builder()
        .label("Add…")
        .valign(gtk::Align::Center)
        .build();
    custom_add.set_widget_name("displays-custom-add");
    let custom_row = adw::ActionRow::builder()
        .title("Custom resolutions")
        .subtitle(
            "Add a resolution this screen doesn't list. If the screen can't show it, it \
             switches back in 15 seconds.",
        )
        .build();
    custom_row.add_suffix(&custom_add);
    let more = adw::ExpanderRow::builder().title("More options").build();
    more.add_row(&vrr);
    more.add_row(&mirror);
    more.add_row(&custom_row);
    let screen_group = adw::PreferencesGroup::builder().title("Screen").build();
    for r in [
        picker.upcast_ref::<gtk::Widget>(),
        on.upcast_ref(),
        resolution.upcast_ref(),
        refresh.upcast_ref(),
        scale.upcast_ref(),
        rotation.upcast_ref(),
        more.upcast_ref(),
    ] {
        screen_group.add(r);
    }

    let prefs = adw::PreferencesPage::new();
    prefs.add(&arrangement);
    prefs.add(&screen_group);

    let status = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .wrap(true)
        .css_classes(["dim-label"])
        .build();
    let apply = gtk::Button::builder()
        .label("Apply")
        .css_classes(["suggested-action", "pill"])
        .sensitive(false)
        .build();
    let bottom = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .margin_start(24)
        .margin_end(24)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    bottom.append(&status);
    bottom.append(&apply);

    let root: gtk::Widget = if displays.is_some() {
        let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
        prefs.set_vexpand(true);
        b.append(&prefs);
        b.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        b.append(&bottom);
        b.upcast()
    } else {
        adw::StatusPage::builder()
            .icon_name("video-display-symbolic")
            .title("Gimbal can't change displays on this desktop")
            .build()
            .upcast()
    };

    let page = Rc::new(DisplaysPage {
        root,
        displays,
        paths,
        wanted: RefCell::default(),
        selected: RefCell::default(),
        arrangement,
        area,
        picker,
        on,
        resolution,
        refresh,
        scale,
        rotation,
        more,
        vrr,
        mirror,
        custom_add,
        custom_rows: RefCell::default(),
        custom: RefCell::default(),
        custom_dialog: RefCell::default(),
        identify,
        apply,
        status,
        keep: RefCell::default(),
        keep_seconds: Cell::new(15),
        res_choices: RefCell::default(),
        rate_choices: RefCell::default(),
        scale_choices: RefCell::default(),
        mirror_choices: RefCell::default(),
        filling: Cell::new(false),
        drag: Cell::new(None),
        view: Cell::new((1.0, 0.0, 0.0, 0, 0)),
        draws: Cell::new(0),
        dirty: Cell::new(false),
    });
    let Some(displays) = page.displays.clone() else {
        return page;
    };
    wire(&page);
    reload(&page);
    // The desktop's own changes (a screen plugged in or out, DS8).
    let weak = Rc::downgrade(&page);
    displays.on_change(move || {
        if let Some(p) = weak.upgrade() {
            changed_elsewhere(&p);
        }
    });
    page
}

/// The desktop's layout, as it is now, into the page.
pub fn reload(page: &Rc<DisplaysPage>) {
    let Some(d) = &page.displays else {
        return;
    };
    let mut screens = d.screens();
    displays::normalize(&mut screens);
    // The resolutions the person added are offered with the screen's own.
    let custom = gm_system::displays::custom_resolutions(&page.paths);
    let all = screens.clone();
    for s in screens.iter_mut() {
        s.modes = displays::with_custom(&s.modes, &custom.for_screen(s, &all));
    }
    page.custom.replace(custom);
    // Listed as they sit on the desk, left to right (screens that are off
    // last), not in the desktop's own order.
    screens.sort_by_key(|s| (!s.enabled, s.x, s.y));
    let keep = page.selected.borrow().clone();
    let selected = screens
        .iter()
        .find(|s| s.connector == keep)
        .or_else(|| screens.iter().find(|s| s.enabled && s.is_builtin()))
        .or_else(|| screens.iter().find(|s| s.enabled))
        .or(screens.first())
        .map(|s| s.connector.clone())
        .unwrap_or_default();
    page.wanted.replace(screens);
    page.selected.replace(selected);
    page.dirty.set(false);
    page.apply.set_sensitive(false);
    fill(page);
}

fn changed_elsewhere(page: &Rc<DisplaysPage>) {
    // While "Keep these settings?" is open, the change is ours.
    if page.keep.borrow().is_some() {
        return;
    }
    let Some(d) = &page.displays else {
        return;
    };
    let mut now: Vec<String> = d.screens().into_iter().map(|s| s.connector).collect();
    let mut had: Vec<String> = page
        .wanted
        .borrow()
        .iter()
        .map(|s| s.connector.clone())
        .collect();
    now.sort();
    had.sort();
    if page.dirty.get() && now == had {
        // The same screens: the user's unapplied changes stay.
        return;
    }
    if page.dirty.get() {
        page.status
            .set_label("The screens changed, so your changes were undone.");
    }
    reload(page);
}

fn selected_index(page: &DisplaysPage) -> Option<usize> {
    let sel = page.selected.borrow();
    page.wanted
        .borrow()
        .iter()
        .position(|s| s.connector == *sel)
}

/// Shows the selected screen's settings and redraws.
fn fill(page: &Rc<DisplaysPage>) {
    page.filling.set(true);
    let all = page.wanted.borrow().clone();
    let several = all.len() > 1;
    // DS2: one screen alone has no arrangement.
    page.arrangement.set_visible(several);
    page.picker.set_visible(several);
    let names: Vec<String> = all.iter().map(|s| s.name(&all)).collect();
    let idx = selected_index(page).unwrap_or(0);
    set_items(&page.picker, &names, idx);
    if let Some(s) = all.get(idx) {
        page.on.set_active(s.enabled);
        let may_turn_off = displays::can_turn_off(&all, &s.connector);
        page.on.set_sensitive(!s.enabled || may_turn_off);
        page.on.set_subtitle(if s.enabled && !may_turn_off {
            "The only screen that's on"
        } else {
            ""
        });
        for r in [&page.resolution, &page.refresh, &page.scale, &page.rotation] {
            r.set_sensitive(s.enabled);
        }
        // Resolution.
        let res = displays::resolutions(&s.modes);
        let (cw, ch, cr) = s.current.unwrap_or((0, 0, 0));
        let customs = page.custom.borrow().for_screen(s, &all);
        let labels: Vec<String> = res
            .iter()
            .map(|(w, h, p)| {
                if *p {
                    format!("{w} × {h} (recommended)")
                } else if customs.iter().any(|c| c.width == *w && c.height == *h) {
                    format!("{w} × {h} (custom)")
                } else {
                    format!("{w} × {h}")
                }
            })
            .collect();
        let ri = res.iter().position(|r| r.0 == cw && r.1 == ch).unwrap_or(0);
        set_items(&page.resolution, &labels, ri);
        page.res_choices
            .replace(res.iter().map(|r| (r.0, r.1)).collect());
        // Refresh rate for it.
        let rates = displays::refresh_rates(&s.modes, cw, ch);
        let labels: Vec<String> = rates
            .iter()
            .map(|m| displays::hz_label(m.refresh_mhz))
            .collect();
        let rti = rates
            .iter()
            .position(|m| (m.refresh_mhz - cr).abs() < 10)
            .unwrap_or(0);
        set_items(&page.refresh, &labels, rti);
        page.refresh
            .set_visible(rates.len() > 1 || rates.iter().any(|m| m.refresh_mhz > 0));
        page.rate_choices
            .replace(rates.iter().map(|m| m.refresh_mhz).collect());
        // Scale.
        let scales = displays::scale_choices(s.scale);
        let labels: Vec<String> = scales.iter().map(|v| displays::scale_label(*v)).collect();
        let si = scales
            .iter()
            .position(|v| (v - s.scale).abs() < 0.001)
            .unwrap_or(0);
        set_items(&page.scale, &labels, si);
        page.scale_choices.replace(scales);
        // Rotation.
        let labels: Vec<String> = displays::ROTATIONS
            .iter()
            .map(|(_, l)| (*l).to_string())
            .collect();
        set_items(&page.rotation, &labels, usize::from(s.transform.min(3)));
        // More options.
        page.vrr.set_visible(s.vrr_supported);
        page.vrr.set_active(s.vrr);
        page.vrr.set_sensitive(s.enabled);
        let d = page.displays.as_ref();
        let mirror_on = d.is_some_and(|d| d.mirror_available()) && several;
        page.mirror.set_visible(mirror_on);
        if mirror_on {
            let current = gm_system::displays::mirror(&page.paths);
            let mut choices: Vec<Option<String>> = vec![None];
            let mut labels = vec!["Nothing".to_string()];
            for o in all.iter().filter(|o| o.connector != s.connector) {
                choices.push(Some(o.connector.clone()));
                labels.push(o.name(&all));
            }
            let mi = current
                .filter(|m| m.source == s.connector)
                .and_then(|m| {
                    choices
                        .iter()
                        .position(|c| c.as_deref() == Some(&*m.target))
                })
                .unwrap_or(0);
            set_items(&page.mirror, &labels, mi);
            page.mirror_choices.replace(choices);
        }
        show_custom_rows(page, &customs);
        page.more.set_visible(true);
    }
    page.filling.set(false);
    page.area.queue_draw();
}

fn edit(page: &Rc<DisplaysPage>, f: impl FnOnce(&mut Screen)) {
    if page.filling.get() {
        return;
    }
    let Some(i) = selected_index(page) else {
        return;
    };
    let before = page.wanted.borrow()[i].clone();
    f(&mut page.wanted.borrow_mut()[i]);
    // A row reporting the value it already has: nothing changed.
    if page.wanted.borrow()[i] == before {
        return;
    }
    fix_layout(&mut page.wanted.borrow_mut());
    page.dirty.set(true);
    page.apply.set_sensitive(true);
    page.status.set_label("");
    fill(page);
}

/// After a change of size (resolution, scale, rotation, a screen turned on
/// or off), screens may overlap or leave a gap: each one is snapped again,
/// left to right, then the layout starts at 0,0.
pub fn fix_layout(screens: &mut [Screen]) {
    if displays::layout_ok(screens) {
        displays::normalize(screens);
        return;
    }
    let mut order: Vec<usize> = (0..screens.len())
        .filter(|i| screens[*i].enabled && screens[*i].logical_size().is_some())
        .collect();
    order.sort_by_key(|i| (screens[*i].x, screens[*i].y));
    let mut placed: Vec<usize> = Vec::new();
    for i in order {
        if !placed.is_empty() {
            let mut rects: Vec<Rect> = placed.iter().map(|j| rect_of(&screens[*j])).collect();
            rects.push(rect_of(&screens[i]));
            let (x, y) = displays::snap(&rects, rects.len() - 1, screens[i].x, screens[i].y);
            screens[i].x = x;
            screens[i].y = y;
        }
        placed.push(i);
    }
    displays::normalize(screens);
}

fn rect_of(s: &Screen) -> Rect {
    let (w, h) = s.logical_size().unwrap_or((1, 1));
    Rect {
        x: s.x,
        y: s.y,
        w,
        h,
    }
}

/// Puts the screen at `x`, `y` snapped against the other screens that are
/// on. False if that screen isn't on.
fn place_snapped(all: &mut [Screen], connector: &str, x: i32, y: i32) -> bool {
    let on: Vec<usize> = (0..all.len())
        .filter(|i| all[*i].logical_size().is_some())
        .collect();
    let Some(k) = on.iter().position(|i| all[*i].connector == connector) else {
        return false;
    };
    let rects: Vec<Rect> = on.iter().map(|i| rect_of(&all[*i])).collect();
    let (sx, sy) = displays::snap(&rects, k, x, y);
    all[on[k]].x = sx;
    all[on[k]].y = sy;
    true
}

/// Starts dragging a screen: it's selected, and the picture keeps its
/// zoom until the drop. False if that screen isn't on. The gesture and the
/// tests both come here.
pub fn begin_drag(page: &Rc<DisplaysPage>, connector: &str) -> bool {
    let hit = page
        .wanted
        .borrow()
        .iter()
        .enumerate()
        .find(|(_, s)| s.connector == connector && s.logical_size().is_some())
        .map(|(i, s)| (i, s.x, s.y));
    page.drag.set(hit);
    if hit.is_none() {
        return false;
    }
    page.selected.replace(connector.to_string());
    fill(page);
    true
}

/// Moves a screen while it's dragged (M2b): snapped as it goes, so it is
/// always drawn touching another screen and lands where it was shown. The
/// layout isn't moved back to 0,0 until the drop, so the picture stays
/// still under the pointer. The gesture and the tests both come here.
pub fn drag_screen(page: &Rc<DisplaysPage>, connector: &str, x: i32, y: i32) {
    if place_snapped(&mut page.wanted.borrow_mut(), connector, x, y) {
        page.area.queue_draw();
    }
}

/// Moves a screen to where it was dropped, snapped (DS2). The drag's end
/// and the tests both come here.
pub fn drop_screen(page: &Rc<DisplaysPage>, connector: &str, x: i32, y: i32) {
    page.drag.set(None);
    {
        let mut all = page.wanted.borrow_mut();
        if !place_snapped(&mut all, connector, x, y) {
            return;
        }
        displays::normalize(&mut all);
    }
    page.selected.replace(connector.to_string());
    page.dirty.set(true);
    page.apply.set_sensitive(true);
    page.status.set_label("");
    fill(page);
}

fn wire(page: &Rc<DisplaysPage>) {
    let w = Rc::downgrade(page);
    page.picker.connect_selected_notify(move |row| {
        let Some(p) = w.upgrade() else { return };
        if p.filling.get() {
            return;
        }
        let c = p
            .wanted
            .borrow()
            .get(row.selected() as usize)
            .map(|s| s.connector.clone());
        if let Some(c) = c
            && c != *p.selected.borrow()
        {
            p.selected.replace(c);
            fill(&p);
        }
    });
    let w = Rc::downgrade(page);
    page.on.connect_active_notify(move |row| {
        let Some(p) = w.upgrade() else { return };
        let on = row.is_active();
        edit(&p, |s| {
            s.enabled = on;
            if on && s.current.is_none() {
                s.current = s
                    .modes
                    .iter()
                    .find(|m| m.preferred)
                    .or(s.modes.first())
                    .map(|m| (m.width, m.height, m.refresh_mhz));
                // Placed to the right of everything; fix_layout snaps it.
                s.x = i32::MAX / 4;
            }
        });
    });
    let w = Rc::downgrade(page);
    page.resolution.connect_selected_notify(move |row| {
        let Some(p) = w.upgrade() else { return };
        let Some((rw, rh)) = p.res_choices.borrow().get(row.selected() as usize).copied() else {
            return;
        };
        edit(&p, |s| {
            let rates = displays::refresh_rates(&s.modes, rw, rh);
            let keep = s.current.map(|c| c.2).unwrap_or(0);
            let r = rates
                .iter()
                .find(|m| (m.refresh_mhz - keep).abs() < 10)
                .or(rates.first())
                .map(|m| m.refresh_mhz)
                .unwrap_or(keep);
            s.current = Some((rw, rh, r));
        });
    });
    let w = Rc::downgrade(page);
    page.refresh.connect_selected_notify(move |row| {
        let Some(p) = w.upgrade() else { return };
        let Some(r) = p
            .rate_choices
            .borrow()
            .get(row.selected() as usize)
            .copied()
        else {
            return;
        };
        edit(&p, |s| {
            if let Some(c) = s.current.as_mut() {
                c.2 = r;
            }
        });
    });
    let w = Rc::downgrade(page);
    page.scale.connect_selected_notify(move |row| {
        let Some(p) = w.upgrade() else { return };
        let Some(v) = p
            .scale_choices
            .borrow()
            .get(row.selected() as usize)
            .copied()
        else {
            return;
        };
        edit(&p, |s| s.scale = v);
    });
    let w = Rc::downgrade(page);
    page.rotation.connect_selected_notify(move |row| {
        let Some(p) = w.upgrade() else { return };
        let t = displays::ROTATIONS
            .get(row.selected() as usize)
            .map(|r| r.0)
            .unwrap_or(0);
        edit(&p, |s| s.transform = t);
    });
    let w = Rc::downgrade(page);
    page.vrr.connect_active_notify(move |row| {
        let Some(p) = w.upgrade() else { return };
        let on = row.is_active();
        edit(&p, |s| s.vrr = on);
    });
    // Mirroring isn't a layout: it's saved and started as it's picked.
    let w = Rc::downgrade(page);
    page.mirror.connect_selected_notify(move |row| {
        let Some(p) = w.upgrade() else { return };
        if p.filling.get() {
            return;
        }
        let target = p
            .mirror_choices
            .borrow()
            .get(row.selected() as usize)
            .cloned()
            .flatten();
        let source = p.selected.borrow().clone();
        let m = target.map(|t| Mirror { source, target: t });
        let Some(d) = &p.displays else { return };
        match gm_system::displays::set_mirror(d, &p.paths, m.as_ref()) {
            Ok(()) => p.status.set_label(if m.is_some() {
                "Mirroring is on."
            } else {
                "Mirroring is off."
            }),
            Err(e) => p.status.set_label(&e),
        }
    });
    let w = Rc::downgrade(page);
    page.custom_add.connect_clicked(move |_| {
        if let Some(p) = w.upgrade() {
            ask_custom(&p);
        }
    });
    let w = Rc::downgrade(page);
    page.apply.connect_clicked(move |_| {
        if let Some(p) = w.upgrade() {
            glib::spawn_future_local(apply(p));
        }
    });
    let w = Rc::downgrade(page);
    page.identify.connect_clicked(move |b| {
        if let Some(p) = w.upgrade() {
            identify(&p, b);
        }
    });
    wire_area(page);
}

fn wire_area(page: &Rc<DisplaysPage>) {
    let w = Rc::downgrade(page);
    page.area.set_draw_func(move |area, cr, width, height| {
        let Some(p) = w.upgrade() else { return };
        draw(&p, area, cr, width, height);
    });
    let drag = gtk::GestureDrag::new();
    let w = Rc::downgrade(page);
    drag.connect_drag_begin(move |_, x, y| {
        let Some(p) = w.upgrade() else { return };
        let (k, ox, oy, mx, my) = p.view.get();
        let lx = ((x - ox) / k) as i32 + mx;
        let ly = ((y - oy) / k) as i32 + my;
        let hit = p.wanted.borrow().iter().find_map(|s| {
            let (sw, sh) = s.logical_size()?;
            (lx >= s.x && lx < s.x + sw && ly >= s.y && ly < s.y + sh).then(|| s.connector.clone())
        });
        match hit {
            Some(c) => {
                begin_drag(&p, &c);
            }
            None => p.drag.set(None),
        }
    });
    let w = Rc::downgrade(page);
    drag.connect_drag_update(move |_, dx, dy| {
        let Some(p) = w.upgrade() else { return };
        let Some((i, sx, sy)) = p.drag.get() else {
            return;
        };
        // The zoom is the one from the drag's start: draw() keeps it
        // while a drag runs.
        let k = p.view.get().0;
        let c = p.wanted.borrow()[i].connector.clone();
        drag_screen(&p, &c, sx + (dx / k) as i32, sy + (dy / k) as i32);
    });
    let w = Rc::downgrade(page);
    drag.connect_drag_end(move |_, _, _| {
        let Some(p) = w.upgrade() else { return };
        let Some((i, _, _)) = p.drag.get() else {
            return;
        };
        let (c, x, y) = {
            let all = p.wanted.borrow();
            (all[i].connector.clone(), all[i].x, all[i].y)
        };
        drop_screen(&p, &c, x, y);
    });
    page.area.add_controller(drag);
}

/// The zoom and origin that fit every screen in the area, with a margin.
fn fit(rects: &[(usize, Rect)], width: i32, height: i32) -> (f64, f64, f64, i32, i32) {
    let minx = rects.iter().map(|(_, r)| r.x).min().unwrap_or(0);
    let miny = rects.iter().map(|(_, r)| r.y).min().unwrap_or(0);
    let maxx = rects.iter().map(|(_, r)| r.x + r.w).max().unwrap_or(1);
    let maxy = rects.iter().map(|(_, r)| r.y + r.h).max().unwrap_or(1);
    let pad = 24.0;
    let k = ((f64::from(width) - 2.0 * pad) / f64::from((maxx - minx).max(1)))
        .min((f64::from(height) - 2.0 * pad) / f64::from((maxy - miny).max(1)))
        .max(0.001);
    let ox = (f64::from(width) - f64::from(maxx - minx) * k) / 2.0;
    let oy = (f64::from(height) - f64::from(maxy - miny) * k) / 2.0;
    (k, ox, oy, minx, miny)
}

fn draw(
    page: &DisplaysPage,
    area: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    width: i32,
    height: i32,
) {
    let all = page.wanted.borrow();
    let rects: Vec<(usize, Rect)> = all
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.logical_size().map(|_| (i, rect_of(s))))
        .collect();
    if rects.is_empty() {
        return;
    }
    page.draws.set(page.draws.get() + 1);
    // While a screen is dragged the picture keeps the zoom and origin it
    // had when the drag began (M2b): fitting it again on every frame made
    // the screens grow and shrink under the pointer.
    let (k, ox, oy, minx, miny) = if page.drag.get().is_some() {
        page.view.get()
    } else {
        let view = fit(&rects, width, height);
        page.view.set(view);
        view
    };
    let fg = area.color();
    let accent = adw::StyleManager::default().accent_color_rgba();
    let selected = page.selected.borrow().clone();
    for (i, r) in &rects {
        let s = &all[*i];
        let x = ox + f64::from(r.x - minx) * k + 2.0;
        let y = oy + f64::from(r.y - miny) * k + 2.0;
        let w = f64::from(r.w) * k - 4.0;
        let h = f64::from(r.h) * k - 4.0;
        let sel = s.connector == selected;
        let c = if sel { accent } else { fg };
        cr.set_source_rgba(
            f64::from(c.red()),
            f64::from(c.green()),
            f64::from(c.blue()),
            if sel { 0.45 } else { 0.15 },
        );
        cr.rectangle(x, y, w, h);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(
            f64::from(c.red()),
            f64::from(c.green()),
            f64::from(c.blue()),
            0.9,
        );
        cr.set_line_width(if sel { 2.0 } else { 1.0 });
        let _ = cr.stroke();
        cr.set_source_rgba(
            f64::from(fg.red()),
            f64::from(fg.green()),
            f64::from(fg.blue()),
            1.0,
        );
        cr.set_font_size(12.0);
        let name = s.name(&all);
        cr.move_to(x + 8.0, y + 20.0);
        let _ = cr.show_text(&name);
        if let Some((cw, ch, _)) = s.current {
            cr.move_to(x + 8.0, y + 36.0);
            let _ = cr.show_text(&format!("{cw} × {ch}"));
        }
    }
}

/// Shows each screen's name on that screen for 3 seconds (DS3).
fn identify(page: &DisplaysPage, button: &gtk::Button) {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let all = page.wanted.borrow().clone();
    let monitors = display.monitors();
    let mut windows = Vec::new();
    for i in 0..monitors.n_items() {
        let Some(m) = monitors.item(i).and_downcast::<gtk::gdk::Monitor>() else {
            continue;
        };
        let conn = m.connector().map(|c| c.to_string()).unwrap_or_default();
        let Some(s) = all.iter().find(|s| s.connector == conn) else {
            continue;
        };
        let label = gtk::Label::builder()
            .label(s.name(&all))
            .css_classes(["title-1"])
            .build();
        let win = gtk::Window::builder()
            .child(&label)
            .decorated(false)
            .build();
        if let Some(root) = button.root().and_downcast::<gtk::Window>() {
            win.set_transient_for(Some(&root));
        }
        win.fullscreen_on_monitor(&m);
        win.present();
        windows.push(win);
    }
    glib::timeout_add_local_once(Duration::from_secs(3), move || {
        for w in windows {
            w.close();
        }
    });
}

// ── custom resolutions ─────────────────────────────────────────────────────

/// The rows under "Custom resolutions": one per resolution added for the
/// selected screen, each with Remove. Rebuilt only when the list changed.
fn show_custom_rows(page: &Rc<DisplaysPage>, customs: &[CustomResolution]) {
    let same = {
        let rows = page.custom_rows.borrow();
        rows.len() == customs.len() && rows.iter().zip(customs).all(|((c, _), n)| c == n)
    };
    if same {
        return;
    }
    for (_, row) in page.custom_rows.take() {
        page.more.remove(&row);
    }
    let mut rows = Vec::new();
    for c in customs {
        let row = adw::ActionRow::builder().title(c.label()).build();
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Remove")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let w = Rc::downgrade(page);
        let which = c.clone();
        remove.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                remove_custom(&p, &which);
            }
        });
        row.add_suffix(&remove);
        page.more.add_row(&row);
        rows.push((c.clone(), row));
    }
    page.custom_rows.replace(rows);
}

/// What the desktop itself lists for a screen.
fn reported_modes(page: &DisplaysPage, connector: &str) -> Vec<displays::Mode> {
    page.displays
        .as_ref()
        .and_then(|d| d.screens().into_iter().find(|s| s.connector == connector))
        .map(|s| s.modes)
        .unwrap_or_default()
}

/// Adds a resolution to the selected screen, as typed in the dialog: saved
/// at once, offered under Resolution, not used until it's picked and
/// applied. The dialog and the tests both come here.
pub fn add_custom(
    page: &Rc<DisplaysPage>,
    width: &str,
    height: &str,
    hz: &str,
) -> Result<(), String> {
    let wanted = displays::parse_custom(width, height, hz).map_err(|e| e.message().to_string())?;
    let all = page.wanted.borrow().clone();
    let i = selected_index(page).ok_or("No screen is picked.")?;
    let s = &all[i];
    let reported = reported_modes(page, &s.connector);
    let mut custom = page.custom.borrow().clone();
    let c = custom
        .add(s, &all, &reported, wanted)
        .map_err(|e| e.message().to_string())?;
    gm_system::displays::save_custom_resolutions(&page.paths, &custom)?;
    page.custom.replace(custom);
    {
        let mut w = page.wanted.borrow_mut();
        w[i].modes = displays::with_custom(&w[i].modes, std::slice::from_ref(&c));
    }
    page.status.set_label(&format!(
        "Added {}. Pick it under Resolution, then Apply.",
        c.label()
    ));
    fill(page);
    Ok(())
}

/// Removes one of the selected screen's custom resolutions. A screen using
/// it keeps it until another resolution is applied; an unapplied pick of
/// it goes back to the screen's recommended one.
pub fn remove_custom(page: &Rc<DisplaysPage>, c: &CustomResolution) {
    let all = page.wanted.borrow().clone();
    let Some(i) = selected_index(page) else {
        return;
    };
    let s = &all[i];
    let mut custom = page.custom.borrow().clone();
    custom.remove(s, &all, c.width, c.height, c.refresh_mhz);
    if let Err(e) = gm_system::displays::save_custom_resolutions(&page.paths, &custom) {
        page.status.set_label(&e);
        return;
    }
    let modes = displays::with_custom(
        &reported_modes(page, &s.connector),
        &custom.for_screen(s, &all),
    );
    page.custom.replace(custom);
    {
        let mut w = page.wanted.borrow_mut();
        let still = |m: &displays::Mode, (cw, ch, cr): (i32, i32, i32)| {
            m.width == cw && m.height == ch && (m.refresh_mhz - cr).abs() < 10
        };
        if let Some(cur) = w[i].current
            && !modes.iter().any(|m| still(m, cur))
        {
            w[i].current = modes
                .iter()
                .find(|m| m.preferred)
                .or(modes.first())
                .map(|m| (m.width, m.height, m.refresh_mhz));
            page.dirty.set(true);
            page.apply.set_sensitive(true);
        }
        w[i].modes = modes;
        fix_layout(&mut w);
    }
    page.status.set_label(&format!("Removed {}.", c.label()));
    fill(page);
}

/// "Add a custom resolution": width, height and refresh rate (60 Hz to
/// start), checked as they're typed; Add is on only when they can be added.
fn ask_custom(page: &Rc<DisplaysPage>) {
    let all = page.wanted.borrow().clone();
    let Some(s) = selected_index(page).map(|i| all[i].clone()) else {
        return;
    };
    let entry = |title: &str, text: &str, name: &str| {
        let e = adw::EntryRow::builder().title(title).text(text).build();
        e.set_input_purpose(gtk::InputPurpose::Number);
        e.set_widget_name(name);
        e
    };
    let width = entry("Width", "", "displays-custom-width");
    let height = entry("Height", "", "displays-custom-height");
    let hz = entry("Refresh rate (Hz)", "60", "displays-custom-hz");
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    list.append(&width);
    list.append(&height);
    list.append(&hz);
    let error = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .css_classes(["error"])
        .build();
    error.set_widget_name("displays-custom-error");
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&list);
    body.append(&error);
    let dialog = adw::AlertDialog::builder()
        .heading("Add a custom resolution")
        .body(format!(
            "For {}. Pixels across and down, like 2256 and 1504.",
            s.name(&all)
        ))
        .extra_child(&body)
        .close_response("cancel")
        .default_response("add")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("add", "Add");
    dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("add", false);
    let reported = reported_modes(page, &s.connector);
    let check = {
        let (dialog, width, height, hz, error) = (
            dialog.clone(),
            width.clone(),
            height.clone(),
            hz.clone(),
            error.clone(),
        );
        let custom = page.custom.borrow().clone();
        let (s, all) = (s.clone(), all.clone());
        move || {
            let typed = [width.text(), height.text(), hz.text()];
            let result = displays::parse_custom(&typed[0], &typed[1], &typed[2])
                .and_then(|v| custom.clone().add(&s, &all, &reported, v).map(|_| ()));
            dialog.set_response_enabled("add", result.is_ok());
            // Nothing to complain about until every field has something.
            let said = match result {
                Err(e) if typed.iter().all(|t| !t.trim().is_empty()) => e.message(),
                _ => "",
            };
            error.set_label(said);
            error.set_visible(!said.is_empty());
        }
    };
    check();
    let check = Rc::new(check);
    for e in [&width, &height, &hz] {
        let check = check.clone();
        e.connect_changed(move |_| check());
    }
    page.custom_dialog.replace(Some(dialog.clone()));
    let w = Rc::downgrade(page);
    dialog.connect_response(None, move |_, response| {
        let Some(p) = w.upgrade() else { return };
        p.custom_dialog.replace(None);
        if response != "add" {
            return;
        }
        if let Err(e) = add_custom(&p, &width.text(), &height.text(), &hz.text()) {
            p.status.set_label(&e);
        }
    });
    dialog.present(Some(&page.root));
}

/// Apply (DS7): ask, use, then "Keep these display settings?".
async fn apply(page: Rc<DisplaysPage>) {
    let Some(d) = page.displays.clone() else {
        return;
    };
    let mut wanted = page.wanted.borrow().clone();
    fix_layout(&mut wanted);
    page.apply.set_sensitive(false);
    if let Err(e) = d.test(&wanted).await {
        page.status.set_label(e.message());
        page.apply.set_sensitive(true);
        return;
    }
    let before = d.screens();
    if let Err(e) = d.apply(&wanted).await {
        page.status.set_label(e.message());
        page.apply.set_sensitive(true);
        return;
    }
    let keep = ask_keep(&page).await;
    page.keep.replace(None);
    if keep {
        let mut now = d.screens();
        displays::normalize(&mut now);
        match gm_system::displays::save(&page.paths, &now) {
            Ok(()) => page
                .status
                .set_label("Saved. These settings stay after a restart."),
            Err(e) => page.status.set_label(&e),
        }
        reload(&page);
    } else {
        match d.apply(&before).await {
            Ok(()) => page.status.set_label("Went back to the previous settings."),
            Err(e) => page.status.set_label(e.message()),
        }
        reload(&page);
    }
}

/// The 15-second question; `true` for Keep.
async fn ask_keep(page: &Rc<DisplaysPage>) -> bool {
    let secs = page.keep_seconds.get();
    let body = |n: u32| {
        if n == 1 {
            "Going back to the previous settings in 1 second.".to_string()
        } else {
            format!("Going back to the previous settings in {n} seconds.")
        }
    };
    let dialog = adw::AlertDialog::builder()
        .heading("Keep these display settings?")
        .body(body(secs))
        .close_response("back")
        .default_response("back")
        .build();
    dialog.add_response("back", "Go back");
    dialog.add_response("keep", "Keep");
    dialog.set_response_appearance("keep", adw::ResponseAppearance::Suggested);
    page.keep.replace(Some(dialog.clone()));
    let left = Rc::new(Cell::new(secs));
    {
        let dialog = dialog.clone();
        let left = left.clone();
        glib::timeout_add_seconds_local(1, move || {
            // Answered already.
            if dialog.parent().is_none() {
                return glib::ControlFlow::Break;
            }
            let n = left.get().saturating_sub(1);
            left.set(n);
            if n == 0 {
                dialog.close();
                return glib::ControlFlow::Break;
            }
            dialog.set_body(&body(n));
            glib::ControlFlow::Continue
        });
    }
    let parent = page.root.clone();
    dialog.choose_future(Some(&parent)).await == "keep"
}
