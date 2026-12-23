// SPDX-License-Identifier: GPL-3.0-or-later
//! The screener in the window (M50): the Library's "Try the app before
//! installing it" switch, the trial launch's dialog with Skip, the
//! assistant's second look (only with AI on), the label at the top of every
//! review, the second "Install anyway" for warning signs, and the results
//! kept per app. The rules are gm-core's `screen`; the runs are
//! gm-system's `sandbox`, `trial` and `netrec`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gm_core::assistant as asst;
use gm_core::netrec::{Connection, Phase};
use gm_core::screen::{self as scr, Input, Kind, Label, Screened};
use gm_system::sandbox::Work;
use gm_system::trial::{self, TrialResult};

use crate::apps_page::{AppsPage, Source, present, set_note, small};

// ---- The switch (B7) ------------------------------------------------------

pub fn try_row(list: &gtk::ListBox) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title("Try the app before installing it")
        .subtitle("Runs the app for a minute on a hidden screen to see what it connects to. Installs take a minute longer.")
        .subtitle_lines(0)
        .active(true)
        .build();
    row.set_widget_name("try-apps");
    list.append(&row);
    row
}

pub fn connect_try_row(page: &Rc<AppsPage>) {
    page.try_row.set_active(page.versions.borrow().try_apps);
    let p = page.clone();
    page.try_row.connect_active_notify(move |row| {
        let on = row.is_active();
        if p.versions.borrow().try_apps == on {
            return;
        }
        p.versions.borrow_mut().try_apps = on;
        let s = p.versions.borrow().clone();
        if let Err(e) = gm_system::versions::write(&p.source.settings_path(), &s) {
            set_note(&p, &e, true);
        }
    });
}

pub fn trying(page: &AppsPage) -> bool {
    page.versions.borrow().try_apps
}

// ---- The trial launch (B) --------------------------------------------------

/// Whether, and how, the app was tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tried {
    Ran(u64),
    /// It ended by itself after this many seconds.
    Quit(u64),
    /// Skip, after this many seconds.
    Skipped(u64),
    Off,
    NothingToStart,
    /// It couldn't be built or started, in words.
    Couldnt(String),
}

impl Tried {
    pub fn ran(&self) -> bool {
        matches!(self, Tried::Ran(_) | Tried::Quit(5..) | Tried::Skipped(5..))
    }

    pub fn words(&self) -> String {
        match self {
            Tried::Ran(s) => format!(
                "The app ran for {s} {} on a hidden screen, in the sandbox.",
                if *s == 1 { "second" } else { "seconds" }
            ),
            Tried::Quit(s @ 0..5) => format!(
                "The app quit by itself after {s} {}, so its trial shows very little. Some apps can't run on the hidden screen.",
                if *s == 1 { "second" } else { "seconds" }
            ),
            Tried::Quit(s) => format!(
                "The app ran for {s} seconds on a hidden screen, in the sandbox, then quit by itself."
            ),
            Tried::Skipped(0) => "The app wasn't tried: skipped.".into(),
            Tried::Skipped(s) => format!(
                "The app ran for {s} {} on a hidden screen, in the sandbox, until you pressed Skip.",
                if *s == 1 { "second" } else { "seconds" }
            ),
            Tried::Off => {
                "The app wasn't tried: turned off in Library → When you install an app.".into()
            }
            Tried::NothingToStart => {
                "Gimbal couldn't tell what to start, so it didn't try the app.".into()
            }
            Tried::Couldnt(why) => format!("The app wasn't tried: {why}"),
        }
    }
}

thread_local! {
    /// The trial's dialog while it runs, for the tests.
    static TRIAL: RefCell<Option<adw::AlertDialog>> = const { RefCell::new(None) };
}

/// The trial's dialog, while one runs.
#[cfg_attr(not(test), allow(dead_code))]
pub fn current_trial() -> Option<adw::AlertDialog> {
    TRIAL.with(|t| t.borrow().clone())
}

/// The tests' stand-in for a trial: `trial-fake.json` in the fake folder.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FakeTrial {
    connections: Vec<Connection>,
    new_files: Vec<String>,
    ran: Vec<String>,
    looked_for: Vec<String>,
    quit: bool,
    /// How long the stand-in takes, so Skip can be pressed.
    millis: u64,
}

/// Runs `program` in `work`'s sandbox for a minute (or until Skip), with
/// its dialog. Off when the Library's switch is off.
pub async fn run_trial(
    page: &Rc<AppsPage>,
    work: &Work,
    program: Option<Vec<String>>,
    name: &str,
) -> (Tried, Option<TrialResult>) {
    if !trying(page) {
        return (Tried::Off, None);
    }
    let Some(program) = program else {
        return (Tried::NothingToStart, None);
    };
    let seconds = trial::SECONDS;
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Trying “{name}”"))
        .body("It runs for a minute on a hidden screen, in a sandbox, to see what it connects to and what it changes. Nothing on your computer changes.")
        .close_response("skip")
        .build();
    dialog.set_widget_name("trial-dialog");
    let bar = gtk::ProgressBar::builder().show_text(true).build();
    bar.set_text(Some(&format!("{seconds} seconds left")));
    dialog.set_extra_child(Some(&bar));
    dialog.add_response("skip", "Skip");
    let control: Rc<trial::Control> = Rc::default();
    {
        let control = control.clone();
        dialog.connect_response(None, move |_, r| {
            if r == "skip" {
                control.skip();
            }
        });
    }
    TRIAL.with(|t| t.replace(Some(dialog.clone())));
    present(page, &dialog);
    let started = std::time::Instant::now();
    let tick = {
        let bar = bar.clone();
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let gone = started.elapsed().as_secs().min(seconds);
            bar.set_fraction(gone as f64 / seconds as f64);
            bar.set_text(Some(&format!("{} seconds left", seconds - gone)));
            glib::ControlFlow::Continue
        })
    };
    let places = page.source.places();
    let result = match &page.source {
        Source::System => trial::launch(work, &places, &program, seconds, control.clone()).await,
        Source::Fake(dir) => {
            let fake: FakeTrial = std::fs::read_to_string(dir.join("trial-fake.json"))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let until = std::time::Instant::now() + Duration::from_millis(fake.millis);
            while std::time::Instant::now() < until && !control.was_skipped() {
                glib::timeout_future(Duration::from_millis(20)).await;
            }
            let _ = std::fs::write(dir.join("trial-started.txt"), program.join(" "));
            TrialResult {
                ran_for: if control.was_skipped() || fake.quit {
                    0
                } else {
                    seconds
                },
                skipped: control.was_skipped(),
                quit: fake.quit,
                connections: fake.connections,
                network: gm_core::sandbox::Network::Recorded,
                new_files: fake.new_files,
                ran: fake.ran,
                looked_for: fake.looked_for,
                picture: None,
                failed: None,
                no_screen: None,
            }
        }
    };
    tick.remove();
    TRIAL.with(|t| t.replace(None));
    dialog.force_close();
    let tried = if let Some(why) = &result.failed {
        Tried::Couldnt(why.clone())
    } else if result.quit {
        Tried::Quit(result.ran_for)
    } else if result.skipped {
        Tried::Skipped(result.ran_for)
    } else {
        Tried::Ran(result.ran_for)
    };
    (tried, Some(result))
}

// ---- The assistant's second look (D) --------------------------------------

/// The fixed result with the assistant's view added, when "Check what
/// installers do" is allowed; else the fixed result as it is. The note says
/// what happened when it isn't plain.
pub async fn second_look(
    page: &Rc<AppsPage>,
    input: &Input,
    fixed: Screened,
    kind_words: &str,
) -> (Screened, Option<String>) {
    let Some(agents) = page.source.agent_allowed(gm_core::agents::SCREEN_INSTALLS) else {
        return (fixed, None);
    };
    let settings = agents.assistant;
    let places = page.source.places();
    let home = places.home.display().to_string();
    let user = glib::user_name().to_string_lossy().into_owned();
    let lines = scr::record_lines(input, &home, &user);
    let message = asst::screen_message(kind_words, &input.name, &lines);
    let from = asst::sent_to(&settings);
    let dialog = adw::AlertDialog::builder()
        .heading("Checking what it did")
        .body(format!(
            "The assistant is reading the trial's record ({from})…"
        ))
        .build();
    dialog.set_widget_name("agent-screen-checking");
    dialog.set_extra_child(Some(&adw::Spinner::new()));
    dialog.add_response("skip", "Skip");
    dialog.set_close_response("skip");
    // Skip (or closing it) goes on with Gimbal's own check; a model that
    // is still loading can take minutes.
    let (skip_tx, skip) = async_channel::bounded::<()>(1);
    dialog.connect_response(None, move |_, _| {
        let _ = skip_tx.try_send(());
    });
    present(page, &dialog);
    let ask = async {
        match &page.source {
            Source::System => {
                let key = page.source.keyring().load(settings.provider).await;
                gm_system::assistant::ask_value(
                    &settings,
                    key.as_deref(),
                    &asst::screen_task(),
                    &message,
                    &places.cache,
                    false,
                )
                .await
            }
            Source::Fake(dir) => {
                let _ =
                    std::fs::write(dir.join("assistant-fake/last-screen-request.txt"), &message);
                std::fs::read_to_string(dir.join("assistant-fake/screen.json"))
                    .map_err(|e| e.to_string())
                    .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
            }
        }
    };
    let answer = first(ask, async {
        let _ = skip.recv().await;
        Err::<serde_json::Value, String>("skipped".into())
    })
    .await;
    let skipped = matches!(&answer, Err(e) if e == "skipped");
    dialog.force_close();
    match answer.and_then(|v| asst::screen_answer(&v)) {
        Ok(a) => {
            let (merged, dropped) = scr::merge(&fixed, &a, &lines, &from);
            let note = (dropped > 0).then(|| {
                format!(
                    "The assistant gave {dropped} {} Gimbal couldn't find in the record, so {} left out.",
                    if dropped == 1 { "reason" } else { "reasons" },
                    if dropped == 1 { "it was" } else { "they were" }
                )
            });
            (merged, note)
        }
        Err(_) if skipped => (
            fixed,
            Some("The assistant's look was skipped, so this is Gimbal's own check only.".into()),
        ),
        Err(_) => (
            fixed,
            Some("The assistant didn't answer, so this is Gimbal's own check only.".into()),
        ),
    }
}

// ---- What the review shows (E) --------------------------------------------

/// Everything the top of a review shows.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub kind: Kind,
    pub screened: Screened,
    pub connections: Vec<Connection>,
    pub picture: Option<PathBuf>,
    pub tried: Tried,
    /// Lines under the label: the network wasn't recorded, the assistant's
    /// note.
    pub notes: Vec<String>,
    /// The sites it came from, marked in the connections list.
    pub own_sites: Vec<String>,
}

impl Outcome {
    pub fn saved(&self, version: &str) -> scr::Saved {
        scr::Saved {
            screened: self.screened.clone(),
            hosts: scr::hosts_of(&self.connections),
            day: gm_system::sandbox::today(),
            version: version.to_string(),
            not_tried: !self.tried.ran(),
        }
    }
}

/// The screener for any install: Gimbal's checks, then the assistant's.
pub async fn judge(
    page: &Rc<AppsPage>,
    input: Input,
    tried: Tried,
    picture: Option<PathBuf>,
    mut notes: Vec<String>,
) -> Outcome {
    let known = scr::known_publishers(&page.source.index());
    let fixed = scr::check(&input, &known);
    let kind_words = match input.kind {
        Kind::Command => "install command",
        Kind::Folder => "a project folder's installer",
        Kind::Deb => ".deb package",
        Kind::AppImage => "AppImage",
        Kind::Tar => "tar app",
        Kind::Flake => "a project's own Nix recipe (flake)",
    };
    let (screened, note) = second_look(page, &input, fixed, kind_words).await;
    notes.extend(note);
    let own_sites = input
        .sources
        .iter()
        .filter_map(|u| scr::host_of(u))
        .map(|h| gm_core::netrec::site(&h))
        .collect();
    Outcome {
        kind: input.kind,
        screened,
        connections: input.connections.clone(),
        picture,
        tried,
        notes,
        own_sites,
    }
}

/// The screener for an install command's finished run (or a folder's):
/// the trial launch of what it made, then `judge`. The trial's
/// connections and files are added to the report, so the review lists them.
pub async fn screen_run(
    page: &Rc<AppsPage>,
    work: &Work,
    report: &mut gm_core::sandbox::Report,
    kind: Kind,
    name: &str,
) -> Outcome {
    let places = page.source.places();
    let program = if trying(page) {
        trial::what_to_start(work, &places, report)
    } else {
        None
    };
    let (tried, result) = run_trial(page, work, program, name).await;
    let mut input = Input::from_report(kind, name, &work.command, report);
    input.output = scr::tail(
        &std::fs::read_to_string(work.dir.join("output")).unwrap_or_default(),
        4000,
    );
    let mut notes = Vec::new();
    if kind == Kind::Folder {
        notes.push("This folder has changes that aren't published anywhere, so Gimbal can't update it. To update it, check it again.".into());
    }
    if let gm_core::sandbox::Network::NotRecorded(why) = &report.network {
        notes.push(why.clone());
    }
    let mut picture = None;
    if let Some(t) = result {
        input.add_trial(
            &t.connections,
            &t.ran,
            &t.new_files,
            &t.looked_for,
            matches!(t.network, gm_core::sandbox::Network::Recorded),
        );
        if let Some(why) = &t.no_screen {
            notes.push(why.clone());
        }
        picture = t.picture;
    }
    judge(page, input, tried, picture, notes).await
}

fn label_icon(label: Label) -> &'static str {
    match label {
        Label::Warning => "dialog-warning-symbolic",
        Label::Unknown => "dialog-information-symbolic",
        Label::Known => "emblem-default-symbolic",
    }
}

fn evidence_line(text: &str, monospace: bool) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(true)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    if monospace {
        l.add_css_class("monospace");
    }
    l
}

/// A closed row with the lines that show it inside.
fn evidence_row(title: &str, evidence: &[String]) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder()
        .title(title)
        .title_lines(0)
        .use_markup(false)
        .build();
    for e in evidence {
        row.add_row(&evidence_line(e, true));
    }
    row
}

/// The top of a review (Part E): the label and its line, the reasons with
/// their evidence, how the app was tried, what it connected to, and what
/// it showed.
pub fn section(page: &Rc<AppsPage>, o: &Outcome) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.set_widget_name("screen-section");
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let head = adw::ActionRow::builder()
        .title(o.screened.label.title())
        .subtitle(o.screened.line(o.tried.ran()))
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    head.set_widget_name("screen-label");
    let icon = gtk::Image::from_icon_name(label_icon(o.screened.label));
    if o.screened.label == Label::Warning {
        icon.add_css_class("error");
        head.add_css_class("error");
    }
    head.add_prefix(&icon);
    list.append(&head);
    for r in &o.screened.reasons {
        let row = evidence_row(&r.text, &r.evidence);
        row.set_widget_name("screen-reason");
        if r.by_assistant {
            row.set_subtitle("The assistant's reason");
        }
        list.append(&row);
    }
    // Neither changes the label: notices in sight, the rest closed.
    let (notices, info): (Vec<&scr::Note>, Vec<&scr::Note>) = o
        .screened
        .notes
        .iter()
        .partition(|n| n.level == scr::Level::Notice);
    for n in notices {
        let row = evidence_row(&n.text, &n.evidence);
        row.set_widget_name("screen-notice");
        row.add_prefix(&gtk::Image::from_icon_name("dialog-information-symbolic"));
        list.append(&row);
    }
    if !info.is_empty() {
        let row = evidence_row("Also checked", &[]);
        row.set_widget_name("screen-info");
        for n in info {
            let lines = std::iter::once(&n.text).chain(&n.evidence);
            for (i, l) in lines.enumerate() {
                row.add_row(&evidence_line(l, i > 0));
            }
        }
        list.append(&row);
    }
    b.append(&list);
    let tried = small(&o.tried.words(), "dim-label");
    tried.set_widget_name("screen-tried");
    b.append(&tried);
    if let Some(from) = &o.screened.assistant {
        let l = small(
            &format!("Also checked by the assistant: {from}."),
            "dim-label",
        );
        l.set_widget_name("agent-screen-note");
        b.append(&l);
    }
    for n in &o.notes {
        let l = small(n, "dim-label");
        l.set_widget_name("screen-note");
        b.append(&l);
    }

    // What it connected to (E2).
    let hosts = gtk::ListBox::new();
    hosts.add_css_class("boxed-list");
    hosts.set_selection_mode(gtk::SelectionMode::None);
    hosts.set_widget_name("screen-hosts");
    let mut any = false;
    for (phase, title) in [
        (Phase::Install, "During the install"),
        (Phase::Trial, "While the app ran"),
    ] {
        let these: Vec<&Connection> = o.connections.iter().filter(|c| c.phase == phase).collect();
        if these.is_empty() {
            continue;
        }
        any = true;
        let exp = adw::ExpanderRow::builder()
            .title(title)
            .subtitle(format!(
                "{} {}",
                these.len(),
                if these.len() == 1 { "host" } else { "hosts" }
            ))
            .expanded(these.len() <= 6)
            .build();
        for c in these {
            let host = if matches!(c.port, 443 | 80) {
                c.host.clone()
            } else {
                format!("{}:{}", c.host, c.port)
            };
            let mut sub = vec![format!(
                "{} {}",
                c.count,
                if c.count == 1 { "time" } else { "times" }
            )];
            if !c.programs.is_empty() {
                sub.push(format!("by {}", c.programs.join(", ")));
            }
            if !c.bare && o.own_sites.contains(&gm_core::netrec::site(&c.host)) {
                sub.push("where it came from".into());
            }
            if c.local {
                sub.push("on your own network".into());
            } else if c.bare {
                sub.push("no name looked up".into());
            }
            let row = adw::ActionRow::builder()
                .title(host)
                .subtitle(sub.join(" · "))
                .use_markup(false)
                .build();
            row.set_widget_name("screen-host");
            exp.add_row(&row);
        }
        hosts.append(&exp);
    }
    if any {
        b.append(&crate::sandbox_ui::heading_pub("What it connected to"));
        b.append(&hosts);
    }

    // What it showed (E3).
    if let Some(p) = &o.picture {
        b.append(&crate::sandbox_ui::heading_pub("What it showed"));
        let pic = gtk::Picture::for_filename(p);
        pic.set_can_shrink(true);
        pic.set_content_fit(gtk::ContentFit::Contain);
        pic.set_size_request(-1, 140);
        let button = gtk::Button::builder().child(&pic).build();
        button.add_css_class("flat");
        button.set_widget_name("screen-picture");
        button.set_tooltip_text(Some("Show it larger"));
        let path = p.clone();
        let pg = page.clone();
        button.connect_clicked(move |_| show_picture(&pg, &path));
        b.append(&button);
    }
    b
}

fn show_picture(page: &Rc<AppsPage>, path: &Path) {
    let d = adw::AlertDialog::builder()
        .heading("What it showed")
        .close_response("close")
        .prefer_wide_layout(true)
        .build();
    let pic = gtk::Picture::for_filename(path);
    pic.set_can_shrink(true);
    pic.set_size_request(640, 360);
    d.set_extra_child(Some(&pic));
    d.add_response("close", "Close");
    present(page, &d);
}

/// Install, after a second "Install anyway" when there were warning signs
/// (E4).
pub fn confirm_install(
    page: &Rc<AppsPage>,
    screened: Option<&Screened>,
    name: &str,
    then: impl Fn() + 'static,
    otherwise: impl Fn() + 'static,
) {
    if screened.is_none_or(|s| s.label != Label::Warning) {
        then();
        return;
    }
    let d = adw::AlertDialog::builder()
        .heading(format!("Install “{name}” anyway?"))
        .body("Gimbal saw things in its trial that malware does. Install it only if you trust where it came from.")
        .default_response("cancel")
        .close_response("cancel")
        .build();
    d.set_widget_name("screen-confirm");
    d.add_response("cancel", "Don't install");
    d.add_response("install", "Install anyway");
    d.set_response_appearance("install", adw::ResponseAppearance::Destructive);
    d.connect_response(None, move |_, r| {
        if r == "install" {
            then();
        } else {
            otherwise();
        }
    });
    present(page, &d);
}

/// Keeps an app's result (F1).
pub fn keep(page: &AppsPage, kind: Kind, id: &str, outcome: &Outcome, version: &str) {
    let path = gm_system::screened::path(&page.source.places().data);
    let _ = gm_system::screened::save(&path, &scr::key(kind, id), outcome.saved(version));
}

/// An app's kept result, for its page (F1).
pub fn kept(page: &AppsPage, kind: Kind, id: &str) -> Option<scr::Saved> {
    let path = gm_system::screened::path(&page.source.places().data);
    gm_system::screened::load(&path).remove(&scr::key(kind, id))
}

// ---- Imported files and flakes (B3, B4) -----------------------------------

/// The row shown while a file is checked.
pub fn checking_row(what: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.set_widget_name("screen-section");
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let row = adw::ActionRow::builder()
        .title("Checking it first")
        .subtitle(what)
        .subtitle_lines(0)
        .build();
    row.set_widget_name("screen-checking");
    row.add_prefix(&adw::Spinner::new());
    list.append(&row);
    b.append(&list);
    b
}

/// Puts a result where the checking row was.
pub fn fill(page: &Rc<AppsPage>, holder: &gtk::Box, o: &Outcome) {
    while let Some(c) = holder.first_child() {
        holder.remove(&c);
    }
    holder.append(&section(page, o));
}

/// Builds an imported `.deb` ("deb") or AppImage ("appimage") as the
/// person for its trial (B3). The tests' stand-in is `fake-built/` in the
/// fake folder.
pub async fn build_for_trial(
    page: &Rc<AppsPage>,
    kind: &str,
    file: &Path,
    file_name: &str,
    entry: serde_json::Value,
    cancel: &gio::Cancellable,
) -> Result<PathBuf, String> {
    match &page.source {
        Source::System => {
            gm_system::trial::build_import(kind, file, file_name, entry, cancel, |_| {}).await
        }
        Source::Fake(dir) => {
            let built = dir.join("fake-built");
            if built.is_dir() {
                Ok(built)
            } else {
                Err("it didn't build here".into())
            }
        }
    }
}

/// The trial of something already built (a .deb or AppImage built by
/// `build_for_trial`, a flake built by M49), then `judge`.
pub async fn screen_built(
    page: &Rc<AppsPage>,
    mut input: Input,
    built: Result<PathBuf, String>,
    name: &str,
) -> Outcome {
    let places = page.source.places();
    let mut notes = Vec::new();
    let (tried, result) = match built {
        Err(why) => (
            Tried::Couldnt(format!(
                "it didn't build here ({why}), so only the file was checked."
            )),
            None,
        ),
        Ok(out) => {
            let program = if trying(page) {
                gm_system::trial::program_of(&out)
            } else {
                None
            };
            match gm_system::sandbox::prepare(&places, "", gm_core::sandbox::Distro::ThisSystem) {
                Ok(work) => {
                    let mut r = run_trial(page, &work, program, name).await;
                    // The picture outlives the sandbox it was taken in.
                    if let Some(t) = &mut r.1 {
                        t.picture = t
                            .picture
                            .take()
                            .and_then(|p| keep_picture(&places.cache, &p));
                    }
                    gm_system::sandbox::discard(&places, &work);
                    r
                }
                Err(e) => (Tried::Couldnt(e), None),
            }
        }
    };
    let mut picture = None;
    if let Some(t) = result {
        input.add_trial(
            &t.connections,
            &t.ran,
            &t.new_files,
            &t.looked_for,
            matches!(t.network, gm_core::sandbox::Network::Recorded),
        );
        if let gm_core::sandbox::Network::NotRecorded(why) = &t.network {
            notes.push(why.clone());
        }
        if let Some(why) = &t.no_screen {
            notes.push(why.clone());
        }
        picture = t.picture;
    }
    judge(page, input, tried, picture, notes).await
}

/// Copies a trial's picture out of its sandbox, and clears the ones
/// earlier previews left.
fn keep_picture(cache: &Path, from: &Path) -> Option<PathBuf> {
    let dir = cache.join("screener");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let to = dir.join(format!("trial-{}.png", glib::monotonic_time()));
    std::fs::copy(from, &to).ok().map(|_| to)
}

/// Whichever future ends first; the other is no longer waited for.
async fn first<T>(a: impl Future<Output = T>, b: impl Future<Output = T>) -> T {
    let (mut a, mut b) = (std::pin::pin!(a), std::pin::pin!(b));
    std::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(v) = a.as_mut().poll(cx) {
            return std::task::Poll::Ready(v);
        }
        b.as_mut().poll(cx)
    })
    .await
}

/// GitHub's checksum of a downloaded release file, compared off the main
/// thread (C1).
pub async fn published(url: Option<String>, file: &Path) -> Option<bool> {
    gm_core::screen::release_api(url.as_deref()?)?;
    let file = file.to_path_buf();
    gio::spawn_blocking(move || gm_system::screened::github_published(url.as_deref(), &file))
        .await
        .ok()
        .flatten()
}
