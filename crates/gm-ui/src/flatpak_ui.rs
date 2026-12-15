// SPDX-License-Identifier: GPL-3.0-or-later
//! Flatpaks in the Apps tab (gimbal-manager-prompts/P5b-flatpaks-and-
//! search.md): the installed apps, whoever installed them, kept current as
//! Flatpak changes (F1-F6); the preview and install from Flathub, and
//! `.flatpakref` files (F7-F9). Every change goes through Flatpak itself,
//! as the user; gimbald takes no part and `apps.json` never mentions them.
//!
//! In the tests (`Source::Fake(dir)`) Flatpak is gm-system's stand-in
//! script in `dir/flatpak/`; starting an app is recorded in `launched.log`.

use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gm_core::catalog::CatalogApp;
use gm_core::flatpak::{Installation, Installed, Ref, Update};
// M45 F3: pinned rows follow the masks, not just the saved switch choice.
use gm_system::flatpak::Flatpak;
use gm_system::{Event, Outcome};

use crate::apps_page::{self, AppsPage, Job, Source};

/// The open preview, for the handlers and the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub struct FlatpakForm {
    pub dialog: adw::AlertDialog,
    pub id: String,
    pub name: String,
    pub branch: String,
    pub access: Vec<String>,
}

/// The open "Remove?" dialog with its switch (F5).
#[cfg_attr(not(test), allow(dead_code))]
pub struct RemoveForm {
    pub dialog: adw::AlertDialog,
    pub delete_data: adw::SwitchRow,
    pub app: Installed,
}

pub fn flatpak_for(source: &Source) -> Flatpak {
    match source {
        Source::System => Flatpak::system(),
        Source::Fake(dir) => Flatpak::fake(&dir.join("flatpak")),
    }
}

/// Reads Flathub's catalog in the background and starts watching both
/// installations (F3). A change re-reads the list after a second, once.
pub fn start(page: &Rc<AppsPage>) {
    let weak = Rc::downgrade(page);
    let monitors = page.flatpak.watch(move || {
        let Some(p) = weak.upgrade() else { return };
        if p.flatpak_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(&p);
        glib::timeout_add_local_once(Duration::from_secs(1), move || {
            if let Some(p) = weak.upgrade() {
                p.flatpak_pending.set(false);
                refresh_flatpaks(&p);
            }
        });
    });
    page.monitors.replace(monitors);
    load_catalog(page);
}

/// (Re)reads Flathub's catalog off the main thread, then redraws.
pub fn load_catalog(page: &Rc<AppsPage>) {
    let flatpak = page.flatpak.clone();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let apps = gio::spawn_blocking(move || flatpak.catalog())
            .await
            .unwrap_or_default();
        p.catalog.replace(Rc::new(apps));
        crate::search_ui::rebuild(&p);
        apps_page::draw(&p);
    });
}

/// Reads the installed Flatpaks and each installation's masks again (off
/// the main thread) and redraws. Without Flatpak there's simply nothing to
/// list.
pub fn refresh_flatpaks(page: &Rc<AppsPage>) {
    let flatpak = page.flatpak.clone();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let (result, masks) = gio::spawn_blocking(move || {
            let mut masks = apps_page::FlatpakMasks::default();
            if let Ok(m) = flatpak.masks(Installation::System) {
                masks.system = m;
            }
            if let Ok(m) = flatpak.masks(Installation::User) {
                masks.user = m;
            }
            (flatpak.installed(), masks)
        })
        .await
        .unwrap_or_else(|_| {
            (
                Err("Reading Flatpak's list failed.".into()),
                Default::default(),
            )
        });
        p.flatpak_reads.set(p.flatpak_reads.get() + 1);
        let had = !p.flatpaks.borrow().is_empty();
        p.flatpak_masks.replace(masks);
        match result {
            Ok(apps) => {
                // An update that's no longer installed isn't waiting.
                p.flatpak_updates
                    .borrow_mut()
                    .retain(|u| apps.iter().any(|a| a.id == u.id && a.version != u.version));
                let first = !had && !apps.is_empty();
                p.flatpaks.replace(apps);
                // M45, R6 / F2: apps switched off in M40 are masked once in
                // this session, and only when the mask isn't already there.
                if !p.flatpak_masks_synced.get() {
                    p.flatpak_masks_synced.set(true);
                    let auto = p.auto.borrow().clone();
                    let masks = p.flatpak_masks.borrow().clone();
                    let todo: Vec<String> = p
                        .flatpaks
                        .borrow()
                        .iter()
                        .filter(|a| {
                            !auto.is_on(gm_core::auto_update::Switch::Flatpak, &a.id)
                                && !masks.has(a.installation, &a.id)
                        })
                        .map(|a| a.id.clone())
                        .collect();
                    for id in todo {
                        crate::pinned_ui::set_pin_side_effect(
                            &p,
                            gm_core::auto_update::Switch::Flatpak,
                            &id,
                            true,
                        );
                    }
                }
                if first {
                    apps_page::check_updates(&p, false);
                }
            }
            Err(e) if e == "Flatpak isn't installed." => {
                p.flatpaks.replace(Vec::new());
            }
            Err(e) => apps_page::set_note(&p, &e, true),
        }
        apps_page::draw(&p);
    });
}

/// The updates waiting (blocking), from a day-old cache unless `force`.
pub fn read_updates(flatpak: &Flatpak, force: bool) -> Option<Vec<Update>> {
    flatpak.updates_cached(force)
}

/// The updates that still apply: an installed app, at another version. A
/// day-old cache may list one that was installed since.
pub fn pending_updates(page: &AppsPage) -> Vec<Update> {
    let apps = page.flatpaks.borrow().clone();
    let updates = page.flatpak_updates.borrow().clone();
    updates
        .into_iter()
        .filter(|u| {
            apps.iter().any(|a| a.id == u.id && a.version != u.version)
                && !crate::pinned_ui::is_pinned(page, gm_core::auto_update::Switch::Flatpak, &u.id)
        })
        .collect()
}

/// The catalog's entry for an app, if Flathub lists it.
pub fn catalog_entry(page: &AppsPage, id: &str) -> Option<CatalogApp> {
    page.catalog.borrow().iter().find(|a| a.id == id).cloned()
}

/// An app's icon: the catalog's cached one, else a plain symbol.
pub fn icon(page: &AppsPage, app: Option<&CatalogApp>) -> gtk::Image {
    if let Some(path) = app.and_then(|a| page.flatpak.icon(a)) {
        let image = gtk::Image::from_file(path);
        image.set_pixel_size(32);
        return image;
    }
    gtk::Image::from_icon_name("application-x-executable-symbolic")
}

/// A Flatpak's row for "Installed by you" (F4-F6).
pub fn row(page: &Rc<AppsPage>, a: &Installed) -> adw::ActionRow {
    use gm_core::auto_update::Switch;
    let updates = page.flatpak_updates.borrow().clone();
    let pinned = crate::pinned_ui::is_pinned(page, Switch::Flatpak, &a.id);
    let entry = catalog_entry(page, &a.id);
    let from = entry
        .as_ref()
        .map(CatalogApp::from_developer)
        .unwrap_or_else(|| "from an unknown developer".into());
    let mut subtitle = if a.version.is_empty() {
        format!("Flatpak · {from}")
    } else {
        format!("Flatpak · version {} · {from}", a.version)
    };
    if a.installation == Installation::User {
        subtitle.push_str(" · just for you");
    }
    let update = updates
        .iter()
        .find(|u| u.id == a.id && u.version != a.version);
    if let Some(u) = update
        && !pinned
    {
        if u.version.is_empty() {
            subtitle.push_str(" · Update available");
        } else {
            subtitle.push_str(&format!(" · Update available: version {}", u.version));
        }
    }
    subtitle.push_str(&apps_page::auto_suffix(
        page,
        Switch::Flatpak,
        &a.id,
        update.map(|u| u.version.as_str()),
    ));
    subtitle.push_str(&crate::pinned_ui::suffix(
        page,
        Switch::Flatpak,
        &a.id,
        &a.version,
    ));
    subtitle.push_str(&crate::pinned_ui::result_suffix(
        page,
        Switch::Flatpak,
        &a.id,
    ));
    let name = a.display_name().to_string();
    let row = adw::ActionRow::builder()
        .title(&name)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    row.add_prefix(&icon(page, entry.as_ref()));
    if let Some(u) = update
        && !pinned
    {
        let button = gtk::Button::builder()
            .label("Update")
            .valign(gtk::Align::Center)
            .build();
        button.add_css_class("suggested-action");
        button.set_widget_name(&format!("update-flatpak-{}", a.id));
        let p = page.clone();
        let (app, name, version) = (a.clone(), name.clone(), u.version.clone());
        button.connect_clicked(move |_| {
            apps_page::run(
                &p,
                Job::UpdateFlatpak {
                    app: Some(app.clone()),
                    name: name.clone(),
                    version: version.clone(),
                    pinned: false,
                },
            )
        });
        row.add_suffix(&button);
    }
    let remove = gtk::Button::builder()
        .label("Remove")
        .valign(gtk::Align::Center)
        .build();
    remove.set_widget_name(&format!("remove-flatpak-{}", a.id));
    let p = page.clone();
    let app = a.clone();
    remove.connect_clicked(move |_| confirm_remove(&p, &app));
    row.add_suffix(&remove);
    row.add_suffix(&apps_page::auto_toggle(
        page,
        gm_core::auto_update::Switch::Flatpak,
        &a.id,
        &name,
    ));
    row
}

/// "Remove?" with the switch to delete the app's own files too (F5).
pub fn confirm_remove(page: &Rc<AppsPage>, app: &Installed) {
    let name = app.display_name().to_string();
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Remove “{name}”?"))
        .body("Its settings and files stay in your home folder, so they're there if you install it again, unless you choose to delete them.")
        .default_response("cancel")
        .close_response("cancel")
        .build();
    let delete_data = adw::SwitchRow::builder()
        .title("Also delete its settings and files")
        .active(false)
        .build();
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.append(&delete_data);
    dialog.set_extra_child(Some(&list));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("remove", "Remove");
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let form = Rc::new(RemoveForm {
        dialog: dialog.clone(),
        delete_data,
        app: app.clone(),
    });
    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.flatpak_remove.replace(None);
        if response == "remove" {
            apps_page::run(
                &p,
                Job::RemoveFlatpak {
                    app: f.app.clone(),
                    name: name.clone(),
                    delete_data: f.delete_data.is_active(),
                },
            );
        }
    });
    page.flatpak_remove.replace(Some(form));
    apps_page::present(page, &dialog);
}

async fn mask_system_flatpak(id: &str, action: &str) -> Result<(), String> {
    let client = gm_system::Client::system().await?;
    let reply = client
        .set_pinned_actions(&[(id.to_string(), action.to_string())], |_| {})
        .await?;
    if let Some((_, why)) = reply
        .failed
        .into_iter()
        .find(|(failed_id, _)| failed_id == id)
    {
        return Err(why);
    }
    if !reply.outcome.ok {
        return Err(reply.outcome.message);
    }
    Ok(())
}

/// Runs a Flatpak job, turning Flatpak's lines into the dialog's stage and
/// log. The list refreshes through the monitors and after the job.
pub async fn run_job(
    flatpak: &Flatpak,
    source: &crate::apps_page::Source,
    job: &Job,
    mut on: impl FnMut(Event),
) -> Result<Outcome, String> {
    let mut line = |l: &str| {
        if let Some(stage) = gm_core::flatpak::stage(l) {
            on(Event::Progress(-1.0, stage));
        }
        if !l.is_empty() {
            on(Event::Log(l.to_string()));
        }
    };
    let result = match job {
        Job::InstallFlatpak { id, branch, .. } => {
            let mut r = Ref::flathub_app(id);
            r.branch = branch.clone();
            flatpak.install(&r, &mut line).await
        }
        Job::UpdateFlatpak { app, pinned, .. } => {
            if *pinned && let Some(a) = app {
                if a.installation == Installation::System
                    && matches!(source, crate::apps_page::Source::System)
                {
                    // M45 F2: unmask and mask through gimbald (same pin-apps
                    // action, no password); mask again even on failure.
                    let unmasked = mask_system_flatpak(&a.id, "unmask-flatpak").await;
                    let updated = match &unmasked {
                        Ok(()) => flatpak.update(Some(a), &mut line).await,
                        Err(e) => Err(e.clone()),
                    };
                    let masked = mask_system_flatpak(&a.id, "mask-flatpak").await;
                    updated?;
                    unmasked?;
                    masked?;
                    Ok(())
                } else {
                    flatpak.update_pinned(a, &mut line).await
                }
            } else {
                flatpak.update(app.as_ref(), &mut line).await
            }
        }
        Job::RemoveFlatpak {
            app, delete_data, ..
        } => flatpak.remove(app, *delete_data, &mut line).await,
        _ => Err("Not a Flatpak change.".into()),
    };
    Ok(match result {
        Ok(()) => Outcome {
            ok: true,
            message: job.done(None).unwrap_or_default(),
        },
        Err(e) => Outcome {
            ok: false,
            message: format!(
                "{}. Flatpak's output is under Details.",
                e.trim_end_matches('.')
            ),
        },
    })
}

/// "NAME is installed." with an Open button (part 2).
pub fn confirm_with_open(page: &Rc<AppsPage>, text: &str, id: &str) {
    let toast = adw::Toast::builder()
        .title(text)
        .button_label("Open")
        .timeout(8)
        .build();
    let p = page.clone();
    let id = id.to_string();
    toast.connect_button_clicked(move |_| {
        if let Err(e) = launch(&p, &id) {
            apps_page::set_note(&p, &e, true);
        }
    });
    apps_page::confirm_toast(page, toast, text);
}

/// Starts an installed Flatpak: its exported desktop file, else
/// `flatpak run ID`, detached.
pub fn launch(page: &AppsPage, id: &str) -> Result<(), String> {
    match &page.source {
        Source::Fake(dir) => apps_page::append_line(&dir.join("launched.log"), id),
        Source::System => {
            use gio::prelude::AppInfoExt;
            let wanted = format!("{id}.desktop");
            if let Some(info) = gio::AppInfo::all()
                .into_iter()
                .find(|i| i.id().as_deref() == Some(wanted.as_str()))
            {
                return info
                    .launch(&[], gio::AppLaunchContext::NONE)
                    .map_err(|e| e.to_string());
            }
            gio::Subprocess::newv(
                &[
                    std::ffi::OsStr::new("flatpak"),
                    "run".as_ref(),
                    std::ffi::OsStr::new(id),
                ],
                gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
            )
            .map(|child| child.wait_async(gio::Cancellable::NONE, |_| {}))
            .map_err(|e| e.to_string())
        }
    }
}

// ---- Installing from Flathub (part 2) -----------------------------------

/// A file's text when it's a `.flatpakref` (chosen by content; small files
/// only).
pub fn flatpakref_text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    gm_core::flatpak::looks_like_flatpakref(&text).then_some(text)
}

/// A `.flatpakref` file (F9): Flathub apps open their preview.
pub fn open_flatpakref(page: &Rc<AppsPage>, text: &str) {
    match gm_core::flatpak::parse_flatpakref(text) {
        Ok(r) => open_flatpak(page, &r.id, &r.branch),
        Err(e) => apps_page::set_note(page, &e, true),
    }
}

/// What the preview shows: Flathub's details, read off the main thread.
struct Details {
    entry: Option<CatalogApp>,
    info: Option<gm_core::flatpak::RemoteInfo>,
    access: Option<Vec<String>>,
}

/// Shows the preview for a Flathub app (F8), or says Flathub isn't set up.
/// Reached from a `.flatpakref` file; search opens the app's page instead
/// (P5c, G1).
pub fn open_flatpak(page: &Rc<AppsPage>, id: &str, branch: &str) {
    apps_page::set_note(page, "", false);
    if !gm_core::flatpak::valid_id(id) {
        apps_page::set_note(page, "This isn't a Flatpak app.", true);
        return;
    }
    let flatpak = page.flatpak.clone();
    let entry = catalog_entry(page, id);
    let mut r = Ref::flathub_app(id);
    r.branch = branch.to_string();
    let p = page.clone();
    let (id, branch) = (id.to_string(), branch.to_string());
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            if !flatpak.has_flathub() {
                return Err(
                    "Flathub isn't set up yet. Gimbal sets it up the next time you're online."
                        .to_string(),
                );
            }
            let (info, access) = match flatpak.remote_info(&r) {
                Ok((i, a)) => (Some(i), Some(a)),
                Err(_) => (None, None),
            };
            Ok(Details {
                entry,
                info,
                access,
            })
        })
        .await
        .unwrap_or_else(|_| Err("Reading Flathub's details failed.".into()));
        match result {
            Ok(d) if d.entry.is_none() && d.info.is_none() => apps_page::set_note(
                &p,
                "Flathub doesn't have this app, or couldn't be reached.",
                true,
            ),
            Ok(d) => show_preview(&p, &id, &branch, d),
            Err(e) => apps_page::set_note(&p, &e, true),
        }
    });
}

fn show_preview(page: &Rc<AppsPage>, id: &str, branch: &str, d: Details) {
    let name = d
        .entry
        .as_ref()
        .map(|e| e.name.clone())
        .unwrap_or_else(|| id.rsplit('.').next().unwrap_or(id).to_string());
    let installed = page.flatpaks.borrow().iter().any(|a| a.id == id);
    let dialog = adw::AlertDialog::builder()
        .heading(if installed {
            format!("“{name}” is already installed")
        } else {
            format!("Install “{name}”?")
        })
        .default_response("install")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let details = gtk::ListBox::new();
    details.add_css_class("boxed-list");
    details.set_selection_mode(gtk::SelectionMode::None);
    details.append(&apps_page::detail_row("App", &name));
    if let Some(e) = &d.entry {
        if !e.summary.is_empty() {
            details.append(&apps_page::detail_row("What it is", &e.summary));
        }
        let mut developer = if e.developer.is_empty() {
            "Unknown developer".to_string()
        } else {
            e.developer.clone()
        };
        if e.verified {
            developer.push_str(" · Verified by Flathub");
        }
        details.append(&apps_page::detail_row("Developer", &developer));
        if let Some(open) = e.open_source() {
            details.append(&apps_page::detail_row(
                "Licence",
                if open {
                    "Open source"
                } else {
                    "Not open source"
                },
            ));
        }
    }
    let version = d
        .info
        .as_ref()
        .map(|i| i.version.clone())
        .filter(|v| !v.is_empty())
        .or_else(|| d.entry.as_ref().map(|e| e.version.clone()))
        .unwrap_or_default();
    if !version.is_empty() {
        details.append(&apps_page::detail_row("Version", &version));
    }
    if let Some(size) = d
        .info
        .as_ref()
        .map(|i| i.download_size.clone())
        .filter(|s| !s.is_empty())
    {
        details.append(&apps_page::detail_row("Download size", &size));
    }
    content.append(&details);

    let access = d.access.clone().unwrap_or_default();
    match &d.access {
        Some(lines) if !lines.is_empty() => {
            content.append(&apps_page::small("What it can reach:", "heading"));
            let list = gtk::ListBox::new();
            list.add_css_class("boxed-list");
            list.set_selection_mode(gtk::SelectionMode::None);
            for line in lines {
                let row = adw::ActionRow::builder()
                    .title(line)
                    .use_markup(false)
                    .build();
                row.set_widget_name("access");
                list.append(&row);
            }
            content.append(&list);
        }
        Some(_) => {}
        None => content.append(&apps_page::small(
            "Couldn't reach Flathub to check what this app can reach.",
            "warning",
        )),
    }
    content.append(&apps_page::small(
        "This app comes from Flathub, not Gimbal OS. It runs in Flatpak's sandbox with the access listed above, which its developer chose. Only install apps you trust.",
        "dim-label",
    ));
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("install", "Install");
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("install", !installed);
    let form = Rc::new(FlatpakForm {
        dialog: dialog.clone(),
        id: id.to_string(),
        name: name.clone(),
        branch: branch.to_string(),
        access,
    });
    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.flatpak_preview.replace(None);
        if response == "install" {
            apps_page::run(
                &p,
                Job::InstallFlatpak {
                    id: f.id.clone(),
                    name: f.name.clone(),
                    branch: f.branch.clone(),
                },
            );
        }
    });
    page.flatpak_preview.replace(Some(form));
    apps_page::present(page, &dialog);
}
