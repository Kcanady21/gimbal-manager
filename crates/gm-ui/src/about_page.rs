// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → About (gimbal-manager-prompts/M15-about-and-firmware.md):
//! this computer, its software, Copy details, and its firmware through
//! fwupd.
//!
//! - **This computer / Software** (AF1): read when the page is shown
//!   (gm-system's about.rs), never a serial number.
//! - **Firmware** (AF2–AF6): fwupd's devices that can be updated, each
//!   with "Up to date" or its update, notes, what it needs and **Update**;
//!   **Check now**; "Restart to finish" when an update waits for a restart.
//!   Passwords follow fwupd's own policy (AF3).
//!
//! The stand-in (`apps_page::Source::Fake`) reads its folder's
//! `about.json` (a `Details`), `firmware-devices.json` and
//! `firmware-remotes.json`; `firmware-none` means fwupd isn't there,
//! `firmware-fails` holds a D-Bus error ("NAME: message") for the next
//! install or check. Installs and checks are recorded in `firmware-calls`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gm_core::about::{self as ab, Details};
use gm_core::firmware::{self as fw, Device, Remote};

use crate::apps_page::{AppsPage, Source};

pub struct AboutPage {
    pub root: gtk::Widget,
    fake: Option<PathBuf>,
    pub details: RefCell<Option<Details>>,
    pub name: adw::ActionRow,
    pub change_name: gtk::Button,
    pub model: adw::ActionRow,
    pub bios: adw::ActionRow,
    pub cpu: adw::ActionRow,
    pub memory: adw::ActionRow,
    pub graphics: adw::ActionRow,
    pub storage: adw::ActionRow,
    pub gimbal: adw::ActionRow,
    pub nixos: adw::ActionRow,
    pub kernel: adw::ActionRow,
    pub desktop: adw::ActionRow,
    pub manager: adw::ActionRow,
    /// What's new: Gimbal OS's changelog (M29 WL7). Kept for the tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub whats_new: gtk::Button,
    /// Welcome & tour… (M29 WL1).
    #[cfg_attr(not(test), allow(dead_code))]
    pub welcome: adw::ButtonRow,
    pub copy: adw::ButtonRow,
    pub copied: gtk::Label,
    pub firmware: adw::PreferencesGroup,
    pub check: gtk::Button,
    pub fw_status: gtk::Label,
    pub show_all: adw::SwitchRow,
    pub restart: adw::ActionRow,
    pub restart_now: gtk::Button,
    pub rows: RefCell<Vec<Rc<FwRow>>>,
    pub devices: RefCell<Vec<Device>>,
    remotes: RefCell<Vec<Remote>>,
    /// fwupd's answer to the last read: None while reading.
    pub fw_error: RefCell<Option<String>>,
    /// A device being updated, or a check running.
    pub busy: RefCell<Option<String>>,
    /// Devices updated this run that finish at the next restart.
    pub pending: RefCell<Vec<String>>,
    /// Opens Settings → Time & language (the name's "Change…").
    pub on_name: RefCell<Option<Box<dyn Fn()>>>,
    reads: Cell<u64>,
    /// When Check now last succeeded: fwupd's own time only moves when
    /// the list changed (the build VM, Dec 7).
    checked: Cell<u64>,
}

/// A device's row.
// `notes` is read by the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub struct FwRow {
    pub id: String,
    pub row: adw::ExpanderRow,
    pub update: gtk::Button,
    pub progress: gtk::ProgressBar,
    pub progress_row: adw::ActionRow,
    pub notes: gtk::Label,
}

fn info_row(title: &str, name: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .subtitle_selectable(true)
        .subtitle_lines(0)
        .build();
    r.add_css_class("property");
    r.set_widget_name(name);
    r
}

fn wrapping(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .wrap(true)
        .xalign(0.0)
        .use_markup(false)
        .build()
}

pub fn build(apps: Rc<AppsPage>) -> Rc<AboutPage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };
    let change_name = gtk::Button::builder()
        .label("Change…")
        .valign(gtk::Align::Center)
        .build();
    change_name.set_widget_name("about-change-name");
    let name = info_row("Name", "about-name");
    name.add_suffix(&change_name);
    let model = info_row("Model", "about-model");
    let bios = info_row("BIOS", "about-bios");
    let cpu = info_row("Processor", "about-cpu");
    let memory = info_row("Memory", "about-memory");
    let graphics = info_row("Graphics", "about-graphics");
    let storage = info_row("Storage", "about-storage");
    let computer = adw::PreferencesGroup::builder()
        .title("This computer")
        .build();
    for r in [&name, &model, &bios, &cpu, &memory, &graphics, &storage] {
        computer.add(r);
    }

    let gimbal = info_row("Gimbal OS", "about-gimbal");
    let nixos = info_row("Based on", "about-nixos");
    let kernel = info_row("Kernel", "about-kernel");
    let desktop = info_row("Desktop", "about-desktop");
    let manager = info_row("Gimbal Manager", "about-manager");
    let whats_new = gtk::Button::builder()
        .icon_name("document-open-recent-symbolic")
        .tooltip_text("What's new")
        .valign(gtk::Align::Center)
        .build();
    whats_new.add_css_class("flat");
    whats_new.set_widget_name("about-whats-new");
    gimbal.add_suffix(&whats_new);
    let software = adw::PreferencesGroup::builder().title("Software").build();
    for r in [&gimbal, &nixos, &kernel, &desktop, &manager] {
        software.add(r);
    }
    let welcome = adw::ButtonRow::builder()
        .start_icon_name("help-browser-symbolic")
        .build();
    welcome.set_use_markup(false);
    welcome.set_title("Welcome & tour…");
    welcome.set_widget_name("about-welcome");
    software.add(&welcome);
    {
        let source = apps.source.clone();
        whats_new.connect_clicked(move |b| {
            crate::welcome::whats_new(
                b,
                &crate::welcome::changelog_path_for(&source),
                &crate::welcome::file_path_for(&source),
            );
        });
        welcome.connect_activated(|row| {
            let _ = row.activate_action("app.welcome", None);
        });
    }
    let copy = adw::ButtonRow::builder()
        .title("Copy details")
        .start_icon_name("edit-copy-symbolic")
        .build();
    copy.set_widget_name("about-copy");
    let copied = wrapping("");
    copied.add_css_class("dim-label");
    copied.set_visible(false);
    copied.set_widget_name("about-copied");
    let copy_group = adw::PreferencesGroup::builder()
        .description(
            "Everything above as plain text, for a bug report or a forum post. No serial numbers.",
        )
        .build();
    copy_group.add(&copy);
    copy_group.add(&copied);

    let check = gtk::Button::builder()
        .label("Check now")
        .valign(gtk::Align::Center)
        .build();
    check.set_widget_name("fw-check");
    let firmware = adw::PreferencesGroup::builder()
        .title("Firmware")
        .description("Updates for this computer's firmware and devices, from the Linux Vendor Firmware Service.")
        .header_suffix(&check)
        .build();
    let fw_status = wrapping("Reading…");
    fw_status.set_widget_name("fw-status");
    fw_status.add_css_class("dim-label");
    let restart_now = gtk::Button::builder()
        .label("Restart now")
        .valign(gtk::Align::Center)
        .build();
    restart_now.add_css_class("suggested-action");
    restart_now.set_widget_name("fw-restart");
    let restart = adw::ActionRow::builder()
        .title("")
        .use_markup(false)
        .title_lines(0)
        .visible(false)
        .build();
    restart.add_prefix(&gtk::Image::from_icon_name("system-reboot-symbolic"));
    restart.add_suffix(&restart_now);
    restart.set_widget_name("fw-restart-row");
    let show_all = adw::SwitchRow::builder()
        .title("Show all devices")
        .subtitle("Including ones fwupd can't update")
        .build();
    show_all.set_widget_name("fw-show-all");
    firmware.add(&fw_status);
    firmware.add(&restart);
    let after = adw::PreferencesGroup::new();
    after.add(&show_all);

    let page = adw::PreferencesPage::new();
    page.add(&computer);
    page.add(&software);
    page.add(&copy_group);
    page.add(&firmware);
    page.add(&after);

    let about = Rc::new(AboutPage {
        root: page.upcast(),
        fake,
        details: RefCell::default(),
        name,
        change_name,
        model,
        bios,
        cpu,
        memory,
        graphics,
        storage,
        gimbal,
        nixos,
        kernel,
        desktop,
        manager,
        whats_new,
        welcome,
        copy,
        copied,
        firmware,
        check,
        fw_status,
        show_all,
        restart,
        restart_now,
        rows: RefCell::default(),
        devices: RefCell::default(),
        remotes: RefCell::default(),
        fw_error: RefCell::default(),
        busy: RefCell::default(),
        pending: RefCell::default(),
        on_name: RefCell::default(),
        reads: Cell::new(0),
        checked: Cell::new(0),
    });
    let p = about.clone();
    about.change_name.connect_clicked(move |_| {
        if let Some(f) = p.on_name.borrow().as_ref() {
            f();
        }
    });
    let p = about.clone();
    about.copy.connect_activated(move |_| copy_details(&p));
    let p = about.clone();
    about.check.connect_clicked(move |_| check_now(&p));
    let p = about.clone();
    about
        .show_all
        .connect_active_notify(move |_| draw_firmware(&p));
    let p = about.clone();
    about
        .restart_now
        .connect_clicked(move |_| restart_computer(&p));
    let p = about.clone();
    about.root.connect_map(move |_| refresh(&p));
    about
}

fn fake_path(page: &AboutPage, f: &str) -> Option<PathBuf> {
    page.fake.as_ref().map(|d| d.join(f))
}

fn record(page: &AboutPage, line: &str) {
    if let Some(p) = fake_path(page, "firmware-calls") {
        let mut t = std::fs::read_to_string(&p).unwrap_or_default();
        t.push_str(line);
        t.push('\n');
        let _ = std::fs::write(p, t);
    }
}

/// The stand-in's next failure ("NAME: message"), used up.
fn fake_fail(page: &AboutPage) -> Option<String> {
    let p = fake_path(page, "firmware-fails")?;
    let t = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    let (name, message) = t.trim().split_once(": ").unwrap_or((t.trim(), ""));
    Some(fw::error_words(name, message))
}

/// Reads everything again: the details (off the main thread) and fwupd.
pub fn refresh(page: &Rc<AboutPage>) {
    let n = page.reads.get() + 1;
    page.reads.set(n);
    let p = page.clone();
    glib::spawn_future_local(async move {
        let details = match &p.fake {
            Some(dir) => std::fs::read_to_string(dir.join("about.json"))
                .ok()
                .and_then(|t| serde_json::from_str::<Details>(&t).ok())
                .unwrap_or_default(),
            None => {
                let name = gm_system::timedate::hostname();
                gio::spawn_blocking(move || {
                    gm_system::about::read_details(
                        std::path::Path::new("/etc/nixos/flake.lock"),
                        name,
                        env!("CARGO_PKG_VERSION"),
                    )
                })
                .await
                .unwrap_or_default()
            }
        };
        if p.reads.get() != n {
            return;
        }
        p.details.replace(Some(details));
        draw_details(&p);
    });
    read_firmware(page);
}

fn draw_details(page: &AboutPage) {
    let Some(d) = page.details.borrow().clone() else {
        return;
    };
    let or = |s: &str, none: &str| {
        if s.is_empty() {
            none.to_string()
        } else {
            s.to_string()
        }
    };
    page.name.set_subtitle(&or(&d.name, "Not set"));
    page.model.set_subtitle(&d.model);
    page.bios.set_visible(d.bios.is_some());
    page.bios.set_subtitle(d.bios.as_deref().unwrap_or(""));
    page.cpu.set_subtitle(&d.cpu);
    page.memory.set_subtitle(&or(&d.memory, "Unknown"));
    page.graphics.set_title(if d.graphics.len() > 1 {
        "Graphics cards"
    } else {
        "Graphics"
    });
    page.graphics
        .set_subtitle(&or(&d.graphics.join("\n"), "Unknown"));
    let drives: Vec<String> = d
        .disks
        .iter()
        .filter(|x| ab::internal(x))
        .map(ab::disk_words)
        .collect();
    page.storage
        .set_subtitle(&or(&drives.join("\n"), "Unknown"));
    page.gimbal.set_title(&d.gimbal.0);
    page.gimbal.set_subtitle(&d.gimbal.1);
    page.nixos.set_visible(d.nixos.is_some());
    page.nixos.set_subtitle(d.nixos.as_deref().unwrap_or(""));
    page.kernel.set_subtitle(&format!("Linux {}", d.kernel));
    page.desktop.set_subtitle(&ab::desktop_words(&d));
    page.manager.set_subtitle(&d.manager);
}

/// Copy details (AF1): the text on the clipboard.
pub fn copy_details(page: &AboutPage) {
    let Some(d) = page.details.borrow().clone() else {
        return;
    };
    page.root.clipboard().set_text(&ab::copy_text(&d));
    page.copied
        .set_label("Copied. Paste it wherever you're asking for help.");
    page.copied.set_visible(true);
}

/// Reads fwupd's devices and remotes (or the stand-in's).
pub fn read_firmware(page: &Rc<AboutPage>) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        let answer: Result<(Vec<Device>, Vec<Remote>), String> = match &p.fake {
            Some(dir) => {
                if dir.join("firmware-none").exists() {
                    Err(fw::error_words(
                        "org.freedesktop.DBus.Error.ServiceUnknown",
                        "",
                    ))
                } else {
                    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default();
                    Ok((
                        serde_json::from_str(&read("firmware-devices.json")).unwrap_or_default(),
                        serde_json::from_str(&read("firmware-remotes.json")).unwrap_or_default(),
                    ))
                }
            }
            None => match gm_system::firmware::Fwupd::connect().await {
                Ok(f) => match f.devices().await {
                    Ok(d) => Ok((d, f.remotes().await.unwrap_or_default())),
                    Err(e) => Err(e),
                },
                Err(e) => Err(e),
            },
        };
        match answer {
            Ok((devices, remotes)) => {
                p.devices.replace(devices);
                p.remotes.replace(remotes);
                p.fw_error.replace(None);
            }
            Err(e) => {
                p.devices.replace(Vec::new());
                p.remotes.replace(Vec::new());
                p.fw_error.replace(Some(e));
            }
        }
        draw_firmware(&p);
    });
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Draws the firmware group from the last read.
pub fn draw_firmware(page: &Rc<AboutPage>) {
    for r in page.rows.borrow_mut().drain(..) {
        page.firmware.remove(&r.row);
    }
    let busy = page.busy.borrow().clone();
    page.check.set_sensitive(busy.is_none());
    if let Some(e) = page.fw_error.borrow().as_ref() {
        page.fw_status.set_label(e);
        page.check.set_visible(false);
        page.restart.set_visible(false);
        return;
    }
    page.check.set_visible(true);
    let devices = page.devices.borrow().clone();
    let shown = fw::sorted(&devices, page.show_all.is_active());
    let waiting = fw::waiting(&devices).len();
    let last = fw::last_checked(&page.remotes.borrow())
        .into_iter()
        .chain((page.checked.get() > 0).then(|| page.checked.get()))
        .max();
    let checked = fw::checked_words(last, now());
    let status = match (busy.as_deref(), shown.is_empty(), waiting) {
        (Some("check"), ..) => "Checking for firmware updates…".to_string(),
        (_, true, _) => format!("No device here can get firmware updates. {checked}"),
        (_, false, 0) if devices.iter().any(Device::waiting_restart) => {
            format!("Nothing else to update. {checked}")
        }
        (_, false, 0) => format!("Everything is up to date. {checked}"),
        (_, false, 1) => format!("1 update is available. {checked}"),
        (_, false, n) => format!("{n} updates are available. {checked}"),
    };
    page.fw_status.set_label(&status);
    let mut rows = Vec::new();
    for d in shown {
        let row = fw_row(page, d, busy.as_deref());
        page.firmware.add(&row.row);
        rows.push(row);
    }
    page.rows.replace(rows);
    // Restart to finish (AF5): an update this run, or one fwupd says waits.
    let mut waiting_restart: Vec<String> = devices
        .iter()
        .filter(|d| d.waiting_restart())
        .map(Device::title)
        .collect();
    for id in page.pending.borrow().iter() {
        if let Some(d) = devices.iter().find(|d| &d.id == id)
            && !waiting_restart.contains(&d.title())
        {
            waiting_restart.push(d.title());
        }
    }
    page.restart.set_visible(!waiting_restart.is_empty());
    page.restart.set_title(&format!(
        "Restart to finish updating {}.",
        waiting_restart.join(" and ")
    ));
}

fn fw_row(page: &Rc<AboutPage>, d: &Device, busy: Option<&str>) -> Rc<FwRow> {
    let row = adw::ExpanderRow::builder()
        .title(d.title())
        .subtitle(fw::state_words(d))
        .use_markup(false)
        .build();
    row.set_widget_name(&format!("fw-device-{}", d.id));
    let icon = if d.icon.is_empty() {
        "application-x-firmware-symbolic"
    } else {
        &d.icon
    };
    row.add_prefix(&gtk::Image::from_icon_name(&format!(
        "{}-symbolic",
        icon.trim_end_matches("-symbolic")
    )));
    let update = gtk::Button::builder()
        .label("Update")
        .valign(gtk::Align::Center)
        .build();
    update.add_css_class("suggested-action");
    update.set_widget_name(&format!("fw-update-{}", d.id));
    let progress = gtk::ProgressBar::builder()
        .valign(gtk::Align::Center)
        .width_request(120)
        .build();
    let progress_row = adw::ActionRow::builder()
        .title("")
        .use_markup(false)
        .visible(false)
        .build();
    progress_row.add_suffix(&progress);
    progress_row.set_widget_name(&format!("fw-progress-{}", d.id));
    let notes = wrapping("");
    notes.set_margin_top(8);
    notes.set_margin_bottom(8);
    notes.set_margin_start(12);
    notes.set_margin_end(12);
    notes.set_selectable(true);
    let blocked = d.problems & !fw::problem::LOWER_PRIORITY & !fw::problem::IS_EMULATED != 0;
    // Progress first, where it's seen while the notes are open.
    row.add_row(&progress_row);
    match d.update() {
        Some(r) => {
            row.add_suffix(&update);
            update.set_visible(busy != Some(d.id.as_str()));
            update.set_sensitive(busy.is_none() && !blocked);
            let mut text = Vec::new();
            let body = fw::notes(&r.description);
            text.push(if body.is_empty() {
                format!("Version {}.", r.version)
            } else {
                format!("Version {}:\n\n{body}", r.version)
            });
            if r.size > 0 {
                text.push(format!("Size: {}.", gm_core::drives::size_label(r.size)));
            }
            for n in fw::needs_words(d) {
                text.push(n.to_string());
            }
            notes.set_label(&text.join("\n\n"));
            row.add_row(&notes);
        }
        None => {
            let mut lines = Vec::new();
            if !d.vendor.is_empty() {
                lines.push(format!("Made by {}.", d.vendor));
            }
            if !d.summary.is_empty() {
                lines.push(d.summary.clone());
            }
            if d.updatable() {
                lines.extend(fw::needs_words(d).iter().map(|s| s.to_string()));
            }
            row.set_enable_expansion(!lines.is_empty());
            notes.set_label(&lines.join("\n"));
            row.add_row(&notes);
        }
    }
    let r = Rc::new(FwRow {
        id: d.id.clone(),
        row,
        update,
        progress,
        progress_row,
        notes,
    });
    if busy == Some(d.id.as_str()) {
        r.progress_row.set_visible(true);
        r.progress_row.set_title("Starting…");
        r.row.set_expanded(true);
    }
    let (p, id) = (page.clone(), d.id.clone());
    r.update.connect_clicked(move |_| install(&p, &id));
    r
}

fn row_for(page: &AboutPage, id: &str) -> Option<Rc<FwRow>> {
    page.rows.borrow().iter().find(|r| r.id == id).cloned()
}

fn show_progress(page: &AboutPage, id: &str, words: &str, fraction: Option<f64>) {
    if let Some(r) = row_for(page, id) {
        r.progress_row.set_visible(true);
        r.progress_row.set_title(words);
        r.row.set_subtitle(words);
        match fraction {
            Some(f) => r.progress.set_fraction(f),
            None => r.progress.pulse(),
        }
    }
}

/// Update (AF2): installs the device's offered release.
pub fn install(page: &Rc<AboutPage>, id: &str) {
    if page.busy.borrow().is_some() {
        return;
    }
    let Some(device) = page.devices.borrow().iter().find(|d| d.id == id).cloned() else {
        return;
    };
    let Some(release) = device.update().cloned() else {
        return;
    };
    page.busy.replace(Some(id.to_string()));
    draw_firmware(page);
    let p = page.clone();
    let id = id.to_string();
    glib::spawn_future_local(async move {
        let result = match p.fake.clone() {
            Some(dir) => fake_install(&p, &dir, &device, &release).await,
            None => {
                let remotes = p.remotes.borrow().clone();
                match gm_system::firmware::Fwupd::connect().await {
                    Ok(f) => {
                        let (pp, idd) = (p.clone(), id.clone());
                        f.install(
                            &device,
                            &release,
                            &remotes,
                            &gm_system::firmware::cache_dir(),
                            move |pr| show_progress(&pp, &idd, &pr.words, pr.fraction),
                        )
                        .await
                    }
                    Err(e) => Err(e),
                }
            }
        };
        p.busy.replace(None);
        match result {
            Ok(()) => {
                if device.has(fw::device_flag::NEEDS_REBOOT)
                    || device.has(fw::device_flag::NEEDS_SHUTDOWN)
                {
                    p.pending.borrow_mut().push(id.clone());
                }
                p.fw_error.replace(None);
                read_firmware(&p);
            }
            Err(e) => {
                draw_firmware(&p);
                p.fw_status.set_label(&e);
            }
        }
    });
}

/// The stand-in's install: a few steps of progress, then the device at the
/// new version (or waiting for a restart).
async fn fake_install(
    page: &Rc<AboutPage>,
    dir: &std::path::Path,
    device: &Device,
    release: &fw::Release,
) -> Result<(), String> {
    record(page, &format!("install {} {}", device.id, release.version));
    for (words, f) in [("Downloading…", 0.5), ("Writing…", 0.3), ("Checking…", 0.9)] {
        show_progress(page, &device.id, words, Some(f));
        glib::timeout_future(Duration::from_millis(20)).await;
    }
    if let Some(e) = fake_fail(page) {
        return Err(e);
    }
    let path = dir.join("firmware-devices.json");
    let mut all: Vec<Device> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if let Some(d) = all.iter_mut().find(|d| d.id == device.id) {
        if d.has(fw::device_flag::NEEDS_REBOOT) {
            d.update_state = fw::update_state::NEEDS_REBOOT;
        } else {
            d.version = release.version.clone();
        }
        d.releases.clear();
    }
    let _ = std::fs::write(&path, serde_json::to_string(&all).unwrap_or_default());
    Ok(())
}

/// Check now: fetches the list of firmware again.
pub fn check_now(page: &Rc<AboutPage>) {
    if page.busy.borrow().is_some() {
        return;
    }
    page.busy.replace(Some("check".into()));
    draw_firmware(page);
    let p = page.clone();
    glib::spawn_future_local(async move {
        let result = match &p.fake {
            Some(dir) => {
                record(&p, "refresh");
                glib::timeout_future(Duration::from_millis(20)).await;
                match fake_fail(&p) {
                    Some(e) => Err(e),
                    None => {
                        let path = dir.join("firmware-remotes.json");
                        let mut r: Vec<Remote> = std::fs::read_to_string(&path)
                            .ok()
                            .and_then(|t| serde_json::from_str(&t).ok())
                            .unwrap_or_default();
                        for x in &mut r {
                            if x.enabled && x.kind == fw::remote_kind::DOWNLOAD {
                                x.mtime = now();
                            }
                        }
                        let _ =
                            std::fs::write(&path, serde_json::to_string(&r).unwrap_or_default());
                        Ok(())
                    }
                }
            }
            None => match gm_system::firmware::Fwupd::connect().await {
                Ok(f) => f.refresh(&gm_system::firmware::cache_dir()).await,
                Err(e) => Err(e),
            },
        };
        p.busy.replace(None);
        match result {
            Ok(()) => {
                p.checked.set(now());
                read_firmware(&p);
            }
            Err(e) => {
                draw_firmware(&p);
                p.fw_status.set_label(&e);
            }
        }
    });
}

/// Restart now (AF5): logind's Reboot, as Time & language's restart.
pub fn restart_computer(page: &Rc<AboutPage>) {
    if page.fake.is_some() {
        record(page, "restart");
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Err(e) = gm_system::timedate::restart().await {
            p.fw_status.set_label(&e);
        }
    });
}

/// The waiting devices (for the Library's Gimbal OS group, AF4): the
/// stand-in's, or fwupd's.
pub async fn waiting(source: &Source) -> Vec<Device> {
    match source {
        Source::Fake(dir) => {
            if dir.join("firmware-none").exists() {
                return Vec::new();
            }
            let all: Vec<Device> = std::fs::read_to_string(dir.join("firmware-devices.json"))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            fw::waiting(&all).into_iter().cloned().collect()
        }
        Source::System => gm_system::firmware::waiting().await,
    }
}
