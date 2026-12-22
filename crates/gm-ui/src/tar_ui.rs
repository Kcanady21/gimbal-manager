// SPDX-License-Identifier: GPL-3.0-or-later
//! Tar archive install UI (gimbal-manager-prompts/M52-apps-from-a-tar.md,
//! Part C): "Reading the file…" with Cancel, then the preview with the
//! NixOS/recipe/Gimbal choice first (T1), program picker when unsure (T6),
//! editable name, command-only menu switch (T7), updater/Vulkan notes (T9),
//! screener label and connections (T8), and Install / Cancel (no Run once).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use adw::prelude::*;
use gm_core::apps::{TarApp, TarMenu};
use gm_core::nixindex::{self, TarEntry};
use gm_core::page::{DebCheck, KindRow, Page, State};
use gm_core::tarapp;
use gm_system::TarPreview;

use crate::apps_page::{AppsPage, Job, remove_button, run, set_note};

/// The open tar preview dialog.
pub struct TarForm {
    pub dialog: adw::AlertDialog,
    pub preview: TarPreview,
    pub path: PathBuf,
    pub alt: Option<TarEntry>,
    pub use_alt: Option<gtk::CheckButton>,
    pub name_entry: adw::EntryRow,
    pub program_row: adw::ComboRow,
    pub menu_switch: Option<adw::SwitchRow>,
    pub screen_box: gtk::Box,
    pub screen: RefCell<Option<crate::screen_ui::Outcome>>,
    pub screen_cancel: RefCell<gio::Cancellable>,
    pub screen_done: Cell<bool>,
    pub tried_program: RefCell<Option<String>>,
}

fn small(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .xalign(0.0)
        .build();
    l.add_css_class(class);
    l.add_css_class("caption");
    l
}

/// Builds the JSON fields passed to gimbald's `InstallTar`.
pub fn fields_json(preview: &TarPreview, name: &str, program: &str, add_menu: bool) -> String {
    let info = &preview.info;
    let menu = add_menu.then(|| {
        let (icon, icon_asar) = match &info.icon {
            Some(tarapp::IconSource::File(s)) => (s.clone(), String::new()),
            Some(tarapp::IconSource::Asar { asar, path }) => (path.clone(), asar.clone()),
            None => (String::new(), String::new()),
        };
        TarMenu {
            name: name.to_string(),
            desktop_name: info.desktop_name.clone(),
            desktop: info.shipped_desktop.clone().unwrap_or_default(),
            icon,
            icon_asar,
            electron: info.electron,
        }
    });
    serde_json::json!({
        "id": info.id,
        "name": name,
        "version": info.version,
        "publisher": info.publisher,
        "summary": info.summary,
        "format": info.format.extension(),
        "program": program,
        "menu": menu,
    })
    .to_string()
}

/// Returns the selected candidate path, or `None` when `ask_program` is true
/// and the placeholder ("Choose a program…") is still selected.
pub fn selected_program(form: &TarForm) -> Option<String> {
    let sel = form.program_row.selected() as usize;
    if form.preview.info.ask_program {
        if sel == 0 {
            return None;
        }
        form.preview
            .info
            .candidates
            .get(sel - 1)
            .map(|c| c.path.clone())
    } else {
        form.preview
            .info
            .candidates
            .get(sel)
            .map(|c| c.path.clone())
            .or_else(|| Some(form.preview.info.program.clone()))
    }
}

fn update_install_enabled(form: &TarForm) {
    let can_pick = !form.preview.info.ask_program || form.program_row.selected() > 0;
    form.dialog
        .set_response_enabled("install", form.screen_done.get() && can_pick);
}

/// Row for an installed tar app in the Library.
pub fn tar_row(page: &Rc<AppsPage>, t: &TarApp) -> adw::ActionRow {
    let publisher = if t.publisher.is_empty() {
        "Unknown publisher"
    } else {
        t.publisher.as_str()
    };
    let kind_label = if t.menu.is_none() {
        "Command from tar"
    } else {
        "Tar archive"
    };
    let mut subtitle = format!("{kind_label} · version {} · from {publisher}", t.version);
    let check = page.tar_checks.borrow().get(&t.id).cloned();
    if let Some(c) = &check
        && let Some(v) = &c.newer_version
    {
        if c.available.is_some() {
            subtitle.push_str(&format!(" · Update available: version {v}"));
        } else {
            subtitle.push_str(&format!(
                " · Newer version {v} exists (no matching tar asset found)"
            ));
        }
    }
    let row = adw::ActionRow::builder()
        .title(&t.name)
        .subtitle(subtitle)
        .use_markup(false)
        .build();
    if let Some(c) = check
        && let Some(av) = c.available
    {
        let b = gtk::Button::builder()
            .label("Update")
            .valign(gtk::Align::Center)
            .build();
        b.add_css_class("suggested-action");
        b.set_widget_name(&format!("update-tar-{}", t.id));
        let p = page.clone();
        let name = t.name.clone();
        b.connect_clicked(move |_| download_and_open_tar(&p, &name, av.clone()));
        row.add_suffix(&b);
    }
    row.add_suffix(&remove_button(page, &t.id, &t.name));
    row
}

/// Buttons on a tar app's own page (M52 / F8): "Set where to check…",
/// "Forget source", "Check now", and "Update" (downloads and opens the same
/// preview; never auto-installs or auto-stages).
pub fn tar_app_buttons(page: &Rc<AppsPage>, m: &Page, k: &KindRow, row: &adw::ExpanderRow) {
    let Some(tar) = page.apps.borrow().tar(&k.id).cloned() else {
        return;
    };
    let saved = gm_system::deb_update::read_sources(&page.source.deb_sources());
    if saved.contains_key(&k.id) {
        let b = gtk::Button::builder()
            .label("Forget source")
            .valign(gtk::Align::Center)
            .build();
        b.set_widget_name("forget-tar-source");
        let (p, id) = (page.clone(), k.id.clone());
        b.connect_clicked(move |_| {
            let _ = gm_system::deb_update::forget_source(&p.source.deb_sources(), &id);
            p.tar_checks.borrow_mut().remove(&id);
            crate::apps_page::draw(&p);
        });
        row.add_suffix(&b);
    }
    match &k.deb_check {
        DebCheck::Known(_) => {
            if let State::UpdateAvailable(_) = &k.state
                && let Some(av) = page
                    .tar_checks
                    .borrow()
                    .get(&k.id)
                    .and_then(|c| c.available.clone())
            {
                let b = gtk::Button::builder()
                    .label("Update")
                    .valign(gtk::Align::Center)
                    .build();
                b.add_css_class("suggested-action");
                b.set_widget_name("update-tar");
                let (p, name) = (page.clone(), m.name.clone());
                b.connect_clicked(move |_| download_and_open_tar(&p, &name, av.clone()));
                row.add_suffix(&b);
            } else if let Some(c) = page.tar_checks.borrow().get(&k.id)
                && let Some(v) = &c.newer_version
                && c.available.is_none()
            {
                row.add_row(
                    &adw::ActionRow::builder()
                        .title(format!(
                            "Newer version {v} exists on GitHub, but no matching Linux x86_64 tar asset was found."
                        ))
                        .title_lines(0)
                        .use_markup(false)
                        .build(),
                );
            }
            let b = gtk::Button::builder()
                .label("Check now")
                .valign(gtk::Align::Center)
                .build();
            b.set_widget_name("check-tar-now");
            let (p, t) = (page.clone(), tar.clone());
            b.connect_clicked(move |_| check_tar_now(&p, t.clone()));
            row.add_suffix(&b);
        }
        DebCheck::Unknown => {
            let b = gtk::Button::builder()
                .label("Set where to check…")
                .valign(gtk::Align::Center)
                .build();
            b.set_widget_name("set-tar-source");
            let (p, t, name) = (page.clone(), tar.clone(), m.name.clone());
            b.connect_clicked(move |_| tar_source_dialog(&p, &t, &name));
            row.add_suffix(&b);
        }
        DebCheck::Weekly(_) | DebCheck::NotDeb => {}
    }
}

/// Checks one tar app's GitHub releases right now.
pub fn check_tar_now(page: &Rc<AppsPage>, tar: TarApp) {
    let saved = gm_system::deb_update::read_sources(&page.source.deb_sources());
    let Some(repo) = gm_system::deb_update::tar_github_repo(&tar, &saved) else {
        set_note(page, "No GitHub link is set for this tar app.", true);
        return;
    };
    let source = page.source.clone();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let t = tar.clone();
        let r = repo.clone();
        let check = gio::spawn_blocking(move || match &source {
            crate::apps_page::Source::System => {
                gm_system::deb_update::check_tar_github(&t, &r, &gm_system::appimage_update::fetch)
            }
            crate::apps_page::Source::Fake(dir) => {
                let (fetch, _) = crate::apps_page::fake_web(dir);
                gm_system::deb_update::check_tar_github(&t, &r, &fetch)
            }
        })
        .await
        .unwrap_or_else(|_| gm_system::deb_update::TarCheck {
            repo,
            error: Some("The update check stopped.".into()),
            ..Default::default()
        });
        if let Some(e) = &check.error {
            set_note(&p, e, true);
        } else if let Some(v) = &check.newer_version {
            set_note(
                &p,
                &format!("Version {v} is available for {}.", tar.name),
                false,
            );
        } else {
            set_note(&p, &format!("{} is up to date.", tar.name), false);
        }
        p.tar_checks.borrow_mut().insert(tar.id, check);
        crate::apps_page::draw(&p);
    });
}

/// Downloads a newer tar release into Gimbal's cache and opens the standard
/// preview flow for it. Never installs automatically.
pub fn download_and_open_tar(
    page: &Rc<AppsPage>,
    name: &str,
    available: gm_core::appimage_update::Available,
) {
    let dir = glib::user_cache_dir()
        .join("gimbal-manager")
        .join("downloads");
    set_note(
        page,
        &format!("Downloading {name} {}…", available.version),
        false,
    );
    let p = page.clone();
    glib::spawn_future_local(async move {
        match gm_system::appimage_update::download(&available, &dir, |_| {}).await {
            Ok(path) => open_tar(&p, &path),
            Err(e) => set_note(&p, &e, true),
        }
    });
}

/// Dialog asking for a GitHub repository link to check a tar app for updates.
pub fn tar_source_dialog(page: &Rc<AppsPage>, tar: &TarApp, name: &str) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Where does {name} publish updates?"))
        .body("Paste the app's GitHub link (https://github.com/owner/repo). Gimbal only checks for newer releases; it never installs tar updates on its own.")
        .default_response("save")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let entry = adw::EntryRow::builder()
        .title("GitHub link")
        .text(tar.url.as_deref().unwrap_or(""))
        .build();
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.append(&entry);
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.add_css_class("caption");
    status.add_css_class("error");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.append(&list);
    content.append(&status);
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("save", "Save");
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled(
        "save",
        gm_core::deb_update::github_repo_from_url(&entry.text()).is_some(),
    );
    let d = dialog.clone();
    let st = status.clone();
    entry.connect_changed(move |e| {
        let ok = gm_core::deb_update::github_repo_from_url(&e.text()).is_some();
        d.set_response_enabled("save", ok);
        st.set_visible(false);
    });
    let (p, t, e) = (page.clone(), tar.clone(), entry.clone());
    dialog.connect_response(None, move |_, response| {
        if response != "save" {
            return;
        }
        let Some(repo) = gm_core::deb_update::github_repo_from_url(&e.text()) else {
            return;
        };
        let src = gm_core::deb_update::Source::GitHub(gm_core::deb_update::GitHubSource {
            repo,
            asset: String::new(),
        });
        match gm_system::deb_update::save_source(&p.source.deb_sources(), &t.id, &src) {
            Ok(()) => {
                check_tar_now(&p, t.clone());
                crate::apps_page::draw(&p);
            }
            Err(err) => set_note(&p, &err, true),
        }
    });
    crate::apps_page::present(page, &dialog);
}

fn run_screen(page: &Rc<AppsPage>, form: &Rc<TarForm>, program: String) {
    let cancel = gio::Cancellable::new();
    form.screen_cancel.replace(cancel.clone());
    form.screen_done.set(false);
    update_install_enabled(form);
    while let Some(c) = form.screen_box.first_child() {
        form.screen_box.remove(&c);
    }
    form.screen_box.append(&crate::screen_ui::checking_row(
        if crate::screen_ui::trying(page) {
            "Gimbal builds it as you, then runs it for a minute on a hidden screen to see what it connects to."
        } else {
            "Gimbal checks where it came from."
        },
    ));
    let p = page.clone();
    let f = Rc::downgrade(form);
    let (path, preview) = (form.path.clone(), form.preview.clone());
    glib::spawn_future_local(async move {
        let info = &preview.info;
        let mut input = gm_core::screen::Input::from_link(
            gm_core::screen::Kind::Tar,
            &info.name,
            preview.url.as_deref(),
        );
        input.published = crate::screen_ui::published(preview.url.clone(), &path).await;
        if cancel.is_cancelled() {
            return;
        }
        let tried = if crate::screen_ui::trying(&p) {
            let entry: serde_json::Value = serde_json::from_str(&fields_json(
                &preview,
                &info.name,
                &program,
                !info.command_only,
            ))
            .unwrap_or_default();
            let store_name = tarapp::store_file_name(&info.id, &info.version, info.format);
            let built =
                crate::screen_ui::build_for_trial(&p, "tar", &path, &store_name, entry, &cancel)
                    .await;
            if cancel.is_cancelled() {
                return;
            }
            (
                Some(program.clone()),
                crate::screen_ui::screen_built(&p, input, built, &info.name).await,
            )
        } else {
            (
                None,
                crate::screen_ui::judge(&p, input, crate::screen_ui::Tried::Off, None, vec![])
                    .await,
            )
        };
        if cancel.is_cancelled() {
            return;
        }
        if let Some(f) = f.upgrade() {
            f.tried_program.replace(tried.0);
            crate::screen_ui::fill(&p, &f.screen_box, &tried.1);
            f.screen.replace(Some(tried.1));
            f.screen_done.set(true);
            update_install_enabled(&f);
        }
    });
}

/// Opens a tar archive: shows "Reading the file…" with Cancel straight away
/// while streaming the archive off the main thread.
pub fn open_tar(page: &Rc<AppsPage>, path: &Path) {
    set_note(page, "", false);
    let cancelled = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let reading = adw::AlertDialog::builder()
        .heading("Reading the file…")
        .body(file_name)
        .build();
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .halign(gtk::Align::Center)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    reading.set_extra_child(Some(&spinner));
    reading.add_response("cancel", "Cancel");
    let flag = cancelled.clone();
    let done = finished.clone();
    let p_close = page.clone();
    reading.connect_response(None, move |_, _| {
        p_close.tar_reading.replace(None);
        if !done.load(Ordering::Relaxed) {
            flag.store(true, Ordering::Relaxed);
        }
    });
    page.tar_reading.replace(Some(reading.clone()));
    if let Some(root) = page.root.root()
        && let Ok(w) = root.downcast::<gtk::Window>()
    {
        reading.present(Some(&w));
    }

    let p = page.clone();
    let path = path.to_path_buf();
    let flag = cancelled.clone();
    let done = finished.clone();
    glib::spawn_future_local(async move {
        let file = path.clone();
        let stop = flag.clone();
        let result = gio::spawn_blocking(move || {
            gm_system::inspect_tar_cancel(&file, &|| stop.load(Ordering::Relaxed))
        })
        .await
        .unwrap_or_else(|_| Err("Reading the tar file failed.".into()));
        // F1: mark finished and read the cancel flag BEFORE force_close(),
        // because force_close() synchronously emits the close response.
        done.store(true, Ordering::Relaxed);
        let was_cancelled = flag.load(Ordering::Relaxed);
        reading.force_close();
        p.tar_reading.replace(None);
        if was_cancelled {
            return;
        }
        match result {
            Ok(preview) => show_tar_preview(&p, path, preview),
            Err(e) => set_note(&p, &e, true),
        }
    });
}

fn show_tar_preview(page: &Rc<AppsPage>, path: PathBuf, preview: TarPreview) {
    let info = &preview.info;
    let index = page.source.index();
    let alt = index.for_tar(&info.match_keys).cloned();
    let size_text = glib::format_size(info.size);

    let dialog = adw::AlertDialog::builder()
        .heading(&info.name)
        .body("From a tar file")
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build();

    // Screener row at the top (M50 / T8).
    let screen_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&screen_box);

    // T1: Gimbal / recipe / NixOS version offered first.
    let mut use_alt: Option<gtk::CheckButton> = None;
    if let Some(a) = &alt {
        let choice = gtk::ListBox::new();
        choice.add_css_class("boxed-list");
        choice.set_selection_mode(gtk::SelectionMode::None);
        let alt_check = gtk::CheckButton::new();
        let tar_check = gtk::CheckButton::new();
        tar_check.set_group(Some(&alt_check));
        alt_check.set_active(true);

        let (alt_title, alt_sub, other_label) = if !a.builtin.is_empty() {
            (
                format!("Gimbal's own {} — {} · Recommended", a.name, a.version),
                "Already included in Gimbal OS and kept up to date with system updates.",
                "Gimbal",
            )
        } else if !a.recipe.is_empty() {
            (
                format!("Use the {} recipe — {} · Recommended", a.name, a.version),
                "Sets the app up the Gimbal OS way, with automatic updates and proper system integration.",
                "Gimbal recipe",
            )
        } else {
            (
                format!("Use the NixOS version — {} · Recommended", a.version),
                "Comes from NixOS, uses the system's own libraries, and updates with Gimbal OS.",
                "NixOS",
            )
        };
        let alt_row = adw::ActionRow::builder()
            .title(alt_title)
            .subtitle(alt_sub)
            .subtitle_lines(0)
            .use_markup(false)
            .activatable_widget(&alt_check)
            .build();
        alt_row.add_prefix(&alt_check);
        let tar_row = adw::ActionRow::builder()
            .title(format!(
                "This tar file — {}, from {}",
                info.version, info.publisher
            ))
            .subtitle("Comes straight from the file you downloaded. Choose it if you need this exact version.")
            .subtitle_lines(0)
            .use_markup(false)
            .activatable_widget(&tar_check)
            .build();
        tar_row.add_prefix(&tar_check);
        choice.append(&alt_row);
        choice.append(&tar_row);
        content.append(&choice);
        content.append(&small(
            &nixindex::tar_comparison_line(&info.version, &a.version, other_label),
            "dim-label",
        ));
        use_alt = Some(alt_check);
    }

    // Main metadata rows (matches AppImage preview shape).
    let details = gtk::ListBox::new();
    details.add_css_class("boxed-list");
    details.set_selection_mode(gtk::SelectionMode::None);

    let model = gtk::StringList::new(&[]);
    if info.ask_program {
        model.append("Choose a program…");
    }
    for c in &info.candidates {
        model.append(&c.path);
    }
    let program_row = adw::ComboRow::builder()
        .title(if info.ask_program {
            "Starts with (choose the program)"
        } else {
            "Starts with"
        })
        .model(&model)
        .selected(0)
        .build();
    program_row.set_widget_name("tar-program-row");

    // F10: when unsure, put "Starts with" above all other rows.
    if info.ask_program {
        details.append(&program_row);
    }

    let name_entry = adw::EntryRow::builder()
        .title("Name")
        .text(&info.name)
        .build();
    details.append(&name_entry);
    for (k, v) in [
        ("Version", info.version.as_str()),
        ("Publisher", info.publisher.as_str()),
        ("Size", size_text.as_str()),
    ] {
        details.append(
            &adw::ActionRow::builder()
                .title(k)
                .subtitle(v)
                .use_markup(false)
                .build(),
        );
    }
    if !info.ask_program {
        details.append(&program_row);
    }

    // T7 / F10: command-only switch to add a menu entry.
    let menu_switch = if info.command_only {
        let bin = tarapp::bin_name(&info.program, &info.id);
        let sw = adw::SwitchRow::builder()
            .title("Add a menu entry")
            .subtitle(format!("Adds the command `{bin}`"))
            .active(false)
            .build();
        sw.set_widget_name("tar-menu-switch");
        details.append(&sw);
        Some(sw)
    } else {
        None
    };
    content.append(&details);

    for note in &info.notes {
        content.append(&small(note, "warning"));
    }
    content.append(&small(
        "The tar file doesn't come from Gimbal OS. It runs with your account's access to your files, so only install apps from publishers you trust.",
        "dim-label",
    ));

    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("install", "Install");
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("install", false);

    let initial_program = info.program.clone();
    let form = Rc::new(TarForm {
        dialog: dialog.clone(),
        preview,
        path,
        alt,
        use_alt,
        name_entry,
        program_row,
        menu_switch,
        screen_box,
        screen: RefCell::new(None),
        screen_cancel: RefCell::new(gio::Cancellable::new()),
        screen_done: Cell::new(false),
        tried_program: RefCell::new(None),
    });

    // F10: keep Install disabled until a program is chosen, and re-run the
    // trial if the user picks a different program than the one tried.
    {
        let p = page.clone();
        let f = Rc::downgrade(&form);
        form.program_row.connect_selected_notify(move |_| {
            let Some(f) = f.upgrade() else { return };
            update_install_enabled(&f);
            if let Some(picked) = selected_program(&f)
                && crate::screen_ui::trying(&p)
                && f.tried_program.borrow().as_deref() != Some(picked.as_str())
            {
                f.screen_cancel.borrow().cancel();
                run_screen(&p, &f, picked);
            }
        });
    }

    // Screener check (T8).
    run_screen(page, &form, initial_program);

    let closed = Rc::new(Cell::new(false));
    let p = page.clone();
    let f = form.clone();
    let c = closed.clone();
    dialog.connect_response(None, move |_, response| {
        if c.replace(true) {
            return;
        }
        p.tar_form.replace(None);
        f.screen_cancel.borrow().cancel();
        if response != "install" {
            return;
        }
        let alt_chosen = f.use_alt.as_ref().is_some_and(|b| b.is_active());
        if alt_chosen && let Some(a) = &f.alt {
            if !a.builtin.is_empty() {
                set_note(
                    &p,
                    &format!(
                        "{} ({}) is already built into Gimbal OS.",
                        a.name, a.version
                    ),
                    false,
                );
                return;
            } else if !a.recipe.is_empty() {
                run(
                    &p,
                    Job::Recipe {
                        id: a.recipe.clone(),
                        name: a.name.clone(),
                        instead_of: f.preview.info.id.clone(),
                        channel: crate::versions_ui::default_channel(&p),
                    },
                );
                return;
            } else if !a.attr.is_empty() {
                run(
                    &p,
                    Job::Nix {
                        attr: a.attr.clone(),
                        name: a.name.clone(),
                        version: a.version.clone(),
                        instead_of: f.preview.info.id.clone(),
                        channel: crate::versions_ui::default_channel(&p),
                    },
                );
                return;
            }
        }
        let Some(program) = selected_program(&f) else {
            return;
        };
        let name = {
            let t = f.name_entry.text().trim().to_string();
            if t.is_empty() {
                f.preview.info.name.clone()
            } else {
                t
            }
        };
        let add_menu = match &f.menu_switch {
            Some(sw) => sw.is_active(),
            None => true,
        };
        let fields = fields_json(&f.preview, &name, &program, add_menu);
        let screen = f.screen.borrow().clone();
        let screened = screen.as_ref().map(|o| o.screened.clone());
        let (p2, f2) = (p.clone(), f.clone());
        let app_name = name.clone();
        crate::screen_ui::confirm_install(
            &p,
            screened.as_ref(),
            &name,
            move || {
                if let Some(o) = &screen {
                    crate::screen_ui::keep(
                        &p2,
                        gm_core::screen::Kind::Tar,
                        &f2.preview.info.id,
                        o,
                        &f2.preview.info.version,
                    );
                }
                let url = f2.preview.url.clone().unwrap_or_default();
                run(
                    &p2,
                    Job::Tar {
                        path: f2.path.clone(),
                        url,
                        name: app_name.clone(),
                        version: f2.preview.info.version.clone(),
                        id: f2.preview.info.id.clone(),
                        publisher: f2.preview.info.publisher.clone(),
                        summary: f2.preview.info.summary.clone(),
                        size: f2.preview.info.size,
                        format: f2.preview.info.format.extension().to_string(),
                        program: program.clone(),
                        add_menu,
                        fields: fields.clone(),
                    },
                );
            },
            || {},
        );
    });
    page.tar_form.replace(Some(form.clone()));
    if let Some(root) = page.root.root()
        && let Ok(w) = root.downcast::<gtk::Window>()
    {
        dialog.present(Some(&w));
    }
}
