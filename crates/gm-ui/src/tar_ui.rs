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
use gm_core::tarapp;
use gm_system::TarPreview;

use crate::apps_page::{AppsPage, Job, append_line, remove_button, run, set_note};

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
    pub screen_cancel: gio::Cancellable,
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
    let row = adw::ActionRow::builder()
        .title(&t.name)
        .subtitle(format!(
            "{kind_label} · version {} · from {publisher}",
            t.version
        ))
        .use_markup(false)
        .build();
    row.add_suffix(&remove_button(page, &t.id, &t.name));
    row
}

/// Opens a tar archive: shows "Reading the file…" with Cancel straight away
/// while streaming the archive off the main thread.
pub fn open_tar(page: &Rc<AppsPage>, path: &Path) {
    set_note(page, "", false);
    let cancelled = Arc::new(AtomicBool::new(false));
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
    reading.connect_response(None, move |_, _| {
        flag.store(true, Ordering::Relaxed);
    });
    if let Some(root) = page.root.root()
        && let Ok(w) = root.downcast::<gtk::Window>()
    {
        reading.present(Some(&w));
    }

    let p = page.clone();
    let path = path.to_path_buf();
    let flag = cancelled.clone();
    glib::spawn_future_local(async move {
        let file = path.clone();
        let stop = flag.clone();
        let result = gio::spawn_blocking(move || {
            gm_system::inspect_tar_cancel(&file, &|| stop.load(Ordering::Relaxed))
        })
        .await
        .unwrap_or_else(|_| Err("Reading the tar file failed.".into()));
        reading.force_close();
        if flag.load(Ordering::Relaxed) {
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
    screen_box.append(&crate::screen_ui::checking_row(
        if crate::screen_ui::trying(page) {
            "Gimbal builds it as you, then runs it for a minute on a hidden screen to see what it connects to."
        } else {
            "Gimbal checks where it came from."
        },
    ));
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
            .title(format!("This tar file — {}, from {}", info.version, info.publisher))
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
    let model = gtk::StringList::new(&[]);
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
    details.append(&program_row);

    // T7: command-only switch to add a menu entry.
    let menu_switch = if info.command_only {
        let bin = tarapp::bin_name(&info.program, &info.id);
        let sw = adw::SwitchRow::builder()
            .title("Add a menu entry")
            .subtitle(format!("Adds the command `{bin}`"))
            .active(false)
            .build();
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
        screen_cancel: gio::Cancellable::new(),
    });

    // Screener check (T8).
    {
        let p = page.clone();
        let f = Rc::downgrade(&form);
        let (path, preview) = (form.path.clone(), form.preview.clone());
        let cancel = form.screen_cancel.clone();
        glib::spawn_future_local(async move {
            let info = &preview.info;
            let mut input = gm_core::screen::Input::from_link(
                gm_core::screen::Kind::Tar,
                &info.name,
                preview.url.as_deref(),
            );
            input.published = crate::screen_ui::published(preview.url.clone(), &path).await;
            let o = if crate::screen_ui::trying(&p) {
                let entry: serde_json::Value = serde_json::from_str(&fields_json(
                    &preview,
                    &info.name,
                    &info.program,
                    !info.command_only,
                ))
                .unwrap_or_default();
                let store_name = tarapp::store_file_name(&info.id, &info.version, info.format);
                let built = crate::screen_ui::build_for_trial(
                    &p,
                    "tar",
                    &path,
                    &store_name,
                    entry,
                    &cancel,
                )
                .await;
                if cancel.is_cancelled() {
                    return;
                }
                crate::screen_ui::screen_built(&p, input, built, &info.name).await
            } else {
                crate::screen_ui::judge(&p, input, crate::screen_ui::Tried::Off, None, vec![]).await
            };
            if let Some(f) = f.upgrade() {
                crate::screen_ui::fill(&p, &f.screen_box, &o);
                f.screen.replace(Some(o));
                f.dialog.set_response_enabled("install", true);
            }
        });
    }

    let closed = Rc::new(Cell::new(false));
    let p = page.clone();
    let f = form.clone();
    let c = closed.clone();
    dialog.connect_response(None, move |_, response| {
        if c.replace(true) {
            return;
        }
        f.screen_cancel.cancel();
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
        let name = {
            let t = f.name_entry.text().trim().to_string();
            if t.is_empty() {
                f.preview.info.name.clone()
            } else {
                t
            }
        };
        let sel = f.program_row.selected() as usize;
        let program = f
            .preview
            .info
            .candidates
            .get(sel)
            .map(|c| c.path.clone())
            .unwrap_or_else(|| f.preview.info.program.clone());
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
                let _ = append_line;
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
    if let Some(root) = page.root.root()
        && let Ok(w) = root.downcast::<gtk::Window>()
    {
        dialog.present(Some(&w));
    }
}
