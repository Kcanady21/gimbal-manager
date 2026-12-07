// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Appearance → Windows (gimbal-manager-prompts/M22-windows.md):
//! a live preview, border width and corner roundness, no border or gaps with
//! one window, the gaps between windows and around the edges (one value,
//! top-and-bottom plus left-and-right, or each side: Mango's A2), what shows
//! through see-through windows, and the default layout.
//!
//! No text input (WG1): sliders, toggle buttons, switches and pictures.
//! Everything goes to `~/.config/mango/appearance.conf` (M20's file; Mango
//! reloads it on its own). A slider writes once it settles (about 250 ms
//! after the last move), so dragging doesn't reload Mango many times.
//!
//! The stand-in (`apps_page::Source::Fake`) writes the same file in its
//! folder's `mango/`; `appearance-fails` makes a write fail with its text.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gm_core::appearance::{self as ap, LAYOUTS, Layout, MangoFile, OuterMode, Windows};

/// How long a slider waits after the last move before writing.
pub const SETTLE: Duration = Duration::from_millis(250);

/// One slider row: its key in [`Windows`], the row, the scale and its
/// value label.
pub struct Slider {
    pub key: &'static str,
    pub row: adw::ActionRow,
    pub scale: gtk::Scale,
    pub value: gtk::Label,
}

pub struct WindowsGroup {
    pub group: adw::PreferencesGroup,
    fake: Option<PathBuf>,
    path: PathBuf,
    status: gtk::Label,
    pub preview: gtk::DrawingArea,
    pub sliders: Vec<Rc<Slider>>,
    pub single: adw::SwitchRow,
    pub inner_separate: adw::SwitchRow,
    pub outer_buttons: Vec<(OuterMode, gtk::ToggleButton)>,
    pub see_behind: adw::SwitchRow,
    pub blur: adw::SwitchRow,
    pub layouts: Vec<(&'static str, gtk::ToggleButton)>,
    pub more: gtk::ToggleButton,
    pub more_box: gtk::FlowBox,
    pub layout_words: gtk::Label,
    pub reset: adw::ButtonRow,
    pub windows: RefCell<Windows>,
    pending: RefCell<Option<glib::SourceId>>,
    filling: Cell<bool>,
}

fn slider(key: &'static str, title: &str, max: u32) -> Rc<Slider> {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, f64::from(max), 1.0);
    scale.set_digits(0);
    scale.set_draw_value(false);
    scale.set_width_request(220);
    scale.set_valign(gtk::Align::Center);
    scale.set_widget_name(&format!("wn-{key}"));
    // The wheel scrolls the page unless the slider was clicked or tabbed to
    // (M8's fix; seen again here: scrolling down set the border to 0).
    crate::pointer_page::wheel_scrolls_the_page(&scale);
    let value = gtk::Label::builder().width_chars(6).xalign(1.0).build();
    value.add_css_class("numeric");
    let row = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .build();
    row.add_suffix(&scale);
    row.add_suffix(&value);
    Rc::new(Slider {
        key,
        row,
        scale,
        value,
    })
}

/// A rounded rectangle's path.
fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cr.close_path();
}

/// The widget's accent and text colors, for drawing.
fn colors(w: &gtk::Widget) -> (gtk::gdk::RGBA, gtk::gdk::RGBA) {
    let fg = w.color();
    #[allow(deprecated)]
    let accent = w
        .style_context()
        .lookup_color("accent_bg_color")
        .unwrap_or(gtk::gdk::RGBA::new(0.4, 0.5, 0.9, 1.0));
    (accent, fg)
}

fn set_rgba(cr: &gtk::cairo::Context, c: &gtk::gdk::RGBA, alpha: f32) {
    cr.set_source_rgba(
        f64::from(c.red()),
        f64::from(c.green()),
        f64::from(c.blue()),
        f64::from(c.alpha() * alpha),
    );
}

/// The preview: a screen of 960×540 logical pixels at a quarter size, a
/// bar, and three windows (one left, two stacked right) with the borders,
/// corners and gaps to scale.
fn draw_preview(
    w: &Windows,
    widget: &gtk::Widget,
    cr: &gtk::cairo::Context,
    width: i32,
    height: i32,
) {
    let (accent, fg) = colors(widget);
    let s = f64::from(width) / 960.0;
    let (sw, sh) = (f64::from(width), f64::from(height));
    set_rgba(cr, &fg, 0.10);
    rounded(cr, 0.0, 0.0, sw, sh, 6.0);
    let _ = cr.fill();
    // The bar.
    let bar = 28.0 * s;
    set_rgba(cr, &fg, 0.22);
    cr.rectangle(0.0, 0.0, sw, bar);
    let _ = cr.fill();
    let (top, bottom, left, right) = (
        f64::from(w.top) * s,
        f64::from(w.bottom) * s,
        f64::from(w.left) * s,
        f64::from(w.right) * s,
    );
    let (ih, iv) = if w.inner_separate {
        (f64::from(w.inner_h) * s, f64::from(w.inner_v) * s)
    } else {
        (f64::from(w.inner_h) * s, f64::from(w.inner_h) * s)
    };
    let x0 = left;
    let y0 = bar + top;
    let aw = (sw - left - right).max(4.0);
    let ah = (sh - bar - top - bottom).max(4.0);
    let half = ((aw - ih) / 2.0).max(2.0);
    let rh = ((ah - iv) / 2.0).max(2.0);
    let boxes = [
        (x0, y0, half, ah, true),
        (x0 + half + ih, y0, aw - half - ih, rh, false),
        (
            x0 + half + ih,
            y0 + rh + iv,
            aw - half - ih,
            ah - rh - iv,
            false,
        ),
    ];
    let b = (f64::from(w.border) * s).max(if w.border > 0 { 1.0 } else { 0.0 });
    let r = f64::from(w.radius) * s;
    for (x, y, bw, bh, focused) in boxes {
        if b > 0.0 {
            if focused {
                set_rgba(cr, &accent, 1.0);
            } else {
                set_rgba(cr, &fg, 0.45);
            }
            rounded(cr, x, y, bw, bh, r);
            let _ = cr.fill();
        }
        set_rgba(cr, &fg, 0.06);
        let inner_r = (r - b).max(0.0);
        rounded(
            cr,
            x + b,
            y + b,
            (bw - 2.0 * b).max(1.0),
            (bh - 2.0 * b).max(1.0),
            inner_r,
        );
        let _ = cr.fill();
        // A title line.
        set_rgba(cr, &fg, 0.30);
        cr.rectangle(
            x + b + 4.0,
            y + b + 4.0,
            ((bw - 2.0 * b) * 0.4).max(0.0),
            3.0,
        );
        let _ = cr.fill();
    }
}

/// A layout's picture: where windows go, in a 64×40 box.
fn draw_layout(
    name: &str,
    widget: &gtk::Widget,
    cr: &gtk::cairo::Context,
    width: i32,
    height: i32,
) {
    let (accent, fg) = colors(widget);
    let (w, h) = (f64::from(width), f64::from(height));
    set_rgba(cr, &fg, 0.10);
    rounded(cr, 0.0, 0.0, w, h, 4.0);
    let _ = cr.fill();
    let g = 2.0;
    let (x0, y0, aw, ah) = (g, g, w - 2.0 * g, h - 2.0 * g);
    let win = |x: f64, y: f64, ww: f64, hh: f64, main: bool| {
        if main {
            set_rgba(cr, &accent, 0.85);
        } else {
            set_rgba(cr, &fg, 0.40);
        }
        rounded(cr, x0 + x * aw, y0 + y * ah, ww * aw - g, hh * ah - g, 2.0);
        let _ = cr.fill();
    };
    let vertical = name.starts_with("vertical_");
    // Rects as (x, y, w, h, main) in a 0..1 box; vertical layouts swap axes.
    let r: Vec<(f64, f64, f64, f64, bool)> = match name.trim_start_matches("vertical_") {
        "dwindle" => vec![
            (0.0, 0.0, 0.5, 1.0, true),
            (0.5, 0.0, 0.5, 0.5, false),
            (0.5, 0.5, 0.25, 0.5, false),
            (0.75, 0.5, 0.25, 0.5, false),
        ],
        "tile" => vec![
            (0.0, 0.0, 0.6, 1.0, true),
            (0.6, 0.0, 0.4, 0.34, false),
            (0.6, 0.34, 0.4, 0.33, false),
            (0.6, 0.67, 0.4, 0.33, false),
        ],
        "right_tile" => vec![
            (0.4, 0.0, 0.6, 1.0, true),
            (0.0, 0.0, 0.4, 0.5, false),
            (0.0, 0.5, 0.4, 0.5, false),
        ],
        "center_tile" => vec![
            (0.25, 0.0, 0.5, 1.0, true),
            (0.0, 0.0, 0.25, 1.0, false),
            (0.75, 0.0, 0.25, 1.0, false),
        ],
        "scroller" => vec![
            (-0.2, 0.0, 0.3, 1.0, false),
            (0.1, 0.0, 0.8, 1.0, true),
            (0.9, 0.0, 0.3, 1.0, false),
        ],
        "grid" => vec![
            (0.0, 0.0, 0.5, 0.5, true),
            (0.5, 0.0, 0.5, 0.5, false),
            (0.0, 0.5, 0.5, 0.5, false),
            (0.5, 0.5, 0.5, 0.5, false),
        ],
        "fair" => vec![
            (0.0, 0.0, 0.34, 1.0, true),
            (0.34, 0.0, 0.33, 1.0, false),
            (0.67, 0.0, 0.33, 1.0, false),
        ],
        "monocle" => vec![(0.0, 0.0, 1.0, 1.0, true)],
        "deck" => vec![
            (0.0, 0.0, 0.6, 1.0, true),
            (0.66, 0.08, 0.34, 0.92, false),
            (0.63, 0.04, 0.34, 0.92, false),
            (0.6, 0.0, 0.34, 0.92, false),
        ],
        // Traditional: floating windows where you put them.
        _ => vec![(0.05, 0.1, 0.55, 0.6, false), (0.35, 0.3, 0.6, 0.65, true)],
    };
    // Mostly within the box (the scroller's cut-off ends included).
    cr.save().ok();
    rounded(cr, 0.0, 0.0, w, h, 4.0);
    cr.clip();
    for (x, y, ww, hh, main) in r {
        if vertical {
            win(y, x, hh, ww, main);
        } else {
            win(x, y, ww, hh, main);
        }
    }
    cr.restore().ok();
}

fn layout_button(l: &'static Layout) -> gtk::ToggleButton {
    let pic = gtk::DrawingArea::builder()
        .content_width(64)
        .content_height(40)
        .build();
    let name = l.name;
    pic.set_draw_func(move |a, cr, w, h| draw_layout(name, a.upcast_ref(), cr, w, h));
    let label = gtk::Label::new(Some(l.title));
    label.add_css_class("caption");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
    content.append(&pic);
    content.append(&label);
    let b = gtk::ToggleButton::builder().child(&content).build();
    b.add_css_class("flat");
    b.set_widget_name(&format!("wn-layout-{}", l.name));
    b.set_tooltip_text(Some(l.words));
    b
}

fn mode_button(mode: OuterMode, label: &str) -> gtk::ToggleButton {
    let pic = gtk::DrawingArea::builder()
        .content_width(22)
        .content_height(16)
        .build();
    pic.set_draw_func(move |a, cr, w, h| {
        let (accent, fg) = colors(a.upcast_ref());
        let (w, h) = (f64::from(w), f64::from(h));
        set_rgba(cr, &fg, 0.35);
        cr.rectangle(0.0, 0.0, w, h);
        let _ = cr.stroke();
        set_rgba(cr, &accent, 0.9);
        let (t, b, l, r) = match mode {
            OuterMode::Same => (3.0, 3.0, 3.0, 3.0),
            OuterMode::Pairs => (2.0, 2.0, 5.0, 5.0),
            OuterMode::Sides => (5.0, 2.0, 3.0, 6.0),
        };
        cr.rectangle(l, t, w - l - r, h - t - b);
        let _ = cr.fill();
    });
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    content.append(&pic);
    content.append(&gtk::Label::new(Some(label)));
    let b = gtk::ToggleButton::builder().child(&content).build();
    b.set_widget_name(&format!("wn-outer-{mode:?}").to_lowercase());
    b
}

pub fn build(fake: Option<PathBuf>, path: PathBuf, status: gtk::Label) -> Rc<WindowsGroup> {
    let group = adw::PreferencesGroup::builder()
        .title("Windows")
        .description("Changes show on your desktop at once.")
        .build();

    let preview = gtk::DrawingArea::builder()
        .content_width(240)
        .content_height(135)
        .halign(gtk::Align::Center)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    preview.set_widget_name("wn-preview");
    let preview_row = gtk::ListBoxRow::builder()
        .activatable(false)
        .selectable(false)
        .child(&preview)
        .build();
    group.add(&preview_row);

    let border = slider("border", "Border width", ap::BORDER_MAX);
    let radius = slider("radius", "Corner roundness", ap::RADIUS_MAX);
    let single = adw::SwitchRow::builder()
        .title("No border or gaps with one window")
        .build();
    single.set_widget_name("wn-single");
    let inner = slider("inner_h", "Gaps between windows", ap::GAP_MAX);
    let inner_separate = adw::SwitchRow::builder()
        .title("Different across and down")
        .build();
    inner_separate.set_widget_name("wn-inner-separate");
    let inner_v = slider("inner_v", "Down", ap::GAP_MAX);

    // Around the edges: three toggle buttons, linked.
    let modes = [
        (OuterMode::Same, "Same all round"),
        (OuterMode::Pairs, "Top & bottom, left & right"),
        (OuterMode::Sides, "Each side"),
    ];
    let buttons_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    buttons_box.add_css_class("linked");
    buttons_box.set_valign(gtk::Align::Center);
    let mut outer_buttons: Vec<(OuterMode, gtk::ToggleButton)> = Vec::new();
    for (m, label) in modes {
        let b = mode_button(m, label);
        if let Some((_, first)) = outer_buttons.first() {
            b.set_group(Some(first));
        }
        buttons_box.append(&b);
        outer_buttons.push((m, b));
    }
    let edges = adw::ActionRow::builder()
        .title("Gaps around the edges")
        .subtitle(ap::TOP_GAP_NOTE)
        .build();
    // The buttons get a row of their own: beside the title they squeeze it
    // in a narrow window (build VM).
    buttons_box.set_homogeneous(true);
    buttons_box.set_halign(gtk::Align::Fill);
    buttons_box.set_margin_start(12);
    buttons_box.set_margin_end(12);
    buttons_box.set_margin_top(6);
    buttons_box.set_margin_bottom(10);
    let buttons_row = gtk::ListBoxRow::builder()
        .activatable(false)
        .selectable(false)
        .child(&buttons_box)
        .build();
    let all = slider("all", "All sides", ap::GAP_MAX);
    let tb = slider("top_bottom", "Top and bottom", ap::GAP_MAX);
    let lr = slider("left_right", "Left and right", ap::GAP_MAX);
    let top = slider("top", "Top", ap::GAP_MAX);
    let bottom = slider("bottom", "Bottom", ap::GAP_MAX);
    let left = slider("left", "Left", ap::GAP_MAX);
    let right = slider("right", "Right", ap::GAP_MAX);

    let see_behind = adw::SwitchRow::builder()
        .title("Show what's behind see-through windows")
        .subtitle(ap::SEE_BEHIND_NOTE)
        .build();
    see_behind.set_widget_name("wn-see-behind");
    let blur = adw::SwitchRow::builder()
        .title("Blur it")
        .subtitle("Off: clear, like glass")
        .build();
    blur.set_widget_name("wn-blur");

    // The default layout: pictures.
    let main_box = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .max_children_per_line(5)
        .min_children_per_line(3)
        .homogeneous(true)
        .build();
    let more_box = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .max_children_per_line(5)
        .min_children_per_line(3)
        .homogeneous(true)
        .visible(false)
        .build();
    let mut layouts: Vec<(&'static str, gtk::ToggleButton)> = Vec::new();
    for l in LAYOUTS.iter() {
        let b = layout_button(l);
        if let Some((_, first)) = layouts.first() {
            b.set_group(Some(first));
        }
        if l.more {
            more_box.append(&b);
        } else {
            main_box.append(&b);
        }
        layouts.push((l.name, b));
    }
    let more = gtk::ToggleButton::builder()
        .label("More layouts")
        .halign(gtk::Align::Start)
        .build();
    more.add_css_class("flat");
    more.set_widget_name("wn-more-layouts");
    let layout_words = gtk::Label::builder().wrap(true).xalign(0.0).build();
    layout_words.add_css_class("dim-label");
    let layout_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    let layout_title = gtk::Label::builder()
        .label("Default layout")
        .xalign(0.0)
        .build();
    layout_box.append(&layout_title);
    layout_box.append(&main_box);
    layout_box.append(&more);
    layout_box.append(&more_box);
    layout_box.append(&layout_words);
    let layout_row = gtk::ListBoxRow::builder()
        .activatable(false)
        .selectable(false)
        .child(&layout_box)
        .build();

    let reset = adw::ButtonRow::builder()
        .title("Back to Gimbal's window look")
        .build();
    reset.set_widget_name("wn-reset");

    let sliders = vec![
        border.clone(),
        radius.clone(),
        inner.clone(),
        inner_v.clone(),
        all.clone(),
        tb.clone(),
        lr.clone(),
        top.clone(),
        bottom.clone(),
        left.clone(),
        right.clone(),
    ];
    for r in [&border.row, &radius.row] {
        group.add(r);
    }
    group.add(&single);
    group.add(&inner.row);
    group.add(&inner_separate);
    group.add(&inner_v.row);
    group.add(&edges);
    group.add(&buttons_row);
    for s in [&all, &tb, &lr, &top, &bottom, &left, &right] {
        group.add(&s.row);
    }
    group.add(&see_behind);
    group.add(&blur);
    group.add(&layout_row);
    group.add(&reset);

    let wg = Rc::new(WindowsGroup {
        group,
        fake,
        path,
        status,
        preview,
        sliders,
        single,
        inner_separate,
        outer_buttons,
        see_behind,
        blur,
        layouts,
        more,
        more_box,
        layout_words,
        reset,
        windows: RefCell::new(Windows::default()),
        pending: RefCell::default(),
        filling: Cell::new(false),
    });

    let p = wg.clone();
    wg.preview.set_draw_func(move |a, cr, w, h| {
        let win = p.windows.borrow().clone();
        draw_preview(&win, a.upcast_ref(), cr, w, h);
    });
    for s in &wg.sliders {
        let (p, key) = (wg.clone(), s.key);
        s.scale.connect_value_changed(move |sc| {
            if p.filling.get() {
                return;
            }
            let v = sc.value().round().max(0.0) as u32;
            slider_moved(&p, key, v);
        });
    }
    let p = wg.clone();
    wg.single.connect_active_notify(move |s| {
        changed(&p, |w| w.single_plain = s.is_active());
    });
    let p = wg.clone();
    wg.inner_separate.connect_active_notify(move |s| {
        changed(&p, |w| w.set_inner_separate(s.is_active()));
    });
    for (m, b) in &wg.outer_buttons {
        let (p, m) = (wg.clone(), *m);
        b.connect_toggled(move |b| {
            if b.is_active() {
                changed(&p, |w| w.set_outer_mode(m));
            }
        });
    }
    let p = wg.clone();
    wg.see_behind.connect_active_notify(move |s| {
        changed(&p, |w| {
            w.see_behind = s.is_active();
            if !w.see_behind {
                w.blur = true;
            }
        });
    });
    let p = wg.clone();
    wg.blur.connect_active_notify(move |s| {
        changed(&p, |w| w.blur = s.is_active());
    });
    for (name, b) in &wg.layouts {
        let (p, name) = (wg.clone(), *name);
        b.connect_toggled(move |b| {
            if b.is_active() {
                changed(&p, |w| w.layout = name.to_string());
            }
        });
    }
    let p = wg.clone();
    wg.more
        .connect_toggled(move |b| p.more_box.set_visible(b.is_active()));
    let p = wg.clone();
    wg.reset.connect_activated(move |_| reset_look(&p));
    wg
}

fn read(page: &WindowsGroup) -> MangoFile {
    MangoFile::parse(&std::fs::read_to_string(&page.path).unwrap_or_default())
}

/// Shows what's in the file.
pub fn refresh(page: &Rc<WindowsGroup>) {
    let w = read(page).windows;
    page.windows.replace(w);
    show(page);
}

fn slider_value(w: &Windows, key: &str) -> u32 {
    match key {
        "border" => w.border,
        "radius" => w.radius,
        "inner_h" => w.inner_h,
        "inner_v" => w.inner_v,
        "all" | "top_bottom" | "top" => w.top,
        "bottom" => w.bottom,
        "left_right" | "left" => w.left,
        "right" => w.right,
        _ => 0,
    }
}

/// Puts the widgets in step with `page.windows`.
fn show(page: &Rc<WindowsGroup>) {
    let w = page.windows.borrow().clone();
    page.filling.set(true);
    for s in &page.sliders {
        let v = slider_value(&w, s.key);
        s.scale.set_value(f64::from(v));
        s.value.set_label(&format!("{v} px"));
        let visible = match s.key {
            "inner_v" => w.inner_separate,
            "all" => w.outer_mode == OuterMode::Same,
            "top_bottom" | "left_right" => w.outer_mode == OuterMode::Pairs,
            "top" | "bottom" | "left" | "right" => w.outer_mode == OuterMode::Sides,
            _ => true,
        };
        s.row.set_visible(visible);
        if s.key == "inner_h" {
            s.row.set_title(if w.inner_separate {
                "Gaps between windows, across"
            } else {
                "Gaps between windows"
            });
        }
    }
    page.single.set_active(w.single_plain);
    page.inner_separate.set_active(w.inner_separate);
    for (m, b) in &page.outer_buttons {
        b.set_active(*m == w.outer_mode);
    }
    page.see_behind.set_active(w.see_behind);
    page.blur.set_active(w.blur);
    page.blur.set_visible(w.see_behind);
    for (name, b) in &page.layouts {
        b.set_active(*name == w.layout);
    }
    let words = ap::layout(&w.layout).map(|l| l.words).unwrap_or_default();
    page.layout_words
        .set_label(&format!("{words} {}", ap::LAYOUT_NOTE));
    if ap::layout(&w.layout).is_some_and(|l| l.more) {
        page.more.set_active(true);
    }
    page.reset.set_visible(!w.is_gimbal());
    page.filling.set(false);
    page.preview.queue_draw();
}

fn fake_fail(page: &WindowsGroup) -> Result<(), String> {
    if let Some(dir) = &page.fake
        && let Ok(t) = std::fs::read_to_string(dir.join("appearance-fails"))
    {
        let _ = std::fs::remove_file(dir.join("appearance-fails"));
        return Err(t.trim().to_string());
    }
    Ok(())
}

/// Writes the file with the window values; the cursor and other lines kept.
fn write(page: &Rc<WindowsGroup>) {
    let r = fake_fail(page).and_then(|()| {
        let mut f = read(page);
        f.windows = page.windows.borrow().clone();
        if f.is_empty() {
            gm_system::appearance::remove_file(&page.path)
        } else {
            gm_system::appearance::write_file(&page.path, &f.to_text())
        }
    });
    match r {
        Ok(()) => {
            page.status.set_visible(false);
        }
        Err(e) => {
            page.status.set_label(&e);
            page.status.set_visible(true);
            refresh(page);
        }
    }
}

/// Writes now if a slider's write is waiting (the tests, and leaving the
/// page).
pub fn flush(page: &Rc<WindowsGroup>) {
    let waiting = page.pending.borrow_mut().take();
    if let Some(id) = waiting {
        id.remove();
        write(page);
    }
}

/// A switch, toggle button or picture changed: written at once.
fn changed(page: &Rc<WindowsGroup>, f: impl FnOnce(&mut Windows)) {
    if page.filling.get() {
        return;
    }
    flush(page);
    f(&mut page.windows.borrow_mut());
    show(page);
    write(page);
}

/// A slider moved: the preview and its value follow at once, the file once
/// it settles.
fn slider_moved(page: &Rc<WindowsGroup>, key: &str, v: u32) {
    {
        let mut w = page.windows.borrow_mut();
        match key {
            "border" => w.border = v,
            "radius" => w.radius = v,
            "inner_h" => {
                w.inner_h = v;
                if !w.inner_separate {
                    w.inner_v = v;
                }
            }
            "inner_v" => w.inner_v = v,
            "all" => {
                w.top = v;
                w.bottom = v;
                w.left = v;
                w.right = v;
            }
            "top_bottom" => {
                w.top = v;
                w.bottom = v;
            }
            "left_right" => {
                w.left = v;
                w.right = v;
            }
            "top" => w.top = v,
            "bottom" => w.bottom = v,
            "left" => w.left = v,
            "right" => w.right = v,
            _ => {}
        }
    }
    if let Some(s) = page.sliders.iter().find(|s| s.key == key) {
        s.value.set_label(&format!("{v} px"));
    }
    page.reset.set_visible(!page.windows.borrow().is_gimbal());
    page.preview.queue_draw();
    let old = page.pending.borrow_mut().take();
    if let Some(id) = old {
        id.remove();
    }
    let p = page.clone();
    let id = glib::timeout_add_local_once(SETTLE, move || {
        p.pending.replace(None);
        write(&p);
    });
    page.pending.replace(Some(id));
}

/// Back to Gimbal's window look: the page's lines out of the file.
pub fn reset_look(page: &Rc<WindowsGroup>) {
    flush(page);
    page.windows.replace(Windows::default());
    show(page);
    write(page);
}
