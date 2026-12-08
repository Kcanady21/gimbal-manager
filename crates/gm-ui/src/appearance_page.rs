// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Appearance (gimbal-manager-prompts/M20-appearance.md): the
//! style (Noctalia's, read only), fonts, your own fonts, the pointer style
//! and the title-bar buttons.
//!
//! - Light and dark, the colors and the wallpaper are Noctalia's (D17): the
//!   rows show them and two buttons open Noctalia's settings there (AP2).
//! - Fonts and title-bar buttons are GSettings', as the person; apps follow
//!   through the settings portal (AP3, AP6).
//! - The pointer style goes to `~/.config/mango/appearance.conf`, GSettings'
//!   `cursor-theme` and `~/.config/environment.d/gimbal-pointer.conf` (AP5).
//!
//! The stand-in (`apps_page::Source::Fake`) keeps the keys in its folder's
//! `appearance-keys.json`, finds pointer themes in `appearance-icons/`,
//! Noctalia's answers in `appearance-noctalia.json`, the person's fonts in
//! `fonts/`, writes `mango/appearance.conf` and
//! `environment.d/gimbal-pointer.conf` there, and records calls in
//! `appearance-calls`. `appearance-fails` makes the next change fail with
//! its text.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::appearance::{self as ap, Buttons, Keys, MangoFile, Noctalia};
use gm_system::appearance as sa;
use gm_system::theming as st;

use crate::apps_page::{AppsPage, Source};

/// The three font keys: id, title, subtitle.
const FONTS: [(&str, &str, &str); 3] = [
    ("font", "Interface", "Menus, buttons and labels in apps"),
    ("document", "Documents", "Text in documents and web pages"),
    ("monospace", "Monospace", "Code and terminals"),
];

/// Preview size for pointers.
const PREVIEW: u32 = 32;

pub struct AppearancePage {
    pub root: gtk::Widget,
    fake: Option<PathBuf>,
    pub mode: adw::ActionRow,
    pub colors: adw::ActionRow,
    pub wallpaper: adw::ActionRow,
    pub wallpaper_pic: gtk::Picture,
    pub change_style: gtk::Button,
    pub change_wallpaper: gtk::Button,
    pub fonts: Vec<(&'static str, adw::ActionRow, gtk::FontDialogButton)>,
    pub fonts_reset: adw::ButtonRow,
    pub own_group: adw::PreferencesGroup,
    pub own_rows: RefCell<Vec<(PathBuf, adw::ActionRow, gtk::Button)>>,
    pub add_fonts: adw::ButtonRow,
    pub fonts_note: gtk::Label,
    pub pointer_group: adw::PreferencesGroup,
    pub pointer_rows: RefCell<Vec<(String, adw::ActionRow, gtk::Image)>>,
    /// "Flatpak apps use this style" (M25).
    pub flatpak_theme: adw::SwitchRow,
    pub minimize: adw::SwitchRow,
    pub maximize: adw::SwitchRow,
    pub side: adw::ComboRow,
    pub status: gtk::Label,
    pub keys: RefCell<Keys>,
    wallpaper_shown: RefCell<String>,
    filling: Cell<bool>,
    watching: Cell<bool>,
    /// Settings → Appearance → Windows (M22).
    pub windows: Rc<crate::windows_group::WindowsGroup>,
}

fn group(title: &str, description: Option<&str>) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title(title).build();
    if let Some(d) = description {
        g.set_description(Some(d));
    }
    g
}

pub fn build(apps: Rc<AppsPage>) -> Rc<AppearancePage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };

    // Style (Noctalia's).
    let style = group("Style", Some(ap::STYLE_NOTE));
    let change_style = gtk::Button::builder()
        .label("Change style…")
        .valign(gtk::Align::Center)
        .build();
    change_style.set_widget_name("ap-change-style");
    let mode = adw::ActionRow::builder()
        .title("Light or dark")
        .use_markup(false)
        .build();
    mode.add_suffix(&change_style);
    let colors = adw::ActionRow::builder()
        .title("Colors")
        .use_markup(false)
        .build();
    let wallpaper_pic = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .width_request(96)
        .height_request(54)
        .can_shrink(true)
        .valign(gtk::Align::Center)
        .build();
    wallpaper_pic.add_css_class("card");
    wallpaper_pic.set_overflow(gtk::Overflow::Hidden);
    let change_wallpaper = gtk::Button::builder()
        .label("Change wallpaper…")
        .valign(gtk::Align::Center)
        .build();
    change_wallpaper.set_widget_name("ap-change-wallpaper");
    let wallpaper = adw::ActionRow::builder()
        .title("Wallpaper")
        .use_markup(false)
        .build();
    wallpaper.add_prefix(&wallpaper_pic);
    wallpaper.add_suffix(&change_wallpaper);
    // M25 TH4: Flatpak apps may read Noctalia's GTK colours.
    let flatpak_theme = adw::SwitchRow::builder()
        .title(gm_core::theming::FLATPAK_TITLE)
        .subtitle(gm_core::theming::FLATPAK_NOTE)
        .use_markup(false)
        .build();
    flatpak_theme.set_widget_name("ap-flatpak-theme");
    for r in [
        mode.upcast_ref::<gtk::Widget>(),
        colors.upcast_ref(),
        wallpaper.upcast_ref(),
        flatpak_theme.upcast_ref(),
    ] {
        style.add(r);
    }

    // Fonts.
    let fonts_group = group("Fonts", Some(ap::FONTS_NOTE));
    let mut fonts = Vec::new();
    for (id, title, subtitle) in FONTS {
        let button = gtk::FontDialogButton::new(Some(gtk::FontDialog::new()));
        button.set_level(gtk::FontLevel::Font);
        button.set_valign(gtk::Align::Center);
        button.set_widget_name(&format!("ap-font-{id}"));
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(subtitle)
            .build();
        row.add_suffix(&button);
        fonts_group.add(&row);
        fonts.push((id, row, button));
    }
    let fonts_reset = adw::ButtonRow::builder()
        .title("Back to Gimbal's fonts")
        .build();
    fonts_reset.set_widget_name("ap-fonts-reset");
    fonts_group.add(&fonts_reset);

    // Your fonts.
    let own_group = group("Your fonts", Some("Fonts you added, for you only."));
    let add_fonts = adw::ButtonRow::builder()
        .title("Add fonts…")
        .start_icon_name("list-add-symbolic")
        .build();
    add_fonts.set_widget_name("ap-add-fonts");
    own_group.add(&add_fonts);
    let fonts_note = gtk::Label::builder()
        .label(ap::NEW_FONTS_NOTE)
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    fonts_note.add_css_class("dim-label");
    own_group.add(&fonts_note);

    // Pointer.
    let pointer_group = group("Pointer", Some(ap::POINTER_NOTE));

    // Title bar buttons.
    let buttons = group(
        "Title bar buttons",
        Some("In apps that draw their own title bar. Close is always there."),
    );
    let minimize = adw::SwitchRow::builder().title("Minimize").build();
    minimize.set_widget_name("ap-minimize");
    let maximize = adw::SwitchRow::builder().title("Maximize").build();
    maximize.set_widget_name("ap-maximize");
    let side = adw::ComboRow::builder()
        .title("Buttons")
        .model(&gtk::StringList::new(&["On the right", "On the left"]))
        .build();
    side.set_widget_name("ap-side");
    for r in [
        minimize.upcast_ref::<gtk::Widget>(),
        maximize.upcast_ref(),
        side.upcast_ref(),
    ] {
        buttons.add(r);
    }

    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.add_css_class("error");
    status.set_widget_name("ap-status");
    let status_group = adw::PreferencesGroup::new();
    status_group.add(&status);

    let windows_path = match &fake {
        Some(dir) => dir.join("mango").join(ap::FILE_NAME),
        None => sa::mango_path(),
    };
    let windows = crate::windows_group::build(fake.clone(), windows_path, status.clone());
    let page = adw::PreferencesPage::new();
    for g in [
        &status_group,
        &style,
        &fonts_group,
        &own_group,
        &pointer_group,
        &buttons,
        &windows.group,
    ] {
        page.add(g);
    }
    let ap = Rc::new(AppearancePage {
        root: page.upcast(),
        fake,
        mode,
        colors,
        wallpaper,
        wallpaper_pic,
        change_style,
        change_wallpaper,
        fonts,
        fonts_reset,
        own_group,
        own_rows: RefCell::default(),
        add_fonts,
        fonts_note,
        pointer_group,
        pointer_rows: RefCell::default(),
        flatpak_theme,
        minimize,
        maximize,
        side,
        status,
        keys: RefCell::new(Keys::default()),
        wallpaper_shown: RefCell::default(),
        filling: Cell::new(false),
        watching: Cell::new(false),
        windows,
    });
    let p = ap.clone();
    ap.change_style
        .connect_clicked(move |_| open_noctalia(&p, "appearance"));
    let p = ap.clone();
    ap.change_wallpaper
        .connect_clicked(move |_| open_noctalia(&p, "wallpaper"));
    for (id, _, button) in &ap.fonts {
        let (p, id) = (ap.clone(), *id);
        button.connect_font_desc_notify(move |b| {
            if p.filling.get() {
                return;
            }
            if let Some(d) = b.font_desc() {
                set_font(&p, id, &d.to_str());
            }
        });
    }
    let p = ap.clone();
    ap.fonts_reset.connect_activated(move |_| reset_fonts(&p));
    let p = ap.clone();
    ap.add_fonts.connect_activated(move |_| choose_fonts(&p));
    let p = ap.clone();
    ap.flatpak_theme
        .connect_active_notify(move |_| flatpak_theme_changed(&p));
    for s in [&ap.minimize, &ap.maximize] {
        let p = ap.clone();
        s.connect_active_notify(move |_| buttons_changed(&p));
    }
    let p = ap.clone();
    ap.side
        .connect_selected_notify(move |_| buttons_changed(&p));
    let p = ap.clone();
    ap.root.connect_map(move |w| {
        refresh(&p);
        watch_window(&p, w);
    });
    ap
}

/// Noctalia's style is read again whenever the window comes back to the
/// front while the page is shown (the person may have just changed it in
/// Noctalia's settings).
fn watch_window(page: &Rc<AppearancePage>, w: &gtk::Widget) {
    if page.watching.get() {
        return;
    }
    let Some(window) = w.root().and_downcast::<gtk::Window>() else {
        return;
    };
    page.watching.set(true);
    let p = page.clone();
    window.connect_is_active_notify(move |win| {
        if win.is_active() && p.root.is_mapped() {
            refresh_style(&p);
        }
    });
}

fn calls(page: &AppearancePage, line: &str) {
    if let Some(dir) = &page.fake {
        let _ = crate::apps_page::append_line(&dir.join("appearance-calls"), line);
    }
}

fn say(page: &AppearancePage, text: &str) {
    page.status.set_label(text);
    page.status.set_visible(!text.is_empty());
}

fn fake_fail(page: &AppearancePage) -> Result<(), String> {
    if let Some(dir) = &page.fake
        && let Ok(t) = std::fs::read_to_string(dir.join("appearance-fails"))
    {
        let _ = std::fs::remove_file(dir.join("appearance-fails"));
        return Err(t.trim().to_string());
    }
    Ok(())
}

fn mango_path(page: &AppearancePage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("mango").join(ap::FILE_NAME),
        None => sa::mango_path(),
    }
}

fn env_path(page: &AppearancePage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("environment.d").join(ap::ENV_FILE),
        None => sa::env_path(),
    }
}

fn fonts_dir(page: &AppearancePage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("fonts"),
        None => sa::fonts_dir(),
    }
}

fn read_keys(page: &AppearancePage) -> Keys {
    match &page.fake {
        Some(dir) => std::fs::read_to_string(dir.join("appearance-keys.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default(),
        None => sa::read_keys(),
    }
}

fn write_keys(page: &AppearancePage, k: &Keys) -> Result<(), String> {
    match &page.fake {
        Some(dir) => std::fs::write(
            dir.join("appearance-keys.json"),
            serde_json::to_string(k).unwrap_or_default(),
        )
        .map_err(|e| e.to_string()),
        None => sa::write_keys(k),
    }
}

/// Back to the system's defaults for these keys (Gimbal's).
fn reset_keys(page: &AppearancePage, names: &[&str]) {
    match &page.fake {
        Some(_) => {
            let mut k = read_keys(page);
            let d = Keys::default();
            for n in names {
                match *n {
                    "font-name" => k.font = d.font.clone(),
                    "document-font-name" => k.document_font = d.document_font.clone(),
                    "monospace-font-name" => k.monospace_font = d.monospace_font.clone(),
                    "cursor-theme" => k.cursor_theme = d.cursor_theme.clone(),
                    _ => {}
                }
            }
            let _ = write_keys(page, &k);
            calls(page, &format!("reset {}", names.join(" ")));
        }
        None => sa::reset_keys(names),
    }
}

fn themes(page: &AppearancePage) -> Vec<sa::Theme> {
    let dirs = match &page.fake {
        Some(dir) => vec![dir.join("appearance-icons")],
        None => sa::icon_dirs(),
    };
    sa::themes(&dirs, PREVIEW)
}

/// The pointer Mango draws now: the page's file, or Gimbal's.
pub fn current_pointer(page: &AppearancePage) -> String {
    MangoFile::parse(&std::fs::read_to_string(mango_path(page)).unwrap_or_default())
        .cursor_theme
        .unwrap_or_else(|| ap::GIMBAL_POINTER.to_string())
}

/// Shows what's set (read again each time the page is shown).
pub fn refresh(page: &Rc<AppearancePage>) {
    let k = read_keys(page);
    page.filling.set(true);
    for (id, row, button) in &page.fonts {
        let name = font_key(&k, id);
        button.set_font_desc(&gtk::pango::FontDescription::from_string(name));
        row.set_tooltip_text(Some(&ap::font_words(name)));
    }
    page.fonts_reset.set_visible(!k.gimbal_fonts());
    let b = Buttons::parse(&k.button_layout);
    page.minimize.set_active(b.minimize);
    page.maximize.set_active(b.maximize);
    page.side.set_selected(u32::from(b.left));
    let on = st::read_settings(&theming_path(page)).flatpak;
    page.flatpak_theme.set_active(on);
    let blocked = gm_core::theming::blocked(&st::read_override(&override_path(page)));
    page.flatpak_theme
        .set_subtitle(&gm_core::theming::flatpak_words(on, &blocked));
    page.keys.replace(k);
    page.filling.set(false);
    refresh_pointers(page);
    refresh_own_fonts(page);
    refresh_style(page);
    crate::windows_group::refresh(&page.windows);
}

fn font_key<'a>(k: &'a Keys, id: &str) -> &'a str {
    match id {
        "document" => &k.document_font,
        "monospace" => &k.monospace_font,
        _ => &k.font,
    }
}

fn texture(img: &gm_core::appearance::CursorImage) -> gtk::gdk::MemoryTexture {
    let bytes = glib::Bytes::from(&img.pixels);
    gtk::gdk::MemoryTexture::new(
        img.width as i32,
        img.height as i32,
        gtk::gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &bytes,
        img.width as usize * 4,
    )
}

/// The pointer rows: only the check moves when the same themes are there
/// (rebuilding the rows would make the page jump).
fn refresh_pointers(page: &Rc<AppearancePage>) {
    let now = current_pointer(page);
    let found = themes(page);
    {
        let rows = page.pointer_rows.borrow();
        if rows.len() == found.len() && rows.iter().zip(&found).all(|((n, _, _), t)| *n == t.name) {
            for (n, _, check) in rows.iter() {
                check.set_visible(*n == now);
            }
            return;
        }
    }
    for (_, r, _) in page.pointer_rows.borrow_mut().drain(..) {
        page.pointer_group.remove(&r);
    }
    let mut rows = Vec::new();
    for t in found {
        let title = if t.name == ap::GIMBAL_POINTER {
            format!("{} (Gimbal's choice)", t.words)
        } else {
            t.words.clone()
        };
        let r = adw::ActionRow::builder()
            .title(title)
            .activatable(true)
            .use_markup(false)
            .build();
        r.set_widget_name(&format!("ap-pointer-{}", t.name));
        let pic = gtk::Picture::builder()
            .width_request(PREVIEW as i32)
            .height_request(PREVIEW as i32)
            .can_shrink(false)
            .valign(gtk::Align::Center)
            .build();
        if let Some(img) = &t.preview {
            pic.set_paintable(Some(&texture(img)));
        }
        r.add_prefix(&pic);
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.set_visible(t.name == now);
        r.add_suffix(&check);
        let (p, name) = (page.clone(), t.name.clone());
        r.connect_activated(move |_| set_pointer(&p, &name));
        page.pointer_group.add(&r);
        rows.push((t.name, r, check));
    }
    page.pointer_rows.replace(rows);
}

fn refresh_own_fonts(page: &Rc<AppearancePage>) {
    let found = sa::own_fonts(&fonts_dir(page));
    {
        let rows = page.own_rows.borrow();
        if rows.len() == found.len() && rows.iter().zip(&found).all(|((p, _, _), f)| *p == f.path) {
            return;
        }
    }
    for (_, r, _) in page.own_rows.borrow_mut().drain(..) {
        page.own_group.remove(&r);
    }
    let mut rows = Vec::new();
    for f in found {
        let r = adw::ActionRow::builder()
            .title(&f.name)
            .use_markup(false)
            .build();
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Remove")
            .valign(gtk::Align::Center)
            .build();
        remove.add_css_class("flat");
        r.add_suffix(&remove);
        let (p, path) = (page.clone(), f.path.clone());
        remove.connect_clicked(move |_| remove_font(&p, &path));
        page.own_group.add(&r);
        rows.push((f.path, r, remove));
    }
    page.own_rows.replace(rows);
}

fn show_style(page: &AppearancePage, n: Option<Noctalia>) {
    let Some(n) = n else {
        page.mode.set_subtitle("Noctalia isn't running");
        page.colors.set_subtitle("");
        page.wallpaper.set_subtitle("");
        page.wallpaper_pic.set_paintable(gtk::gdk::Paintable::NONE);
        page.wallpaper_shown.replace(String::new());
        page.change_style.set_sensitive(false);
        page.change_wallpaper.set_sensitive(false);
        return;
    };
    page.mode.set_subtitle(&ap::mode_words(&n.mode));
    page.colors.set_subtitle(&ap::colors_words(&n.colors));
    let file = Path::new(&n.wallpaper);
    page.wallpaper
        .set_subtitle(&ap::wallpaper_words(&n.wallpaper));
    if *page.wallpaper_shown.borrow() != n.wallpaper {
        if n.wallpaper.is_empty() {
            page.wallpaper_pic.set_paintable(gtk::gdk::Paintable::NONE);
        } else {
            page.wallpaper_pic.set_filename(Some(file));
        }
        page.wallpaper_shown.replace(n.wallpaper.clone());
    }
    page.change_style.set_sensitive(true);
    page.change_wallpaper.set_sensitive(true);
}

/// Noctalia's style: read from the stand-in's file, or with `noctalia msg`
/// off the main thread.
fn refresh_style(page: &Rc<AppearancePage>) {
    if let Some(dir) = &page.fake {
        let n = std::fs::read_to_string(dir.join("appearance-noctalia.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        show_style(page, n);
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Ok(n) = gio::spawn_blocking(sa::read_noctalia).await {
            show_style(&p, n);
        }
    });
}

/// Saves the keys; on failure the page shows what's in effect again.
fn save_keys(page: &Rc<AppearancePage>, k: Keys) {
    match fake_fail(page).and_then(|()| write_keys(page, &k)) {
        Ok(()) => say(page, ""),
        Err(e) => say(page, &e),
    }
    refresh(page);
}

/// A font button changed.
pub fn set_font(page: &Rc<AppearancePage>, id: &str, name: &str) {
    let mut k = page.keys.borrow().clone();
    if font_key(&k, id) == name {
        return;
    }
    match id {
        "document" => k.document_font = name.to_string(),
        "monospace" => k.monospace_font = name.to_string(),
        _ => k.font = name.to_string(),
    }
    save_keys(page, k);
}

/// Back to Gimbal's fonts.
pub fn reset_fonts(page: &Rc<AppearancePage>) {
    match fake_fail(page) {
        Ok(()) => {
            reset_keys(
                page,
                &["font-name", "document-font-name", "monospace-font-name"],
            );
            say(page, "");
        }
        Err(e) => say(page, &e),
    }
    refresh(page);
}

fn theming_path(page: &AppearancePage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("gimbal").join(gm_core::theming::FILE_NAME),
        None => st::settings_path(),
    }
}

fn override_path(page: &AppearancePage) -> PathBuf {
    match &page.fake {
        Some(dir) => dir.join("flatpak-overrides").join("global"),
        None => st::override_path(),
    }
}

/// M25: the Flatpak switch moved. The choice is kept, then the override
/// follows it; Flatpak reads it when an app starts.
fn flatpak_theme_changed(page: &Rc<AppearancePage>) {
    if page.filling.get() {
        return;
    }
    let on = page.flatpak_theme.is_active();
    // The switch also reports being put back after a failed save; nothing
    // changed then (as the title-bar switches, buttons_changed).
    if on == st::read_settings(&theming_path(page)).flatpak {
        return;
    }
    let r = fake_fail(page).and_then(|()| {
        st::write_settings(
            &theming_path(page),
            &gm_core::theming::Theming { flatpak: on },
        )?;
        st::apply(&override_path(page), on)
    });
    match r {
        Ok(_) => {
            calls(
                page,
                &format!("flatpak-theme {}", if on { "on" } else { "off" }),
            );
            say(page, "");
        }
        Err(e) => say(page, &e),
    }
    refresh(page);
}

/// The title-bar switches or side changed.
fn buttons_changed(page: &Rc<AppearancePage>) {
    if page.filling.get() {
        return;
    }
    let mut k = page.keys.borrow().clone();
    let mut b = Buttons::parse(&k.button_layout);
    b.minimize = page.minimize.is_active();
    b.maximize = page.maximize.is_active();
    b.left = page.side.selected() == 1;
    let layout = b.to_layout();
    if layout == k.button_layout {
        return;
    }
    k.button_layout = layout;
    save_keys(page, k);
}

/// A pointer style chosen: Mango's file, GSettings and X11 apps' file.
/// Gimbal's own takes all three away.
pub fn set_pointer(page: &Rc<AppearancePage>, name: &str) {
    let r = fake_fail(page).and_then(|()| {
        let path = mango_path(page);
        let mut file = MangoFile::parse(&std::fs::read_to_string(&path).unwrap_or_default());
        if name == ap::GIMBAL_POINTER {
            file.cursor_theme = None;
            if file.is_empty() {
                sa::remove_file(&path)?;
            } else {
                sa::write_file(&path, &file.to_text())?;
            }
            sa::remove_file(&env_path(page))?;
            reset_keys(page, &["cursor-theme"]);
            Ok(())
        } else {
            file.cursor_theme = Some(name.to_string());
            sa::write_file(&path, &file.to_text())?;
            sa::write_file(&env_path(page), &ap::env_text(name))?;
            let mut k = read_keys(page);
            k.cursor_theme = name.to_string();
            write_keys(page, &k)
        }
    });
    match r {
        Ok(()) => say(page, ""),
        Err(e) => say(page, &e),
    }
    refresh(page);
}

/// Add fonts…: a file dialog for font files.
fn choose_fonts(page: &Rc<AppearancePage>) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Fonts"));
    for ext in ap::FONT_EXTENSIONS {
        filter.add_suffix(ext);
    }
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title("Add fonts")
        .accept_label("Add")
        .filters(&filters)
        .default_filter(&filter)
        .build();
    let window = page
        .root
        .root()
        .and_then(|r| r.downcast::<gtk::Window>().ok());
    let p = page.clone();
    dialog.open_multiple(window.as_ref(), gio::Cancellable::NONE, move |res| {
        let Ok(list) = res else {
            return;
        };
        let files: Vec<PathBuf> = (0..list.n_items())
            .filter_map(|i| list.item(i).and_downcast::<gio::File>())
            .filter_map(|f| f.path())
            .collect();
        add_font_files(&p, &files);
    });
}

fn fc_cache(page: &AppearancePage) {
    match &page.fake {
        Some(_) => calls(page, "fc-cache"),
        None => sa::fc_cache(&fonts_dir(page)),
    }
}

/// Copies font files into the person's fonts folder.
pub fn add_font_files(page: &Rc<AppearancePage>, files: &[PathBuf]) {
    let r = fake_fail(page).and_then(|()| sa::add_fonts(&fonts_dir(page), files));
    match r {
        Ok(0) => say(page, "Those aren't font files (.ttf, .otf, .ttc)."),
        Ok(_) => {
            fc_cache(page);
            say(page, "");
            page.fonts_note.set_visible(true);
        }
        Err(e) => say(page, &e),
    }
    refresh(page);
}

/// Removes one of the person's fonts.
pub fn remove_font(page: &Rc<AppearancePage>, path: &Path) {
    let r = fake_fail(page).and_then(|()| sa::remove_file(path));
    match r {
        Ok(()) => {
            fc_cache(page);
            say(page, "");
        }
        Err(e) => say(page, &e),
    }
    refresh(page);
}

/// Opens Noctalia's settings at its Appearance or Wallpaper section (D17).
fn open_noctalia(page: &AppearancePage, section: &str) {
    match &page.fake {
        Some(_) => calls(page, &format!("noctalia {section}")),
        None => sa::open_noctalia(section),
    }
}
