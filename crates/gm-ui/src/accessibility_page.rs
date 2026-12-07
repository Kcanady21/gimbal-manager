// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Accessibility (gimbal-manager-prompts/M17-accessibility.md):
//! text size, high contrast, pointer size, shake to find the pointer and
//! reduce animation.
//!
//! - GTK's settings through GSettings, as the person (AC2, AC3); apps
//!   follow through the settings portal.
//! - Mango's in `~/.config/mango/accessibility.conf`, which Mango reloads on
//!   its own.
//! - Noctalia's own size and animations are Noctalia's (D17): a note and a
//!   button that opens its settings.
//!
//! The stand-in (`apps_page::Source::Fake`) keeps GTK's values in its
//! folder's `accessibility-gtk.json`, writes `mango/accessibility.conf`
//! there, and records Noctalia's button in `accessibility-calls`.
//! `accessibility-fails` makes saving fail with its text.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::accessibility::{self as ax, Gtk, MangoFile, Settings};

use crate::apps_page::{AppsPage, Source};

pub struct AccessibilityPage {
    pub root: gtk::Widget,
    fake: Option<PathBuf>,
    pub text: adw::ComboRow,
    pub contrast: adw::SwitchRow,
    pub pointer: adw::ComboRow,
    pub shake: adw::SwitchRow,
    pub reduce: adw::SwitchRow,
    pub noctalia: gtk::Button,
    pub status: gtk::Label,
    filling: Cell<bool>,
}

fn combo(title: &str, words: Vec<String>, name: &str) -> adw::ComboRow {
    let refs: Vec<&str> = words.iter().map(String::as_str).collect();
    let r = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&refs))
        .build();
    r.set_widget_name(name);
    r
}

fn switch(title: &str, subtitle: &str, name: &str) -> adw::SwitchRow {
    let r = adw::SwitchRow::builder()
        .title(title)
        .subtitle(subtitle)
        .build();
    r.set_widget_name(name);
    r
}

pub fn build(apps: Rc<AppsPage>) -> Rc<AccessibilityPage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };
    let text = combo(
        "Text size",
        (0..ax::TEXT_SIZES.len()).map(ax::text_words).collect(),
        "ax-text",
    );
    text.set_subtitle("In apps. Some use it when they next start.");
    let contrast = switch(
        "High contrast",
        "Stronger outlines and colours in apps",
        "ax-contrast",
    );
    let pointer = combo(
        "Pointer size",
        (0..ax::POINTER_SIZES.len())
            .map(ax::pointer_words)
            .collect(),
        "ax-pointer",
    );
    let shake = switch(
        "Shake to find the pointer",
        "Shake the mouse quickly and the pointer grows for a moment",
        "ax-shake",
    );
    let reduce = switch(
        "Reduce animation",
        "Windows and apps change without moving or fading",
        "ax-reduce",
    );
    let seeing = adw::PreferencesGroup::builder().title("Seeing").build();
    for r in [
        text.upcast_ref::<gtk::Widget>(),
        contrast.upcast_ref(),
        pointer.upcast_ref(),
        shake.upcast_ref(),
        reduce.upcast_ref(),
    ] {
        seeing.add(r);
    }
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.add_css_class("error");
    status.set_widget_name("ax-status");
    seeing.add(&status);

    let noctalia = gtk::Button::builder()
        .label("Noctalia's settings")
        .valign(gtk::Align::Center)
        .build();
    noctalia.set_widget_name("ax-noctalia");
    let note = adw::ActionRow::builder()
        .title("The bar and panels")
        .subtitle(
            "Noctalia's bar and panels have their own size and animations, in Noctalia's settings.",
        )
        .subtitle_lines(0)
        .build();
    note.add_suffix(&noctalia);
    let shell = adw::PreferencesGroup::new();
    shell.add(&note);

    let page = adw::PreferencesPage::new();
    page.add(&seeing);
    page.add(&shell);
    let ap = Rc::new(AccessibilityPage {
        root: page.upcast(),
        fake,
        text,
        contrast,
        pointer,
        shake,
        reduce,
        noctalia,
        status,
        filling: Cell::new(false),
    });
    let p = ap.clone();
    ap.text.connect_selected_notify(move |_| changed(&p));
    let p = ap.clone();
    ap.pointer.connect_selected_notify(move |_| changed(&p));
    for s in [&ap.contrast, &ap.shake, &ap.reduce] {
        let p = ap.clone();
        s.connect_active_notify(move |_| changed(&p));
    }
    let p = ap.clone();
    ap.noctalia.connect_clicked(move |_| open_noctalia(&p));
    let p = ap.clone();
    ap.root.connect_map(move |_| refresh(&p));
    refresh(&ap);
    ap
}

fn file_path(page: &AccessibilityPage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("mango").join(ax::FILE_NAME),
        None => gm_system::accessibility::file_path(),
    }
}

fn read_gtk(page: &AccessibilityPage) -> Gtk {
    match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("accessibility-gtk.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default(),
        None => gm_system::accessibility::read_gtk(),
    }
}

/// What's set now.
pub fn current(page: &AccessibilityPage) -> Settings {
    let file = MangoFile::parse(&std::fs::read_to_string(file_path(page)).unwrap_or_default());
    Settings::read(&read_gtk(page), &file)
}

/// Shows what's set (read again each time the page is shown: something
/// else may have changed GTK's settings).
pub fn refresh(page: &AccessibilityPage) {
    let s = current(page);
    page.filling.set(true);
    page.text.set_selected(s.text as u32);
    page.contrast.set_active(s.high_contrast);
    page.pointer.set_selected(s.pointer as u32);
    page.shake.set_active(s.shake);
    page.reduce.set_active(s.reduce_animation);
    page.filling.set(false);
}

fn chosen(page: &AccessibilityPage) -> Settings {
    Settings {
        text: page.text.selected() as usize,
        high_contrast: page.contrast.is_active(),
        pointer: page.pointer.selected() as usize,
        shake: page.shake.is_active(),
        reduce_animation: page.reduce.is_active(),
    }
}

fn save(page: &AccessibilityPage, s: &Settings) -> Result<(), String> {
    if let Some(dir) = &page.fake
        && let Ok(text) = std::fs::read_to_string(dir.join("accessibility-fails"))
    {
        return Err(text.trim().to_string());
    }
    match &page.fake {
        Some(dir) => std::fs::write(
            dir.join("accessibility-gtk.json"),
            serde_json::to_string(&s.gtk()).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?,
        None => gm_system::accessibility::write_gtk(&s.gtk())?,
    }
    gm_system::accessibility::write_file(&file_path(page), &s.file().to_text())
}

/// A control changed: both sides saved at once; on failure the page shows
/// what's in effect again.
fn changed(page: &AccessibilityPage) {
    if page.filling.get() {
        return;
    }
    let s = chosen(page);
    match save(page, &s) {
        Ok(()) => page.status.set_visible(false),
        Err(e) => {
            page.status.set_label(&e);
            page.status.set_visible(true);
            refresh(page);
        }
    }
}

/// Opens Noctalia's settings (D17: its own size and animations are there).
fn open_noctalia(page: &AccessibilityPage) {
    if let Some(dir) = &page.fake {
        let _ = crate::apps_page::append_line(&dir.join("accessibility-calls"), "noctalia");
        return;
    }
    let _ = gio::Subprocess::newv(
        &[
            "noctalia".as_ref(),
            "msg".as_ref(),
            "settings-open".as_ref(),
        ],
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    );
}
