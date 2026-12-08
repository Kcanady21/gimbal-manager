// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Export & restore (gimbal-manager-prompts/M24-export-restore.md,
//! ER10, ER11): Export… (a drive, the folders, a password, progress),
//! Restore… (an export or another drive's home folder, the folders, what
//! comes over, progress, Restart now), a restore waiting for the restart,
//! and the report after it with Put back.
//!
//! Only your own home folder. Gimbal's settings and imported apps go
//! through gimbald (`Job::RestoreChoices`, one password prompt and one
//! rebuild); Flatpak apps through Flatpak; the home folder is staged as
//! you and put in place at the next restart (gm-system's `restore`).
//!
//! The stand-in (`apps_page::Source::Fake`) uses its folder's `home/` as
//! the home folder and the folder itself as `/etc/nixos`; drives to export
//! to are in `export-drives.json` (`[{"name", "path", "fsType"}]`), other
//! drives' mount points in `other-drives.json` (`[{"name", "path"}]`).
//! Flatpak installs and Restart now are recorded in `restore-calls`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use adw::prelude::*;
use gm_core::drives::size_label;
use gm_core::export::{self as ex, Flatpaks, Manifest};
use gm_core::restore::{self as rs, Kind, Pending, Report};
use gm_system::export::{self as exs, Progress};
use gm_system::restore::{self as rss, FoundExport, FoundHome};

use crate::apps_page::{self, AppsPage, Job, Source};

pub struct ExportPage {
    pub root: gtk::Widget,
    pub apps: Rc<AppsPage>,
    fake: Option<PathBuf>,
    pub home: PathBuf,
    pub config_dir: PathBuf,
    pub export: adw::ButtonRow,
    pub restore: adw::ButtonRow,
    pub waiting: adw::PreferencesGroup,
    pub report: adw::PreferencesGroup,
    report_rows: RefCell<Vec<gtk::Widget>>,
    pub status: gtk::Label,
    pub flow: RefCell<Option<Rc<Flow>>>,
}

/// The Export… or Restore… dialog.
pub struct Flow {
    pub dialog: adw::Dialog,
    pub stack: gtk::Stack,
    pub title: adw::WindowTitle,
    pub back: gtk::Button,
    /// Each step's box (by name) holding its content.
    pub boxes: RefCell<Vec<(String, gtk::Box)>>,
    pub progress: Arc<Progress>,
    pub bar: gtk::ProgressBar,
    pub stage: gtk::Label,
    pub cancel: gtk::Button,
    /// The restore's state as it's chosen.
    pub state: RefCell<RestoreState>,
    /// The export's state as it's chosen.
    pub export_state: RefCell<ExportState>,
    /// The folder switches shown on the "what" step: (top names, switch).
    pub folders: RefCell<Vec<(Vec<String>, adw::SwitchRow)>>,
    pub busy: Cell<bool>,
}

#[derive(Default)]
pub struct ExportState {
    pub dest: Option<(String, PathBuf, String)>,
    pub walk: Option<exs::Walk>,
    pub password: Option<(adw::SwitchRow, gtk::PasswordEntry, gtk::PasswordEntry)>,
    pub go: Option<gtk::Button>,
    pub space: Option<gtk::Label>,
    pub free: u64,
}

#[derive(Default, Clone)]
pub struct RestoreState {
    pub export: Option<(FoundExport, Vec<(String, String)>)>,
    pub home: Option<FoundHome>,
    pub drive: String,
    pub password: Option<String>,
    /// Top-level names and their sizes (an export knows names only).
    pub tops: Vec<(String, u64)>,
    /// Top-level names that are files, not folders.
    pub files: Vec<String>,
    pub flatpaks: Flatpaks,
    pub old_apps: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FakeDrive {
    name: String,
    path: PathBuf,
    #[serde(default)]
    fs_type: String,
}

pub fn build(apps: Rc<AppsPage>) -> Rc<ExportPage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };
    let (home, config_dir) = match &fake {
        Some(dir) => (dir.join("home"), dir.clone()),
        None => (glib::home_dir(), PathBuf::from("/etc/nixos")),
    };
    let page = adw::PreferencesPage::new();

    let waiting = adw::PreferencesGroup::builder()
        .title("A restore is waiting")
        .visible(false)
        .build();
    waiting.set_widget_name("ex-waiting");
    page.add(&waiting);

    let report = adw::PreferencesGroup::builder()
        .title("What your restore brought over")
        .visible(false)
        .build();
    report.set_widget_name("ex-report");
    page.add(&report);

    let export_group = adw::PreferencesGroup::builder()
        .title("Export")
        .description("Copy your home folder, Gimbal's settings and your apps to another drive, to bring them to a new drive or computer.")
        .build();
    let export = adw::ButtonRow::builder()
        .title("Export…")
        .start_icon_name("document-send-symbolic")
        .build();
    export.set_widget_name("ex-export");
    export_group.add(&export);
    page.add(&export_group);

    let restore_group = adw::PreferencesGroup::builder()
        .title("Restore")
        .description("Bring your files, settings and apps over from an export, or from your home folder on another drive: an older Gimbal OS or another Linux.")
        .build();
    let restore = adw::ButtonRow::builder()
        .title("Restore…")
        .start_icon_name("document-revert-symbolic")
        .build();
    restore.set_widget_name("ex-restore");
    restore_group.add(&restore);
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .margin_top(12)
        .build();
    status.set_widget_name("ex-status");
    restore_group.add(&status);
    page.add(&restore_group);

    let ep = Rc::new(ExportPage {
        root: page.upcast(),
        apps,
        fake,
        home,
        config_dir,
        export,
        restore,
        waiting,
        report,
        report_rows: RefCell::default(),
        status,
        flow: RefCell::default(),
    });
    let p = ep.clone();
    ep.export.connect_activated(move |_| open_export(&p));
    let p = ep.clone();
    ep.restore.connect_activated(move |_| open_restore(&p));
    let p = ep.clone();
    ep.root.connect_map(move |_| refresh(&p));
    ep
}

fn say(page: &ExportPage, text: &str, error: bool) {
    page.status.set_label(text);
    page.status.set_visible(!text.is_empty());
    if error {
        page.status.add_css_class("error");
    } else {
        page.status.remove_css_class("error");
    }
}

fn record(page: &ExportPage, line: &str) {
    if let Some(dir) = &page.fake {
        let _ = apps_page::append_line(&dir.join("restore-calls"), line);
    }
}

/// The page's waiting restore and report, from the files.
pub fn refresh(page: &Rc<ExportPage>) {
    for w in page.report_rows.take() {
        if w.is_ancestor(&page.waiting) {
            page.waiting.remove(&w);
        } else {
            page.report.remove(&w);
        }
    }
    let mut rows: Vec<gtk::Widget> = Vec::new();
    match rss::pending(&page.home) {
        Some(p) => {
            page.waiting.set_visible(true);
            page.waiting.set_description(Some(&format!(
                "{} Your files are put in place when the computer restarts.",
                if p.source.is_empty() {
                    String::new()
                } else {
                    format!("From {}.", p.source)
                }
            )));
            if let Some(e) = &p.error {
                let row = adw::ActionRow::builder()
                    .title("The last restart stopped part-way")
                    .subtitle(e)
                    .build();
                row.add_css_class("error");
                page.waiting.add(&row);
                rows.push(row.upcast());
            }
            let restart = adw::ButtonRow::builder()
                .title("Restart now")
                .start_icon_name("system-reboot-symbolic")
                .build();
            restart.add_css_class("suggested-action");
            restart.set_widget_name("ex-restart");
            let pg = page.clone();
            restart.connect_activated(move |_| restart_now(&pg));
            page.waiting.add(&restart);
            rows.push(restart.upcast());
            let cancel = adw::ButtonRow::builder()
                .title("Cancel the restore")
                .build();
            cancel.set_widget_name("ex-cancel-restore");
            let pg = page.clone();
            cancel.connect_activated(move |_| {
                match rss::cancel_pending(&pg.home) {
                    Ok(()) => say(
                        &pg,
                        "The restore was cancelled. Nothing in your home folder changed.",
                        false,
                    ),
                    Err(e) => say(&pg, &format!("Couldn't cancel: {e}"), true),
                }
                refresh(&pg);
            });
            page.waiting.add(&cancel);
            rows.push(cancel.upcast());
        }
        None => page.waiting.set_visible(false),
    }
    match rss::report(&page.home) {
        Some(r) => {
            page.report.set_visible(true);
            report_rows(page, &r, &mut rows);
            if !r.seen {
                rss::mark_seen(&page.home);
            }
        }
        None => page.report.set_visible(false),
    }
    page.report_rows.replace(rows);
}

fn list_row(
    title: &str,
    items: &[String],
    put_back: Option<(Rc<ExportPage>, bool)>,
) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder()
        .title(title)
        .subtitle(format!("{}", items.len()))
        .build();
    for (i, item) in items.iter().enumerate() {
        if i >= 200 {
            row.add_row(
                &adw::ActionRow::builder()
                    .title(format!("…and {} more", items.len() - 200))
                    .build(),
            );
            break;
        }
        let r = adw::ActionRow::builder()
            .title(glib::markup_escape_text(item))
            .build();
        if let Some((page, aside)) = &put_back {
            let b = gtk::Button::builder()
                .label("Put back")
                .valign(gtk::Align::Center)
                .build();
            b.set_widget_name("ex-put-back");
            let pg = page.clone();
            let rel = item.clone();
            let aside = *aside;
            b.connect_clicked(move |_| {
                match rss::put_back(&pg.home, &rel, aside) {
                    Ok(()) => say(&pg, &format!("{rel} is back."), false),
                    Err(e) => say(&pg, &format!("Couldn't put {rel} back: {e}"), true),
                }
                refresh(&pg);
            });
            r.add_suffix(&b);
        }
        row.add_row(&r);
    }
    row
}

fn report_rows(page: &Rc<ExportPage>, r: &Report, rows: &mut Vec<gtk::Widget>) {
    page.report.set_description(Some(&r.summary()));
    let mut add = |w: gtk::Widget| {
        page.report.add(&w);
        rows.push(w);
    };
    for line in &r.pending.done {
        add(adw::ActionRow::builder()
            .title(glib::markup_escape_text(line))
            .build()
            .upcast());
    }
    if !r.pending.moved.is_empty() {
        add(list_row(
            "App profiles moved to Gimbal's built-in apps",
            &r.pending.moved,
            None,
        )
        .upcast());
    }
    if !r.pending.set_aside.is_empty() {
        let row = list_row(
            "Set aside from your old desktop",
            &r.pending.set_aside,
            Some((page.clone(), true)),
        );
        row.set_widget_name("ex-set-aside");
        add(row.upcast());
    }
    if !r.replaced.is_empty() {
        let row = list_row(
            "Replaced on this computer (kept)",
            &r.replaced,
            Some((page.clone(), false)),
        );
        row.set_widget_name("ex-replaced");
        add(row.upcast());
    }
    if !r.problems.is_empty() {
        let row = list_row(
            "Couldn't be put in place (your copy is kept in the restore folder)",
            &r.problems,
            None,
        );
        row.set_widget_name("ex-problems");
        add(row.upcast());
    }
    let mut never: Vec<String> = rs::NEVER.iter().map(|s| s.to_string()).collect();
    never.extend(r.pending.not_brought.iter().cloned());
    add(list_row("Not brought over", &never, None).upcast());
    if !r.pending.old_apps.is_empty() {
        let row = list_row(
            "Apps your old system had: look for them in the Store",
            &r.pending.old_apps,
            None,
        );
        row.set_widget_name("ex-old-apps");
        add(row.upcast());
    }
    if !r.pending.old_username.is_empty() {
        add(adw::ActionRow::builder()
            .title("Your username changed")
            .subtitle(format!(
                "Some apps remember full paths with “{}” in them; they may ask where things are.",
                r.pending.old_username
            ))
            .build()
            .upcast());
    }
    add(adw::ActionRow::builder()
        .title("Saved passwords")
        .subtitle(rs::KEYRING_NOTE)
        .build()
        .upcast());
    let clear = adw::ButtonRow::builder()
        .title("Clear restore files")
        .build();
    clear.set_widget_name("ex-clear");
    clear.add_css_class("destructive-action");
    let pg = page.clone();
    clear.connect_activated(move |_| {
        match rss::clear(&pg.home) {
            Ok(()) => say(&pg, "The restore's leftover files were deleted.", false),
            Err(e) => say(&pg, &e, true),
        }
        refresh(&pg);
    });
    add(clear.upcast());
}

fn restart_now(page: &Rc<ExportPage>) {
    if page.fake.is_some() {
        record(page, "restart");
        return;
    }
    let pg = page.clone();
    glib::spawn_future_local(async move {
        if let Err(e) = gm_system::timedate::restart().await {
            say(&pg, &e, true);
        }
    });
}

// The dialogs.

fn new_flow(page: &Rc<ExportPage>, title: &str) -> Rc<Flow> {
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::SlideLeftRight)
        .vhomogeneous(false)
        .build();
    let header = adw::HeaderBar::new();
    let wtitle = adw::WindowTitle::new(title, "");
    header.set_title_widget(Some(&wtitle));
    let back = gtk::Button::from_icon_name("go-previous-symbolic");
    back.set_visible(false);
    back.set_tooltip_text(Some("Back"));
    header.pack_start(&back);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&stack)
        .build();
    tv.set_content(Some(&scroll));
    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(560)
        .content_height(620)
        .child(&tv)
        .build();
    let bar = gtk::ProgressBar::new();
    let stage = gtk::Label::builder().wrap(true).xalign(0.0).build();
    let cancel = gtk::Button::with_label("Stop");
    let flow = Rc::new(Flow {
        dialog,
        stack,
        title: wtitle,
        back,
        boxes: RefCell::default(),
        progress: Progress::new(),
        bar,
        stage,
        cancel,
        state: RefCell::default(),
        export_state: RefCell::default(),
        folders: RefCell::default(),
        busy: Cell::new(false),
    });
    let f = flow.clone();
    flow.back.connect_clicked(move |_| {
        let order = ["from", "password", "what"];
        let now = f.stack.visible_child_name().unwrap_or_default().to_string();
        if let Some(i) = order.iter().position(|o| *o == now)
            && i > 0
        {
            let prev = if order[i - 1] == "password" && f.state.borrow().password.is_none() {
                "from"
            } else {
                order[i - 1]
            };
            show_step(&f, prev);
        }
    });
    let f = flow.clone();
    flow.dialog.connect_close_attempt(move |d| {
        if f.busy.get() {
            f.progress.cancel.store(true, Ordering::Relaxed);
            f.stage.set_label("Stopping…");
        } else {
            d.force_close();
        }
    });
    flow.dialog.set_can_close(false);
    page.flow.replace(Some(flow.clone()));
    let pg = page.clone();
    flow.dialog.connect_closed(move |_| {
        pg.flow.replace(None);
        refresh(&pg);
    });
    flow
}

fn step(flow: &Rc<Flow>, name: &str) -> gtk::Box {
    if let Some((_, b)) = flow.boxes.borrow().iter().find(|(n, _)| n == name) {
        while let Some(c) = b.first_child() {
            b.remove(&c);
        }
        return b.clone();
    }
    let b = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(18)
        .margin_end(18)
        .build();
    flow.stack.add_named(&b, Some(name));
    flow.boxes.borrow_mut().push((name.to_string(), b.clone()));
    b
}

fn show_step(flow: &Rc<Flow>, name: &str) {
    flow.stack.set_visible_child_name(name);
    flow.back
        .set_visible(matches!(name, "password" | "what") && !flow.busy.get());
}

fn note(text: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .xalign(0.0)
        .build();
    l.add_css_class("dim-label");
    l
}

fn present(page: &Rc<ExportPage>, flow: &Rc<Flow>) {
    flow.dialog.present(Some(&page.root));
}

/// The progress step, ticking until `running` goes false.
fn progress_step(flow: &Rc<Flow>, what: &str) {
    let b = step(flow, "progress");
    let t = gtk::Label::builder()
        .label(what)
        .wrap(true)
        .xalign(0.0)
        .build();
    t.add_css_class("title-4");
    b.append(&t);
    b.append(&flow.bar);
    b.append(&flow.stage);
    flow.cancel.set_halign(gtk::Align::Start);
    b.append(&flow.cancel);
    flow.progress.done.store(0, Ordering::Relaxed);
    flow.progress.total.store(0, Ordering::Relaxed);
    flow.progress.cancel.store(false, Ordering::Relaxed);
    flow.bar.set_fraction(0.0);
    flow.busy.set(true);
    flow.back.set_visible(false);
    show_step(flow, "progress");
    let f = flow.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
        if !f.busy.get() {
            return glib::ControlFlow::Break;
        }
        let total = f.progress.total.load(Ordering::Relaxed);
        if total > 0 {
            f.bar.set_fraction(f.progress.fraction());
            f.bar.set_text(Some(&format!(
                "{} of {}",
                size_label(f.progress.done.load(Ordering::Relaxed).min(total)),
                size_label(total)
            )));
            f.bar.set_show_text(true);
        } else {
            f.bar.pulse();
        }
        let s = f.progress.stage();
        if !s.is_empty() && !f.progress.cancel.load(Ordering::Relaxed) {
            f.stage.set_label(&s);
        }
        glib::ControlFlow::Continue
    });
}

fn finish_step(flow: &Rc<Flow>, title: &str, body: &str, error: bool) -> gtk::Box {
    flow.busy.set(false);
    let b = step(flow, "done");
    let page = adw::StatusPage::builder()
        .title(title)
        .description(glib::markup_escape_text(body))
        .icon_name(if error {
            "dialog-warning-symbolic"
        } else {
            "object-select-symbolic"
        })
        .build();
    page.set_widget_name("ex-done");
    b.append(&page);
    show_step(flow, "done");
    b
}

/// Mounted drives that aren't the system's own (Export's "where").
async fn dest_drives(page: &ExportPage) -> Vec<(String, PathBuf, String)> {
    if let Some(dir) = &page.fake {
        let list: Vec<FakeDrive> = std::fs::read_to_string(dir.join("export-drives.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        return list
            .into_iter()
            .map(|d| (d.name, d.path, d.fs_type))
            .collect();
    }
    let system = [
        "/",
        "/home",
        "/nix",
        "/nix/store",
        "/var/log",
        "/swap",
        "/boot",
        "/boot/efi",
    ];
    let parts = gm_system::udisks::parts().await.unwrap_or_default();
    let mut out = Vec::new();
    for p in parts {
        if p.ignore || p.usage != "filesystem" {
            continue;
        }
        for mp in &p.mount_points {
            if system.contains(&mp.as_str()) || mp.starts_with("/boot") {
                continue;
            }
            let name = if !p.label.is_empty() {
                p.label.clone()
            } else if !p.drive_name.is_empty() {
                p.drive_name.clone()
            } else {
                mp.clone()
            };
            out.push((name, PathBuf::from(mp), p.fs_type.clone()));
        }
    }
    out
}

fn fs_type_of(path: &Path) -> String {
    gio::File::for_path(path)
        .query_filesystem_info("filesystem::type", gio::Cancellable::NONE)
        .ok()
        .and_then(|i| i.attribute_string("filesystem::type"))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

// Export.

fn open_export(page: &Rc<ExportPage>) {
    if page.flow.borrow().is_some() {
        return;
    }
    say(page, "", false);
    let flow = new_flow(page, "Export");
    let b = step(&flow, "from");
    b.append(&note(
        "Choose the drive the export goes on. It needs room for your home folder.",
    ));
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    list.set_widget_name("ex-drives");
    b.append(&list);
    let spinner = adw::Spinner::new();
    list.append(&spinner);
    let folder = adw::ButtonRow::builder().title("Choose a folder…").build();
    folder.set_widget_name("ex-choose-folder");
    let fl = flow.clone();
    let pg = page.clone();
    folder.connect_activated(move |_| {
        let chooser = gtk::FileDialog::builder()
            .title("Export to")
            .modal(true)
            .build();
        let fl = fl.clone();
        let pg = pg.clone();
        let win = pg.root.root().and_downcast::<gtk::Window>();
        chooser.select_folder(win.as_ref(), gio::Cancellable::NONE, move |r| {
            if let Ok(f) = r
                && let Some(path) = f.path()
            {
                let fs = fs_type_of(&path);
                let name = path.display().to_string();
                export_what(&pg, &fl, (name, path, fs));
            }
        });
    });
    let folders = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    folders.add_css_class("boxed-list");
    folders.append(&folder);
    b.append(&folders);
    show_step(&flow, "from");
    present(page, &flow);
    let pg = page.clone();
    let fl = flow.clone();
    glib::spawn_future_local(async move {
        let drives = dest_drives(&pg).await;
        if let Some(row) = spinner.parent() {
            list.remove(&row);
        }
        if drives.is_empty() {
            list.append(
                &adw::ActionRow::builder()
                    .title("No other drive is open")
                    .subtitle("Connect a drive and open it in Files, or choose a folder.")
                    .build(),
            );
        }
        for (name, path, fs) in drives {
            let free = exs::free_space(&path);
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&name))
                .subtitle(format!("{} free", size_label(free)))
                .activatable(true)
                .build();
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            row.set_widget_name("ex-drive");
            let pg = pg.clone();
            let fl = fl.clone();
            row.connect_activated(move |_| {
                export_what(&pg, &fl, (name.clone(), path.clone(), fs.clone()))
            });
            list.append(&row);
        }
    });
}

/// The folder rows: visible folders each, hidden ones together.
/// The folder rows: visible folders each; loose files at the top of home
/// together; hidden ones together.
fn folder_rows(
    flow: &Rc<Flow>,
    b: &gtk::Box,
    tops: &[(String, u64)],
    files: &[String],
    on_change: Rc<dyn Fn()>,
) {
    let group = adw::PreferencesGroup::builder()
        .title("What to bring")
        .description(
            "Caches, the Trash and Flatpak apps (they're installed again) are never copied.",
        )
        .build();
    let mut rows: Vec<(Vec<String>, adw::SwitchRow)> = Vec::new();
    let hidden: Vec<&(String, u64)> = tops.iter().filter(|(n, _)| n.starts_with('.')).collect();
    let loose: Vec<&(String, u64)> = tops
        .iter()
        .filter(|(n, _)| !n.starts_with('.') && files.contains(n))
        .collect();
    let visible: Vec<&(String, u64)> = tops
        .iter()
        .filter(|(n, _)| !n.starts_with('.') && !files.contains(n))
        .collect();
    let mut visible = visible;
    visible.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let known = tops.iter().any(|(_, s)| *s > 0);
    for (name, size) in visible {
        let row = adw::SwitchRow::builder()
            .title(glib::markup_escape_text(name))
            .active(true)
            .build();
        if known {
            row.set_subtitle(&if *size == 0 {
                "Empty".to_string()
            } else {
                size_label(*size)
            });
        }
        row.set_widget_name("ex-folder");
        let oc = on_change.clone();
        row.connect_active_notify(move |_| oc());
        group.add(&row);
        rows.push((vec![name.clone()], row));
    }
    if !loose.is_empty() {
        let size: u64 = loose.iter().map(|(_, s)| s).sum();
        let row = adw::SwitchRow::builder()
            .title("Files at the top of your home folder")
            .subtitle(format!(
                "{} {}",
                loose.len(),
                if loose.len() == 1 { "file" } else { "files" }
            ))
            .active(true)
            .build();
        if known {
            row.set_subtitle(&format!(
                "{} {} · {}",
                loose.len(),
                if loose.len() == 1 { "file" } else { "files" },
                size_label(size)
            ));
        }
        row.set_widget_name("ex-folder-files");
        let oc = on_change.clone();
        row.connect_active_notify(move |_| oc());
        group.add(&row);
        rows.push((loose.iter().map(|(n, _)| n.clone()).collect(), row));
    }
    if !hidden.is_empty() {
        let size: u64 = hidden.iter().map(|(_, s)| s).sum();
        let row = adw::SwitchRow::builder()
            .title("Settings and hidden files")
            .active(true)
            .build();
        row.set_subtitle(&if known {
            format!(
                "{} · app settings, keys, browser profiles",
                size_label(size)
            )
        } else {
            "App settings, keys, browser profiles".to_string()
        });
        row.set_widget_name("ex-folder-hidden");
        let oc = on_change.clone();
        row.connect_active_notify(move |_| oc());
        group.add(&row);
        rows.push((hidden.iter().map(|(n, _)| n.clone()).collect(), row));
    }
    b.append(&group);
    flow.folders.replace(rows);
}

fn chosen(flow: &Flow) -> (Vec<String>, Vec<String>) {
    let mut on = Vec::new();
    let mut off = Vec::new();
    for (names, sw) in flow.folders.borrow().iter() {
        if sw.is_active() {
            on.extend(names.iter().cloned());
        } else {
            off.extend(names.iter().cloned());
        }
    }
    (on, off)
}

fn export_what(page: &Rc<ExportPage>, flow: &Rc<Flow>, dest: (String, PathBuf, String)) {
    let free = exs::free_space(&dest.1);
    flow.title.set_subtitle(&dest.0);
    let b = step(flow, "what");
    let measuring = gtk::Box::builder().spacing(12).build();
    measuring.append(&adw::Spinner::new());
    measuring.append(&gtk::Label::new(Some("Measuring your home folder…")));
    b.append(&measuring);
    show_step(flow, "what");
    {
        let mut st = flow.export_state.borrow_mut();
        st.dest = Some(dest);
        st.free = free;
    }
    let home = page.home.clone();
    let pg = page.clone();
    let fl = flow.clone();
    glib::spawn_future_local(async move {
        let w = gio::spawn_blocking(move || exs::walk(&home, None, &Progress::default()))
            .await
            .unwrap_or_else(|_| Err("stopped".into()));
        b.remove(&measuring);
        let w = match w {
            Ok(w) => w,
            Err(e) => {
                b.append(&note(&format!("Couldn't read your home folder: {e}")));
                return;
            }
        };
        export_what_ready(&pg, &fl, &b, w);
    });
}

fn export_what_ready(page: &Rc<ExportPage>, flow: &Rc<Flow>, b: &gtk::Box, w: exs::Walk) {
    let tops: Vec<(String, u64)> = w.tops.iter().map(|t| (t.name.clone(), t.bytes)).collect();
    let fl = flow.clone();
    let on_change: Rc<dyn Fn()> = Rc::new(move || export_check(&fl));
    let files: Vec<String> = w
        .tops
        .iter()
        .filter(|t| !t.dir)
        .map(|t| t.name.clone())
        .collect();
    folder_rows(flow, b, &tops, &files, on_change.clone());

    // Apps that keep files open.
    let open: Vec<String> = if page.fake.is_some() {
        Vec::new()
    } else {
        gm_system::keyboard::open_apps()
            .into_iter()
            .filter(|(id, _)| ex::keeps_files_open(id))
            .map(|(id, title)| if title.is_empty() { id } else { title })
            .collect()
    };
    if !open.is_empty() {
        let l = gtk::Label::builder()
            .label(format!(
                "Close these for a clean copy: {}.",
                open.join(", ")
            ))
            .wrap(true)
            .xalign(0.0)
            .build();
        l.add_css_class("warning");
        b.append(&l);
    }

    let pw_group = adw::PreferencesGroup::builder()
        .title("Password")
        .description(ex::PASSWORD_NOTE)
        .build();
    let pw_row = adw::SwitchRow::builder()
        .title("Protect with a password")
        .active(false)
        .build();
    pw_row.set_widget_name("ex-password-switch");
    let pw1 = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text("Password")
        .visible(false)
        .build();
    let pw2 = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text("Type it again")
        .visible(false)
        .build();
    pw_group.add(&pw_row);
    let entries = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(6)
        .build();
    entries.append(&pw1);
    entries.append(&pw2);
    pw_group.add(&entries);
    b.append(&pw_group);
    let (a, c) = (pw1.clone(), pw2.clone());
    let fl = flow.clone();
    pw_row.connect_active_notify(move |r| {
        a.set_visible(r.is_active());
        c.set_visible(r.is_active());
        export_check(&fl);
    });
    for e in [&pw1, &pw2] {
        let fl = flow.clone();
        e.connect_changed(move |_| export_check(&fl));
    }

    let space = note("");
    space.set_widget_name("ex-space");
    b.append(&space);
    let go = gtk::Button::builder()
        .label("Export")
        .halign(gtk::Align::End)
        .build();
    go.add_css_class("suggested-action");
    go.add_css_class("pill");
    go.set_widget_name("ex-go");
    b.append(&go);
    {
        let mut st = flow.export_state.borrow_mut();
        st.walk = Some(w);
        st.password = Some((pw_row.clone(), pw1, pw2));
        st.go = Some(go.clone());
        st.space = Some(space);
    }
    let pg = page.clone();
    let fl = flow.clone();
    go.connect_clicked(move |_| run_export(&pg, &fl));
    export_check(flow);
}

/// The space line and whether Export can go.
fn export_check(flow: &Rc<Flow>) {
    let (on, _) = chosen(flow);
    let st = flow.export_state.borrow();
    let Some(w) = &st.walk else { return };
    let need = w.bytes_of(&on);
    let room = ex::has_room(need, st.free);
    if let Some(l) = &st.space {
        l.set_label(&ex::space_words(need, st.free));
    }
    let pw_ok = match &st.password {
        Some((sw, a, b)) => !sw.is_active() || (!a.text().is_empty() && a.text() == b.text()),
        None => true,
    };
    if let Some(go) = &st.go {
        go.set_sensitive(room && pw_ok && !on.is_empty());
    }
}

fn run_export(page: &Rc<ExportPage>, flow: &Rc<Flow>) {
    let (on, off) = chosen(flow);
    let (dest, password) = {
        let st = flow.export_state.borrow();
        let pw = st
            .password
            .as_ref()
            .and_then(|(sw, a, _)| sw.is_active().then(|| a.text().to_string()));
        (st.dest.clone(), pw)
    };
    // Clear the entries: the password lives only in the run.
    if let Some((_, a, b)) = &flow.export_state.borrow().password {
        a.set_text("");
        b.set_text("");
    }
    let Some((_, dir, fs)) = dest else { return };
    let (date, made) = exs::today();
    let name = glib::real_name().to_string_lossy().to_string();
    let user = glib::user_name().to_string_lossy().to_string();
    let who = if name.is_empty() || name == "Unknown" {
        user.clone()
    } else {
        name.clone()
    };
    let dest = exs::free_name(&dir, &ex::folder_name(&who, &date));
    let flatpak = crate::flatpak_ui::flatpak_for(&page.apps.source);
    let plan = exs::ExportPlan {
        home: page.home.clone(),
        config_dir: page.config_dir.clone(),
        dest,
        split: ex::needs_pieces(&fs) || ex::needs_pieces(&fs_type_of(&dir)),
        chosen: on,
        left_out: off,
        password,
        manifest: Manifest {
            format: ex::FORMAT,
            gimbal_os: exs::gimbal_os(&page.config_dir),
            made,
            username: user,
            name: if name == "Unknown" {
                String::new()
            } else {
                name
            },
            computer: glib::host_name().to_string(),
            ..Manifest::default()
        },
        flatpaks: if page.fake.is_some() {
            Flatpaks::default()
        } else {
            exs::flatpak_list(&flatpak)
        },
        list_file: glib::user_cache_dir().join("gimbal-manager/export-list"),
        nix_store: "nix-store".into(),
    };
    progress_step(flow, "Exporting");
    let p = flow.progress.clone();
    let fl = flow.clone();
    let pg = page.clone();
    let fc = flow.clone();
    flow.cancel.connect_clicked(move |_| {
        fc.progress.cancel.store(true, Ordering::Relaxed);
        fc.stage.set_label("Stopping…");
    });
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || exs::run_export(plan, p))
            .await
            .unwrap_or_else(|_| Err("stopped".into()));
        match r {
            Ok(folder) => {
                let b = finish_step(
                    &fl,
                    "Exported",
                    &format!(
                        "Your export is in “{}”. Keep the drive somewhere safe until you've restored it.",
                        folder.display()
                    ),
                    false,
                );
                let close = gtk::Button::builder()
                    .label("Close")
                    .halign(gtk::Align::Center)
                    .build();
                close.add_css_class("pill");
                let d = fl.dialog.clone();
                close.connect_clicked(move |_| {
                    d.force_close();
                });
                b.append(&close);
                say(&pg, &format!("Exported to {}.", folder.display()), false);
            }
            Err(e) if e == exs::CANCELLED => {
                fl.busy.set(false);
                fl.dialog.force_close();
                say(
                    &pg,
                    "The export was stopped. Nothing was left on the drive.",
                    false,
                );
            }
            Err(e) => {
                finish_step(&fl, "The export didn't finish", &e, true);
            }
        }
    });
}

// Restore.

fn other_mounts(page: &ExportPage) -> Vec<(String, PathBuf)> {
    if let Some(dir) = &page.fake {
        let list: Vec<FakeDrive> = std::fs::read_to_string(dir.join("other-drives.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        return list.into_iter().map(|d| (d.name, d.path)).collect();
    }
    Vec::new()
}

pub(crate) fn open_restore(page: &Rc<ExportPage>) {
    if page.flow.borrow().is_some() {
        return;
    }
    say(page, "", false);
    if rss::pending(&page.home).is_some() {
        say(
            page,
            "A restore is already waiting for the restart. Restart, or cancel it first.",
            true,
        );
        return;
    }
    let flow = new_flow(page, "Restore");
    let b = step(&flow, "from");
    b.append(&note("Bring things over from an export, or from your home folder on another drive. Nothing on that drive is changed."));
    let exports = adw::PreferencesGroup::builder().title("Exports").build();
    exports.set_widget_name("ex-exports");
    let homes = adw::PreferencesGroup::builder()
        .title("Home folders on other drives")
        .build();
    homes.set_widget_name("ex-homes");
    let spinner = adw::Spinner::new();
    b.append(&spinner);
    b.append(&exports);
    b.append(&homes);
    let look = adw::ButtonRow::builder()
        .title("Look on other drives")
        .build();
    look.set_widget_name("ex-look");
    homes.add(&look);
    let choose = adw::ButtonRow::builder()
        .title("Choose an export folder…")
        .build();
    exports.add(&choose);
    let fl = flow.clone();
    let pg = page.clone();
    choose.connect_activated(move |_| {
        let chooser = gtk::FileDialog::builder()
            .title("The export folder")
            .modal(true)
            .build();
        let fl = fl.clone();
        let pg = pg.clone();
        let win = pg.root.root().and_downcast::<gtk::Window>();
        chooser.select_folder(win.as_ref(), gio::Cancellable::NONE, move |r| {
            if let Ok(f) = r
                && let Some(path) = f.path()
            {
                match exs::read_export(&path) {
                    Ok((manifest, sums)) => pick_export(
                        &pg,
                        &fl,
                        FoundExport {
                            dir: path,
                            manifest,
                        },
                        sums,
                    ),
                    Err(e) => fl.stage.set_label(&e),
                }
            }
        });
    });
    show_step(&flow, "from");
    present(page, &flow);

    let pg = page.clone();
    let fl = flow.clone();
    let lk = look.clone();
    let hm = homes.clone();
    look.connect_activated(move |_| {
        lk.set_sensitive(false);
        let pg = pg.clone();
        let fl = fl.clone();
        let homes = hm.clone();
        glib::spawn_future_local(async move {
            let found = look_on_drives(&pg).await;
            if found.is_empty() {
                homes.add(
                    &adw::ActionRow::builder()
                        .title("No home folders found")
                        .subtitle("An encrypted drive needs unlocking in Files first.")
                        .build(),
                );
            }
            for (drive, h) in found {
                add_home_row(&pg, &fl, &homes, &drive, h);
            }
        });
    });

    let pg = page.clone();
    let fl = flow.clone();
    glib::spawn_future_local(async move {
        let mounts: Vec<PathBuf> = dest_drives(&pg)
            .await
            .into_iter()
            .map(|(_, p, _)| p)
            .chain(other_mounts(&pg).into_iter().map(|(_, p)| p))
            .collect();
        let found = gio::spawn_blocking(move || rss::find_exports(&mounts))
            .await
            .unwrap_or_default();
        spinner.set_visible(false);
        for e in found {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&e.manifest.words()))
                .subtitle(if e.manifest.password {
                    "Protected with a password".to_string()
                } else {
                    e.dir.display().to_string()
                })
                .activatable(true)
                .build();
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            row.set_widget_name("ex-found-export");
            let pg = pg.clone();
            let fl = fl.clone();
            row.connect_activated(move |_| {
                let sums = exs::read_export(&e.dir).map(|(_, s)| s).unwrap_or_default();
                pick_export(&pg, &fl, e.clone(), sums);
            });
            exports.add(&row);
        }
        // Drives already open are looked at at once.
        for (drive, h) in homes_on(&pg, &already_mounted(&pg).await) {
            add_home_row(&pg, &fl, &homes, &drive, h);
        }
    });
}

async fn already_mounted(page: &ExportPage) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = other_mounts(page);
    out.extend(dest_drives(page).await.into_iter().map(|(n, p, _)| (n, p)));
    out
}

fn homes_on(page: &ExportPage, mounts: &[(String, PathBuf)]) -> Vec<(String, FoundHome)> {
    let mut out = Vec::new();
    for (name, mp) in mounts {
        for h in rss::find_homes(mp, &page.home) {
            if !out
                .iter()
                .any(|(_, x): &(String, FoundHome)| x.path == h.path)
            {
                out.push((name.clone(), h));
            }
        }
    }
    out
}

/// Mounts other drives' partitions read-only (not the system's, not open
/// already) and looks for home folders.
async fn look_on_drives(page: &ExportPage) -> Vec<(String, FoundHome)> {
    if page.fake.is_some() {
        return homes_on(page, &other_mounts(page));
    }
    let parts = gm_system::udisks::parts().await.unwrap_or_default();
    let mut mounts: Vec<(String, PathBuf)> = Vec::new();
    for p in &parts {
        if p.ignore || p.usage != "filesystem" || p.partition_table {
            continue;
        }
        if !["ext4", "btrfs", "xfs", "f2fs"].contains(&p.fs_type.as_str()) {
            continue;
        }
        let name = if p.drive_name.is_empty() {
            p.label.clone()
        } else {
            p.drive_name.clone()
        };
        if let Some(mp) = p.mount_points.first() {
            if !["/", "/home", "/nix", "/nix/store", "/var/log", "/swap"].contains(&mp.as_str())
                && !mp.starts_with("/boot")
            {
                mounts.push((name, PathBuf::from(mp)));
            }
            continue;
        }
        if let Ok(mp) = gm_system::udisks::mount_read_only(&p.object).await
            && !mp.is_empty()
        {
            mounts.push((name, PathBuf::from(mp)));
        }
    }
    homes_on(page, &mounts)
}

fn add_home_row(
    page: &Rc<ExportPage>,
    flow: &Rc<Flow>,
    group: &adw::PreferencesGroup,
    drive: &str,
    h: FoundHome,
) {
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(&h.words(drive)))
        .subtitle(if h.readable {
            h.path.display().to_string()
        } else {
            "It belongs to another account number, so it can't be read from here.".to_string()
        })
        .activatable(h.readable)
        .sensitive(h.readable)
        .build();
    if h.readable {
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    }
    row.set_widget_name("ex-found-home");
    let pg = page.clone();
    let fl = flow.clone();
    let drive = drive.to_string();
    row.connect_activated(move |_| pick_home(&pg, &fl, &drive, h.clone()));
    group.add(&row);
}

fn pick_export(
    page: &Rc<ExportPage>,
    flow: &Rc<Flow>,
    e: FoundExport,
    sums: Vec<(String, String)>,
) {
    {
        let mut st = flow.state.borrow_mut();
        *st = RestoreState::default();
        st.tops = e.manifest.included.iter().map(|n| (n.clone(), 0)).collect();
        st.flatpaks =
            Flatpaks::parse(&std::fs::read_to_string(e.dir.join(ex::FLATPAKS)).unwrap_or_default());
        st.export = Some((e.clone(), sums));
    }
    flow.title.set_subtitle(&e.manifest.words());
    if e.manifest.password {
        let b = step(flow, "password");
        b.append(&note("This export is protected with a password."));
        let entry = gtk::PasswordEntry::builder()
            .show_peek_icon(true)
            .placeholder_text("The export's password")
            .build();
        entry.set_widget_name("ex-restore-password");
        b.append(&entry);
        let err = gtk::Label::builder().xalign(0.0).wrap(true).build();
        err.add_css_class("error");
        b.append(&err);
        let go = gtk::Button::builder()
            .label("Next")
            .halign(gtk::Align::End)
            .build();
        go.add_css_class("suggested-action");
        go.add_css_class("pill");
        b.append(&go);
        let pg = page.clone();
        let fl = flow.clone();
        let en = entry.clone();
        let next = move || {
            let pw = en.text().to_string();
            let check = {
                let st = fl.state.borrow();
                let (fe, _) = st.export.as_ref().expect("export");
                rss::check_password(&fe.dir, &fe.manifest, &pw)
            };
            match check {
                Ok(()) => {
                    en.set_text("");
                    fl.state.borrow_mut().password = Some(pw);
                    restore_what(&pg, &fl);
                }
                Err(e) => err.set_label(&e),
            }
        };
        let n2 = Rc::new(next);
        let n = n2.clone();
        go.connect_clicked(move |_| n());
        entry.connect_activate(move |_| n2());
        show_step(flow, "password");
        entry.grab_focus();
    } else {
        restore_what(page, flow);
    }
}

fn pick_home(page: &Rc<ExportPage>, flow: &Rc<Flow>, drive: &str, h: FoundHome) {
    flow.title.set_subtitle(&h.words(drive));
    let b = step(flow, "what");
    let measuring = gtk::Box::builder().spacing(12).build();
    measuring.append(&adw::Spinner::new());
    measuring.append(&gtk::Label::new(Some("Measuring the home folder…")));
    b.append(&measuring);
    show_step(flow, "what");
    let pg = page.clone();
    let fl = flow.clone();
    let drive = drive.to_string();
    glib::spawn_future_local(async move {
        let path = h.path.clone();
        let root = h.root.clone();
        let r = gio::spawn_blocking(move || {
            let w = exs::walk(&path, None, &Progress::default());
            let old = rss::old_system(&path, root.as_deref());
            (w, old)
        })
        .await;
        let Ok((w, old)) = r else { return };
        let w = match w {
            Ok(w) => w,
            Err(e) => {
                b.remove(&measuring);
                b.append(&note(&e));
                return;
            }
        };
        {
            let mut st = fl.state.borrow_mut();
            *st = RestoreState::default();
            st.tops = w.tops.iter().map(|t| (t.name.clone(), t.bytes)).collect();
            st.files = w
                .tops
                .iter()
                .filter(|t| !t.dir)
                .map(|t| t.name.clone())
                .collect();
            st.flatpaks = old.flatpaks;
            st.old_apps = if h.kind == Kind::OtherLinux {
                old.apps
            } else {
                Vec::new()
            };
            st.drive = drive;
            st.home = Some(h);
        }
        restore_what(&pg, &fl);
    });
}

/// Flatpak apps to install again: not Gimbal's built-in ones, not ones
/// installed already.
fn flatpaks_to_install(page: &ExportPage, all: &Flatpaks) -> Vec<ex::FlatpakApp> {
    let have: Vec<String> = if page.fake.is_some() {
        Vec::new()
    } else {
        gm_system::flatpak::Flatpak::system()
            .installed()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.id)
            .collect()
    };
    let mut out: Vec<ex::FlatpakApp> = Vec::new();
    for a in &all.apps {
        if rs::bundled(&a.id) || have.contains(&a.id) || out.iter().any(|o| o.id == a.id) {
            continue;
        }
        out.push(a.clone());
    }
    out
}

/// What Gimbal's settings and imported apps come from.
fn choice_files(
    page: &ExportPage,
    st: &RestoreState,
) -> (Vec<(String, PathBuf)>, Vec<PathBuf>, Vec<String>) {
    let _ = page;
    if let Some((fe, _)) = &st.export {
        let choices = fe
            .manifest
            .choices
            .iter()
            .filter(|c| ex::CHOICE_FILES.contains(&c.as_str()))
            .map(|c| (c.clone(), fe.dir.join(ex::CHOICES_DIR).join(c)))
            .filter(|(_, p)| p.is_file())
            .collect();
        let apps: Vec<PathBuf> = fe
            .manifest
            .apps
            .iter()
            .filter(|a| ex::plain_name(&a.file))
            .map(|a| fe.dir.join(ex::APPS_DIR).join(&a.file))
            .filter(|p| p.is_file())
            .collect();
        let names = fe.manifest.apps.iter().map(|a| a.name.clone()).collect();
        return (choices, apps, names);
    }
    if let Some(h) = &st.home
        && h.kind == Kind::Gimbal
        && let Some(root) = &h.root
    {
        let choices = rss::old_gimbal_choices(root);
        let apps_text = choices
            .iter()
            .find(|(n, _)| n == "apps.json")
            .and_then(|(_, p)| std::fs::read_to_string(p).ok());
        let apps = gm_core::apps::Apps::parse(apps_text.as_deref()).unwrap_or_default();
        let mut files = Vec::new();
        let mut names = Vec::new();
        for a in ex::app_files(&apps) {
            let Some(store) = exs::store_path_of("nix-store", &a.sha256, &a.file) else {
                continue;
            };
            let rel = store.strip_prefix("/").unwrap_or(&store).to_path_buf();
            let name = store.file_name().map(PathBuf::from).unwrap_or_default();
            let candidates = [
                root.join(&rel),
                h.mount_point.join("@nix/store").join(&name),
                h.mount_point.join("@nix").join("store").join(&name),
                h.mount_point.join("nix/store").join(&name),
            ];
            if let Some(p) = candidates.into_iter().find(|p| p.is_file()) {
                files.push(p);
                names.push(a.name.clone());
            }
        }
        return (choices, files, names);
    }
    (Vec::new(), Vec::new(), Vec::new())
}

fn restore_what(page: &Rc<ExportPage>, flow: &Rc<Flow>) {
    let b = step(flow, "what");
    let st = flow.state.borrow().clone();
    let fl = flow.clone();
    let on_change: Rc<dyn Fn()> = Rc::new(move || restore_check(&fl));
    folder_rows(flow, &b, &st.tops, &st.files, on_change);

    let (choices, _, app_names) = choice_files(page, &st);
    let flatpaks = flatpaks_to_install(page, &st.flatpaks);
    let group = adw::PreferencesGroup::builder()
        .title("Also brought over")
        .build();
    group.set_widget_name("ex-also");
    if !choices.is_empty() {
        let words: Vec<&str> = choices.iter().map(|(n, _)| rs::choice_words(n)).collect();
        group.add(
            &adw::ActionRow::builder()
                .title("Gimbal's settings")
                .subtitle(words.join(", "))
                .build(),
        );
    }
    if !app_names.is_empty() {
        group.add(
            &adw::ActionRow::builder()
                .title("Imported apps")
                .subtitle(glib::markup_escape_text(&app_names.join(", ")))
                .build(),
        );
    }
    if !flatpaks.is_empty() {
        let names: Vec<String> = flatpaks.iter().map(|f| f.name.clone()).collect();
        group.add(
            &adw::ActionRow::builder()
                .title("Flatpak apps, installed again")
                .subtitle(glib::markup_escape_text(&names.join(", ")))
                .build(),
        );
    }
    let other = st.home.as_ref().is_some_and(|h| h.kind == Kind::OtherLinux);
    if other {
        group.add(
            &adw::ActionRow::builder()
                .title("Your old desktop's settings")
                .subtitle("Set aside, not deleted: Gimbal's look and keys stay as they are. You can put each one back afterwards.")
                .build(),
        );
    }
    if group.first_child().is_some() {
        b.append(&group);
    }
    b.append(&note("Your files are put in place when the computer restarts, before you log in. Anything they replace is kept."));
    let space = note("");
    space.set_widget_name("ex-space");
    b.append(&space);
    let go = gtk::Button::builder()
        .label("Restore")
        .halign(gtk::Align::End)
        .build();
    go.add_css_class("suggested-action");
    go.add_css_class("pill");
    go.set_widget_name("ex-go");
    b.append(&go);
    {
        let mut es = flow.export_state.borrow_mut();
        es.go = Some(go.clone());
        es.space = Some(space);
        es.free = exs::free_space(&page.home);
    }
    let pg = page.clone();
    let fl = flow.clone();
    go.connect_clicked(move |_| run_restore(&pg, &fl));
    restore_check(flow);
    show_step(flow, "what");
}

fn restore_check(flow: &Rc<Flow>) {
    let (on, _) = chosen(flow);
    let st = flow.state.borrow();
    let need: u64 = match &st.export {
        Some((fe, _)) => fe.manifest.home_bytes,
        None => st
            .tops
            .iter()
            .filter(|(n, _)| on.contains(n))
            .map(|(_, s)| s)
            .sum(),
    };
    let es = flow.export_state.borrow();
    let room = ex::has_room(need, es.free);
    if let Some(l) = &es.space {
        l.set_label(&if room {
            format!(
                "Up to {} is copied to this drive, which has {} free.",
                size_label(need),
                size_label(es.free)
            )
        } else {
            format!(
                "Up to {} is needed, and this drive has {} free. Leave out a large folder first.",
                size_label(need),
                size_label(es.free)
            )
        });
    }
    if let Some(go) = &es.go {
        go.set_sensitive(room && !on.is_empty());
    }
}

fn run_restore(page: &Rc<ExportPage>, flow: &Rc<Flow>) {
    let (on, _) = chosen(flow);
    let st = flow.state.borrow().clone();
    let all: Vec<String> = st.tops.iter().map(|(n, _)| n.clone()).collect();
    progress_step(flow, "Restoring");
    flow.cancel.set_sensitive(false);
    let (choices, app_files, _) = choice_files(page, &st);
    let flatpaks = flatpaks_to_install(page, &st.flatpaks);
    let pg = page.clone();
    let fl = flow.clone();
    glib::spawn_future_local(async move {
        let mut done: Vec<String> = Vec::new();
        let mut not_brought: Vec<String> = Vec::new();
        // 1. Gimbal's settings and imported apps (one password prompt).
        if !choices.is_empty() {
            fl.progress
                .set_stage("Bringing Gimbal's settings over (your password may be asked for)");
            let (send, recv) = async_channel::bounded::<(bool, String)>(1);
            apps_page::run_then(
                &pg.apps,
                Job::RestoreChoices {
                    choices: choices.clone(),
                    apps: app_files.clone(),
                },
                Some(Box::new(move |apps: &Rc<AppsPage>, ok: bool| {
                    let message = apps
                        .last_outcome
                        .borrow()
                        .as_ref()
                        .map(|o| o.message.clone())
                        .unwrap_or_default();
                    let _ = send.try_send((ok, message));
                })),
            );
            match recv.recv().await {
                Ok((true, m)) => done.push(m),
                Ok((false, m)) => not_brought.push(format!(
                    "Gimbal's settings and imported apps: {}",
                    if m.is_empty() {
                        "they weren't changed.".to_string()
                    } else {
                        m
                    }
                )),
                Err(_) => not_brought.push("Gimbal's settings and imported apps.".into()),
            }
        }
        // 2. Flatpak apps.
        let n = flatpaks.len();
        let mut installed = Vec::new();
        for (i, app) in flatpaks.iter().enumerate() {
            fl.progress
                .set_stage(&format!("Installing {} ({} of {n})", app.name, i + 1));
            let ok = install_flatpak(&pg, app).await;
            if ok {
                installed.push(app.name.clone());
            } else {
                not_brought.push(format!("{}: install it from the Store.", app.name));
            }
        }
        if !installed.is_empty() {
            done.push(format!(
                "Flatpak apps installed again: {}.",
                installed.join(", ")
            ));
        }
        // 3. The home folder, staged.
        fl.cancel.set_sensitive(true);
        let fc = fl.clone();
        fl.cancel.connect_clicked(move |_| {
            fc.progress.cancel.store(true, Ordering::Relaxed);
            fc.stage.set_label("Stopping…");
        });
        let (source, kind, words, old_user) = match (&st.export, &st.home) {
            (Some((fe, sums)), _) => (
                rss::Source::Export {
                    dir: fe.dir.clone(),
                    manifest: Box::new(fe.manifest.clone()),
                    sums: sums.clone(),
                    password: st.password.clone(),
                },
                Kind::Export,
                fe.manifest.words(),
                fe.manifest.username.clone(),
            ),
            (None, Some(h)) => (
                rss::Source::Dir {
                    path: h.path.clone(),
                },
                h.kind,
                h.words(&st.drive),
                h.username.clone(),
            ),
            _ => return,
        };
        let me = glib::user_name().to_string_lossy().to_string();
        let plan = rss::StagePlan {
            home: pg.home.clone(),
            kind,
            source,
            chosen: on,
            all,
            words,
            old_username: if old_user == me || old_user.is_empty() {
                String::new()
            } else {
                old_user
            },
            list_file: glib::user_cache_dir().join("gimbal-manager/restore-list"),
        };
        let p = fl.progress.clone();
        let r = gio::spawn_blocking(move || rss::stage(plan, p))
            .await
            .unwrap_or_else(|_| Err("stopped".into()));
        match r {
            Ok(mut pending) => {
                pending.done = done;
                pending.not_brought = not_brought;
                pending.old_apps = st.old_apps.clone();
                if let Err(e) = rss::write_pending(&pg.home, &pending) {
                    finish_step(&fl, "The restore didn't finish", &e, true);
                    return;
                }
                restore_done(&pg, &fl, &pending);
            }
            Err(e) if e == exs::CANCELLED => {
                fl.busy.set(false);
                fl.dialog.force_close();
                say(
                    &pg,
                    "The restore was stopped. Nothing in your home folder changed.",
                    false,
                );
            }
            Err(e) => {
                finish_step(&fl, "The restore didn't finish", &e, true);
            }
        }
    });
}

async fn install_flatpak(page: &ExportPage, app: &ex::FlatpakApp) -> bool {
    if !gm_core::flatpak::valid_id(&app.id) {
        return false;
    }
    if page.fake.is_some() {
        record(page, &format!("flatpak install {} {}", app.origin, app.id));
        return true;
    }
    let flatpak = gm_system::flatpak::Flatpak::system();
    let branch = if app.branch.is_empty() {
        "stable".to_string()
    } else {
        app.branch.clone()
    };
    let r = gm_core::flatpak::Ref {
        runtime: false,
        id: app.id.clone(),
        arch: "x86_64".into(),
        branch,
    };
    if app.origin.is_empty() || app.origin == gm_core::flatpak::FLATHUB {
        flatpak.install(&r, |_| {}).await.is_ok()
    } else {
        let r = r.to_string();
        flatpak
            .run(
                &[
                    "install",
                    "--system",
                    "--noninteractive",
                    "-y",
                    &app.origin,
                    &r,
                ],
                |_| {},
            )
            .await
            .is_ok()
    }
}

fn restore_done(page: &Rc<ExportPage>, flow: &Rc<Flow>, p: &Pending) {
    let mut body = format!(
        "Your files are ready. They're put in place when the computer restarts, before you log in ({} items).",
        p.entries.len()
    );
    if !p.set_aside.is_empty() {
        body.push_str(&format!(
            " {} settings from your old desktop are set aside.",
            p.set_aside.len()
        ));
    }
    let b = finish_step(flow, "Restart to finish", &body, false);
    let row = gtk::Box::builder()
        .spacing(12)
        .halign(gtk::Align::Center)
        .build();
    let restart = gtk::Button::with_label("Restart now");
    restart.add_css_class("suggested-action");
    restart.add_css_class("pill");
    restart.set_widget_name("ex-restart-now");
    let later = gtk::Button::with_label("Later");
    later.add_css_class("pill");
    row.append(&later);
    row.append(&restart);
    b.append(&row);
    let pg = page.clone();
    restart.connect_clicked(move |_| restart_now(&pg));
    let d = flow.dialog.clone();
    later.connect_clicked(move |_| {
        d.force_close();
    });
    refresh(page);
}
