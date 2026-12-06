// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Keyboard → Keyboard shortcuts (gimbal-manager-prompts/
//! M6b-keyboard-shortcuts.md): every shortcut in plain words with its keys,
//! the actions that have none yet, a search by words or keys, and changing
//! one by pressing the new keys (SK1–SK3). The rules are gm-core's
//! `shortcuts`.
//!
//! The page reads Gimbal's defaults (`~/.config/mango/default-shortcuts.conf`)
//! and the user's changes (`~/.config/gimbal/shortcuts.json`), and writes
//! both the changes and `~/.config/mango/shortcuts.conf`, which Mango reads
//! and reloads at once. No root.
//!
//! The stand-in (`apps_page::Source::Fake`) keeps all three in its folder.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::shortcuts::{self as sc, Changes, Combo, Group, Mod, Row};

use crate::apps_page::Source;

/// Where the page reads and writes.
pub struct Paths {
    pub defaults: PathBuf,
    pub changes: PathBuf,
    pub conf: PathBuf,
}

impl Paths {
    pub fn of(source: &Source) -> Paths {
        match source {
            Source::System => {
                let mango = glib::user_config_dir().join("mango");
                Paths {
                    defaults: mango.join(sc::DEFAULTS_NAME),
                    changes: glib::user_config_dir()
                        .join("gimbal")
                        .join(sc::CHANGES_NAME),
                    conf: mango.join(sc::CONF_NAME),
                }
            }
            Source::Fake(dir) => Paths {
                defaults: dir.join(sc::DEFAULTS_NAME),
                changes: dir.join(sc::CHANGES_NAME),
                conf: dir.join(sc::CONF_NAME),
            },
        }
    }
}

/// Noctalia's own keys inside its panels (SK5): shown, never changed here.
const NOCTALIA_KEYS: [(&str, &str); 8] = [
    (
        "Move up, down, left or right",
        "Inside a panel: the launcher's list, the Control Center",
    ),
    ("Confirm", "Open the chosen item, or submit"),
    ("Cancel", "Close a popup or panel"),
    (
        "Next or previous control",
        "Move between buttons and fields",
    ),
    (
        "Next or previous category",
        "The launcher's categories, the Control Center's tabs",
    ),
    ("Copy", "Copy the chosen item"),
    ("Delete", "Delete the chosen item (the clipboard history)"),
    ("Select all", "The whole desktop, in a region screenshot"),
];

pub struct ShortcutsPage {
    pub nav_page: adw::NavigationPage,
    pub search: gtk::SearchEntry,
    prefs: adw::PreferencesPage,
    groups: RefCell<Vec<adw::PreferencesGroup>>,
    paths: Paths,
    pub data: RefCell<Vec<Row>>,
    /// The rows on screen, with what they show.
    pub rows: RefCell<Vec<(Row, adw::ActionRow)>>,
    pub capture: RefCell<Option<Rc<Capture>>>,
    pub reset_dialog: RefCell<Option<adw::AlertDialog>>,
    pub message: gtk::Label,
}

/// "Press the new keys".
pub struct Capture {
    pub dialog: adw::Dialog,
    pub row: Row,
    pub prompt: gtk::Label,
    /// The keys pressed, waiting for "Use it here" when they're taken.
    pub pending: RefCell<Option<Combo>>,
    pub use_it: gtk::Button,
    pub remove: gtk::Button,
    pub back: gtk::Button,
}

fn keycaps(combo: &Combo) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    b.set_valign(gtk::Align::Center);
    for (i, cap) in combo.caps().iter().enumerate() {
        if i > 0 {
            let plus = gtk::Label::new(Some("+"));
            plus.add_css_class("dim-label");
            b.append(&plus);
        }
        let l = gtk::Label::new(Some(cap));
        l.add_css_class("keycap");
        b.append(&l);
    }
    b
}

pub fn build(source: &Source) -> Rc<ShortcutsPage> {
    let prefs = adw::PreferencesPage::new();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search by what it does or its keys (close, Super+Q)")
        .hexpand(true)
        .build();
    search.set_widget_name("sc-search");
    let message = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    message.set_visible(false);
    let top = gtk::Box::new(gtk::Orientation::Vertical, 8);
    top.set_margin_top(12);
    top.set_margin_start(12);
    top.set_margin_end(12);
    top.append(&search);
    top.append(&message);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let clamp = adw::Clamp::builder().maximum_size(720).child(&top).build();
    column.append(&clamp);
    column.append(&prefs);
    prefs.set_vexpand(true);
    let nav_page = adw::NavigationPage::builder()
        .title("Keyboard shortcuts")
        .tag("shortcuts")
        .child(&column)
        .build();
    let page = Rc::new(ShortcutsPage {
        nav_page,
        search,
        prefs,
        groups: RefCell::default(),
        paths: Paths::of(source),
        data: RefCell::default(),
        rows: RefCell::default(),
        capture: RefCell::default(),
        reset_dialog: RefCell::default(),
        message,
    });
    let p = page.clone();
    page.search.connect_search_changed(move |_| draw(&p));
    load(&page);
    page
}

/// Reads the defaults and the changes, then draws.
pub fn load(page: &Rc<ShortcutsPage>) {
    let defaults = std::fs::read_to_string(&page.paths.defaults).unwrap_or_default();
    let changes = Changes::parse(std::fs::read_to_string(&page.paths.changes).ok().as_deref());
    page.data.replace(sc::rows(&defaults, &changes));
    if defaults.is_empty() {
        say(
            page,
            "Gimbal's default shortcuts weren't found, so only your own are shown.",
        );
    }
    draw(page);
}

fn say(page: &ShortcutsPage, text: &str) {
    page.message.set_label(text);
    page.message.set_visible(!text.is_empty());
}

fn draw(page: &Rc<ShortcutsPage>) {
    for g in page.groups.take() {
        page.prefs.remove(&g);
    }
    let text = page.search.text().to_string();
    let data = page.data.borrow().clone();
    let mut shown: Vec<(Row, adw::ActionRow)> = Vec::new();
    let mut groups = Vec::new();
    for group in Group::ALL {
        let mut rows: Vec<&Row> = data
            .iter()
            .filter(|r| r.group == group && sc::matches(r, &text))
            .collect();
        if rows.is_empty() {
            continue;
        }
        // With keys first, then the ones without, each by name.
        rows.sort_by(|a, b| {
            a.keys
                .is_none()
                .cmp(&b.keys.is_none())
                .then_with(|| a.words.cmp(&b.words))
        });
        let g = adw::PreferencesGroup::builder()
            .title(group.words())
            .build();
        if group == Group::Mouse {
            g.set_description(Some(
                "Mouse buttons and the scroll wheel, with a key held. Touchpad gestures are changed in Mouse &amp; touchpad.",
            ));
        }
        for r in rows {
            let row = adw::ActionRow::builder()
                .title(r.words.as_str())
                .use_markup(false)
                .build();
            row.set_widget_name(&format!("sc-row-{}", r.action));
            match &r.keys {
                // A swipe in words: "Swipe four fingers up".
                Some(k) if r.is_gesture() => {
                    let l = gtk::Label::new(Some(&sc::gesture_words(k)));
                    l.add_css_class("dim-label");
                    row.add_suffix(&l);
                }
                Some(k) => row.add_suffix(&keycaps(k)),
                None => {
                    let none = gtk::Label::new(Some("No shortcut"));
                    none.add_css_class("dim-label");
                    row.add_suffix(&none);
                }
            }
            if r.is_gesture() {
                row.set_subtitle("Change it in Mouse & touchpad");
            } else if r.changed() {
                row.set_subtitle(&match &r.default {
                    Some(d) => format!("Changed. Gimbal's: {}", d.words()),
                    None => "Your own".to_string(),
                });
            }
            if r.editable {
                let edit = gtk::Button::builder()
                    .icon_name("document-edit-symbolic")
                    .tooltip_text(if r.keys.is_some() {
                        "Change"
                    } else {
                        "Set a shortcut"
                    })
                    .valign(gtk::Align::Center)
                    .build();
                edit.add_css_class("flat");
                // One action can have several keys: the name says which.
                edit.set_widget_name(&format!(
                    "sc-edit-{}@{}",
                    r.action,
                    r.keys.as_ref().map(|k| k.mango()).unwrap_or_default()
                ));
                let (p, rr) = (page.clone(), r.clone());
                edit.connect_clicked(move |_| show_capture(&p, &rr));
                row.add_suffix(&edit);
                row.set_activatable_widget(Some(&edit));
            }
            g.add(&row);
            shown.push((r.clone(), row));
        }
        page.prefs.add(&g);
        groups.push(g);
    }
    // Noctalia's own panel keys (SK5) and Reset all, when not searching.
    if text.trim().is_empty() {
        let g = adw::PreferencesGroup::builder()
            .title("Inside Noctalia's panels")
            .description("Noctalia's own keys, set in its settings.")
            .build();
        for (title, sub) in NOCTALIA_KEYS {
            g.add(
                &adw::ActionRow::builder()
                    .title(title)
                    .subtitle(sub)
                    .use_markup(false)
                    .build(),
            );
        }
        let open = adw::ButtonRow::builder()
            .title("Change these in Noctalia's settings")
            .end_icon_name("adw-external-link-symbolic")
            .build();
        open.set_widget_name("sc-noctalia");
        open.connect_activated(|_| {
            let _ = gio::Subprocess::newv(
                &[
                    "noctalia".as_ref(),
                    "msg".as_ref(),
                    "settings-open".as_ref(),
                ],
                gio::SubprocessFlags::NONE,
            );
        });
        g.add(&open);
        page.prefs.add(&g);
        groups.push(g);
        let end = adw::PreferencesGroup::new();
        let reset = adw::ButtonRow::builder()
            .title("Reset all shortcuts")
            .build();
        reset.add_css_class("destructive-action");
        reset.set_widget_name("sc-reset-all");
        let p = page.clone();
        reset.connect_activated(move |_| ask_reset(&p));
        end.add(&reset);
        page.prefs.add(&end);
        groups.push(end);
    }
    page.groups.replace(groups);
    page.rows.replace(shown);
}

/// Saves a change: `shortcuts.json`, then `shortcuts.conf` (Mango reloads).
fn save(page: &Rc<ShortcutsPage>, changes: &Changes) {
    match write_changes(&page.paths, changes) {
        Ok(()) => say(page, ""),
        Err(e) => say(page, &e),
    }
    load(page);
}

/// `shortcuts.json`, then `shortcuts.conf` (Mango reloads). The Mouse &
/// touchpad page's gestures save the same way (M8 MT4).
pub fn write_changes(paths: &Paths, changes: &Changes) -> Result<(), String> {
    if let Some(dir) = paths.changes.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&paths.changes, changes.to_json())
        .map_err(|e| format!("couldn't save your shortcuts: {e}"))?;
    let defaults = std::fs::read_to_string(&paths.defaults).unwrap_or_default();
    gm_system::keyboard::write_conf(&paths.conf, &sc::to_conf(&defaults, changes))
}

fn changes(page: &ShortcutsPage) -> Changes {
    Changes::parse(std::fs::read_to_string(&page.paths.changes).ok().as_deref())
}

/// Gives `row` new keys (`None`: no shortcut). Keys another shortcut had are
/// taken from it (the user agreed first).
pub fn set_keys(page: &Rc<ShortcutsPage>, row: &Row, keys: Option<Combo>) {
    let mut c = changes(page);
    if let Some(k) = &keys {
        let other = sc::who_uses(&page.data.borrow(), &row.kind, k)
            .filter(|o| !(o.action == row.action && o.keys == row.keys))
            .cloned();
        if let Some(o) = other {
            c.set(
                &o.action,
                &o.kind,
                o.keys.as_ref(),
                o.default.as_ref(),
                None,
            );
        }
    }
    c.set(
        &row.action,
        &row.kind,
        row.keys.as_ref(),
        row.default.as_ref(),
        keys,
    );
    save(page, &c);
}

/// "Back to default" for one row.
pub fn reset_row(page: &Rc<ShortcutsPage>, row: &Row) {
    let mut c = changes(page);
    c.reset(
        &row.action,
        &row.kind,
        row.keys.as_ref(),
        row.default.as_ref(),
    );
    save(page, &c);
}

fn ask_reset(page: &Rc<ShortcutsPage>) {
    let dialog = adw::AlertDialog::builder()
        .heading("Reset all shortcuts?")
        .body("Every shortcut goes back to Gimbal's, and the ones you added are removed.")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("reset", "Reset");
    dialog.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    let p = page.clone();
    dialog.connect_response(None, move |_, r| {
        p.reset_dialog.replace(None);
        if r == "reset" {
            save(&p, &Changes::parse(None));
        }
    });
    page.reset_dialog.replace(Some(dialog.clone()));
    dialog.present(Some(&page.nav_page));
}

/// Mango's shortcuts held back while keys are being caught (Mango supports
/// keyboard-shortcuts-inhibit), so Alt+Q comes here instead of closing the
/// window.
fn inhibit(widget: &impl IsA<gtk::Widget>, on: bool) {
    let Some(surface) = widget.native().and_then(|n| n.surface()) else {
        return;
    };
    if let Ok(top) = surface.downcast::<gtk::gdk::Toplevel>() {
        if on {
            top.inhibit_system_shortcuts(None::<&gtk::gdk::Event>);
        } else {
            top.restore_system_shortcuts();
        }
    }
}

fn show_capture(page: &Rc<ShortcutsPage>, row: &Row) {
    let prompt = gtk::Label::builder()
        .label(match row.kind.as_str() {
            sc::MOUSE => format!(
                "Hold a key like Super or Alt and click the mouse button for “{}”. Esc cancels.",
                row.words
            ),
            sc::AXIS => format!(
                "Hold a key like Super or Alt and scroll for “{}”. Esc cancels.",
                row.words
            ),
            _ => format!("Press the new keys for “{}”. Esc cancels.", row.words),
        })
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    prompt.set_widget_name("sc-prompt");
    let use_it = gtk::Button::builder()
        .label("Use it here")
        .halign(gtk::Align::Center)
        .build();
    use_it.add_css_class("suggested-action");
    use_it.add_css_class("pill");
    use_it.set_visible(false);
    let remove = gtk::Button::builder().label("Remove shortcut").build();
    remove.set_visible(row.keys.is_some());
    let back = gtk::Button::builder().label("Back to default").build();
    back.set_visible(row.changed() && row.default.is_some() || row.changed() && row.keys.is_some());
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_halign(gtk::Align::Center);
    buttons.append(&remove);
    buttons.append(&back);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.set_margin_top(18);
    content.set_margin_bottom(24);
    content.set_margin_start(24);
    content.set_margin_end(24);
    if let Some(k) = &row.keys {
        let now = keycaps(k);
        now.set_halign(gtk::Align::Center);
        content.append(&now);
    }
    content.append(&prompt);
    content.append(&use_it);
    content.append(&buttons);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title("Change shortcut")
        .content_width(420)
        .child(&view)
        .build();
    let cap = Rc::new(Capture {
        dialog: dialog.clone(),
        row: row.clone(),
        prompt,
        pending: RefCell::default(),
        use_it,
        remove,
        back,
    });
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (p, c) = (page.clone(), cap.clone());
    let kind = row.kind.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        let name = key.name().map(|n| n.to_string()).unwrap_or_default();
        if is_modifier(&name) {
            return glib::Propagation::Stop;
        }
        let mods = mods_of(state);
        if name == "Escape" && mods.is_empty() {
            c.dialog.close();
            return glib::Propagation::Stop;
        }
        // A mouse or scroll binding waits for the click or the scroll.
        if kind != sc::KEY {
            return glib::Propagation::Stop;
        }
        let key_name = key.to_lower().name().map(|n| n.to_string()).unwrap_or(name);
        keys_pressed(&p, &c, Combo::new(&mods, &key_name));
        glib::Propagation::Stop
    });
    dialog.add_controller(keys);
    // M8 MT4: a modifier plus a mouse button, or plus the scroll wheel.
    if row.kind == sc::MOUSE {
        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (p, c) = (page.clone(), cap.clone());
        click.connect_pressed(move |g, _, _, _| {
            let mods = mods_of(g.current_event_state());
            let button = match g.current_button() {
                1 => "btn_left",
                2 => "btn_middle",
                3 => "btn_right",
                _ => return,
            };
            mouse_pressed(&p, &c, Combo::new(&mods, button));
        });
        dialog.add_controller(click);
    }
    if row.kind == sc::AXIS {
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (p, c) = (page.clone(), cap.clone());
        scroll.connect_scroll(move |e, _, dy| {
            let mods = mods_of(e.current_event_state());
            let dir = if dy < 0.0 { "UP" } else { "DOWN" };
            mouse_pressed(&p, &c, Combo::new(&mods, dir));
            glib::Propagation::Stop
        });
        dialog.add_controller(scroll);
    }
    let (p, c) = (page.clone(), cap.clone());
    cap.use_it.connect_clicked(move |_| {
        if let Some(k) = c.pending.take() {
            set_keys(&p, &c.row, Some(k));
            c.dialog.close();
        }
    });
    let (p, c) = (page.clone(), cap.clone());
    cap.remove.connect_clicked(move |_| {
        set_keys(&p, &c.row, None);
        c.dialog.close();
    });
    let (p, c) = (page.clone(), cap.clone());
    cap.back.connect_clicked(move |_| {
        reset_row(&p, &c.row);
        c.dialog.close();
    });
    let p = page.clone();
    dialog.connect_closed(move |d| {
        inhibit(d, false);
        p.capture.replace(None);
    });
    page.capture.replace(Some(cap));
    dialog.present(Some(&page.nav_page));
    inhibit(&dialog, true);
}

fn mods_of(state: gtk::gdk::ModifierType) -> Vec<Mod> {
    let mut mods = Vec::new();
    if state.contains(gtk::gdk::ModifierType::SUPER_MASK)
        || state.contains(gtk::gdk::ModifierType::META_MASK)
    {
        mods.push(Mod::Super);
    }
    if state.contains(gtk::gdk::ModifierType::CONTROL_MASK) {
        mods.push(Mod::Ctrl);
    }
    if state.contains(gtk::gdk::ModifierType::ALT_MASK) {
        mods.push(Mod::Alt);
    }
    if state.contains(gtk::gdk::ModifierType::SHIFT_MASK) {
        mods.push(Mod::Shift);
    }
    mods
}

/// A click or a scroll in the capture dialog (M8 MT4). The left and right
/// buttons and the wheel need a key held, or every click and scroll would
/// be taken from the apps.
pub fn mouse_pressed(page: &Rc<ShortcutsPage>, cap: &Rc<Capture>, combo: Combo) {
    if combo.mods.is_empty() && combo.key != "btn_middle" {
        cap.prompt
            .set_label("Hold a key like Super or Alt while you click or scroll, so the click still works in apps.");
        return;
    }
    keys_pressed(page, cap, combo);
}

fn is_modifier(name: &str) -> bool {
    matches!(
        name,
        "Shift_L"
            | "Shift_R"
            | "Control_L"
            | "Control_R"
            | "Alt_L"
            | "Alt_R"
            | "Super_L"
            | "Super_R"
            | "Meta_L"
            | "Meta_R"
            | "ISO_Level3_Shift"
            | "Caps_Lock"
            | "Hyper_L"
            | "Hyper_R"
    )
}

/// Keys pressed in the capture dialog: used at once, or after "Use it
/// here" when another shortcut has them (SK3).
pub fn keys_pressed(page: &Rc<ShortcutsPage>, cap: &Rc<Capture>, keys: Combo) {
    if cap.row.keys.as_ref() == Some(&keys) {
        cap.dialog.close();
        return;
    }
    let other = sc::who_uses(&page.data.borrow(), &cap.row.kind, &keys).cloned();
    match other {
        Some(o) => {
            let mut text = format!(
                "{} already does “{}”. Use it for “{}” instead? “{}” is left with no shortcut.",
                keys.words(),
                o.words,
                cap.row.words,
                o.words
            );
            if o.important {
                text.push_str(" Gimbal relies on it, so make sure you know another way.");
            }
            cap.prompt.set_label(&text);
            cap.pending.replace(Some(keys));
            cap.use_it.set_visible(true);
        }
        None => {
            set_keys(page, &cap.row, Some(keys));
            cap.dialog.close();
        }
    }
}
