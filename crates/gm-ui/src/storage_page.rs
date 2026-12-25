// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Storage (gimbal-manager-prompts/M16-storage.md): what fills
//! the system drive, and ways to free space.
//!
//! - **The drive** (ST1): a bar and one row per part, measured in the
//!   background while the page is shown.
//! - **Free up space:** earlier systems (ST2) and unused system files (ST4)
//!   through gimbald; the Trash (ST6) and Flatpak's unused runtimes (ST8) as
//!   the user. Systems marked as known good (M55) have a row of their own:
//!   nothing here removes them, so it says what they take and opens History.
//! - **Caches and build folders** (ST5), **big downloads** (ST6), **home
//!   snapshots** (ST7) and **other drives**.
//!
//! The stand-in (`apps_page::Source::Fake`) reads its folder's
//! `storage-state.json` (a `StorageState`), records what the page does in
//! `storage-calls`, and changes the state as the real thing would;
//! `storage-fails` makes the next job fail with its text.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::drives::size_label;
use gm_core::storage::{self as st, StorageState};

use crate::apps_page::{self, AppsPage, Job, Source};

/// The bar's colours, by part (libadwaita's palette).
const COLOURS: [(&str, (f64, f64, f64)); 9] = [
    ("system", (0.21, 0.52, 0.89)),
    ("snapshots", (0.57, 0.25, 0.67)),
    ("flatpak", (0.15, 0.64, 0.41)),
    ("caches", (0.96, 0.76, 0.07)),
    ("trash", (0.90, 0.38, 0.0)),
    ("files", (0.11, 0.63, 0.72)),
    ("logs", (0.60, 0.46, 0.33)),
    ("other", (0.36, 0.36, 0.40)),
    ("free", (0.75, 0.75, 0.75)),
];

fn colour(id: &str) -> (f64, f64, f64) {
    COLOURS
        .iter()
        .find(|(i, _)| *i == id)
        .map(|(_, c)| *c)
        .unwrap_or((0.5, 0.5, 0.5))
}

pub struct StoragePage {
    pub root: gtk::Widget,
    apps: Rc<AppsPage>,
    fake: Option<PathBuf>,
    home: PathBuf,
    pub state: RefCell<StorageState>,
    pub drive: adw::PreferencesGroup,
    bar: gtk::DrawingArea,
    pub parts: Vec<(String, adw::ActionRow)>,
    pub systems: adw::ActionRow,
    pub remove: gtk::Button,
    /// The systems marked as known good, shown while there are any (M55).
    pub marked: adw::ActionRow,
    pub show_marked: gtk::Button,
    pub unused: adw::ActionRow,
    pub clean: gtk::Button,
    pub trash: adw::ActionRow,
    pub empty: gtk::Button,
    pub flatpak: adw::ActionRow,
    pub flatpak_remove: gtk::Button,
    pub caches: adw::PreferencesGroup,
    pub cache_rows: RefCell<Vec<(PathBuf, adw::ActionRow, gtk::Button)>>,
    pub downloads: adw::PreferencesGroup,
    pub download_rows: RefCell<Vec<(PathBuf, adw::ActionRow, gtk::Button)>>,
    pub snapshots: adw::PreferencesGroup,
    pub snapshot_rows: RefCell<Vec<(String, adw::ActionRow, Option<gtk::Button>)>>,
    pub others: adw::PreferencesGroup,
    other_rows: RefCell<Vec<adw::ActionRow>>,
    pub status: gtk::Label,
    /// Opens Settings → Drives (set by the window).
    pub on_drives: RefCell<Option<Box<dyn Fn()>>>,
    /// Opens Settings → History's list of earlier systems (the window).
    pub on_history: RefCell<Option<Box<dyn Fn()>>>,
    /// Bumped by each read, so a slow measurement can't overwrite a newer one.
    reads: Cell<u64>,
    /// How many measurements are still running.
    pub measuring: Cell<u32>,
}

fn row(title: &str, name: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .title_lines(0)
        .build();
    r.set_widget_name(name);
    r
}

fn button(label: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(label)
        .valign(gtk::Align::Center)
        .build();
    b.set_widget_name(name);
    b
}

fn dot(id: &str) -> gtk::DrawingArea {
    let (r, g, b) = colour(id);
    let d = gtk::DrawingArea::builder()
        .content_width(12)
        .content_height(12)
        .valign(gtk::Align::Center)
        .build();
    d.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgb(r, g, b);
        let s = f64::from(w.min(h));
        cr.arc(s / 2.0, s / 2.0, s / 2.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    });
    d
}

pub fn build(apps: Rc<AppsPage>) -> Rc<StoragePage> {
    let fake = match &apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    };
    let home = match &fake {
        Some(dir) => dir.join("home"),
        None => glib::home_dir(),
    };
    let bar = gtk::DrawingArea::builder()
        .content_height(18)
        .hexpand(true)
        .margin_bottom(12)
        .build();
    let drive = adw::PreferencesGroup::builder()
        .title("System drive")
        .description("Measuring…")
        .build();
    // The bar is the list's first row, above the parts.
    let bar_row = gtk::ListBoxRow::builder()
        .activatable(false)
        .selectable(false)
        .child(&bar)
        .build();
    bar.set_margin_top(12);
    bar.set_margin_start(12);
    bar.set_margin_end(12);
    drive.add(&bar_row);
    let mut parts = Vec::new();
    for (id, title) in st::PARTS {
        let r = row(title, &format!("storage-part-{id}"));
        r.add_prefix(&dot(id));
        r.set_subtitle("Measuring…");
        drive.add(&r);
        parts.push((id.to_string(), r));
    }

    let remove = button("Remove…", "storage-remove-systems");
    let systems = row("Earlier systems", "storage-systems");
    systems.add_suffix(&remove);
    let show_marked = button("Show in History", "storage-show-marked");
    let marked = row("Known good systems", "storage-marked");
    marked.add_suffix(&show_marked);
    marked.set_visible(false);
    let clean = button("Clean up", "storage-clean");
    let unused = row("Unused system files", "storage-unused");
    unused.add_suffix(&clean);
    let empty = button("Empty…", "storage-empty-trash");
    let trash = row("Trash", "storage-trash");
    trash.add_suffix(&empty);
    let flatpak_remove = button("Remove unused", "storage-flatpak-remove");
    let flatpak = row("Flatpak runtimes", "storage-flatpak");
    flatpak.add_suffix(&flatpak_remove);
    let free_group = adw::PreferencesGroup::builder()
        .title("Free up space")
        .build();
    for r in [&systems, &marked, &unused, &trash, &flatpak] {
        free_group.add(r);
    }
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.set_widget_name("storage-status");
    free_group.add(&status);

    let caches = adw::PreferencesGroup::builder()
        .title("Caches and build folders")
        .description("Apps and builds make these again when they need them.")
        .build();
    let downloads = adw::PreferencesGroup::builder()
        .title("Big files in Downloads")
        .visible(false)
        .build();
    let snapshots = adw::PreferencesGroup::builder()
        .title("Home snapshots")
        .visible(false)
        .build();
    let others = adw::PreferencesGroup::builder()
        .title("Other drives")
        .visible(false)
        .build();

    let page = adw::PreferencesPage::new();
    for g in [
        &drive,
        &free_group,
        &caches,
        &downloads,
        &snapshots,
        &others,
    ] {
        page.add(g);
    }
    let sp = Rc::new(StoragePage {
        root: page.upcast(),
        apps,
        fake,
        home,
        state: RefCell::default(),
        drive,
        bar,
        parts,
        systems,
        remove,
        marked,
        show_marked,
        unused,
        clean,
        trash,
        empty,
        flatpak,
        flatpak_remove,
        caches,
        cache_rows: RefCell::default(),
        downloads,
        download_rows: RefCell::default(),
        snapshots,
        snapshot_rows: RefCell::default(),
        others,
        other_rows: RefCell::default(),
        status,
        on_drives: RefCell::default(),
        on_history: RefCell::default(),
        reads: Cell::new(0),
        measuring: Cell::new(0),
    });
    let p = sp.clone();
    sp.bar.set_draw_func(move |_, cr, w, h| {
        let s = p.state.borrow();
        let parts: Vec<(&str, u64)> = st::PARTS
            .iter()
            .filter_map(|(id, _)| s.parts.get(*id).map(|b| (*id, *b)))
            .collect();
        let mut x = 0.0;
        for (id, share) in st::shares(&parts, s.size, s.free) {
            let width = share * f64::from(w);
            let (r, g, b) = colour(&id);
            cr.set_source_rgb(r, g, b);
            cr.rectangle(x, 0.0, width, f64::from(h));
            let _ = cr.fill();
            x += width;
        }
    });
    let p = sp.clone();
    sp.remove.connect_clicked(move |_| ask_remove(&p));
    let p = sp.clone();
    sp.show_marked.connect_clicked(move |_| {
        if let Some(f) = p.on_history.borrow().as_ref() {
            f();
        }
    });
    let p = sp.clone();
    sp.clean.connect_clicked(move |_| clean_up(&p));
    let p = sp.clone();
    sp.empty.connect_clicked(move |_| ask_empty(&p));
    let p = sp.clone();
    sp.flatpak_remove
        .connect_clicked(move |_| remove_unused_runtimes(&p));
    let p = sp.clone();
    sp.root.connect_map(move |_| {
        // A new look: the last action's line goes.
        say(&p, "", false);
        refresh(&p);
    });
    sp
}

fn record(page: &StoragePage, line: &str) {
    if let Some(dir) = &page.fake {
        let _ = apps_page::append_line(&dir.join("storage-calls"), line);
    }
}

fn say(page: &StoragePage, text: &str, error: bool) {
    page.status.set_label(text);
    page.status.set_visible(!text.is_empty());
    if error {
        page.status.add_css_class("error");
    } else {
        page.status.remove_css_class("error");
    }
}

fn fake_state(dir: &Path) -> StorageState {
    std::fs::read_to_string(dir.join("storage-state.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_fake(dir: &Path, s: &StorageState) {
    let _ = std::fs::write(
        dir.join("storage-state.json"),
        serde_json::to_string(s).unwrap_or_default(),
    );
}

/// Reads everything again: the quick parts at once, the measurements in
/// the background.
pub fn refresh(page: &Rc<StoragePage>) {
    let n = page.reads.get() + 1;
    page.reads.set(n);
    if let Some(dir) = &page.fake {
        page.state.replace(fake_state(dir));
        page.measuring.set(0);
        draw(page);
        return;
    }
    page.state.replace(quick(&page.home));
    page.measuring.set(4);
    draw(page);
    // What the marked systems take that no other kept one needs (M55).
    let (p, s) = (page.clone(), page.state.borrow().clone());
    glib::spawn_future_local(async move {
        let found = gio::spawn_blocking(move || {
            if s.marks.is_empty() {
                return None;
            }
            let theirs: Vec<PathBuf> = s.marks.iter().map(|m| m.system.clone()).collect();
            let others: Vec<PathBuf> = s
                .systems
                .iter()
                .map(|g| g.system.clone())
                .chain(s.booted.clone())
                .filter(|p| !theirs.contains(p))
                .collect();
            gm_system::storage::only_theirs(&theirs, &others)
        })
        .await;
        if p.reads.get() == n {
            p.state.borrow_mut().marked_bytes = found.ok().flatten();
        }
        done_one(&p, n);
    });
    // The parts and the caches (du; seconds).
    let (p, home) = (page.clone(), page.home.clone());
    glib::spawn_future_local(async move {
        let found = gio::spawn_blocking(move || measure(&home)).await;
        if p.reads.get() == n
            && let Ok((parts, caches, downloads)) = found
        {
            let mut s = p.state.borrow_mut();
            s.parts.extend(parts);
            s.caches = caches;
            s.downloads = downloads;
        }
        done_one(&p, n);
    });
    // What a garbage collection would free (about 30 s).
    let p = page.clone();
    glib::spawn_future_local(async move {
        let found = gio::spawn_blocking(gm_system::storage::unused_store).await;
        if p.reads.get() == n {
            p.state.borrow_mut().unused = Some(found.ok().flatten().unwrap_or(0));
        }
        done_one(&p, n);
    });
    // Flatpak's unused runtimes.
    let p = page.clone();
    glib::spawn_future_local(async move {
        let found = gio::spawn_blocking(|| {
            let mut out = Vec::new();
            for (flag, user) in [("--system", false), ("--user", true)] {
                for (u, size) in gm_system::storage::flatpak_unused(flag) {
                    out.push(st::UnusedRuntime {
                        id: u.id,
                        branch: u.branch,
                        size,
                        user,
                    });
                }
            }
            out
        })
        .await;
        if p.reads.get() == n {
            p.state.borrow_mut().flatpak = found.unwrap_or_default();
        }
        done_one(&p, n);
    });
}

fn done_one(page: &Rc<StoragePage>, n: u64) {
    if page.reads.get() != n {
        return;
    }
    page.measuring.set(page.measuring.get().saturating_sub(1));
    draw(page);
}

/// What can be read at once: the drive, the systems, the snapshot tool's
/// files, the logs and the other drives.
fn quick(home: &Path) -> StorageState {
    use gm_core::generations as gen_;
    let (size, free) = gm_system::storage::drive(Path::new("/")).unwrap_or((0, 0));
    let history = crate::history_page::State::read(&crate::history_page::Paths::of(
        &apps_page::Source::System,
    ));
    let uid = std::os::unix::fs::MetadataExt::uid(
        &std::fs::metadata(home).unwrap_or_else(|_| std::fs::metadata("/").expect("/")),
    );
    let snap_dir = Path::new("/var/lib/gimbal-snapshots");
    let snapshots = std::fs::read_to_string(snap_dir.join("space.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<st::SnapshotSpace>(&t).ok());
    let now = glib::DateTime::now_utc().map(|d| d.to_unix()).unwrap_or(0);
    let findings = std::fs::read_to_string(snap_dir.join(format!("user-{uid}/check.json")))
        .map(|t| st::findings(&t, now))
        .unwrap_or_default();
    let mut parts = std::collections::BTreeMap::new();
    if let Some(s) = &snapshots {
        parts.insert("snapshots".to_string(), s.bytes);
    }
    if let Some(l) = gm_system::storage::logs() {
        parts.insert("logs".to_string(), l);
    }
    StorageState {
        size,
        free,
        parts,
        unused: None,
        mark_dates: history
            .marks
            .iter()
            .map(|m| history.system_date(m.number))
            .collect(),
        current: history.current.unwrap_or(0),
        systems: history.gens,
        marks: history.marks,
        marked_bytes: None,
        booted: gen_::system_of(Path::new(gen_::BOOTED)),
        caches: Vec::new(),
        downloads: Vec::new(),
        flatpak: Vec::new(),
        snapshots,
        findings,
        other_drives: other_drives(),
    }
}

/// Drives mounted besides the system drive (not the boot partition).
fn other_drives() -> Vec<st::OtherDrive> {
    let info = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let fields = |l: &str| -> Option<(String, String, String)> {
        let (left, right) = l.split_once(" - ")?;
        let mount = left.split_whitespace().nth(4)?.replace("\\040", " ");
        let mut r = right.split_whitespace();
        let fstype = r.next()?.to_string();
        let source = r.next()?.to_string();
        Some((mount, fstype, source))
    };
    let root = info
        .lines()
        .filter_map(fields)
        .rfind(|(m, _, _)| m == "/")
        .map(|(_, _, s)| s);
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (mount, fstype, source) in info.lines().filter_map(fields) {
        if !source.starts_with("/dev/")
            || Some(&source) == root.as_ref()
            || fstype == "vfat" && mount.starts_with("/boot")
            || seen.contains(&source)
        {
            continue;
        }
        seen.push(source.clone());
        if let Some((size, free)) = gm_system::storage::drive(Path::new(&mount)) {
            out.push(st::OtherDrive { mount, size, free });
        }
    }
    out
}

type Measured = (
    std::collections::BTreeMap<String, u64>,
    Vec<st::Cache>,
    Vec<(PathBuf, u64)>,
);

/// The parts du measures, the caches, and big downloads.
fn measure(home: &Path) -> Measured {
    use gm_system::storage::du;
    let mut parts = std::collections::BTreeMap::new();
    parts.insert(
        "system".to_string(),
        du(Path::new("/nix/store")).unwrap_or(0),
    );
    parts.insert(
        "flatpak".to_string(),
        du(Path::new("/var/lib/flatpak")).unwrap_or(0)
            + du(&home.join(".local/share/flatpak")).unwrap_or(0),
    );
    let caches = gm_system::storage::caches(home);
    let cached: u64 = caches.iter().map(|c| c.bytes).sum();
    let trash = du(&gm_system::storage::trash_dir()).unwrap_or(0);
    let all = du(home).unwrap_or(0);
    parts.insert("caches".to_string(), cached);
    parts.insert("trash".to_string(), trash);
    parts.insert("files".to_string(), st::your_files(all, cached, trash));
    (parts, caches, gm_system::storage::big_downloads())
}

/// Draws the page from the state.
pub fn draw(page: &Rc<StoragePage>) {
    {
        // Other system files: once everything is measured.
        let mut st = page.state.borrow_mut();
        if page.measuring.get() == 0 && st.size > 0 {
            let other = st::other_bytes(st.size, st.free, &st.parts);
            st.parts.insert("other".into(), other);
        }
    }
    let s = page.state.borrow().clone();
    page.drive.set_description(Some(&if s.size > 0 {
        st::drive_words(s.size, s.free)
    } else {
        "Measuring…".to_string()
    }));
    let measured = page.measuring.get() == 0;
    for (id, r) in &page.parts {
        if id == "other" {
            let b = s.parts.get("other").copied().unwrap_or(0);
            r.set_visible(measured && b > 0);
            r.set_subtitle(&size_label(b));
            continue;
        }
        match s.parts.get(id) {
            Some(0) if id == "trash" => r.set_subtitle("Empty"),
            Some(b) => r.set_subtitle(&size_label(*b)),
            None if page.measuring.get() > 0 => r.set_subtitle("Measuring…"),
            None => r.set_subtitle("Unknown"),
        }
        // Home snapshots only where the snapshot tool runs.
        if id == "snapshots" {
            r.set_visible(s.snapshots.is_some());
        }
    }
    page.bar.queue_draw();

    // Earlier systems (ST2).
    let earlier = st::earlier(&s.systems, s.current).len();
    page.systems
        .set_subtitle(&st::systems_words(&s.systems, s.current));
    page.remove.set_sensitive(earlier > 0);
    // The marked ones (M55).
    page.marked.set_visible(!s.marks.is_empty());
    page.marked
        .set_subtitle(&st::marked_words(&s.mark_dates, s.marked_bytes));
    // Unused system files (ST4).
    page.unused.set_subtitle(&st::unused_words(s.unused));
    page.clean
        .set_sensitive(s.unused.is_some_and(|b| b >= 1_000_000));
    // Trash (ST6).
    let trash = s.parts.get("trash").copied();
    page.trash.set_subtitle(&match trash {
        Some(0) => "Empty".to_string(),
        Some(b) => size_label(b),
        None => "Measuring…".to_string(),
    });
    page.empty.set_sensitive(trash.is_some_and(|b| b > 0));
    // Flatpak (ST8).
    let total: u64 = s.flatpak.iter().filter_map(|f| f.size).sum();
    page.flatpak.set_subtitle(&if s.flatpak.is_empty() {
        st::unused_runtimes_words(0)
    } else {
        let names: Vec<String> = s
            .flatpak
            .iter()
            .map(|f| format!("{} {}", f.id, f.branch))
            .collect();
        format!(
            "{}, {}: {}",
            st::unused_runtimes_words(s.flatpak.len()),
            size_label(total),
            names.join(", ")
        )
    });
    page.flatpak_remove.set_sensitive(!s.flatpak.is_empty());

    draw_caches(page, &s);
    draw_downloads(page, &s);
    draw_snapshots(page, &s);
    draw_others(page, &s);
}

fn draw_caches(page: &Rc<StoragePage>, s: &StorageState) {
    for (_, r, _) in page.cache_rows.borrow_mut().drain(..) {
        page.caches.remove(&r);
    }
    let mut rows = Vec::new();
    let mut small = (0usize, 0u64);
    for c in &s.caches {
        if c.bytes < st::SMALL_CACHE {
            small.0 += 1;
            small.1 += c.bytes;
            continue;
        }
        let (title, sub) = st::cache_words(c, &page.home);
        let r = row(&title, "storage-cache");
        r.set_subtitle(&sub);
        let b = button("Clear…", "storage-clear");
        r.add_suffix(&b);
        let (p, path, t) = (page.clone(), c.path.clone(), title.clone());
        b.connect_clicked(move |_| ask_clear(&p, &path, &t));
        page.caches.add(&r);
        rows.push((c.path.clone(), r, b));
    }
    if small.0 > 0 {
        let r = row("Other caches", "storage-cache-other");
        r.set_subtitle(&format!(
            "{} smaller folder{} · {}",
            small.0,
            if small.0 == 1 { "" } else { "s" },
            size_label(small.1)
        ));
        page.caches.add(&r);
        rows.push((PathBuf::new(), r, button("", "")));
    }
    if rows.is_empty() {
        let r = row(
            if page.measuring.get() > 0 {
                "Measuring…"
            } else {
                "No caches or build folders"
            },
            "storage-cache-none",
        );
        page.caches.add(&r);
        rows.push((PathBuf::new(), r, button("", "")));
    }
    page.cache_rows.replace(rows);
}

fn draw_downloads(page: &Rc<StoragePage>, s: &StorageState) {
    for (_, r, _) in page.download_rows.borrow_mut().drain(..) {
        page.downloads.remove(&r);
    }
    let mut rows = Vec::new();
    for (path, bytes) in &s.downloads {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let r = row(&name, "storage-download");
        r.set_subtitle(&size_label(*bytes));
        let b = button("Show in Files", "storage-show");
        r.add_suffix(&b);
        let (p, file) = (page.clone(), path.clone());
        b.connect_clicked(move |_| show_in_files(&p, &file));
        page.downloads.add(&r);
        rows.push((path.clone(), r, b));
    }
    page.downloads.set_visible(!rows.is_empty());
    page.download_rows.replace(rows);
}

fn draw_snapshots(page: &Rc<StoragePage>, s: &StorageState) {
    for (_, r, _) in page.snapshot_rows.borrow_mut().drain(..) {
        page.snapshots.remove(&r);
    }
    let Some(space) = &s.snapshots else {
        page.snapshots.set_visible(false);
        return;
    };
    page.snapshots.set_visible(true);
    page.snapshots.set_description(Some(&format!(
        "{} snapshots keep {} of files you've since changed or deleted. They go on their own: hourly ones after a day, daily ones after a week, weekly ones after a month.",
        space.snapshots,
        size_label(space.bytes)
    )));
    let mut rows = Vec::new();
    for f in &s.findings {
        let (head, body) = st::finding_words(f);
        let r = row(&head, "storage-finding");
        r.set_subtitle(&body);
        let b = st::can_free(f).then(|| {
            let b = button("Free…", "storage-free-snapshots");
            r.add_suffix(&b);
            let (p, folder) = (page.clone(), f.folder.clone());
            b.connect_clicked(move |_| ask_free(&p, &folder));
            b
        });
        page.snapshots.add(&r);
        rows.push((f.folder.clone(), r, b));
    }
    page.snapshot_rows.replace(rows);
}

fn draw_others(page: &Rc<StoragePage>, s: &StorageState) {
    for r in page.other_rows.borrow_mut().drain(..) {
        page.others.remove(&r);
    }
    let mut rows = Vec::new();
    for d in &s.other_drives {
        let r = row(&d.mount, "storage-other-drive");
        r.set_subtitle(&st::drive_words(d.size, d.free));
        let b = button("Drives", "storage-open-drives");
        r.add_suffix(&b);
        let p = page.clone();
        b.connect_clicked(move |_| {
            if let Some(f) = p.on_drives.borrow().as_ref() {
                f();
            }
        });
        page.others.add(&r);
        rows.push(r);
    }
    page.others.set_visible(!rows.is_empty());
    page.other_rows.replace(rows);
}

// Earlier systems (ST2).

/// What keeping the newest `keep` removes, and which marked ones stay (M55).
fn question(s: &StorageState, keep: usize) -> String {
    let going = st::to_remove(&s.systems, s.current, s.booted.as_deref(), keep, &s.marks);
    let marked = st::marked_past(&s.systems, keep, &s.marks);
    st::remove_question(going.len(), keep, marked)
}

fn ask_remove(page: &Rc<StoragePage>) {
    let s = page.state.borrow().clone();
    let a = adw::AlertDialog::builder()
        .heading("Remove earlier systems?")
        .body(question(&s, st::KEEP_DEFAULT))
        .build();
    let words: Vec<String> = st::KEEP_CHOICES
        .iter()
        .map(|k| format!("Keep the newest {k}"))
        .collect();
    let refs: Vec<&str> = words.iter().map(String::as_str).collect();
    let keep = gtk::DropDown::from_strings(&refs);
    keep.set_selected(
        st::KEEP_CHOICES
            .iter()
            .position(|k| *k == st::KEEP_DEFAULT)
            .unwrap_or(0) as u32,
    );
    keep.set_widget_name("storage-keep");
    a.set_extra_child(Some(&keep));
    let (a2, s2) = (a.clone(), s.clone());
    keep.connect_selected_notify(move |d| {
        let k = st::KEEP_CHOICES[d.selected() as usize % st::KEEP_CHOICES.len()];
        a2.set_body(&question(&s2, k));
    });
    a.add_responses(&[("cancel", "Cancel"), ("remove", "Remove")]);
    a.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    a.set_default_response(Some("cancel"));
    let p = page.clone();
    a.connect_response(None, move |_, r| {
        if r == "remove" {
            let k = st::KEEP_CHOICES[keep.selected() as usize % st::KEEP_CHOICES.len()];
            remove_systems(&p, k as u32);
        }
    });
    a.present(Some(&page.root));
}

fn after_job(page: &Rc<StoragePage>) -> crate::apps_page::Then {
    let p = page.clone();
    Box::new(move |apps: &Rc<AppsPage>, ok: bool| {
        let message = apps
            .last_outcome
            .borrow()
            .as_ref()
            .map(|o| o.message.clone())
            .unwrap_or_default();
        say(&p, &message, !ok);
        if ok {
            crate::apps_page::confirm(apps, &message);
        }
        refresh(&p);
    })
}

/// Removes earlier systems, keeping the newest `keep` (gimbald).
pub fn remove_systems(page: &Rc<StoragePage>, keep: u32) {
    apps_page::run_then(
        &page.apps,
        Job::RemoveSystems { keep },
        Some(after_job(page)),
    );
}

/// Clean up (ST4): gimbald collects garbage.
pub fn clean_up(page: &Rc<StoragePage>) {
    apps_page::run_then(&page.apps, Job::CollectGarbage, Some(after_job(page)));
}

// Home snapshots (ST7).

fn ask_free(page: &Rc<StoragePage>, folder: &str) {
    let a = adw::AlertDialog::builder()
        .heading("Delete these snapshots?")
        .body(st::free_question(folder))
        .build();
    a.add_responses(&[("cancel", "Cancel"), ("free", "Delete snapshots")]);
    a.set_response_appearance("free", adw::ResponseAppearance::Destructive);
    a.set_default_response(Some("cancel"));
    let (p, f) = (page.clone(), folder.to_string());
    a.connect_response(None, move |_, r| {
        if r == "free" {
            free_snapshots(&p, &f);
        }
    });
    a.present(Some(&page.root));
}

pub fn free_snapshots(page: &Rc<StoragePage>, folder: &str) {
    apps_page::run_then(
        &page.apps,
        Job::FreeSnapshots {
            folder: folder.to_string(),
        },
        Some(after_job(page)),
    );
}

// Caches (ST5).

/// A path as the rows show it: "~/gm-src/target".
fn shown(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rel) => format!("~/{}", rel.display()),
        Err(_) => path.display().to_string(),
    }
}

fn ask_clear(page: &Rc<StoragePage>, path: &Path, title: &str) {
    let in_cache = path.parent() == Some(&page.home.join(".cache"));
    let a = adw::AlertDialog::builder()
        .heading(format!("Clear {title}?"))
        .body(st::clear_question(&shown(path, &page.home), in_cache))
        .build();
    a.add_responses(&[("cancel", "Cancel"), ("clear", "Clear")]);
    a.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
    a.set_default_response(Some("cancel"));
    let (p, path) = (page.clone(), path.to_path_buf());
    a.connect_response(None, move |_, r| {
        if r == "clear" {
            clear(&p, &path);
        }
    });
    a.present(Some(&page.root));
}

/// Clears a cache or build folder's contents.
pub fn clear(page: &Rc<StoragePage>, path: &Path) {
    if let Some(dir) = page.fake.clone() {
        record(page, &format!("clear {}", path.display()));
        let result = gm_system::storage::clear(path, &page.home);
        let mut s = fake_state(&dir);
        if let Some(c) = s.caches.iter_mut().find(|c| c.path == path) {
            let freed = c.bytes;
            c.bytes = 0;
            if let Some(b) = s.parts.get_mut("caches") {
                *b = b.saturating_sub(freed);
            }
            s.free += freed;
        }
        save_fake(&dir, &s);
        match result {
            Ok(()) => say(page, "Cleared.", false),
            Err(e) => say(page, &e, true),
        }
        refresh(page);
        return;
    }
    let (p, path, home) = (page.clone(), path.to_path_buf(), page.home.clone());
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || gm_system::storage::clear(&path, &home)).await;
        match r {
            Ok(Ok(())) => say(&p, "Cleared.", false),
            Ok(Err(e)) => say(&p, &e, true),
            Err(_) => say(&p, "Clearing failed.", true),
        }
        refresh(&p);
    });
}

// Trash (ST6).

fn ask_empty(page: &Rc<StoragePage>) {
    let a = adw::AlertDialog::builder()
        .heading("Empty the Trash?")
        .body("Everything in the Trash is deleted for good.")
        .build();
    a.add_responses(&[("cancel", "Cancel"), ("empty", "Empty Trash")]);
    a.set_response_appearance("empty", adw::ResponseAppearance::Destructive);
    a.set_default_response(Some("cancel"));
    let p = page.clone();
    a.connect_response(None, move |_, r| {
        if r == "empty" {
            empty_trash(&p);
        }
    });
    a.present(Some(&page.root));
}

pub fn empty_trash(page: &Rc<StoragePage>) {
    if let Some(dir) = page.fake.clone() {
        record(page, "empty-trash");
        let mut s = fake_state(&dir);
        let freed = s.parts.insert("trash".into(), 0).unwrap_or(0);
        s.free += freed;
        save_fake(&dir, &s);
        say(page, "The Trash is empty.", false);
        refresh(page);
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        match gio::spawn_blocking(gm_system::storage::empty_trash).await {
            Ok(Ok(())) => say(&p, "The Trash is empty.", false),
            Ok(Err(e)) => say(&p, &e, true),
            Err(_) => say(&p, "Couldn't empty the Trash.", true),
        }
        refresh(&p);
    });
}

// Flatpak (ST8).

pub fn remove_unused_runtimes(page: &Rc<StoragePage>) {
    let flags: Vec<&'static str> = {
        let s = page.state.borrow();
        let mut f = Vec::new();
        if s.flatpak.iter().any(|r| !r.user) {
            f.push("--system");
        }
        if s.flatpak.iter().any(|r| r.user) {
            f.push("--user");
        }
        f
    };
    page.flatpak_remove.set_sensitive(false);
    say(page, "Removing unused runtimes…", false);
    if let Some(dir) = page.fake.clone() {
        record(page, &format!("flatpak-remove-unused {}", flags.join(" ")));
        let mut s = fake_state(&dir);
        let freed: u64 = s.flatpak.iter().filter_map(|f| f.size).sum();
        s.flatpak.clear();
        s.free += freed;
        save_fake(&dir, &s);
        say(page, &st::freed_words(freed), false);
        refresh(page);
        return;
    }
    let freed: u64 = page
        .state
        .borrow()
        .flatpak
        .iter()
        .filter_map(|f| f.size)
        .sum();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || {
            for f in flags {
                gm_system::storage::flatpak_remove_unused(f)?;
            }
            Ok::<(), String>(())
        })
        .await;
        match r {
            Ok(Ok(())) => say(&p, &st::freed_words(freed), false),
            Ok(Err(e)) => say(&p, &e, true),
            Err(_) => say(&p, "Flatpak failed.", true),
        }
        refresh(&p);
    });
}

// Downloads (ST6).

/// Show in Files: the file manager's `ShowItems` (Gimbal Files answers it).
pub fn show_in_files(page: &StoragePage, file: &Path) {
    record(page, &format!("show {}", file.display()));
    if page.fake.is_some() {
        return;
    }
    let uri = gio::File::for_path(file).uri().to_string();
    glib::spawn_future_local(async move {
        if let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await {
            let _ = bus
                .call_future(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1",
                    "ShowItems",
                    Some(&(vec![uri], "").to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    10_000,
                )
                .await;
        }
    });
}

/// The stand-in's gimbald for M16's jobs, changing `storage-state.json` as
/// the real ones change the system.
pub fn fake_job(dir: &Path, job: &Job) -> gm_system::Outcome {
    let fail = std::fs::read_to_string(dir.join("storage-fails")).ok();
    let _ = std::fs::remove_file(dir.join("storage-fails"));
    if let Some(text) = fail {
        return gm_system::Outcome {
            ok: false,
            message: text.trim().to_string(),
        };
    }
    let mut s = fake_state(dir);
    let message = match job {
        Job::RemoveSystems { keep } => {
            let _ = apps_page::append_line(
                &dir.join("storage-calls"),
                &format!("remove-systems {keep}"),
            );
            let going = st::to_remove(
                &s.systems,
                s.current,
                s.booted.as_deref(),
                *keep as usize,
                &s.marks,
            );
            if going.is_empty() {
                "There were no earlier systems to remove.".to_string()
            } else {
                s.systems.retain(|g| !going.contains(&g.number));
                let freed = going.len() as u64 * 150_000_000;
                if let Some(b) = s.parts.get_mut("system") {
                    *b = b.saturating_sub(freed);
                }
                s.free += freed;
                format!(
                    "Removed {} earlier system{}. {}",
                    going.len(),
                    if going.len() == 1 { "" } else { "s" },
                    st::freed_words(freed)
                )
            }
        }
        Job::CollectGarbage => {
            let _ = apps_page::append_line(&dir.join("storage-calls"), "collect-garbage");
            let freed = s.unused.unwrap_or(0);
            s.unused = Some(0);
            if let Some(b) = s.parts.get_mut("system") {
                *b = b.saturating_sub(freed);
            }
            s.free += freed;
            st::freed_words(freed)
        }
        Job::FreeSnapshots { folder } => {
            let _ = apps_page::append_line(
                &dir.join("storage-calls"),
                &format!("free-snapshots {folder}"),
            );
            let freed: u64 = s
                .findings
                .iter()
                .filter(|f| &f.folder == folder)
                .map(|f| f.kept_bytes)
                .sum();
            s.findings.retain(|f| &f.folder != folder);
            if let Some(sp) = s.snapshots.as_mut() {
                sp.bytes = sp.bytes.saturating_sub(freed);
                sp.snapshots = sp.snapshots.saturating_sub(1);
            }
            s.free += freed;
            format!(
                "Deleted 1 snapshot. Snapshots now use {}.",
                size_label(s.snapshots.as_ref().map(|x| x.bytes).unwrap_or(0))
            )
        }
        _ => unreachable!("not a storage job"),
    };
    save_fake(dir, &s);
    gm_system::Outcome { ok: true, message }
}
