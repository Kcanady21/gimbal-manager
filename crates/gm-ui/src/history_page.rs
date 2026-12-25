// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → History (gimbal-manager-prompts/H1-go-back-and-history.md):
//! going back to an earlier system, and D2's history of the system's
//! settings. It lives in Settings, away from the Library, so nobody goes
//! back thinking it's about their apps (H7, Kyle).
//!
//! From top to bottom:
//! - "You started an older system from the boot menu" with Keep this system
//!   and Not now (H4), and Restart now when the running Linux differs from
//!   the system in use (H10);
//! - Go back to an earlier system: the previous one with Go back…, and
//!   Earlier systems, every generation still kept (H7), each with a star
//!   that marks it as known good (M55);
//! - Change history: the switch, the saved changes and their diffs, and
//!   Delete the history… (H8).
//!
//! Everything is read as the user: the profile's links, gimbald's records
//! in `/var/lib/gimbal/generations`, and the history repo with `git`. The
//! changes go through gimbald as Library jobs do (`apps_page::run_then`).
//! `--check-boot` (no window) sends the once-per-boot notification for H4.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::generations::{self as gens, Generation, Having, Mark, Offer, Record};

use crate::apps_page::{self, AppsPage, Job, Source};

/// Where everything is read from.
#[derive(Debug, Clone)]
pub struct Paths {
    pub profile: PathBuf,
    pub records: PathBuf,
    pub history: PathBuf,
    pub history_on: PathBuf,
    pub booted: PathBuf,
    pub current: PathBuf,
    pub boot_id: PathBuf,
    /// "Not now" for this boot: the boot id it was said for.
    pub dismissed: PathBuf,
    /// `--check-boot`'s record: the boot id it notified for.
    pub notified: PathBuf,
}

impl Paths {
    pub fn of(source: &Source) -> Paths {
        match source {
            Source::System => {
                let state = Path::new(gens::STATE_DIR);
                let cache = glib::user_cache_dir().join("gimbal-manager");
                Paths {
                    profile: PathBuf::from(gens::PROFILE),
                    records: state.join(gens::RECORDS),
                    history: state.join(gens::HISTORY),
                    history_on: state.join(gens::HISTORY_ON),
                    booted: PathBuf::from(gens::BOOTED),
                    current: PathBuf::from(gens::CURRENT),
                    boot_id: PathBuf::from("/proc/sys/kernel/random/boot_id"),
                    dismissed: cache.join("boot-dismissed"),
                    notified: cache.join("boot-notified"),
                }
            }
            Source::Fake(dir) => Paths {
                profile: dir.join("profiles/system"),
                records: dir.join(gens::RECORDS),
                history: dir.join(gens::HISTORY),
                history_on: dir.join(gens::HISTORY_ON),
                booted: dir.join("booted"),
                current: dir.join("current"),
                boot_id: dir.join("boot_id"),
                dismissed: dir.join("boot-dismissed"),
                notified: dir.join("boot-notified"),
            },
        }
    }

    fn boot_id(&self) -> String {
        std::fs::read_to_string(&self.boot_id)
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }
}

/// What the page shows, read in one go.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// Every system still kept, those that only a mark keeps too.
    pub gens: Vec<Generation>,
    /// The ones marked as known good (M55), and the profile's own
    /// generations, which are there without a mark.
    pub marks: Vec<Mark>,
    own: Vec<Generation>,
    /// The system you have now (KG4).
    have: Option<Having>,
    pub current: Option<u32>,
    pub records: BTreeMap<u32, Record>,
    /// H4: started from the boot menu on this older generation.
    pub booted_older: Option<u32>,
    /// H10: the running Linux isn't the system's.
    pub restart: bool,
    pub history_on: bool,
    pub history_exists: bool,
}

impl State {
    pub fn read(paths: &Paths) -> State {
        let own = gens::list(&paths.profile);
        let marks = gens::marks(&paths.profile);
        let gens = gens::join(own.clone(), &marks);
        let current = gens::current(&paths.profile);
        let booted = gens::system_of(&paths.booted);
        let running = gens::system_of(&paths.current);
        let booted_older = match (current, &booted, &running) {
            (Some(c), Some(b), Some(r)) => gens::booted_older(&gens, c, b, r),
            _ => None,
        };
        let restart = match (&booted, &running) {
            (Some(b), Some(r)) => gens::other_linux(b, r),
            _ => false,
        };
        State {
            have: gens::having(
                &gens,
                current,
                booted.as_deref(),
                running.as_deref(),
                restart,
            ),
            gens,
            marks,
            own,
            current,
            records: gens::records(&paths.records),
            booted_older,
            restart,
            history_on: paths.history_on.exists(),
            history_exists: paths.history.join("HEAD").exists(),
        }
    }

    fn date(&self, n: u32) -> String {
        let time = self
            .records
            .get(&n)
            .map(|r| r.time)
            .or_else(|| self.gens.iter().find(|g| g.number == n).map(|g| g.time))
            .unwrap_or(0);
        when(time)
    }

    /// The date of the system `n` uses: a go-back's is its origin's.
    pub fn system_date(&self, n: u32) -> String {
        self.date(gens::told_by(n, &self.gens, &self.records))
    }

    /// What an update offers to mark (M55).
    pub fn offer(&self) -> Offer {
        gens::offer(&self.gens, &self.marks, self.have)
    }

    /// The mark on the system `n` uses.
    fn mark(&self, n: u32) -> Option<&Mark> {
        gens::marked(&self.marks, self.system(n)?)
    }

    /// What marking a fourth system does to the mark on `n` (KG5).
    pub fn gives_way_words(&self, n: u32) -> String {
        let kept = self
            .marks
            .iter()
            .find(|m| m.number == n)
            .is_none_or(|m| !gens::only_marked(&self.own, m));
        gens::gives_way_words(&self.system_date(n), kept)
    }

    /// What made the system `n` uses (a go-back's origin's last line).
    fn system_what(&self, n: u32) -> String {
        self.records
            .get(&gens::told_by(n, &self.gens, &self.records))
            .and_then(|r| r.what.last().cloned())
            .unwrap_or_else(|| "Not recorded".into())
    }

    fn previous(&self) -> Option<u32> {
        gens::previous(&self.gens, self.current?, &self.records)
    }

    fn system(&self, n: u32) -> Option<&Path> {
        self.gens
            .iter()
            .find(|g| g.number == n)
            .map(|g| g.system.as_path())
    }
}

/// "Dec 5, 14:02".
pub fn when(seconds: i64) -> String {
    glib::DateTime::from_unix_local(seconds)
        .ok()
        .and_then(|d| d.format("%b %-d, %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "an unknown date".into())
}

/// One saved change in the history.
#[derive(Debug, Clone, PartialEq)]
pub struct Commit {
    pub id: String,
    pub time: i64,
    pub subject: String,
}

/// The most saved changes listed.
const COMMITS_SHOWN: usize = 50;

/// `git` on the history repo, as the user (H8): it's root's, so it's named
/// a safe directory for this call.
fn git(paths: &Paths, args: &[&str]) -> Option<String> {
    let dir = paths.history.display().to_string();
    let out = std::process::Command::new("git")
        .arg("--git-dir")
        .arg(&dir)
        .arg("-c")
        .arg(format!("safe.directory={dir}"))
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn commits(paths: &Paths) -> Vec<Commit> {
    let n = format!("-n{COMMITS_SHOWN}");
    git(paths, &["log", &n, "--format=%H%x09%ct%x09%s"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            Some(Commit {
                id: parts.next()?.to_string(),
                time: parts.next()?.parse().ok()?,
                subject: parts.next().unwrap_or("").to_string(),
            })
        })
        .collect()
}

fn count(paths: &Paths) -> usize {
    git(paths, &["rev-list", "--count", "HEAD"])
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

/// A saved change's diff, without the commit header.
pub fn diff(paths: &Paths, id: &str) -> String {
    git(paths, &["show", "--format=", "--patch", "--no-color", id]).unwrap_or_default()
}

pub struct HistoryPage {
    pub root: gtk::Widget,
    pub nav: adw::NavigationView,
    pub apps: Rc<AppsPage>,
    pub paths: Paths,
    pub state: RefCell<State>,
    pub boot_group: adw::PreferencesGroup,
    pub boot_row: adw::ActionRow,
    pub keep: gtk::Button,
    pub not_now: gtk::Button,
    pub restart_row: adw::ActionRow,
    pub restart: gtk::Button,
    pub previous_row: adw::ActionRow,
    pub go_back: gtk::Button,
    pub earlier_row: adw::ActionRow,
    pub switch: adw::SwitchRow,
    pub changes: adw::PreferencesGroup,
    pub saved_row: adw::ActionRow,
    pub delete: gtk::Button,
    pub commit_rows: RefCell<Vec<adw::ActionRow>>,
    /// Earlier systems, while it's open: a mark changes its rows.
    earlier: RefCell<Option<Earlier>>,
    pub status: gtk::Label,
    /// Set while the page fills itself, so the switch's own change isn't
    /// taken for the user's.
    filling: Cell<bool>,
    /// The open confirmation, for the tests.
    pub dialog: RefCell<Option<adw::AlertDialog>>,
}

/// The open list of earlier systems.
struct Earlier {
    prefs: adw::PreferencesPage,
    group: adw::PreferencesGroup,
    current: Option<u32>,
    rows: Vec<EarlierRow>,
}

struct EarlierRow {
    number: u32,
    row: adw::ActionRow,
    star: gtk::Button,
}

fn button(label: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(label)
        .valign(gtk::Align::Center)
        .build();
    b.set_widget_name(name);
    b
}

/// A pushed page with its own header (and back button).
fn subpage(title: &str, tag: &str, child: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    let view = adw::ToolbarView::new();
    // The window's own header above already has the window's buttons.
    view.add_top_bar(
        &adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build(),
    );
    view.set_content(Some(child));
    adw::NavigationPage::builder()
        .title(title)
        .tag(tag)
        .child(&view)
        .build()
}

pub fn build(apps: Rc<AppsPage>) -> Rc<HistoryPage> {
    let paths = Paths::of(&apps.source);

    let boot_row = adw::ActionRow::builder()
        .title("You started an older system from the boot menu.")
        .subtitle("Next time, the computer starts the newer one again.")
        .build();
    let keep = button("Keep this system", "history-keep");
    keep.add_css_class("suggested-action");
    let not_now = button("Not now", "history-not-now");
    boot_row.add_suffix(&not_now);
    boot_row.add_suffix(&keep);
    let restart_row = adw::ActionRow::builder()
        .title("Restart to finish")
        .subtitle("The system in use has a different Linux version than the one running now.")
        .build();
    let restart = button("Restart now", "history-restart");
    restart_row.add_suffix(&restart);
    let boot_group = adw::PreferencesGroup::new();
    boot_group.add(&boot_row);
    boot_group.add(&restart_row);

    let previous_row = adw::ActionRow::builder().title("Previous system").build();
    let go_back = button("Go back…", "history-go-back");
    previous_row.add_suffix(&go_back);
    let earlier_row = adw::ActionRow::builder()
        .title("Earlier systems")
        .subtitle("Every system still kept, newest first")
        .activatable(true)
        .build();
    earlier_row.set_widget_name("history-earlier");
    earlier_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let back_group = adw::PreferencesGroup::builder()
        .title("Go back to an earlier system")
        .description(
            "Each change to your system makes a new version of it. You can go back to an earlier one; the newer one stays here, and in the boot menu, for 14 days. One you mark as known good stays until you remove the mark.",
        )
        .build();
    back_group.add(&previous_row);
    back_group.add(&earlier_row);

    let switch = adw::SwitchRow::builder()
        .title("Keep a history of system changes")
        .subtitle("Every change to your system's settings is saved, so you can see what changed and when.")
        .build();
    switch.set_widget_name("history-switch");
    let saved_row = adw::ActionRow::builder().title("Saved history").build();
    let delete = button("Delete the history…", "history-delete");
    delete.add_css_class("destructive-action");
    saved_row.add_suffix(&delete);
    let changes = adw::PreferencesGroup::builder()
        .title("Change history")
        .build();
    changes.add(&switch);
    changes.add(&saved_row);

    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    let status_group = adw::PreferencesGroup::new();
    status_group.add(&status);

    let prefs = adw::PreferencesPage::new();
    prefs.add(&boot_group);
    prefs.add(&back_group);
    prefs.add(&changes);
    prefs.add(&status_group);
    let main = adw::NavigationPage::builder()
        .title("History")
        .tag("history-main")
        .child(&prefs)
        .build();
    let nav = adw::NavigationView::new();
    nav.add(&main);

    let page = Rc::new(HistoryPage {
        root: nav.clone().upcast(),
        nav,
        apps,
        paths,
        state: RefCell::default(),
        boot_group,
        boot_row,
        keep,
        not_now,
        restart_row,
        restart,
        previous_row,
        go_back,
        earlier_row,
        switch,
        changes,
        saved_row,
        delete,
        commit_rows: RefCell::default(),
        earlier: RefCell::default(),
        status,
        filling: Cell::new(false),
        dialog: RefCell::default(),
    });
    connect(&page);
    refresh(&page);
    page
}

fn connect(page: &Rc<HistoryPage>) {
    let p = page.clone();
    page.root.connect_map(move |_| refresh(&p));
    let p = page.clone();
    page.go_back.connect_clicked(move |_| {
        let target = p.state.borrow().previous();
        if let Some(target) = target {
            ask_go_back(&p, target);
        }
    });
    let p = page.clone();
    page.earlier_row
        .connect_activated(move |_| show_earlier(&p));
    let p = page.clone();
    page.nav.connect_popped(move |_, popped| {
        if popped.tag().as_deref() == Some("history-earlier") {
            p.earlier.replace(None);
        }
    });
    let p = page.clone();
    page.keep.connect_clicked(move |_| {
        let target = p.state.borrow().booted_older;
        if let Some(target) = target {
            let date = p.state.borrow().system_date(target);
            run(
                &p,
                Job::GoBack {
                    generation: target,
                    date,
                },
            );
        }
    });
    let p = page.clone();
    page.not_now.connect_clicked(move |_| {
        if let Some(dir) = p.paths.dismissed.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&p.paths.dismissed, p.paths.boot_id());
        refresh(&p);
    });
    let p = page.clone();
    page.restart.connect_clicked(move |_| restart_now(&p));
    let p = page.clone();
    page.switch.connect_active_notify(move |s| {
        if p.filling.get() {
            return;
        }
        run(&p, Job::SetHistory(s.is_active()));
    });
    let p = page.clone();
    page.delete.connect_clicked(move |_| ask_delete(&p));
}

/// Reads everything again and redraws.
pub fn refresh(page: &Rc<HistoryPage>) {
    let state = State::read(&page.paths);
    page.filling.set(true);
    let dismissed = std::fs::read_to_string(&page.paths.dismissed)
        .is_ok_and(|id| !id.trim().is_empty() && id.trim() == page.paths.boot_id());
    let older = state.booted_older.filter(|_| !dismissed);
    page.boot_row.set_visible(older.is_some());
    if let Some(n) = older {
        page.boot_row.set_title(&format!(
            "You started an older system from the boot menu ({}).",
            state.system_date(n)
        ));
    }
    page.restart_row.set_visible(state.restart);
    page.boot_group
        .set_visible(older.is_some() || state.restart);

    match state.previous() {
        Some(n) => {
            page.previous_row.set_subtitle(&format!(
                "{}: {}",
                state.system_date(n),
                state.system_what(n)
            ));
            page.go_back.set_sensitive(true);
        }
        None => {
            page.previous_row
                .set_subtitle("There's no earlier system to go back to.");
            page.go_back.set_sensitive(false);
        }
    }

    page.switch.set_active(state.history_on);
    page.saved_row
        .set_visible(state.history_exists && !state.history_on);
    for row in page.commit_rows.take() {
        page.changes.remove(&row);
    }
    if state.history_exists {
        let n = count(&page.paths);
        page.saved_row.set_subtitle(&match n {
            1 => "1 saved change".to_string(),
            n => format!("{n} saved changes"),
        });
        let mut rows = Vec::new();
        for c in commits(&page.paths) {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&c.subject).as_str())
                .subtitle(when(c.time))
                .activatable(true)
                .build();
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let (p, id, subject) = (page.clone(), c.id.clone(), c.subject.clone());
            row.connect_activated(move |_| show_diff(&p, &id, &subject));
            page.changes.add(&row);
            rows.push(row);
        }
        page.commit_rows.replace(rows);
    }
    page.state.replace(state);
    page.filling.set(false);
    update_earlier(page);
}

/// Runs a change through gimbald with the Library's progress dialog, then
/// says how it went here (not on the Library's page).
fn run(page: &Rc<HistoryPage>, job: Job) {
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
            p.status.set_label(&message);
            if ok {
                p.status.remove_css_class("error");
                crate::apps_page::confirm(apps, &message);
            } else {
                p.status.add_css_class("error");
            }
            refresh(&p);
        })),
    );
}

fn ask_go_back(page: &Rc<HistoryPage>, target: u32) {
    let state = page.state.borrow().clone();
    let Some(current) = state.current else {
        return;
    };
    let date = state.system_date(target);
    let mut body = String::new();
    let undone = gens::undone(&state.gens, &state.records, target, current);
    if !undone.is_empty() {
        body.push_str("This undoes:\n");
        for line in &undone {
            body.push_str(&format!("• {line}\n"));
        }
    }
    if state.records.get(&target).is_none_or(|r| !r.files_known) {
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str("Gimbal Manager doesn't know which apps and version files this system had, so your next install or update will bring back the newer setup.");
    }
    if body.is_empty() {
        body.push_str("The newer system stays in the list and the boot menu for 14 days.");
    }
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Go back to the system from {date}?"))
        .body(body.trim_end())
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("go-back", "Go back");
    dialog.set_response_appearance("go-back", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let p = page.clone();
    dialog.connect_response(None, move |_, response| {
        p.dialog.replace(None);
        if response == "go-back" {
            run(
                &p,
                Job::GoBack {
                    generation: target,
                    date: date.clone(),
                },
            );
        }
    });
    page.dialog.replace(Some(dialog.clone()));
    dialog.present(Some(&page.root));
}

fn ask_delete(page: &Rc<HistoryPage>) {
    let n = count(&page.paths);
    let dialog = adw::AlertDialog::builder()
        .heading("Delete the history?")
        .body(match n {
            1 => "This deletes 1 saved change. It can't be undone.".to_string(),
            n => format!("This deletes {n} saved changes. It can't be undone."),
        })
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("delete", "Delete");
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let p = page.clone();
    dialog.connect_response(None, move |_, response| {
        p.dialog.replace(None);
        if response == "delete" {
            run(&p, Job::DeleteHistory);
        }
    });
    page.dialog.replace(Some(dialog.clone()));
    dialog.present(Some(&page.root));
}

/// Earlier systems: every generation still kept, newest first (H7).
pub fn show_earlier(page: &Rc<HistoryPage>) {
    let (group, rows) = earlier_rows(page);
    let prefs = adw::PreferencesPage::new();
    prefs.add(&group);
    page.earlier.replace(Some(Earlier {
        prefs: prefs.clone(),
        group,
        current: page.state.borrow().current,
        rows,
    }));
    page.nav
        .push(&subpage("Earlier systems", "history-earlier", &prefs));
}

fn earlier_rows(page: &Rc<HistoryPage>) -> (adw::PreferencesGroup, Vec<EarlierRow>) {
    let state = page.state.borrow().clone();
    let group = adw::PreferencesGroup::new();
    let current_system = state.current.and_then(|c| state.system(c));
    let mut rows = Vec::new();
    for g in state.gens.iter().rev() {
        let record = state.records.get(&g.number);
        let what = match record {
            Some(r) if !r.what.is_empty() => r.what.join("\n"),
            _ => "Not recorded".to_string(),
        };
        let rev = record
            .and_then(|r| r.rev.as_deref())
            .map(|r| format!("\nGimbal OS {}", r.get(..7).unwrap_or(r)))
            .unwrap_or_default();
        let row = adw::ActionRow::builder()
            .subtitle(glib::markup_escape_text(&format!("{what}{rev}")).as_str())
            .build();
        row.set_widget_name(&format!("history-system-{}", g.number));
        if Some(g.number) == state.current {
            let label = gtk::Label::new(Some("In use"));
            label.add_css_class("dim-label");
            row.add_suffix(&label);
        } else if current_system != Some(g.system.as_path()) {
            let b = button("Go back to this…", &format!("history-go-back-{}", g.number));
            let (p, n) = (page.clone(), g.number);
            b.connect_clicked(move |_| ask_go_back(&p, n));
            row.add_suffix(&b);
        }
        if let Some(id) = record.and_then(|r| r.history.clone()) {
            let b = button("Changes", &format!("history-changes-{}", g.number));
            b.add_css_class("flat");
            let (p, subject) = (page.clone(), state.date(g.number));
            b.connect_clicked(move |_| show_diff(&p, &id, &subject));
            row.add_suffix(&b);
        }
        let star = gtk::Button::builder().valign(gtk::Align::Center).build();
        star.set_widget_name(&format!("history-good-{}", g.number));
        star.add_css_class("flat");
        let (p, n) = (page.clone(), g.number);
        star.connect_clicked(move |_| change_mark(&p, n));
        row.add_suffix(&star);
        group.add(&row);
        let r = EarlierRow {
            number: g.number,
            row,
            star,
        };
        show_mark(&state, &r);
        rows.push(r);
    }
    if state.gens.is_empty() {
        group.set_description(Some("No earlier systems are kept."));
    } else {
        // M27 BM8: the menu at start uses the same words.
        group.set_description(Some(
            "The boot menu shows these names too. A star marks a system as known good: it stays here and in the boot menu until you take the star away.",
        ));
    }
    (group, rows)
}

/// A row's date, "Known good" when it's marked, and its star.
fn show_mark(state: &State, row: &EarlierRow) {
    let marked = state.mark(row.number).is_some();
    let date = state.date(row.number);
    row.row.set_title(&if marked {
        format!("{date} · Known good")
    } else {
        date
    });
    let (icon, does) = if marked {
        ("starred-symbolic", "Remove the mark as known good")
    } else {
        ("non-starred-symbolic", "Mark as known good")
    };
    row.star.set_icon_name(icon);
    row.star.set_tooltip_text(Some(does));
    row.star
        .update_property(&[gtk::accessible::Property::Label(does)]);
}

/// The open list after something changed: its marks where they are, so it
/// doesn't jump, or all of it when there are other systems now.
fn update_earlier(page: &Rc<HistoryPage>) {
    let Some(mut open) = page.earlier.take() else {
        return;
    };
    let state = page.state.borrow().clone();
    let same = open.current == state.current
        && open
            .rows
            .iter()
            .map(|r| r.number)
            .eq(state.gens.iter().rev().map(|g| g.number));
    if same {
        for r in &open.rows {
            show_mark(&state, r);
        }
    } else {
        let (group, rows) = earlier_rows(page);
        open.prefs.remove(&open.group);
        open.prefs.add(&group);
        open.group = group;
        open.rows = rows;
        open.current = state.current;
    }
    page.earlier.replace(Some(open));
}

/// The star on system `n`: marks it, or removes the mark on it. Asks when
/// that costs a system: a fourth mark takes the oldest one's place (KG5),
/// and one that only its mark keeps goes with it (KG6).
fn change_mark(page: &Rc<HistoryPage>, n: u32) {
    let state = page.state.borrow().clone();
    let date = state.system_date(n);
    let marked = state.mark(n).cloned();
    let good = marked.is_none();
    let instead = gens::gives_up(&state.marks)
        .filter(|_| good)
        .map(|m| m.number);
    let job = Job::KnownGood {
        generation: n,
        date: date.clone(),
        good,
        instead,
    };
    let (heading, body, yes) = match (&marked, instead) {
        (Some(m), _) if gens::only_marked(&state.own, m) => (
            "Remove the mark?".to_string(),
            format!(
                "Only the mark keeps the system from {date}. Without it, that system is gone from History and the boot menu, and you can't go back to it."
            ),
            "Remove the mark",
        ),
        (None, Some(old)) => (
            format!("Mark the system from {date} as known good?"),
            state.gives_way_words(old),
            "Mark as known good",
        ),
        _ => return run(page, job),
    };
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    dialog.add_responses(&[("cancel", "Cancel"), ("yes", yes)]);
    dialog.set_response_appearance(
        "yes",
        if good {
            adw::ResponseAppearance::Suggested
        } else {
            adw::ResponseAppearance::Destructive
        },
    );
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let (p, job) = (page.clone(), RefCell::new(Some(job)));
    dialog.connect_response(None, move |_, response| {
        p.dialog.replace(None);
        if response == "yes"
            && let Some(job) = job.take()
        {
            run(&p, job);
        }
    });
    page.dialog.replace(Some(dialog.clone()));
    dialog.present(Some(&page.root));
}

/// One saved change, read-only, with added and removed lines coloured.
pub fn show_diff(page: &Rc<HistoryPage>, id: &str, title: &str) {
    let text = diff(&page.paths, id);
    let buffer = gtk::TextBuffer::new(None);
    let added = gtk::TextTag::builder()
        .name("added")
        .foreground("#26a269")
        .build();
    let removed = gtk::TextTag::builder()
        .name("removed")
        .foreground("#c01c28")
        .build();
    let file = gtk::TextTag::builder().name("file").weight(700).build();
    buffer.tag_table().add(&added);
    buffer.tag_table().add(&removed);
    buffer.tag_table().add(&file);
    if text.trim().is_empty() {
        buffer.set_text("This change has no differences to show.");
    }
    for line in text.lines() {
        let tag = if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ")
        {
            Some(&file)
        } else if line.starts_with('+') {
            Some(&added)
        } else if line.starts_with('-') {
            Some(&removed)
        } else {
            None
        };
        let mut end = buffer.end_iter();
        match tag {
            Some(t) => buffer.insert_with_tags(&mut end, &format!("{line}\n"), &[t]),
            None => buffer.insert(&mut end, &format!("{line}\n")),
        }
    }
    let view = gtk::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .left_margin(12)
        .right_margin(12)
        .top_margin(12)
        .bottom_margin(12)
        .build();
    view.set_widget_name("history-diff");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&view)
        .vexpand(true)
        .build();
    page.nav.push(&subpage(title, "history-diff", &scroll));
}

/// H10's Restart now: through logind, as the user.
fn restart_now(page: &Rc<HistoryPage>) {
    if let Source::Fake(dir) = &page.apps.source {
        let _ = std::fs::write(dir.join("restarted"), "");
        return;
    }
    if let Err(e) = std::process::Command::new("systemctl")
        .arg("reboot")
        .spawn()
    {
        page.status.set_label(&format!("Couldn't restart: {e}"));
    }
}

/// `gimbal-manager --check-boot` (H4): once per boot, if the computer was
/// started on an older system from the boot menu, a notification that opens
/// Settings → History.
pub fn check_boot(source: &Source) -> glib::ExitCode {
    let paths = Paths::of(source);
    let state = State::read(&paths);
    let Some(n) = state.booted_older else {
        println!("gimbal-manager: started on the newest system; nothing to say");
        return glib::ExitCode::SUCCESS;
    };
    let boot = paths.boot_id();
    let told = std::fs::read_to_string(&paths.notified).is_ok_and(|t| t.trim() == boot);
    if told {
        println!("gimbal-manager: already said for this boot");
        return glib::ExitCode::SUCCESS;
    }
    let summary = "You started an older system";
    let date = state.system_date(n);
    let body = if state.mark(n).is_some() {
        format!(
            "This computer is running the system you marked as known good, from {date}. Keep it as the default?"
        )
    } else {
        format!("This computer is running the system from {date}. Keep it as the default?")
    };
    if let Some(dir) = paths.notified.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Source::Fake(dir) = source {
        let _ = std::fs::write(dir.join("notification"), format!("{summary}\n{body}\n"));
        let _ = std::fs::write(&paths.notified, &boot);
        return glib::ExitCode::SUCCESS;
    }
    let notified = paths.notified.clone();
    let sent = move || {
        let _ = std::fs::write(&notified, &boot);
    };
    match crate::weekly::notify_once(summary, &body, "Open History", "--history", sent) {
        Ok(()) => glib::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gimbal-manager: the notification failed: {e}");
            glib::ExitCode::FAILURE
        }
    }
}
