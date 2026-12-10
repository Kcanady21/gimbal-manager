// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Drives (gimbal-manager-prompts/M3-drives.md): the drives that
//! aren't part of the system, grouped by disk, and for each one "Mount at
//! start" with its folder and Read-only. An encrypted drive asks its
//! password at start (DR9); "Unlock now" when it wasn't given. The list is
//! read as the user from udisks2; only the change goes through gimbald
//! (`AddDrive`, `RemoveDrive`), with the Library's progress dialog. GNOME
//! Disks stays for formatting, health and disk images (DR11).
//!
//! The stand-in (`apps_page::Source::Fake`) reads `udisks.json` (a list of
//! `gm_core::drives::Part`) and `drives.json` from its folder, and logs what
//! it would ask udisks in `udisks.log`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::drives::{self as dr, DrivesFile, Kind, Part, State};

use crate::apps_page::{self, AppsPage, Job, Secret, Source};

pub struct DrivesPage {
    pub root: gtk::Widget,
    pub nav: adw::NavigationView,
    pub apps: Rc<AppsPage>,
    pub prefs: adw::PreferencesPage,
    /// The groups made by the last refresh (one per disk, "Not connected").
    pub groups: RefCell<Vec<adw::PreferencesGroup>>,
    pub disks_group: adw::PreferencesGroup,
    pub status: gtk::Label,
    pub parts: RefCell<Vec<Part>>,
    pub file: RefCell<DrivesFile>,
    /// The open drive page's widgets, for the tests.
    pub form: RefCell<Option<Rc<DriveForm>>>,
}

/// One drive's page.
pub struct DriveForm {
    pub part: Part,
    pub at_start: adw::SwitchRow,
    pub folder: adw::EntryRow,
    pub read_only: adw::SwitchRow,
    pub password: adw::PasswordEntryRow,
    pub apply: gtk::Button,
    pub open: gtk::Button,
    pub unlock: gtk::Button,
    pub note: gtk::Label,
    /// The last change's words and whether it failed: kept over a redraw.
    pub message: RefCell<Option<(String, bool)>>,
    /// The state the switch and folder were last set from: a redraw with
    /// the same state keeps what the user chose (a failed try changes
    /// nothing saved, so their choice stays).
    pub filled: RefCell<Option<State>>,
}

fn drives_json(source: &Source) -> PathBuf {
    match source {
        Source::System => PathBuf::from("/etc/nixos").join(dr::FILE_NAME),
        Source::Fake(dir) => dir.join(dr::FILE_NAME),
    }
}

fn home() -> String {
    glib::home_dir().display().to_string()
}

fn fake_log(dir: &std::path::Path, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("udisks.log"))
    {
        let _ = writeln!(f, "{line}");
    }
}

async fn read_parts(source: &Source) -> Result<Vec<Part>, String> {
    match source {
        Source::System => gm_system::udisks::parts().await,
        Source::Fake(dir) => std::fs::read_to_string(dir.join("udisks.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .ok_or_else(|| "No drives were found.".to_string()),
    }
}

pub fn build(apps: Rc<AppsPage>) -> Rc<DrivesPage> {
    let prefs = adw::PreferencesPage::new();
    let disks_row = adw::ActionRow::builder()
        .title("Formatting, health and disk images")
        .subtitle("Use Drives to mount a drive at start, and Disks for everything else.")
        .build();
    let disks = gtk::Button::builder()
        .label("Open Disks")
        .valign(gtk::Align::Center)
        .build();
    disks.set_widget_name("drives-open-disks");
    disks_row.add_suffix(&disks);
    let disks_group = adw::PreferencesGroup::new();
    disks_group.add(&disks_row);
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    disks_group.add(&status);
    prefs.add(&disks_group);
    let main = adw::NavigationPage::builder()
        .title("Drives")
        .tag("drives-main")
        .child(&prefs)
        .build();
    let nav = adw::NavigationView::new();
    nav.add(&main);
    let page = Rc::new(DrivesPage {
        root: nav.clone().upcast(),
        nav,
        apps,
        prefs,
        groups: RefCell::default(),
        disks_group,
        status,
        parts: RefCell::default(),
        file: RefCell::new(DrivesFile::parse(None).unwrap_or_default()),
        form: RefCell::default(),
    });
    let p = page.clone();
    disks.connect_clicked(move |_| open_disks(&p));
    let p = page.clone();
    page.root.connect_map(move |_| refresh(&p));
    page
}

fn open_disks(page: &DrivesPage) {
    if let Source::Fake(dir) = &page.apps.source {
        fake_log(dir, "open gnome-disks");
        return;
    }
    if let Err(e) = std::process::Command::new("gnome-disks").spawn() {
        page.status.set_label(&format!("Couldn't open Disks: {e}"));
    }
}

/// Reads udisks and `drives.json` again, then redraws.
pub fn refresh(page: &Rc<DrivesPage>) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        let parts = read_parts(&p.apps.source).await;
        let file = DrivesFile::parse(
            std::fs::read_to_string(drives_json(&p.apps.source))
                .ok()
                .as_deref(),
        )
        .unwrap_or_else(|_| DrivesFile::parse(None).unwrap_or_default());
        match parts {
            Ok(parts) => {
                p.parts.replace(parts);
                p.file.replace(file);
                draw(&p);
            }
            Err(e) => p.status.set_label(&e),
        }
    });
}

fn draw(page: &Rc<DrivesPage>) {
    for g in page.groups.take() {
        page.prefs.remove(&g);
    }
    page.prefs.remove(&page.disks_group);
    let parts = page.parts.borrow().clone();
    let file = page.file.borrow().clone();
    let mut groups = Vec::new();
    let listed = dr::listed(&parts);
    if listed.is_empty() {
        let g = adw::PreferencesGroup::builder()
            .title("Drives")
            .description("No drives besides the system's are connected.")
            .build();
        groups.push(g);
    }
    for (disk, list) in listed {
        let g = adw::PreferencesGroup::builder()
            .title(disk.as_str())
            .build();
        for p in list {
            let st = dr::state(&p, &parts, &file);
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(dr::title(&p))
                .subtitle(dr::state_words(&st, &p))
                .activatable(true)
                .build();
            row.set_widget_name(&format!("drive-{}", p.uuid));
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let (pg, part) = (page.clone(), p.clone());
            row.connect_activated(move |_| show_drive(&pg, &part));
            g.add(&row);
        }
        groups.push(g);
    }
    let missing = dr::missing(&file, &parts);
    if !missing.is_empty() {
        let g = adw::PreferencesGroup::builder()
            .title("Not connected")
            .description("These are mounted at start when they're connected.")
            .build();
        for d in missing {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&d.label)
                .subtitle(format!("Mounted at start: {}", d.mount_point))
                .build();
            let b = gtk::Button::builder()
                .label("Stop mounting it")
                .valign(gtk::Align::Center)
                .build();
            b.set_widget_name(&format!("drive-forget-{}", d.uuid));
            let (pg, uuid, label) = (page.clone(), d.uuid.clone(), d.label.clone());
            b.connect_clicked(move |_| {
                run(
                    &pg,
                    Job::RemoveDrive {
                        uuid: uuid.clone(),
                        label: label.clone(),
                    },
                )
            });
            row.add_suffix(&b);
            g.add(&row);
        }
        groups.push(g);
    }
    for g in &groups {
        page.prefs.add(g);
    }
    page.prefs.add(&page.disks_group);
    page.groups.replace(groups);
    // An open drive page shows what changed.
    let open = page.form.borrow().as_ref().map(|f| f.part.uuid.clone());
    if let Some(uuid) = open
        && let Some(p) = parts.iter().find(|p| p.uuid == uuid)
    {
        fill(page, p);
    }
}

fn run(page: &Rc<DrivesPage>, job: Job) {
    let p = page.clone();
    apps_page::run_then(
        &page.apps,
        job,
        Some(Box::new(move |apps: &Rc<AppsPage>, ok: bool| {
            let message = apps
                .last_outcome
                .borrow()
                .as_ref()
                .map(|o| o.message.clone())
                .unwrap_or_default();
            let form = p.form.borrow().clone();
            match form {
                Some(f) => {
                    f.message.replace(Some((message.clone(), !ok)));
                }
                None => {
                    p.status.set_label(&message);
                    if ok {
                        p.status.remove_css_class("error");
                    } else {
                        p.status.add_css_class("error");
                    }
                }
            }
            if ok {
                crate::apps_page::confirm(apps, &message);
            }
            refresh(&p);
        })),
    );
}

fn button(label: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(label)
        .valign(gtk::Align::Center)
        .build();
    b.set_widget_name(name);
    b
}

/// A drive's page: Mount at start, its folder, Read-only, the password for
/// an encrypted one, Apply, Open in Files, Unlock now.
pub fn show_drive(page: &Rc<DrivesPage>, part: &Part) {
    let at_start = adw::SwitchRow::builder().title("Mount at start").build();
    at_start.set_widget_name("drives-at-start");
    let folder = adw::EntryRow::builder().title("Folder").build();
    folder.set_widget_name("drives-folder");
    let read_only = adw::SwitchRow::builder()
        .title("Read-only")
        .subtitle("Files on it can be opened but not changed.")
        .build();
    read_only.set_widget_name("drives-read-only");
    let password = adw::PasswordEntryRow::builder()
        .title("The drive's password")
        .build();
    password.set_widget_name("drives-password");
    let group = adw::PreferencesGroup::new();
    group.add(&at_start);
    group.add(&folder);
    group.add(&read_only);
    group.add(&password);
    let apply = button("Apply", "drives-apply");
    apply.add_css_class("suggested-action");
    let open = button("Open in Files", "drives-open");
    let unlock = button("Unlock now", "drives-unlock");
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_margin_top(12);
    buttons.append(&apply);
    buttons.append(&open);
    buttons.append(&unlock);
    let note = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .margin_top(12)
        .css_classes(["dim-label"])
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&buttons);
    content.append(&note);
    group.add(&content);
    let prefs = adw::PreferencesPage::new();
    prefs.add(&group);
    let view = adw::ToolbarView::new();
    // The window's own header above already has the window's buttons.
    view.add_top_bar(
        &adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build(),
    );
    view.set_content(Some(&prefs));
    let nav_page = adw::NavigationPage::builder()
        .title(dr::title(part))
        .tag("drives-drive")
        .child(&view)
        .build();
    let form = Rc::new(DriveForm {
        part: part.clone(),
        at_start,
        folder,
        read_only,
        password,
        apply,
        open,
        unlock,
        note,
        message: RefCell::default(),
        filled: RefCell::default(),
    });
    page.form.replace(Some(form.clone()));
    fill(page, part);
    let p = page.clone();
    form.apply.connect_clicked(move |_| apply_form(&p));
    let p = page.clone();
    form.open.connect_clicked(move |_| open_in_files(&p));
    let p = page.clone();
    form.unlock.connect_clicked(move |_| unlock_now(&p));
    let f = form.clone();
    form.at_start
        .connect_active_notify(move |s| show_options(&f, s.is_active()));
    let p = page.clone();
    nav_page.connect_hidden(move |_| {
        p.form.replace(None);
    });
    page.nav.push(&nav_page);
}

fn show_options(f: &DriveForm, on: bool) {
    f.folder.set_sensitive(on);
    f.read_only.set_sensitive(on);
}

/// Puts the drive's state into its page.
fn fill(page: &DrivesPage, part: &Part) {
    let Some(f) = page.form.borrow().clone() else {
        return;
    };
    let parts = page.parts.borrow().clone();
    let file = page.file.borrow().clone();
    let st = dr::state(part, &parts, &file);
    let kind = dr::kind(part);
    let supported =
        matches!(kind, Kind::Plain | Kind::Encrypted) && !matches!(st, State::Elsewhere(_));
    let (on, folder, ro, mounted_at) = match &st {
        State::AtStart { drive, mounted } => (
            true,
            drive.mount_point.clone(),
            drive.read_only,
            mounted.then(|| drive.mount_point.clone()),
        ),
        State::Locked(d) => (true, d.mount_point.clone(), d.read_only, None),
        State::Opened(m) => (
            false,
            dr::default_mount_point(&part.label, &part.uuid),
            false,
            Some(m.clone()),
        ),
        State::Elsewhere(m) => (false, m.clone(), false, Some(m.clone())),
        State::NotMounted => (
            false,
            dr::default_mount_point(&part.label, &part.uuid),
            false,
            None,
        ),
    };
    if f.filled.borrow().as_ref() != Some(&st) {
        f.at_start.set_active(on);
        f.folder.set_text(&folder);
        f.read_only.set_active(ro);
        f.filled.replace(Some(st.clone()));
    }
    show_options(&f, f.at_start.is_active());
    for w in [
        f.at_start.upcast_ref::<gtk::Widget>(),
        f.folder.upcast_ref(),
        f.read_only.upcast_ref(),
        f.apply.upcast_ref(),
    ] {
        w.set_visible(supported);
    }
    // The password is asked when an encrypted drive is first set up.
    f.password.set_visible(
        supported
            && kind == Kind::Encrypted
            && !matches!(st, State::AtStart { .. } | State::Locked(_)),
    );
    f.open
        .set_visible(mounted_at.is_some() || matches!(st, State::AtStart { .. }));
    f.unlock.set_visible(matches!(st, State::Locked(_)));
    let mut notes = Vec::new();
    match (&kind, &st) {
        (Kind::BitLocker, _) => notes.push("Windows BitLocker drives aren't supported.".to_string()),
        (Kind::Other, _) => notes.push(format!(
            "Gimbal doesn't mount {} drives at start.",
            dr::fs_words(&part.fs_type)
        )),
        (_, State::Elsewhere(m)) => notes.push(format!(
            "This drive is mounted at {m} by the system's own configuration (configuration.nix or custom.nix), so Gimbal leaves it alone."
        )),
        (_, State::Locked(_)) => notes.push(
            "The password wasn't given at start, so the drive is locked. Unlock it now, or restart.".to_string(),
        ),
        (Kind::Encrypted, _) => notes.push(
            "This drive is encrypted: its password is asked for on the start screen.".to_string(),
        ),
        _ => {}
    }
    if part.removable && supported {
        notes.push(
            "This drive can be unplugged. Mounting it at start is for drives that stay connected."
                .into(),
        );
    }
    let last = f.message.borrow().clone();
    let failed = last.as_ref().is_some_and(|(_, failed)| *failed);
    if let Some((m, _)) = last {
        notes.insert(0, m);
    }
    if failed {
        f.note.add_css_class("error");
    } else {
        f.note.remove_css_class("error");
    }
    f.note.set_label(&notes.join("\n\n"));
}

/// Apply: on → `AddDrive` (after closing it in Files); off → `RemoveDrive`.
fn apply_form(page: &Rc<DrivesPage>) {
    let Some(f) = page.form.borrow().clone() else {
        return;
    };
    f.message.replace(None);
    let part = f.part.clone();
    let file = page.file.borrow().clone();
    let label = dr::title(&part);
    if !f.at_start.is_active() {
        if file.get(&part.uuid).is_some() {
            run(
                page,
                Job::RemoveDrive {
                    uuid: part.uuid.clone(),
                    label,
                },
            );
        }
        return;
    }
    let folder = f.folder.text().trim().to_string();
    if let Err(e) = dr::check_mount_point(&folder, &home()) {
        f.note.set_label(&e);
        f.note.add_css_class("error");
        return;
    }
    let encrypted = dr::kind(&part) == Kind::Encrypted;
    // The password goes into the call and the field is cleared.
    let password = Secret(f.password.text().to_string());
    f.password.set_text("");
    if encrypted && password.0.is_empty() && file.get(&part.uuid).is_none() {
        f.note
            .set_label("Type the drive's password: Gimbal checks it unlocks the drive.");
        f.note.add_css_class("error");
        return;
    }
    let parts = page.parts.borrow().clone();
    let fs_type = match dr::cleartext(&part, &parts) {
        Some(c) => c.fs_type.clone(),
        None => part.fs_type.clone(),
    };
    let job = Job::AddDrive {
        uuid: part.uuid.clone(),
        label,
        mount_point: folder,
        read_only: f.read_only.is_active(),
        password,
        fs_type,
        encrypted,
    };
    // Close it in Files first (DR4): gimbald tries it on its own.
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Err(e) = close_in_files(&p, &part).await {
            if let Some(f) = p.form.borrow().as_ref() {
                f.note.set_label(&e);
                f.note.add_css_class("error");
            }
            return;
        }
        run(&p, job);
    });
}

/// Unmounts a drive opened in Files, and locks an encrypted one udisks
/// unlocked, so gimbald can try it.
async fn close_in_files(page: &DrivesPage, part: &Part) -> Result<(), String> {
    let parts = page.parts.borrow().clone();
    let file = page.file.borrow().clone();
    let st = dr::state(part, &parts, &file);
    let clear = dr::cleartext(part, &parts).cloned();
    let opened = matches!(st, State::Opened(_));
    if let Source::Fake(dir) = &page.apps.source {
        if opened {
            fake_log(dir, &format!("unmount {}", part.uuid));
        }
        return Ok(());
    }
    if opened {
        let target = clear.as_ref().unwrap_or(part);
        gm_system::udisks::unmount(&target.object).await?;
    }
    if clear.is_some() && file.get(&part.uuid).is_none() {
        gm_system::udisks::lock(&part.object).await?;
    }
    Ok(())
}

fn open_in_files(page: &DrivesPage) {
    let Some(f) = page.form.borrow().clone() else {
        return;
    };
    let path = f.folder.text().to_string();
    if let Source::Fake(dir) = &page.apps.source {
        fake_log(dir, &format!("open {path}"));
        return;
    }
    let uri = gio::File::for_path(&path).uri();
    if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>) {
        f.note.set_label(&format!("Couldn't open {path}: {e}"));
    }
}

/// "Unlock now" (DR9): asks the password, then udisks unlocks it under the
/// crypttab name, so its folder opens.
fn unlock_now(page: &Rc<DrivesPage>) {
    let Some(f) = page.form.borrow().clone() else {
        return;
    };
    if !f.password.is_visible() {
        f.password.set_visible(true);
        f.password.grab_focus();
        f.note
            .set_label("Type the drive's password, then press Unlock now again.");
        return;
    }
    let password = f.password.text().to_string();
    f.password.set_text("");
    let p = page.clone();
    let part = f.part.clone();
    glib::spawn_future_local(async move {
        let result = match &p.apps.source {
            Source::Fake(dir) if password == "right password" => {
                fake_log(dir, &format!("unlock {}", part.uuid));
                Ok(())
            }
            Source::Fake(_) => Err("That password didn't unlock the drive.".to_string()),
            Source::System => gm_system::udisks::unlock(&part.object, &password).await,
        };
        if let Some(f) = p.form.borrow().as_ref() {
            match &result {
                Ok(()) => {
                    f.note.remove_css_class("error");
                    f.note.set_label("Unlocked.");
                    f.password.set_visible(false);
                }
                Err(e) => {
                    f.note.add_css_class("error");
                    f.note.set_label(e);
                }
            }
        }
        if result.is_ok() {
            refresh(&p);
        }
    });
}
