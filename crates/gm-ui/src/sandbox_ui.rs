// SPDX-License-Identifier: GPL-3.0-or-later
//! The sandbox run of an install command, on the Apps tab
//! (gimbal-manager-prompts/SCOPE-APPS.md, P6b): the run with its output,
//! the review of what it did, Install (copying exactly the reviewed files),
//! and the "Installed by command" and "Found in your home folder" lists.
//! gm-system does the work; nothing here needs root.
//!
//! With `Source::Fake(dir)` the home folder is `dir/home`, and a run copies
//! `dir/sandbox-fixture` (gm-system's `fake_run`) instead of starting
//! bubblewrap.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gm_core::assistant::{self as asst, Action, Candidate, Lookup, Suggestion};
use gm_core::choices::{self as ch, Choice, Choices, Kind, Pick};
use gm_core::homeapps::HomeApp;
use gm_core::sandbox::{Distro, Ending, Report};
use gm_core::translate::{self, Translation};
use gm_system::sandbox::{self as sb, Control, Places, Work};

use crate::apps_page::{AppsPage, Source, present, set_note, small};

/// The run's dialog, for the handlers and the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub struct RunForm {
    pub dialog: adw::AlertDialog,
    pub log: gtk::TextBuffer,
    pub control: Rc<Control>,
    /// The installer's question and the ways to answer it (P6d A2): Yes and
    /// No for a yes/no question, a text field (or a hidden one for a
    /// secret) with Send otherwise, and Use the default always.
    pub question: gtk::Box,
    pub question_label: gtk::Label,
    pub yes: gtk::Button,
    pub no: gtk::Button,
    pub entry: gtk::Entry,
    pub password: gtk::PasswordEntry,
    pub send: gtk::Button,
    pub default: gtk::Button,
    /// "Stop the installer?", while it's open (M36).
    pub confirm: RefCell<Option<adw::AlertDialog>>,
}

impl RunForm {
    fn answer(&self, text: &str) {
        self.control.answer(text);
        self.entry.set_text("");
        self.password.set_text("");
        self.question.set_visible(false);
    }
}

/// Shows the question the installer waits on, or hides it (`None`).
fn show_question(form: &RunForm, q: Option<&gm_core::sandbox::Question>) {
    let Some(q) = q else {
        form.question.set_visible(false);
        return;
    };
    // A bare prompt (`>`) goes with the line above it.
    let text = if q.text.chars().count() <= 3 {
        let all = form
            .log
            .text(&form.log.start_iter(), &form.log.end_iter(), false);
        let before = all
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("");
        format!("{before}\n{}", q.text)
    } else {
        q.text.clone()
    };
    form.question_label
        .set_label(&format!("The installer asks:\n{}", text.trim()));
    let yes_no = q.yes_no.is_some();
    form.yes.set_visible(yes_no);
    form.no.set_visible(yes_no);
    form.entry.set_visible(!yes_no && !q.secret);
    form.password.set_visible(!yes_no && q.secret);
    form.send.set_visible(!yes_no);
    form.default.set_label(match q.yes_no {
        Some(Some(true)) => "Use the default (Yes)",
        Some(Some(false)) => "Use the default (No)",
        _ => "Use the default",
    });
    form.question.set_visible(true);
    if q.secret {
        form.password.grab_focus();
    } else if !yes_no {
        form.entry.grab_focus();
    }
}

/// The review of a finished run.
#[cfg_attr(not(test), allow(dead_code))]
pub struct ReviewForm {
    pub dialog: adw::AlertDialog,
    pub work: Work,
    pub report: Report,
    /// "Name in the Library" (M47), filled with the app's name; empty
    /// turns Install off.
    pub name_row: adw::EntryRow,
    /// A folder of its own (M51 E), or the home folder.
    pub own_folder: adw::SwitchRow,
    /// Tools it brought along: the package, and whether to install it for
    /// the person too.
    pub tools: Vec<(String, gtk::CheckButton)>,
    /// One per `report.shell`.
    pub shell: Vec<gtk::CheckButton>,
    pub distro: adw::ComboRow,
    /// The recorded system lines, sorted out (P6c1).
    pub translation: Translation,
    /// The recipes it calls for: id, name, and whether to set it up.
    pub recipes: Vec<(String, String, gtk::CheckButton)>,
    /// The translated `apt-get install` packages (P6c2), when there are
    /// any, and whether to install them.
    pub packages: Option<gtk::CheckButton>,
    /// The assistant (P6c3): its button when it's turned on, the status
    /// line, and its checked suggestions.
    pub ask: Option<gtk::Button>,
    pub ask_status: gtk::Label,
    pub suggestion_list: gtk::ListBox,
    pub suggestions: RefCell<Vec<Picked>>,
    /// The lines the user's saved choices settle (P6c3c), each with
    /// whether to use it this time.
    pub saved: Vec<(Choice, gtk::CheckButton)>,
    /// The lines nothing settles yet, each with Choose… (P6c3c, C5).
    pub unsettled: Vec<Unsettled>,
    /// M48 C1: the Gimbal OS packages the run had on its PATH ("Try again
    /// with …" or the assistant's), each with whether to keep it.
    pub needed: Vec<(String, gtk::CheckButton)>,
    /// M50: the screener's result, shown at the top.
    pub screen: Option<crate::screen_ui::Outcome>,
}

/// A line under "What Gimbal can't do yet", and what the user chose for it.
#[cfg_attr(not(test), allow(dead_code))]
pub struct Unsettled {
    pub line: String,
    pub row: adw::ActionRow,
    pub button: gtk::Button,
    /// Shown once something is chosen: whether to use it.
    pub check: gtk::CheckButton,
    pub picks: RefCell<Vec<Pick>>,
}

impl Unsettled {
    fn chosen(&self) -> bool {
        self.check.is_active() && !self.picks.borrow().is_empty()
    }
}

/// One of the assistant's suggestions, after Gimbal checked it.
#[cfg_attr(not(test), allow(dead_code))]
pub struct Picked {
    pub suggestion: Suggestion,
    /// Set for recipes and packages that passed the check.
    pub check: Option<gtk::CheckButton>,
    /// What Gimbal found, in plain words.
    pub note: String,
}

impl ReviewForm {
    fn picked(&self, action: Action) -> Vec<String> {
        self.suggestions
            .borrow()
            .iter()
            .filter(|p| p.suggestion.action == action)
            .filter(|p| p.check.as_ref().is_some_and(|c| c.is_active()))
            .map(|p| p.suggestion.value.clone())
            .collect()
    }

    /// The lines settled with something ticked, as choices to save: saved
    /// ones used again, ones chosen now, and the assistant's ticked
    /// recipes, packages and libraries (C1).
    fn choices(&self, link: &str) -> Vec<Choice> {
        let today = sb::today();
        let mut out: Vec<Choice> = Vec::new();
        let mut add = |line: &str, picks: Vec<Pick>, saved: &str| {
            if picks.is_empty() {
                return;
            }
            match out.iter_mut().find(|c| c.line == line) {
                Some(c) => {
                    for p in picks {
                        if !c.picks.contains(&p) {
                            c.picks.push(p);
                        }
                    }
                }
                None => out.push(Choice {
                    line: line.to_string(),
                    picks,
                    from: link.to_string(),
                    saved: saved.to_string(),
                }),
            }
        };
        for (c, check) in &self.saved {
            if check.is_active() {
                add(&c.line, c.picks.clone(), &c.saved);
            }
        }
        for u in self.unsettled.iter().filter(|u| u.chosen()) {
            add(&u.line, u.picks.borrow().clone(), &today);
        }
        for p in self.suggestions.borrow().iter() {
            // Only lines this run recorded and nothing settles.
            if !p.check.as_ref().is_some_and(|c| c.is_active())
                || !self.unsettled.iter().any(|u| u.line == p.suggestion.line)
            {
                continue;
            }
            let kind = match p.suggestion.action {
                Action::Package => Kind::Package,
                Action::Library => Kind::Library,
                Action::Recipe => Kind::Recipe,
                Action::NotNeeded | Action::Unsupported => continue,
            };
            add(
                &p.suggestion.line,
                vec![Pick::new(kind, &p.suggestion.value)],
                &today,
            );
        }
        out
    }

    /// Whether Install has something to do.
    /// Whether Install has something to do, and a name to record it under.
    fn any(&self) -> bool {
        !self.name().is_empty() && self.something()
    }

    /// The name typed in the review (M47).
    pub fn name(&self) -> String {
        self.name_row.text().trim().to_string()
    }

    fn something(&self) -> bool {
        self.report.installs_anything()
            || self.recipes.iter().any(|(_, _, c)| c.is_active())
            || self.packages.as_ref().is_some_and(|c| c.is_active())
            || self.saved.iter().any(|(_, c)| c.is_active())
            || self.unsettled.iter().any(Unsettled::chosen)
            || self.needed.iter().any(|(_, c)| c.is_active())
            || self
                .suggestions
                .borrow()
                .iter()
                .any(|p| p.check.as_ref().is_some_and(|c| c.is_active()))
    }
}

impl Source {
    pub fn places(&self) -> Places {
        match self {
            Source::System => Places::user(),
            Source::Fake(dir) => Places {
                home: dir.join("home"),
                data: dir.join("data"),
                cache: dir.join("cache"),
            },
        }
    }
}

/// "Round 2: with glslang and rustup from Gimbal OS's software." for a
/// run after "Try again with …" (M48 B3); empty for a first run.
pub fn round_words(work: &Work) -> String {
    if work.round <= 1 || work.extra_packages.is_empty() {
        return String::new();
    }
    format!(
        "\n\nRound {}: with {} from Gimbal OS's software.",
        work.round,
        gm_core::wanted::and_list(&work.extra_packages)
    )
}

/// Starts a sandbox run of `command`, showing it the given Linux.
pub fn start(page: &Rc<AppsPage>, command: &str, distro: Distro) {
    start_with(page, command, distro, Extra::default());
}

/// Gimbal OS packages a run gets on its PATH (M42 C3, M48 B2): their
/// `bin` folders, their names, and which try this is.
#[derive(Debug, Clone, PartialEq)]
pub struct Extra {
    pub path: Vec<std::path::PathBuf>,
    pub packages: Vec<String>,
    pub round: u32,
}

impl Default for Extra {
    fn default() -> Self {
        Extra {
            path: Vec::new(),
            packages: Vec::new(),
            round: 1,
        }
    }
}

impl Extra {
    /// What an earlier run had, for running it again as it was (M48 B3:
    /// each new run keeps the earlier runs' additions).
    pub fn of(work: &Work) -> Extra {
        Extra {
            path: work.extra_path.clone(),
            packages: work.extra_packages.clone(),
            round: work.round,
        }
    }

    /// The next round: this run's additions and `packages` with their
    /// `bins`, each once.
    pub fn next(work: &Work, packages: &[String], bins: &[std::path::PathBuf]) -> Extra {
        let mut e = Extra::of(work);
        for p in packages {
            if !e.packages.contains(p) {
                e.packages.push(p.clone());
            }
        }
        for b in bins {
            if !e.path.contains(b) {
                e.path.push(b.clone());
            }
        }
        e.round = work.round + 1;
        e
    }
}

/// `start`, with Gimbal OS packages on the run's PATH (the assistant's
/// "Add software for this run", M42 C3; "Try again with …", M48 B2).
pub fn start_with(page: &Rc<AppsPage>, command: &str, distro: Distro, extra: Extra) {
    set_note(page, "", false);
    let places = page.source.places();
    let mut work = match sb::prepare(&places, command, distro) {
        Ok(w) => w,
        Err(e) => return set_note(page, &e, true),
    };
    work.extra_path = extra.path;
    work.extra_packages = extra.packages;
    work.round = extra.round.max(1);
    // M50 G2: an unpublished project folder's copy, where its command
    // expects it.
    let folder = page.from_folder.borrow().clone();
    if let Some((src, cmd)) = folder
        && cmd == command
    {
        let rel = gm_system::project_folder::place_in_home(&src, &places.home);
        if let Err(e) = sb::copy_into_home(&work, &src, &rel) {
            sb::discard(&places, &work);
            return set_note(page, &e, true);
        }
    }
    let heading = match page.command_app.borrow().as_deref() {
        Some(app) => format!("Trying {app}'s installer in a sandbox"),
        None => "Trying the installer in a sandbox".to_string(),
    };
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(format!(
            "{}It runs in a throwaway home folder, with the rest of the system read-only and a fake sudo. Nothing on your computer changes yet. It can use the internet.{}{}",
            match crate::apps_page::command_way(command) {
                "" => String::new(),
                way => format!("{way} "),
            },
            if distro == Distro::ThisSystem {
                String::new()
            } else {
                format!("\n\nThe script is told this is {}.", distro.label())
            },
            round_words(&work)
        ))
        .close_response("stop")
        .prefer_wide_layout(true)
        .build();
    let bar = gtk::ProgressBar::new();
    let log = gtk::TextBuffer::new(None);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(&bar);
    content.append(&output_view(&log, false));
    // The installer's question (P6d A2), hidden until it asks one.
    let question = gtk::Box::new(gtk::Orientation::Vertical, 6);
    question.set_visible(false);
    question.set_widget_name("installer-question");
    let question_label = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .selectable(true)
        .build();
    question_label.add_css_class("heading");
    question.append(&question_label);
    let entry = gtk::Entry::builder()
        .placeholder_text("Your answer")
        .hexpand(true)
        .build();
    let password = gtk::PasswordEntry::builder()
        .placeholder_text("Your answer (not shown or saved)")
        .show_peek_icon(true)
        .hexpand(true)
        .build();
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let yes = gtk::Button::with_label("Yes");
    yes.add_css_class("suggested-action");
    let no = gtk::Button::with_label("No");
    let send = gtk::Button::with_label("Send");
    send.add_css_class("suggested-action");
    let default = gtk::Button::with_label("Use the default");
    for w in [entry.upcast_ref::<gtk::Widget>(), password.upcast_ref()] {
        buttons.append(w);
    }
    for b in [&yes, &no, &send, &default] {
        buttons.append(b);
    }
    question.append(&buttons);
    question.append(&small(
        "The installer is waiting for an answer. It goes only to the installer in the sandbox.",
        "dim-label",
    ));
    content.append(&question);
    dialog.set_extra_child(Some(&content));
    dialog.add_response("stop", "Stop");
    dialog.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
    let control: Rc<Control> = Rc::default();
    let form = Rc::new(RunForm {
        dialog: dialog.clone(),
        log: log.clone(),
        control: control.clone(),
        question,
        question_label,
        yes,
        no,
        entry,
        password,
        send,
        default,
        confirm: RefCell::default(),
    });
    {
        let f = Rc::downgrade(&form);
        control.on_question(move |q| {
            if let Some(f) = f.upgrade() {
                show_question(&f, q);
            }
        });
        let wire = |b: &gtk::Button, what: fn(&RunForm) -> String| {
            let f = Rc::downgrade(&form);
            b.connect_clicked(move |_| {
                if let Some(f) = f.upgrade() {
                    let text = what(&f);
                    f.answer(&text);
                }
            });
        };
        wire(&form.yes, |_| "y".into());
        wire(&form.no, |_| "n".into());
        wire(&form.default, |_| String::new());
        wire(&form.send, |f| {
            if f.password.is_visible() {
                f.password.text().to_string()
            } else {
                f.entry.text().to_string()
            }
        });
        let f = Rc::downgrade(&form);
        form.entry.connect_activate(move |e| {
            if let Some(f) = f.upgrade() {
                let text = e.text().to_string();
                f.answer(&text);
            }
        });
        let f = Rc::downgrade(&form);
        form.password.connect_activate(move |e| {
            if let Some(f) = f.upgrade() {
                let text = e.text().to_string();
                f.answer(&text);
            }
        });
    }
    // Stop (or Escape) asks first, so it isn't a dead end (M36).
    {
        let f = Rc::downgrade(&form);
        let p = Rc::downgrade(page);
        dialog.connect_response(None, move |_, response| {
            // The run's end closes this dialog with its close response
            // ("stop") too: by then it's no longer the page's run.
            if response == "stop"
                && let (Some(f), Some(p)) = (f.upgrade(), p.upgrade())
                && p.run.borrow().as_ref().is_some_and(|r| Rc::ptr_eq(r, &f))
            {
                confirm_stop(&p, &f);
            }
        });
    }
    page.run.replace(Some(form.clone()));
    let pulse = glib::timeout_add_local(Duration::from_millis(150), move || {
        bar.pulse();
        glib::ControlFlow::Continue
    });
    present(page, &dialog);

    let p = page.clone();
    glib::spawn_future_local(async move {
        // M51 E8: an app with a folder of its own is updated in a copy of
        // it, so its installer finds itself installed.
        let (pl, w) = (places.clone(), work.clone());
        match gio::spawn_blocking(move || sb::seed_from_locker(&pl, &w)).await {
            Ok(Ok(true)) => append(&form.log, "Working on a copy of the app's folder."),
            Ok(Err(e)) => append(&form.log, &format!("Starting from an empty folder: {e}")),
            _ => {}
        }
        let l = form.log.clone();
        let on_line = move |line: &str| append(&l, line);
        let result = match &p.source {
            Source::System => sb::run(&work, &places, control.clone(), on_line).await,
            Source::Fake(dir) => fake(&work, &dir.join("sandbox-fixture"), &control, on_line).await,
        };
        pulse.remove();
        // Between this dialog and the next (reading what it did can take a
        // minute): the welcome waits (M36).
        p.busy.set(true);
        p.run.replace(None);
        if let Some(c) = form.confirm.take() {
            c.force_close();
        }
        form.dialog.force_close();
        p.last_sandbox_ending
            .set(result.as_ref().ok().map(|(ending, _)| *ending));
        // Every run's output is kept, so a failure can be looked into later
        // (Kyle's laptop, Dec 9: Hermes failed and nothing was left to read).
        let saved = save_log(&p, &work, &result);
        p.last_sandbox_log.replace(saved.clone());
        p.last_work.replace(Some(work.clone()));
        // M42 B1, B2: before the sandbox goes, a run that didn't finish
        // keeps its installer's own logs beside the saved one.
        p.last_failed.replace(match &result {
            Ok((ending, output)) if *ending != Ending::Finished => {
                Some(failed_run(&places, &work, saved.as_deref(), output))
            }
            _ => None,
        });
        let saved_line = saved
            .as_ref()
            .map(|path| format!(" Its output is saved in {}.", path.display()))
            .unwrap_or_default();
        match result {
            Ok((ending, output)) => {
                let w = work.clone();
                let pl = places.clone();
                let report = gio::spawn_blocking(move || {
                    let _ = std::fs::write(w.dir.join("output"), &output);
                    sb::collect(&w, &pl, ending, &output)
                })
                .await;
                match report {
                    Ok(mut report) => {
                        report.answers = control.answers();
                        // M50: a finished run's app is tried and judged
                        // before its review; an unfinished one is never
                        // installed, so it isn't.
                        let screen = if report.ending == Ending::Finished {
                            let name = p.command_app.borrow().clone().unwrap_or_else(|| {
                                gm_core::sandbox::app_name(
                                    &report,
                                    &work.command,
                                    &sb::menu_names(&work, &report),
                                )
                            });
                            let kind = if p
                                .from_folder
                                .borrow()
                                .as_ref()
                                .is_some_and(|(_, c)| *c == work.command)
                            {
                                gm_core::screen::Kind::Folder
                            } else {
                                gm_core::screen::Kind::Command
                            };
                            Some(
                                crate::screen_ui::screen_run(&p, &work, &mut report, kind, &name)
                                    .await,
                            )
                        } else {
                            None
                        };
                        let saved = check_saved(&p, &report.system_lines).await;
                        p.busy.set(false);
                        show_review(&p, work, report, saved, screen)
                    }
                    Err(_) => {
                        p.busy.set(false);
                        sb::discard(&places, &work);
                        set_note(&p, "Reading what the installer did failed.", true);
                    }
                }
            }
            Err(e) => {
                p.busy.set(false);
                sb::discard(&places, &work);
                set_note(&p, &format!("{e}{saved_line}"), true);
            }
        }
    });
}

/// "Stop the installer?" over the run (M36): Keep going brings the run
/// back; Stop stops it, and the run's end shows what to do next.
fn confirm_stop(page: &Rc<AppsPage>, form: &Rc<RunForm>) {
    let confirm = adw::AlertDialog::builder()
        .heading("Stop the installer?")
        .body("Nothing has been installed yet, and you can try again later.")
        .default_response("keep")
        .close_response("keep")
        .build();
    confirm.add_response("keep", "Keep going");
    confirm.add_response("stop", "Stop");
    confirm.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
    let f = Rc::downgrade(form);
    let p = Rc::downgrade(page);
    confirm.connect_response(None, move |_, response| {
        let (Some(f), Some(p)) = (f.upgrade(), p.upgrade()) else {
            return;
        };
        f.confirm.replace(None);
        if response == "stop" {
            f.control.stop();
        } else if p.run.borrow().is_some() {
            present(&p, &f.dialog);
        }
    });
    form.confirm.replace(Some(confirm.clone()));
    present(page, &confirm);
}

/// What Gimbal kept of a run that didn't finish (M42 Part B).
#[derive(Debug, Clone, Default)]
pub struct FailedRun {
    /// The installer's own log files, saved beside the run's log.
    pub kept: Vec<std::path::PathBuf>,
    /// The line that says what went wrong, when one was found.
    pub error: Option<String>,
    /// Up to 200 lines around it, the home folder written as `~` (what
    /// the assistant is sent, C2).
    pub log: String,
}

/// Keeps a failed run's own logs in a folder named like its saved log
/// (`hermes-agent-20261213-091203/`) and finds the failed line, in them
/// first, then in what it printed.
fn failed_run(
    places: &Places,
    work: &Work,
    saved: Option<&std::path::Path>,
    output: &str,
) -> FailedRun {
    let kept = match saved {
        Some(log) => sb::keep_logs(work, places, &log.with_extension("")),
        None => Vec::new(),
    };
    let output = gm_core::failed_run::tidy(output, &places.home.to_string_lossy(), false);
    let texts: Vec<&str> = kept
        .iter()
        .map(|(_, t)| t.as_str())
        .chain([output.as_str()])
        .collect();
    let error = gm_core::failed_run::error_line(texts.iter().copied());
    let log = gm_core::failed_run::context(texts.iter().copied(), error.as_deref(), 200);
    FailedRun {
        kept: kept.into_iter().map(|(p, _)| p).collect(),
        error,
        log,
    }
}

/// Save a sandbox run's output: the command, how it ended and everything
/// it printed, in `$XDG_STATE_HOME/gimbal-manager/sandbox/` (the tests' own
/// folder under `Source::Fake`). `None` (logged) when it can't be written.
fn save_log(
    page: &Rc<AppsPage>,
    work: &Work,
    result: &Result<(Ending, String), String>,
) -> Option<std::path::PathBuf> {
    let folder = match &page.source {
        Source::System => glib::user_state_dir()
            .join("gimbal-manager")
            .join("sandbox"),
        Source::Fake(dir) => dir.join("sandbox-logs"),
    };
    let app = page.command_app.borrow().clone();
    let name = gm_core::sandbox::log_name(
        app.as_deref(),
        &glib::DateTime::now_local()
            .and_then(|now| now.format("%Y%m%d-%H%M%S"))
            .map(|text| text.to_string())
            .unwrap_or_default(),
    );
    let (ending, output) = match result {
        Ok((ending, output)) => (format!("{ending:?}"), output.as_str()),
        Err(error) => (format!("didn't run: {error}"), ""),
    };
    let text = format!(
        "Command: {}\nApp: {}\nEnded: {ending}\n\n{output}",
        work.command,
        app.as_deref().unwrap_or("(not known)")
    );
    let path = folder.join(name);
    match std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, text)) {
        Ok(()) => Some(path),
        Err(error) => {
            eprintln!("gimbal-manager: the sandbox log couldn't be saved: {error}");
            None
        }
    }
}

async fn fake(
    work: &Work,
    fixture: &std::path::Path,
    control: &Control,
    mut on_line: impl FnMut(&str),
) -> Result<(Ending, String), String> {
    on_line("Downloading the installer...");
    glib::timeout_future(Duration::from_millis(20)).await;
    // `question`: one question the stand-in installer asks, waiting for the
    // answer like a real one.
    if let Ok(text) = std::fs::read_to_string(fixture.join("question"))
        && let Some(q) = gm_core::sandbox::question(&text)
    {
        on_line("Checking...");
        control.ask(q);
        while control.question().is_some() && !control.was_stopped() {
            glib::timeout_future(Duration::from_millis(20)).await;
        }
    }
    let output = sb::fake_run(work, fixture)?;
    for line in output.lines() {
        on_line(line);
    }
    // `ending`: how the stand-in run ends (`stopped`, `timed-out`,
    // `failed CODE`; M36). Stop during its question stops it too.
    let ending = match std::fs::read_to_string(fixture.join("ending"))
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .as_slice()
    {
        _ if control.was_stopped() => Ending::Stopped,
        ["stopped"] => Ending::Stopped,
        ["timed-out"] => Ending::TimedOut,
        ["failed", code] => Ending::Failed(code.parse().unwrap_or(1)),
        _ => Ending::Finished,
    };
    Ok((ending, output))
}

fn append(log: &gtk::TextBuffer, line: &str) {
    let mut end = log.end_iter();
    log.insert(&mut end, line);
    log.insert(&mut end, "\n");
    // Keep the view to the last few thousand lines.
    if log.line_count() > 4000 {
        let mut start = log.start_iter();
        let mut cut = log.iter_at_line(1000).unwrap_or(log.end_iter());
        log.delete(&mut start, &mut cut);
    }
}

fn output_view(buffer: &gtk::TextBuffer, wrap_in_expander: bool) -> gtk::Widget {
    let view = gtk::TextView::builder()
        .buffer(buffer)
        .editable(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&view)
        .min_content_height(160)
        .build();
    // Follow the output as it comes.
    let adj = scroller.vadjustment();
    buffer.connect_changed(move |_| {
        let a = adj.clone();
        glib::idle_add_local_once(move || a.set_value(a.upper()));
    });
    if wrap_in_expander {
        gtk::Expander::builder()
            .label("Details")
            .child(&scroller)
            .build()
            .upcast()
    } else {
        scroller.upcast()
    }
}

fn heading(text: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .margin_top(6)
        .build();
    l.add_css_class("heading");
    l
}

fn boxed() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list
}

fn row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build()
}

fn mono(text: &str, css: &str) -> gtk::Label {
    let l = small(text, css);
    l.add_css_class("monospace");
    l.set_selectable(true);
    l
}

/// Whether the script seems to want another Linux.
/// The review: what the run did, what Install copies, and what Gimbal
/// can't do yet.
pub fn show_review(
    page: &Rc<AppsPage>,
    work: Work,
    report: Report,
    saved: SavedCheck,
    screen: Option<crate::screen_ui::Outcome>,
) {
    // The Store's name when the run came from a Store page, else the
    // project's (M47).
    let name = page.command_app.borrow().clone().unwrap_or_else(|| {
        gm_core::sandbox::app_name(&report, &work.command, &sb::menu_names(&work, &report))
    });
    // An unfinished run is never installed: only Don't install and Try
    // again (Kyle, M36).
    if report.ending != Ending::Finished {
        return show_unfinished(page, work, report, &name);
    }
    let places = page.source.places();
    let index = page.source.index();
    let own = index.recipe_for_command(&work.command).map(|(id, _)| id);
    let translation = translate::translate_with(&report.system_lines, &index, &saved.usable, own);
    let saved_lines: Vec<Choice> = translation
        .saved()
        .iter()
        .map(|(_, c)| (*c).clone())
        .collect();
    let recipe_ids = translation.recipes();
    let recipe_names: Vec<String> = recipe_ids
        .iter()
        .map(|id| index.recipes.get(id).map_or(id.clone(), |r| r.name.clone()))
        .collect();
    let debs = translation.debs();
    let installs = report.installs_anything()
        || !recipe_ids.is_empty()
        || !debs.is_empty()
        || !saved_lines.is_empty()
        || !work.extra_packages.is_empty();
    let saved_packages = saved_lines
        .iter()
        .flat_map(|c| &c.picks)
        .any(|p| p.action != Kind::Recipe);
    // The heading's verb when it names the app; it follows the name row.
    let verb = if report.installs_anything()
        || !debs.is_empty()
        || saved_packages
        || !work.extra_packages.is_empty()
    {
        Some("Install")
    } else if !recipe_ids.is_empty() {
        None
    } else if !saved_lines.is_empty() {
        Some("Set up")
    } else {
        None
    };
    let dialog = adw::AlertDialog::builder()
        .heading(match verb {
            Some(v) => format!("{v} “{name}”?"),
            None if !recipe_ids.is_empty() => format!("Set up {}?", recipe_names.join(" and ")),
            None => "The installer didn't install anything here".to_string(),
        })
        .body("The installer finished in the sandbox.")
        .default_response(if installs { "install" } else { "cancel" })
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    // M50 E: the screener's label, reasons, hosts and picture, first.
    if let Some(o) = &screen {
        content.append(&crate::screen_ui::section(page, o));
    }

    // M51 E: a folder of its own, or the home folder for the person's own
    // tools and what was copied there before.
    let updates = sb::earlier_locker(&places, &work.command).is_some();
    let copied = !updates && sb::earlier_copy(&places, &work.command, &report);
    let reason = gm_core::lockers::home_reason(&report, &name);
    let own_folder = adw::SwitchRow::builder()
        .title("Keep it in a folder of its own")
        .subtitle(match (&reason, copied) {
            (_, true) => "It's in your home folder already, so it's updated there.".to_string(),
            (Some(why), _) => format!("Off, because {why}"),
            _ => "It sees that folder as your home, with your Documents and Downloads but none of your passwords or keys, and Remove deletes all of it. Off copies it into your home folder instead.".to_string(),
        })
        .subtitle_lines(0)
        .use_markup(false)
        .active(updates || !copied && reason.is_none())
        .sensitive(!updates && !copied)
        .build();
    own_folder.set_widget_name("review-own-folder");

    // M47: the name it's listed under, which the person can change.
    let name_row = adw::EntryRow::builder()
        .title("Name in the Library")
        .text(&name)
        .build();
    name_row.set_widget_name("review-name");
    if installs && verb.is_some() {
        let list = boxed();
        list.append(&name_row);
        if report.installs_anything() {
            list.append(&own_folder);
        }
        content.append(&list);
    }

    if installs || !report.commands.is_empty() || !report.groups.is_empty() {
        content.append(&heading("What it installs"));
        let list = boxed();
        let (commands, more) = report.shown_commands();
        for c in commands {
            list.append(&row(
                &format!("Command: {}", c.name),
                &format!("~/{}", c.path),
            ));
        }
        if more > 0 {
            list.append(&row(
                &format!(
                    "And {more} more {} inside its folders",
                    if more == 1 { "program" } else { "programs" }
                ),
                "Its own helpers; you don't run these yourself.",
            ));
        }
        for m in &report.menu_entries {
            list.append(&row("Menu entry", &format!("~/{m}")));
        }
        for g in &report.groups {
            list.append(&row(
                &format!("~/{}", g.folder),
                &format!(
                    "{} {} · {}",
                    g.files,
                    if g.files == 1 { "file" } else { "files" },
                    gm_core::sandbox::human_size(g.bytes)
                ),
            ));
        }
        if list.first_child().is_some() {
            content.append(&list);
        }
    }
    if report.temporary > 0 {
        content.append(&small(
            &format!(
                "It also left {} temporary {} in ~/.cache, which aren't copied.",
                report.temporary,
                if report.temporary == 1 {
                    "file"
                } else {
                    "files"
                }
            ),
            "dim-label",
        ));
    }
    // Only what's copied into the home touches it.
    let home_only = gtk::Box::new(gtk::Orientation::Vertical, 8);
    own_folder
        .bind_property("active", &home_only, "visible")
        .invert_boolean()
        .sync_create()
        .build();
    if !report.replaces.is_empty() {
        let list: Vec<String> = report.replaces.iter().map(|p| format!("~/{p}")).collect();
        content.append(&small(
            &format!(
                "Install replaces {} you already have: {}",
                if list.len() == 1 { "a file" } else { "files" },
                list.join(", ")
            ),
            "warning",
        ));
    }

    let shell = shell_section(&home_only, &places, &report, &name);
    content.append(&home_only);

    // M51 E5: tools it brought along stay with it; the person can have
    // them too.
    let mut tools = Vec::new();
    let brought = gm_core::lockers::brought_along(&report, &name);
    if !brought.is_empty() {
        let part = gtk::Box::new(gtk::Orientation::Vertical, 8);
        own_folder
            .bind_property("active", &part, "visible")
            .sync_create()
            .build();
        part.append(&heading("Tools it brought along"));
        let list = boxed();
        for (tool, attr) in brought {
            let check = gtk::CheckButton::new();
            let r = row(
                &format!("Install {tool} for me too"),
                &format!(
                    "{name} keeps its own copy either way. Tick this to use {tool} in your terminal, from Gimbal OS's software."
                ),
            );
            check.set_widget_name(&format!("review-tool-{tool}"));
            r.add_prefix(&check);
            r.set_activatable_widget(Some(&check));
            list.append(&r);
            tools.push((attr.to_string(), check));
        }
        part.append(&list);
        content.append(&part);
    }

    // What was answered during the run (P6d A3). Install copies this run's
    // results; nothing is asked again.
    if !report.answers.is_empty() {
        content.append(&heading("Your answers to the installer"));
        let list = boxed();
        for a in &report.answers {
            let r = row(&a.question, &format!("You answered: {}", a.shown()));
            r.set_widget_name("installer-answer");
            list.append(&r);
        }
        content.append(&list);
    }

    if !report.downloads.is_empty() {
        content.append(&heading("What it downloaded"));
        let list = boxed();
        for d in &report.downloads {
            list.append(&row(&d.url, &saved_where(&d.to)));
        }
        content.append(&list);
    }

    // The system lines, sorted out: Gimbal's recipes first, then the
    // packages Gimbal translates.
    let mut recipes = Vec::new();
    let mut packages = None;
    let mut saved_rows = Vec::new();
    if !recipe_ids.is_empty() || !debs.is_empty() || !saved_lines.is_empty() {
        content.append(&heading("Changes to the system"));
        let list = boxed();
        for (id, rname) in recipe_ids.iter().zip(&recipe_names) {
            let check = gtk::CheckButton::new();
            check.set_active(true);
            let changes = index
                .recipes
                .get(id)
                .map(|r| r.changes.join(" · "))
                .unwrap_or_default();
            let r = row(&format!("{rname} · Gimbal recipe"), &changes);
            r.add_prefix(&check);
            r.set_activatable_widget(Some(&check));
            list.append(&r);
            recipes.push((id.clone(), rname.clone(), check));
        }
        if !debs.is_empty() {
            let check = gtk::CheckButton::new();
            check.set_active(true);
            let r = row("Packages from Gimbal OS", &packages_line(&debs, &index));
            r.add_prefix(&check);
            r.set_activatable_widget(Some(&check));
            list.append(&r);
            packages = Some(check);
        }
        // The user's own choices (P6c3c, C3), after Gimbal's.
        for c in &saved_lines {
            let check = gtk::CheckButton::new();
            check.set_active(true);
            let when = if c.saved.is_empty() {
                String::new()
            } else {
                format!("\nChosen {}", c.saved)
            };
            let r = row(
                &format!("Your choice: {}", ch::describe(&c.picks)),
                &format!("{}{when}", c.line),
            );
            r.set_widget_name("saved-choice");
            r.add_prefix(&check);
            r.set_activatable_widget(Some(&check));
            list.append(&r);
            saved_rows.push((c.clone(), check));
        }
        content.append(&list);
        content.append(&small(
            "Gimbal sets these up with Gimbal OS settings instead of the lines below, which the script wrote for Debian or Ubuntu. Your password is asked for, and Remove undoes them.",
            "dim-label",
        ));
        let mut replaced: Vec<&str> = recipe_ids
            .iter()
            .flat_map(|id| translation.covered_by(id))
            .collect();
        for l in translation
            .package_lines()
            .into_iter()
            .chain(translation.saved().into_iter().map(|(l, _)| l))
        {
            if !replaced.contains(&l) {
                replaced.push(l);
            }
        }
        content.append(
            &gtk::Expander::builder()
                .label(format!(
                    "The script's {} {} these replace",
                    replaced.len(),
                    if replaced.len() == 1 { "line" } else { "lines" }
                ))
                .child(&mono(&replaced.join("\n"), "dim-label"))
                .build(),
        );
    }
    // M48 C1: what the run needed from Gimbal OS's software.
    let mut needed = Vec::new();
    if !work.extra_packages.is_empty() {
        content.append(&heading("Needed by the installer"));
        let list = boxed();
        list.set_widget_name("needed-by-installer");
        for attr in &work.extra_packages {
            let check = gtk::CheckButton::new();
            check.set_active(true);
            let r = row(
                attr,
                "The installer needed this. Keep it if the app uses it later, for example to update itself or build add-ons. Untick it to use it only for this install.",
            );
            r.set_widget_name("needed-package");
            r.add_prefix(&check);
            r.set_activatable_widget(Some(&check));
            list.append(&r);
            needed.push((attr.clone(), check));
        }
        content.append(&list);
    }
    let not_needed = translation.not_needed();
    if !not_needed.is_empty() {
        let text: Vec<String> = not_needed
            .iter()
            .map(|(line, why)| format!("{line}\n    → {why}"))
            .collect();
        content.append(
            &gtk::Expander::builder()
                .label(format!(
                    "Not needed on Gimbal OS ({} {})",
                    not_needed.len(),
                    if not_needed.len() == 1 {
                        "line"
                    } else {
                        "lines"
                    }
                ))
                .child(&mono(&text.join("\n"), "dim-label"))
                .build(),
        );
    }
    let unknown = translation.unknown();
    let cant = !unknown.is_empty() || !report.missing.is_empty() || !report.outside.is_empty();
    let mut ask = None;
    let ask_status = small("", "dim-label");
    ask_status.set_visible(false);
    let suggestion_list = boxed();
    suggestion_list.set_visible(false);
    let mut unsettled = Vec::new();
    if cant {
        content.append(&heading("What Gimbal can't do yet"));
        if !unknown.is_empty() {
            content.append(&small(
                "These lines need the system changed, and Gimbal doesn't know how to do that for them yet. They were written down, not run: Gimbal never runs install scripts as root.",
                "warning",
            ));
            // Each line with Choose… (C5), AI on or off.
            let list = boxed();
            for (i, line) in unknown.iter().enumerate() {
                let refused = saved
                    .refused
                    .iter()
                    .find(|(l, _)| l == line)
                    .map(|(_, why)| format!("Your earlier choice can't be used: {why}"))
                    .unwrap_or_default();
                let r = row(line, &refused);
                r.add_css_class("monospace");
                let check = gtk::CheckButton::new();
                check.set_visible(false);
                r.add_prefix(&check);
                let button = gtk::Button::builder()
                    .label("Choose…")
                    .valign(gtk::Align::Center)
                    .tooltip_text("Choose a package from Gimbal OS's software for this line")
                    .build();
                button.set_widget_name(&format!("choose-{i}"));
                r.add_suffix(&button);
                list.append(&r);
                unsettled.push(Unsettled {
                    line: line.to_string(),
                    row: r,
                    button,
                    check,
                    picks: RefCell::default(),
                });
            }
            content.append(&list);
            // D16: only when allowed; off, the review says nothing about AI.
            if let Some(settings) = page.source.agent_allowed(gm_core::agents::INSTALL_SCRIPTS) {
                let b = gtk::Button::builder()
                    .label("Ask the assistant")
                    .halign(gtk::Align::Start)
                    .margin_top(4)
                    .build();
                b.set_widget_name("agent-ask-install-scripts");
                content.append(&b);
                let privacy = small(&settings.assistant.privacy_line(), "dim-label");
                privacy.set_widget_name("agent-privacy");
                content.append(&privacy);
                ask_status.set_widget_name("agent-status");
                content.append(&ask_status);
                suggestion_list.set_widget_name("agent-suggestions");
                content.append(&suggestion_list);
                ask = Some(b);
            }
        }
        if !report.missing.is_empty() {
            content.append(&small(
                &format!(
                    "It tried to run {}, which {} on this system.",
                    report.missing.join(", "),
                    if report.missing.len() == 1 {
                        "isn't"
                    } else {
                        "aren't"
                    }
                ),
                "warning",
            ));
        }
        if !report.outside.is_empty() {
            content.append(&small(
                "It tried to write outside your home folder, which the sandbox doesn't allow:",
                "warning",
            ));
            content.append(&mono(&report.outside.join("\n"), "dim-label"));
        }
    }
    if !report.looked_for.is_empty() {
        let list = small(&report.looked_for.join("\n"), "dim-label");
        list.set_margin_start(12);
        content.append(
            &gtk::Expander::builder()
                .label("What it checked")
                .child(&list)
                .build(),
        );
    }

    // Show the script another Linux and run it again (M44 Part D).
    let distro = distro_row(&report, &dialog, "Run again");
    let other = linux_part(
        page,
        &content,
        &dialog,
        &work,
        &report,
        &distro,
        !installs,
        "Run again",
    );

    content.append(&run_details(&work, &report));
    if let Some(other) = other {
        content.append(&other);
    }

    let scroller = gtk::ScrolledWindow::builder()
        .child(&content)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(460)
        .build();
    dialog.set_extra_child(Some(&scroller));
    dialog.add_response("cancel", "Don't install");
    dialog.add_response("again", "Run again");
    dialog.add_response(
        "install",
        if report.installs_anything() {
            "Install"
        } else {
            "Set up"
        },
    );
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("install", installs);

    let form = Rc::new(ReviewForm {
        dialog: dialog.clone(),
        work,
        report,
        name_row,
        own_folder,
        tools,
        shell,
        distro,
        translation,
        recipes,
        packages,
        ask,
        ask_status,
        suggestion_list,
        suggestions: RefCell::default(),
        saved: saved_rows,
        unsettled,
        needed,
        screen,
    });
    for (i, u) in form.unsettled.iter().enumerate() {
        let f = Rc::downgrade(&form);
        let p = page.clone();
        u.button.connect_clicked(move |_| {
            if let Some(f) = f.upgrade() {
                choose(&p, &f, i);
            }
        });
        let f = Rc::downgrade(&form);
        u.check.connect_toggled(move |_| {
            if let Some(f) = f.upgrade() {
                f.dialog.set_response_enabled("install", f.any());
            }
        });
    }
    if let Some(b) = &form.ask {
        let f = Rc::downgrade(&form);
        let p = page.clone();
        b.connect_clicked(move |_| {
            if let Some(f) = f.upgrade() {
                let p = p.clone();
                glib::spawn_future_local(async move { ask_assistant(&p, &f).await });
            }
        });
    }
    {
        let f = Rc::downgrade(&form);
        form.name_row.connect_changed(move |_| {
            if let Some(f) = f.upgrade() {
                if let Some(v) = verb {
                    f.dialog.set_heading(Some(&format!("{v} “{}”?", f.name())));
                }
                f.dialog.set_response_enabled("install", f.any());
            }
        });
    }
    // Install needs something to do: files, a recipe or the packages.
    let checks = form
        .recipes
        .iter()
        .map(|(_, _, c)| c)
        .chain(form.packages.as_ref())
        .chain(form.saved.iter().map(|(_, c)| c))
        .chain(form.needed.iter().map(|(_, c)| c));
    for check in checks {
        let f = Rc::downgrade(&form);
        check.connect_toggled(move |_| {
            if let Some(f) = f.upgrade() {
                f.dialog.set_response_enabled("install", f.any());
            }
        });
    }
    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.review.replace(None);
        match response {
            // M50 E4: warning signs ask a second time.
            "install" => {
                let (p2, f2) = (p.clone(), f.clone());
                let (p3, f3) = (p.clone(), f.clone());
                crate::screen_ui::confirm_install(
                    &p,
                    f.screen.as_ref().map(|o| &o.screened),
                    &f.name(),
                    move || install(&p2, &f2),
                    move || sb::discard(&p3.source.places(), &f3.work),
                );
            }
            "again" => {
                sb::discard(&places, &f.work);
                let d = Distro::ALL
                    .get(f.distro.selected() as usize)
                    .copied()
                    .unwrap_or_default();
                start_with(&p, &f.work.command, d, Extra::of(&f.work));
            }
            _ => sb::discard(&places, &f.work),
        }
    });
    page.review.replace(Some(form));
    present(page, &dialog);
}

/// The folders a terminal already looks in, as Gimbal Manager's own
/// PATH has them, under `home` written with `~` (M44 A1).
fn on_path(home: &std::path::Path) -> Vec<String> {
    let home = home.to_string_lossy();
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .filter_map(|d| {
            d.strip_prefix(home.as_ref())
                .filter(|rest| rest.starts_with('/'))
                .map(|rest| format!("~{}", rest.trim_end_matches('/')))
        })
        .collect()
}

/// "Lines it adds to your terminal's settings" (M44 Part B): each start-up
/// file by what it's for, what its lines do and what leaving them out
/// means, with the lines themselves under each. When none of it is needed
/// on Gimbal OS (Hermes's `~/.local/bin`), one sentence and nothing to
/// tick. Returns one check box per `report.shell`, for Install.
fn shell_section(
    content: &gtk::Box,
    places: &Places,
    report: &Report,
    name: &str,
) -> Vec<gtk::CheckButton> {
    use gm_core::shell_lines as sl;
    if report.shell.is_empty() {
        return Vec::new();
    }
    let home = places.home.to_string_lossy().into_owned();
    let commands: Vec<String> = report.commands.iter().map(|c| c.path.clone()).collect();
    let path = on_path(&places.home);
    let ctx = sl::Context {
        home: &home,
        commands: &commands,
        on_path: &path,
    };
    let login = std::env::var("SHELL")
        .ok()
        .and_then(|s| s.rsplit('/').next().map(str::to_string))
        .unwrap_or_else(|| "bash".into());
    let meanings: Vec<Vec<sl::Part>> = report
        .shell
        .iter()
        .map(|e| sl::parts(&e.lines, &ctx))
        .collect();
    content.append(&heading("Lines it adds to your terminal's settings"));
    let lines_of = |edits: &[&gm_core::sandbox::ShellEdit]| {
        let text: Vec<String> = edits
            .iter()
            .map(|e| format!("~/{}:\n{}", e.file, e.lines.join("\n")))
            .collect();
        let shown = gtk::Expander::builder()
            .label("Show the lines")
            .child(&mono(&text.join("\n\n"), "dim-label"))
            .build();
        shown.set_widget_name("shell-lines");
        shown
    };
    if meanings.iter().all(|m| sl::not_needed(m)) {
        // B4: nothing to decide.
        let mut dirs: Vec<String> = Vec::new();
        for m in &meanings {
            for p in m {
                if let sl::Kind::AlreadyDone { dir } = &p.kind
                    && !dirs.contains(dir)
                {
                    dirs.push(dir.clone());
                }
            }
        }
        let files: Vec<String> = report
            .shell
            .iter()
            .map(|e| format!("~/{}", e.file))
            .collect();
        let what = if dirs.is_empty() {
            "some comments".to_string()
        } else {
            format!(
                "{} to the folders your terminal looks in for commands",
                join_words(&dirs)
            )
        };
        let line = small(
            &format!(
                "{name} also wanted to add {what}, in {}. Gimbal OS already does that, so nothing is added.",
                join_words(&files)
            ),
            "dim-label",
        );
        line.set_widget_name("shell-not-needed");
        content.append(&line);
        content.append(&lines_of(&report.shell.iter().collect::<Vec<_>>()));
        return report
            .shell
            .iter()
            .map(|_| gtk::CheckButton::new())
            .collect();
    }
    content.append(&small(
        "Installers often add lines here so you can type their commands in a terminal. Gimbal adds them at the end of the file in a marked block, and Remove takes them out again.",
        "dim-label",
    ));
    let list = boxed();
    let mut checks = Vec::new();
    for (edit, parts) in report.shell.iter().zip(&meanings) {
        let check = gtk::CheckButton::new();
        check.set_valign(gtk::Align::Center);
        let needed = !sl::not_needed(parts);
        // B3 (Kyle, Dec 13: "tick them"): not needed is unticked; otherwise
        // ticked wherever your shell reads that file, even if you don't
        // have it yet (Gimbal makes it with only its marked block, and
        // Remove deletes it again). A new ~/.bash_profile or ~/.bash_login
        // would stop bash reading ~/.profile at login, so those only when
        // you have them.
        let exists = places.home.join(&edit.file).exists();
        let hides_profile = sl::hides_profile(&edit.file);
        check.set_active(needed && sl::used_by(&edit.file, &login) && (exists || !hides_profile));
        let mut words = vec![sl::file_line(&edit.file, &login).to_string()];
        if !exists && hides_profile {
            words.push(format!(
                "You don't have ~/{}; making one would stop bash reading ~/.profile when you log in, so it's left unticked.",
                edit.file
            ));
        }
        words.extend(parts.iter().map(|p| p.words.clone()));
        if let Some(w) = sl::without(parts) {
            words.push(w);
        }
        let r = adw::ExpanderRow::builder()
            .title(sl::file_title(&edit.file))
            .subtitle(words.join("\n"))
            .subtitle_lines(0)
            .use_markup(false)
            .build();
        r.set_widget_name("shell-file");
        r.add_prefix(&check);
        let lines = adw::ActionRow::builder()
            .title(edit.lines.join("\n"))
            .title_lines(0)
            .use_markup(false)
            .build();
        lines.add_css_class("monospace");
        lines.set_widget_name("shell-file-lines");
        r.add_row(&lines);
        list.append(&r);
        checks.push(check);
    }
    content.append(&list);
    checks
}

/// "a", "a and b", "a, b and c".
fn join_words(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What showing the installer each Linux does (M44 D1). The row keeps
/// saying Gimbal OS, though installers see NixOS (Kyle, Dec 13).
fn distro_words(d: Distro) -> &'static str {
    match d {
        Distro::ThisSystem => {
            "The installer sees this computer as it is. Most installers that only put files in your home folder need nothing else."
        }
        Distro::Ubuntu => {
            "The installer is told this is Ubuntu, and Gimbal turns the Ubuntu steps it records into Gimbal OS software. Use it when an installer says your Linux isn't supported or needs apt."
        }
    }
}

fn distro_short(d: Distro) -> &'static str {
    match d {
        Distro::ThisSystem => "Gimbal OS",
        Distro::Ubuntu => "Ubuntu",
    }
}

/// "Tell the script this is", set to the Linux the run was shown, with
/// what the selected one does. Changing it renames the dialog's `again`
/// button to "Run again as Ubuntu" (D2); back to the run's own Linux, it's
/// `again` again.
fn distro_row(report: &Report, dialog: &adw::AlertDialog, again: &'static str) -> adw::ComboRow {
    let labels: Vec<&str> = Distro::ALL.iter().map(|d| d.label()).collect();
    let row = adw::ComboRow::builder()
        .title("Tell the script this is")
        .subtitle(distro_words(report.distro))
        .subtitle_lines(0)
        .model(&gtk::StringList::new(&labels))
        .selected(
            Distro::ALL
                .iter()
                .position(|d| *d == report.distro)
                .unwrap_or(0) as u32,
        )
        .build();
    row.set_widget_name("tell-the-script");
    let ran = report.distro;
    let d = dialog.downgrade();
    row.connect_selected_notify(move |row| {
        let picked = Distro::ALL
            .get(row.selected() as usize)
            .copied()
            .unwrap_or_default();
        row.set_subtitle(distro_words(picked));
        if let Some(d) = d.upgrade() {
            if picked == ran {
                d.set_response_label("again", again);
            } else {
                d.set_response_label("again", &format!("{again} as {}", distro_short(picked)));
            }
        }
    });
    row
}

/// The Linux part of a run's dialog (M44 D3, D4, D6): what the installer
/// said about NixOS (with the NixOS version when the Store has it), who
/// chose Ubuntu, why Ubuntu may help (with "Run again as Ubuntu", when
/// `hint`), and the row. The row is in the content when the run gave a
/// sign either way; otherwise it's returned in "Run it showing another
/// Linux", for after Details.
#[allow(clippy::too_many_arguments)]
fn linux_part(
    page: &Rc<AppsPage>,
    content: &gtk::Box,
    dialog: &adw::AlertDialog,
    work: &Work,
    report: &Report,
    distro: &adw::ComboRow,
    hint: bool,
    again: &'static str,
) -> Option<gtk::Expander> {
    let output = std::fs::read_to_string(work.dir.join("output")).unwrap_or_default();
    let said = gm_core::sandbox::nixos_said(&output);
    let index = page.source.index();
    let entry = index
        .for_command(&work.command)
        .map(|(k, e)| (k.to_string(), e.clone()));
    // D6: the installer itself talks about NixOS.
    if let Some(line) = &said {
        let l = small(&format!("The installer said: “{line}”"), "accent");
        l.set_widget_name("installer-nixos-line");
        content.append(&l);
        if let Some((key, app)) = entry.clone() {
            let b = gtk::Button::builder()
                .label("Install the NixOS version instead")
                .halign(gtk::Align::Start)
                .build();
            b.set_widget_name("install-nixos-version");
            let (p, d, w) = (page.clone(), dialog.clone(), work.clone());
            b.connect_clicked(move |_| {
                p.review.replace(None);
                p.unfinished.replace(None);
                p.failure_form.replace(None);
                sb::discard(&p.source.places(), &w);
                d.force_close();
                crate::apps_page::run(
                    &p,
                    crate::apps_page::Job::Nix {
                        attr: app.attr.clone(),
                        name: app.name.clone(),
                        version: app.version.clone(),
                        instead_of: key.clone(),
                        channel: crate::versions_ui::default_channel(&p),
                    },
                );
            });
            content.append(&b);
        }
    }
    // D3: who chose Ubuntu, or why it may help.
    let store_chose = report.distro == Distro::Ubuntu
        && entry.as_ref().is_some_and(|(_, e)| e.distro == "ubuntu");
    let reason = gm_core::sandbox::other_linux_reason(&report.looked_for, &report.missing);
    if store_chose {
        let l = small(
            "Gimbal shows this installer Ubuntu: it only supports Debian-based Linux.",
            "dim-label",
        );
        l.set_widget_name("store-chose-ubuntu");
        content.append(&l);
    } else if hint
        && report.distro == Distro::ThisSystem
        && let Some(reason) = &reason
    {
        let l = small(
            &format!(
                "{reason} It may only support other Linux versions; Gimbal can translate its Ubuntu steps."
            ),
            "accent",
        );
        l.set_widget_name("other-linux-reason");
        content.append(&l);
        let b = gtk::Button::builder()
            .label(format!("{again} as Ubuntu"))
            .halign(gtk::Align::Start)
            .build();
        b.set_widget_name("run-as-ubuntu");
        let (d, row) = (dialog.clone(), distro.clone());
        b.connect_clicked(move |_| {
            if let Some(i) = Distro::ALL.iter().position(|x| *x == Distro::Ubuntu) {
                row.set_selected(i as u32);
            }
            d.emit_by_name::<()>("response", &[&"again"]);
            d.force_close();
        });
        content.append(&b);
    }
    let list = boxed();
    list.append(distro);
    list.set_margin_top(6);
    // D4: no sign either way: the row waits under Details.
    let no_sign = report.distro == Distro::ThisSystem && reason.is_none() && said.is_none();
    if no_sign {
        let e = gtk::Expander::builder()
            .label("Run it showing another Linux")
            .child(&list)
            .build();
        e.set_widget_name("other-linux");
        Some(e)
    } else {
        content.append(&list);
        None
    }
}

/// Details: the script (when it was downloaded) and what the run printed,
/// open when the run failed.
fn run_details(work: &Work, report: &Report) -> gtk::Widget {
    let out = gtk::TextBuffer::new(None);
    let script = report
        .downloads
        .iter()
        .find(|d| !d.capture.is_empty())
        .map(|d| d.capture.clone());
    let mut details = String::new();
    if let Some(script) = &script {
        details.push_str("── The script ──\n");
        details.push_str(script);
        details.push_str("\n── What it printed ──\n");
    }
    details.push_str(&std::fs::read_to_string(work.dir.join("output")).unwrap_or_default());
    out.set_text(&details);
    let details = output_view(&out, true);
    if matches!(report.ending, Ending::Failed(_))
        && let Some(e) = details.downcast_ref::<gtk::Expander>()
    {
        e.set_expanded(true);
    }
    details
}

/// The words for a run that didn't finish (M36): the heading, and the
/// body's sentences, saying first that nothing changed.
pub fn unfinished_words(report: &Report, name: &str) -> (String, String) {
    let heading = match report.ending {
        Ending::Stopped => format!("You stopped {name}'s installer"),
        _ => format!("{name}'s installer didn't finish"),
    };
    let mut body = vec!["Nothing on your computer has changed.".to_string()];
    match report.ending {
        Ending::Failed(code) => body.push(format!(
            "The installer ended with an error (code {code}); what it printed is under Details."
        )),
        Ending::TimedOut => body.push(format!(
            "It ran for {} minutes without finishing, so Gimbal stopped it.",
            sb::TIME_LIMIT.as_secs() / 60
        )),
        _ => {}
    }
    if report.installs_anything() {
        body.push(format!(
            "It had got as far as putting {name} in the sandbox's home folder, but Gimbal doesn't install a run that didn't finish."
        ));
    }
    body.push("Try again runs the installer from the start.".to_string());
    (heading, body.join(" "))
}

/// A run that didn't finish (stopped, failed or out of time): what
/// happened, Don't install and Try again, and what it printed (M36).
fn show_unfinished(page: &Rc<AppsPage>, work: Work, report: Report, name: &str) {
    let (title, mut body) = unfinished_words(&report, name);
    let failed = page.last_failed.borrow().clone().unwrap_or_default();
    if let Some(path) = page.last_sandbox_log.borrow().as_ref() {
        body.push_str(&saved_words(path, &failed.kept));
    }
    let dialog = adw::AlertDialog::builder()
        .heading(title)
        .body(body)
        .default_response("cancel")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    dialog.set_widget_name("unfinished-run");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    // M42 B2: the line that says what went wrong, above everything else.
    if let Some(line) = &failed.error {
        let h = heading("The step that failed said:");
        content.append(&h);
        let l = mono(line, "error");
        l.set_widget_name("failed-line");
        content.append(&l);
    }
    // M48 A3: with no error line in its logs, what it said last.
    if failed.error.is_none() && !report.stopped_with.is_empty() {
        content.append(&heading("It stopped and said:"));
        let l = mono(&report.stopped_with.join("\n"), "error");
        l.set_widget_name("stopped-with");
        content.append(&l);
    }
    // M48 D1: a folder in the real home it looked for, named, never read.
    if !report.home_needed.is_empty() {
        let l = small(&gm_core::wanted::home_words(&report.home_needed), "warning");
        l.set_widget_name("home-needed");
        content.append(&l);
    }
    // M48 B2: what it looked for or asked for, as Gimbal OS packages, and
    // a run with them. No AI: this is Gimbal's own lookup (D16).
    // The dialog's Linux choice, made further down, for the offer's run.
    let distro_cell: Rc<RefCell<Option<adw::ComboRow>>> = Rc::default();
    let wants = gm_core::wanted::wants(
        &report,
        &page.source.index(),
        &sb::read_choices(&page.source.places()).unwrap_or_default(),
    );
    if !wants.is_empty() {
        let status = small("", "dim-label");
        status.set_widget_name("wanted-offer");
        status.set_label(&format!(
            "It looked for or asked for {}. Looking for {} in Gimbal OS's software…",
            gm_core::wanted::and_list(&wants.iter().map(|w| w.what.clone()).collect::<Vec<_>>()),
            if wants.len() == 1 { "it" } else { "them" }
        ));
        content.append(&status);
        let button = gtk::Button::builder()
            .halign(gtk::Align::Start)
            .visible(false)
            .build();
        button.add_css_class("suggested-action");
        button.set_widget_name("try-with-packages");
        content.append(&button);
        let chosen: Rc<RefCell<(Vec<String>, Vec<std::path::PathBuf>)>> = Rc::default();
        {
            let (p, w, c, d) = (page.clone(), work.clone(), chosen.clone(), dialog.clone());
            let distro_pick = distro_cell.clone();
            button.connect_clicked(move |_| {
                let (packages, bins) = c.borrow().clone();
                if packages.is_empty() {
                    return;
                }
                let distro = distro_pick
                    .borrow()
                    .as_ref()
                    .and_then(|r| Distro::ALL.get(r.selected() as usize).copied())
                    .unwrap_or(w.distro);
                p.failure_form.replace(None);
                p.unfinished.replace(None);
                sb::discard(&p.source.places(), &w);
                d.force_close();
                start_with(&p, &w.command, distro, Extra::next(&w, &packages, &bins));
            });
        }
        let (source, added, round) = (page.source.clone(), work.extra_packages.clone(), work.round);
        glib::spawn_future_local(async move {
            let found = resolve_wants(&source, wants).await;
            let pairs: Vec<(gm_core::wanted::Want, gm_core::wanted::Outcome)> = found
                .iter()
                .map(|(w, o, _)| (w.clone(), o.clone()))
                .collect();
            let offer = gm_core::wanted::offer(&pairs, &added, round);
            status.set_label(&gm_core::wanted::offer_words(&pairs, &added));
            if offer.is_empty() {
                if round >= gm_core::wanted::MAX_ROUNDS {
                    status.set_label(&format!(
                        "{} Gimbal stopped offering after {} tries.",
                        status.label(),
                        gm_core::wanted::MAX_ROUNDS
                    ));
                }
                return;
            }
            let mut bins = Vec::new();
            for (_, o, b) in &found {
                if let gm_core::wanted::Outcome::Found(attr) = o
                    && offer.contains(attr)
                {
                    for d in b {
                        if !bins.contains(d) {
                            bins.push(d.clone());
                        }
                    }
                }
            }
            button.set_label(&format!(
                "Try again with {}",
                gm_core::wanted::and_list(&offer)
            ));
            button.set_visible(true);
            chosen.replace((offer, bins));
        });
    }
    // M42 C1: the assistant, only when allowed (D16).
    let help = page
        .source
        .agent_allowed(gm_core::agents::INSTALL_SCRIPTS)
        .map(|settings| {
            let ask = gtk::Button::builder()
                .label("Ask the assistant")
                .halign(gtk::Align::Start)
                .build();
            ask.set_widget_name("agent-ask-failed-run");
            let privacy = small(&settings.assistant.privacy_line(), "dim-label");
            privacy.set_widget_name("agent-privacy");
            let status = gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .selectable(true)
                .visible(false)
                .build();
            status.set_widget_name("agent-status");
            let action = gtk::Button::builder()
                .halign(gtk::Align::Start)
                .visible(false)
                .build();
            action.add_css_class("suggested-action");
            action.set_widget_name("agent-failure-action");
            for w in [
                ask.upcast_ref::<gtk::Widget>(),
                privacy.upcast_ref(),
                status.upcast_ref(),
                action.upcast_ref(),
            ] {
                content.append(w);
            }
            (ask, status, action)
        });
    if !report.answers.is_empty() {
        content.append(&heading("Your answers to the installer"));
        let list = boxed();
        for a in &report.answers {
            let r = row(&a.question, &format!("You answered: {}", a.shown()));
            r.set_widget_name("installer-answer");
            list.append(&r);
        }
        content.append(&list);
    }
    let distro = distro_row(&report, &dialog, "Try again");
    let other = linux_part(
        page,
        &content,
        &dialog,
        &work,
        &report,
        &distro,
        true,
        "Try again",
    );
    distro_cell.replace(Some(distro.clone()));
    content.append(&run_details(&work, &report));
    if let Some(other) = other {
        content.append(&other);
    }
    let scroller = gtk::ScrolledWindow::builder()
        .child(&content)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(460)
        .build();
    dialog.set_extra_child(Some(&scroller));
    if let Some((ask, status, action)) = help {
        let form = Rc::new(FailureForm {
            dialog: dialog.clone(),
            ask,
            status,
            action,
            work: work.clone(),
            ending: report.ending,
            distro: distro.clone(),
            failed,
            chosen: RefCell::default(),
        });
        let (p, f) = (page.clone(), form.clone());
        form.ask.connect_clicked(move |_| {
            let (p, f) = (p.clone(), f.clone());
            glib::spawn_future_local(async move { ask_failure(&p, &f).await });
        });
        let (p, f) = (page.clone(), form.clone());
        form.action.connect_clicked(move |_| {
            let (p, f) = (p.clone(), f.clone());
            glib::spawn_future_local(async move { take_failure_action(&p, &f).await });
        });
        page.failure_form.replace(Some(form));
    }
    dialog.add_response("cancel", "Don't install");
    dialog.add_response("again", "Try again");
    let places = page.source.places();
    let p = page.clone();
    dialog.connect_response(None, move |_, response| {
        p.unfinished.replace(None);
        p.failure_form.replace(None);
        if response == "again" {
            sb::discard(&places, &work);
            let d = Distro::ALL
                .get(distro.selected() as usize)
                .copied()
                .unwrap_or_default();
            start_with(&p, &work.command, d, Extra::of(&work));
        } else {
            sb::discard(&places, &work);
        }
    });
    page.unfinished.replace(Some(dialog.clone()));
    present(page, &dialog);
}

/// Where a failed run's output went (M42 B3): Gimbal's log, and the
/// installer's own logs beside it.
pub fn saved_words(log: &std::path::Path, kept: &[std::path::PathBuf]) -> String {
    let mut words = format!(" Its output is saved in {}.", log.display());
    match kept {
        [] => {}
        [one] => words.push_str(&format!(
            " The installer's own log is saved in {}.",
            one.display()
        )),
        many => words.push_str(&format!(
            " The installer's own logs are saved in {}.",
            many.iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
    words
}

/// The "didn't finish" dialog's assistant part (M42 C), while it's open.
pub struct FailureForm {
    pub dialog: adw::AlertDialog,
    pub ask: gtk::Button,
    pub status: gtk::Label,
    pub action: gtk::Button,
    pub work: Work,
    pub ending: Ending,
    pub distro: adw::ComboRow,
    pub failed: FailedRun,
    /// What the action button does, once the assistant answered.
    pub chosen: RefCell<Option<asst::FailureAction>>,
}

/// The app's other ways to install, as (label, what it installs, command),
/// when `command` is one of a Store app's ways (Hermes, M36).
fn other_ways(command: &str) -> Vec<(String, String, String)> {
    gm_core::starter_apps::LIST
        .iter()
        .find(|a| a.runs(command))
        .map(|a| {
            a.variants
                .iter()
                .filter(|v| v.command != command)
                .map(|v| {
                    (
                        v.label.to_string(),
                        v.line.to_string(),
                        v.command.to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// How a run ended, for the assistant.
fn ending_words(ending: Ending) -> String {
    match ending {
        Ending::Failed(code) => format!("the installer ended with an error (code {code})"),
        Ending::TimedOut => format!(
            "it ran for {} minutes without finishing, so Gimbal stopped it",
            sb::TIME_LIMIT.as_secs() / 60
        ),
        Ending::Stopped => "the person stopped it".into(),
        Ending::Finished => "it finished".into(),
    }
}

/// Asks the assistant why the run failed (C2), checks its answer (C3) and
/// shows it with one button (C4).
async fn ask_failure(page: &Rc<AppsPage>, form: &Rc<FailureForm>) {
    let source = page.source.clone();
    form.ask.set_sensitive(false);
    form.action.set_visible(false);
    form.chosen.replace(None);
    let status = |text: &str, error: bool| {
        form.status.set_label(text);
        form.status.set_visible(true);
        if error {
            form.status.add_css_class("error");
        } else {
            form.status.remove_css_class("error");
        }
    };
    let settings = source.agents().assistant;
    status(
        &format!("Asking the assistant ({})…", settings.who()),
        false,
    );
    let ways = other_ways(&form.work.command);
    let facts = asst::FailureFacts {
        command: form.work.command.clone(),
        ending: ending_words(form.ending),
        error_line: form.failed.error.clone(),
        log: form.failed.log.clone(),
        variants: ways
            .iter()
            .map(|(l, w, _)| (l.clone(), w.clone()))
            .collect(),
        build_tools: if sb::build_tools().is_some() {
            ["gcc", "g++", "make", "pkg-config", "python3", "binutils"]
                .map(String::from)
                .to_vec()
        } else {
            Vec::new()
        },
    };
    let message = asst::failure_message(&facts);
    let answer = match &source {
        Source::System => {
            let key = source.keyring().load(settings.provider).await;
            gm_system::assistant::ask_value(
                &settings,
                key.as_deref(),
                &asst::failure_task(),
                &message,
                &source.places().cache,
                false,
            )
            .await
        }
        Source::Fake(dir) => {
            let _ = std::fs::write(
                dir.join("assistant-fake/last-failure-request.txt"),
                &message,
            );
            std::fs::read_to_string(dir.join("assistant-fake/failure.json"))
                .map_err(|e| e.to_string())
                .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        }
    };
    let labels: Vec<String> = ways.iter().map(|(l, _, _)| l.clone()).collect();
    let answer = match answer.and_then(|v| asst::failure_answer(&v, &labels, &form.failed.log)) {
        Ok(a) => a,
        Err(e) => {
            status(&e, true);
            form.ask.set_sensitive(true);
            return;
        }
    };
    // Every package is checked against Gimbal OS's software (C3).
    let mut dropped = Vec::new();
    let action = match answer.action {
        asst::FailureAction::AddPackages(names) => {
            status("Checking the software it suggests…", false);
            let mut ok = Vec::new();
            for n in names {
                match lookup_check(&source, &n).await {
                    Some(c) if c.free && !c.broken => ok.push(n),
                    _ => dropped.push(n),
                }
            }
            if ok.is_empty() {
                asst::FailureAction::Nothing
            } else {
                asst::FailureAction::AddPackages(ok)
            }
        }
        other => other,
    };
    let mut said = format!("The assistant says: {}", answer.cause);
    if !dropped.is_empty() {
        said.push_str(&format!(
            " It also named {}, which Gimbal OS doesn't have, so {} left out.",
            dropped.join(", "),
            if dropped.len() == 1 {
                "it's"
            } else {
                "they're"
            }
        ));
    }
    match &action {
        asst::FailureAction::TryVariant(label) => {
            form.action.set_label(&format!("Try “{label}”"));
            form.action.set_visible(true);
        }
        asst::FailureAction::AddPackages(names) => {
            said.push_str(" Gimbal can add this software to a new run in the sandbox; nothing is installed until you review it.");
            form.action
                .set_label(&format!("Try again with {}", names.join(", ")));
            form.action.set_visible(true);
        }
        asst::FailureAction::Nothing => said.push_str(" Gimbal can't fix this for you."),
    }
    if let Some(link) = &answer.help_link {
        said.push_str(&format!(" The app's own help: {link}"));
    }
    status(&said, false);
    form.chosen.replace(Some(action));
    form.ask.set_sensitive(true);
}

/// The action button (C4): a new run, the other way or with the checked
/// software on its PATH, reviewed like any other.
async fn take_failure_action(page: &Rc<AppsPage>, form: &Rc<FailureForm>) {
    let Some(action) = form.chosen.borrow().clone() else {
        return;
    };
    let distro = Distro::ALL
        .get(form.distro.selected() as usize)
        .copied()
        .unwrap_or_default();
    let (command, extra) = match action {
        asst::FailureAction::TryVariant(label) => {
            match other_ways(&form.work.command)
                .into_iter()
                .find(|(l, _, _)| *l == label)
            {
                Some((_, _, command)) => (command, Extra::default()),
                None => return,
            }
        }
        asst::FailureAction::AddPackages(names) => {
            form.action.set_sensitive(false);
            form.ask.set_sensitive(false);
            form.status.remove_css_class("error");
            form.status.set_label(&format!(
                "Getting {} from Gimbal OS's software…",
                names.join(", ")
            ));
            let mut bins = Vec::new();
            for n in &names {
                let got = bins_for(&page.source, n).await;
                match got {
                    Ok(b) => bins.extend(b),
                    Err(e) => {
                        form.status.set_label(&e);
                        form.status.add_css_class("error");
                        form.action.set_sensitive(true);
                        form.ask.set_sensitive(true);
                        return;
                    }
                }
            }
            (
                form.work.command.clone(),
                Extra::next(&form.work, &names, &bins),
            )
        }
        asst::FailureAction::Nothing => return,
    };
    page.failure_form.replace(None);
    page.unfinished.replace(None);
    sb::discard(&page.source.places(), &form.work);
    form.dialog.force_close();
    start_with(page, &command, distro, extra);
}

fn saved_where(to: &str) -> String {
    match to {
        "passed on" => "Not saved: passed straight to the script or the next command".into(),
        "into the next command" => "Not saved: passed straight to the next command".into(),
        "/dev/null" => "Not saved: it only checked the link".into(),
        "nowhere (nothing came back)" => "Nothing came back".into(),
        t => format!("Saved to {t}"),
    }
}

/// "git → git-2.51.0, jq → jq-1.8.1 · for prebuilt programs: libfuse3-4".
fn packages_line(debs: &[String], index: &gm_core::nixindex::Index) -> String {
    let mut programs = Vec::new();
    let mut libraries = Vec::new();
    for d in debs {
        match index.deb_packages.get(d.as_str()) {
            Some(k) if k.kind == "library" => libraries.push(d.clone()),
            Some(k) => programs.push(format!("{d} → {}", k.provides.join(" + "))),
            None => programs.push(d.clone()),
        }
    }
    let mut parts = Vec::new();
    if !programs.is_empty() {
        parts.push(programs.join(", "));
    }
    if !libraries.is_empty() {
        parts.push(format!("for prebuilt programs: {}", libraries.join(", ")));
    }
    parts.join(" · ")
}

/// The id of an install command's packages in apps.json (M47): an
/// earlier install of the same link keeps its id, else the record's.
fn translated_id(page: &Rc<AppsPage>, form: &ReviewForm, link: &str) -> String {
    let earlier = gm_system::installed(&page.source.config_dir())
        .ok()
        .and_then(|apps| {
            apps.translated
                .iter()
                .find(|t| !link.is_empty() && gm_core::command::normalize(&t.instead_of) == link)
                .map(|t| t.id.clone())
        });
    earlier.unwrap_or_else(|| format!("command-{}", home_id(page, form)))
}

/// The id the app gets in `commands.json`: a folder of its own has its own
/// rule (M51).
fn home_id(page: &Rc<AppsPage>, form: &ReviewForm) -> String {
    let places = page.source.places();
    if form.own_folder.is_active() {
        sb::locker_id(&places, &form.work.command, &form.name())
    } else {
        sb::record_id(&places, &form.work.command, &form.report, &form.name())
    }
}

/// Install: the chosen recipes, then the packages, through gimbald first
/// (password, rebuild), one after another; the home-folder files only once
/// they all worked.
fn install(page: &Rc<AppsPage>, form: &ReviewForm) {
    // M50 F1: the screener's result is kept with the app.
    if let Some(o) = &form.screen {
        let id = home_id(page, form);
        crate::screen_ui::keep(page, o.kind, &id, o, "");
    }
    let link = gm_core::command::parse(&form.work.command)
        .urls
        .first()
        .map(|u| gm_core::command::normalize(u))
        .unwrap_or_default();
    let mut jobs: Vec<crate::apps_page::Job> = form
        .recipes
        .iter()
        .filter(|(_, _, c)| c.is_active())
        .map(|(id, name, _)| crate::apps_page::Job::Recipe {
            id: id.clone(),
            name: name.clone(),
            instead_of: link.clone(),
            channel: crate::versions_ui::default_channel(page),
        })
        .collect();
    // The assistant's recipes, unless the fixed translator already had them.
    let index = page.source.index();
    for id in form.picked(Action::Recipe) {
        let have = jobs
            .iter()
            .any(|j| matches!(j, crate::apps_page::Job::Recipe { id: r, .. } if *r == id));
        if !have && let Some(r) = index.recipes.get(&id) {
            jobs.push(crate::apps_page::Job::Recipe {
                id: id.clone(),
                name: r.name.clone(),
                instead_of: link.clone(),
                channel: crate::versions_ui::default_channel(page),
            });
        }
    }
    let mut debs = form.translation.debs();
    if !form.packages.as_ref().is_some_and(|c| c.is_active()) {
        debs.clear();
    }
    let mut packages = form.picked(Action::Package);
    let mut libraries = form.picked(Action::Library);
    // M48 C1: the ticked packages the installer needed.
    for (attr, check) in &form.needed {
        if check.is_active() && !packages.contains(attr) {
            packages.push(attr.clone());
        }
    }
    // M51 E5: the tools ticked for the person.
    if form.own_folder.is_active() {
        for (attr, check) in &form.tools {
            if check.is_active() && !packages.contains(attr) {
                packages.push(attr.clone());
            }
        }
    }
    // The user's own (P6c3c): saved choices ticked, and lines chosen now.
    // Each line settled with something ticked is saved once the system
    // part worked (C1).
    let save = form.choices(&link);
    for pick in save.iter().flat_map(|c| &c.picks) {
        let list = match pick.action {
            Kind::Package => &mut packages,
            Kind::Library => &mut libraries,
            Kind::Recipe => {
                let have = jobs.iter().any(
                    |j| matches!(j, crate::apps_page::Job::Recipe { id: r, .. } if *r == pick.value),
                );
                if !have && let Some(r) = index.recipes.get(&pick.value) {
                    jobs.push(crate::apps_page::Job::Recipe {
                        id: pick.value.clone(),
                        name: r.name.clone(),
                        instead_of: link.clone(),
                        channel: crate::versions_ui::default_channel(page),
                    });
                }
                continue;
            }
        };
        if !list.contains(&pick.value) {
            list.push(pick.value.clone());
        }
    }
    if !debs.is_empty() || !packages.is_empty() || !libraries.is_empty() {
        jobs.push(crate::apps_page::Job::Translated(
            gm_core::apps::TranslatedApp {
                id: translated_id(page, form, &link),
                name: form.name(),
                instead_of: link.clone(),
                debs,
                packages,
                libraries,
            },
        ));
    }
    let copy = CopyStep {
        work: form.work.clone(),
        report: form.report.clone(),
        name: form.name(),
        own_folder: form.own_folder.is_active(),
        shell: form.shell.iter().map(|c| c.is_active()).collect(),
        save,
    };
    next_job(page, jobs, copy);
}

// ---- The assistant (P6c3) -------------------------------------------------

/// A package's `bin` folders, fetched into the Nix store as the user (M42
/// C3). The stand-in reads `assistant-fake/bins.json` (attribute -> folder).
async fn bins_for(source: &Source, attr: &str) -> Result<Vec<std::path::PathBuf>, String> {
    match source {
        Source::System => gm_system::assistant::package_bins("nix", attr).await,
        Source::Fake(dir) => std::fs::read_to_string(dir.join("assistant-fake/bins.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| {
                v.get(attr)
                    .and_then(|p| p.as_str())
                    .map(std::path::PathBuf::from)
            })
            .map(|p| vec![p])
            .ok_or_else(|| format!("Getting {attr} failed.")),
    }
}

/// Whether a package fits a want (M48 B1): Gimbal OS has it, it's free and
/// not broken, and for a program, one of its `bin` folders has a file of
/// that name. Returns its `bin` folders.
async fn fits(
    source: &Source,
    want: &gm_core::wanted::Want,
    attr: &str,
) -> Option<Vec<std::path::PathBuf>> {
    if !asst::plain_attr(attr) {
        return None;
    }
    let checked = lookup_check(source, attr).await?;
    if !checked.free || checked.broken {
        return None;
    }
    let bins = bins_for(source, attr).await.ok()?;
    match &want.program {
        Some(p) if !bins.iter().any(|b| b.join(p).exists()) => None,
        _ => Some(bins),
    }
}

/// Each want's package, by its candidates first, then a search (the first
/// of three results that fits); with the package's `bin` folders.
async fn resolve_wants(
    source: &Source,
    wants: Vec<gm_core::wanted::Want>,
) -> Vec<(
    gm_core::wanted::Want,
    gm_core::wanted::Outcome,
    Vec<std::path::PathBuf>,
)> {
    use gm_core::wanted::Outcome;
    let mut out = Vec::new();
    for want in wants {
        let mut tried: Vec<String> = Vec::new();
        let mut hit = None;
        for c in &want.candidates {
            tried.push(c.clone());
            if let Some(b) = fits(source, &want, c).await {
                hit = Some((c.clone(), b));
                break;
            }
        }
        if hit.is_none()
            && let Some(term) = &want.search
        {
            for c in lookup_search(source, term).await.into_iter().take(3) {
                if tried.contains(&c.attr) {
                    continue;
                }
                tried.push(c.attr.clone());
                if let Some(b) = fits(source, &want, &c.attr).await {
                    hit = Some((c.attr, b));
                    break;
                }
            }
        }
        match hit {
            Some((attr, bins)) => out.push((want, Outcome::Found(attr), bins)),
            None => out.push((want, Outcome::NotFound, Vec::new())),
        }
    }
    out
}

/// Packages in Gimbal OS's nixpkgs for a word. The tests' stand-in reads
/// `assistant-fake/search.json` (word -> candidates).
async fn lookup_search(source: &Source, term: &str) -> Vec<Candidate> {
    match source {
        Source::System => gm_system::assistant::search("nix", term, 3)
            .await
            .unwrap_or_default(),
        Source::Fake(dir) => {
            let text =
                std::fs::read_to_string(dir.join("assistant-fake/search.json")).unwrap_or_default();
            serde_json::from_str::<std::collections::BTreeMap<String, Vec<Candidate>>>(&text)
                .ok()
                .and_then(|m| m.get(term).cloned())
                .unwrap_or_default()
        }
    }
}

/// `lookup_check` for the flake choice screen (M49 A2).
pub(crate) async fn lookup_check_pub(
    source: &Source,
    attr: &str,
) -> Option<gm_system::assistant::Checked> {
    lookup_check(source, attr).await
}

/// A section heading, as the reviews use.
pub(crate) fn heading_pub(text: &str) -> gtk::Label {
    heading(text)
}

/// What Gimbal OS's nixpkgs says about an attribute. The stand-in reads
/// `assistant-fake/known.json` (attribute -> name, free, broken).
async fn lookup_check(source: &Source, attr: &str) -> Option<gm_system::assistant::Checked> {
    match source {
        Source::System => gm_system::assistant::check("nix", attr)
            .await
            .ok()
            .flatten(),
        Source::Fake(dir) => {
            let text =
                std::fs::read_to_string(dir.join("assistant-fake/known.json")).unwrap_or_default();
            let v: serde_json::Value = serde_json::from_str(&text).ok()?;
            let e = v.get(attr)?;
            Some(gm_system::assistant::Checked {
                name: e.get("name")?.as_str()?.to_string(),
                free: e.get("free")?.as_bool()?,
                broken: e.get("broken")?.as_bool()?,
            })
        }
    }
}

/// Looks the unknown lines' packages up, asks the assistant, checks every
/// package and recipe it names, and shows the list with checkboxes.
async fn ask_assistant(page: &Rc<AppsPage>, form: &Rc<ReviewForm>) {
    let source = page.source.clone();
    if let Some(b) = &form.ask {
        b.set_sensitive(false);
    }
    let status = |text: &str, css: &str| {
        form.ask_status.set_label(text);
        form.ask_status.set_visible(true);
        form.ask_status.remove_css_class("error");
        form.ask_status.add_css_class(css);
    };
    status(
        "Looking up packages in Gimbal OS's software. The first time can take a minute or two.",
        "dim-label",
    );
    // Lines the user already chose something for aren't asked about.
    let unknown: Vec<String> = form
        .unsettled
        .iter()
        .filter(|u| u.picks.borrow().is_empty())
        .map(|u| u.line.clone())
        .collect();
    let mut terms: Vec<String> = unknown.iter().flat_map(|l| asst::apt_packages(l)).collect();
    terms.extend(form.report.missing.iter().cloned());
    terms.dedup();
    let mut lookups = Vec::new();
    for term in terms.iter().take(12) {
        let mut candidates: Vec<Candidate> = Vec::new();
        for word in asst::search_terms(term).iter().take(6) {
            for c in lookup_search(&source, word).await {
                if candidates.len() < 10 && !candidates.iter().any(|x| x.attr == c.attr) {
                    candidates.push(c);
                }
            }
        }
        lookups.push(Lookup {
            term: term.clone(),
            candidates,
            looks_like: if asst::looks_like_library(term) {
                "library".into()
            } else {
                String::new()
            },
        });
    }
    let settings = source.agents().assistant;
    status(
        &format!("Asking the assistant ({})…", settings.who()),
        "dim-label",
    );
    // A running clock: a local model can take minutes.
    let started = std::time::Instant::now();
    let host = settings.who();
    let label = form.ask_status.clone();
    let ticker = glib::timeout_add_seconds_local(1, move || {
        let s = started.elapsed().as_secs();
        label.set_label(&format!(
            "Asking the assistant ({host})… {}:{:02}",
            s / 60,
            s % 60
        ));
        glib::ControlFlow::Continue
    });
    let index = source.index();
    let script = form
        .report
        .downloads
        .iter()
        .find(|d| !d.capture.is_empty())
        .map(|d| d.capture.clone())
        .unwrap_or_default();
    let message = asst::user_message(
        &unknown,
        &index.recipes,
        &lookups,
        &form.report.looked_for,
        &form.report.missing,
        &script,
    );
    let answer = match &source {
        Source::System => {
            let key = source.keyring().load(settings.provider).await;
            gm_system::assistant::ask(&settings, key.as_deref(), &message, &source.places().cache)
                .await
        }
        Source::Fake(dir) => {
            let _ = std::fs::write(dir.join("assistant-fake/last-request.txt"), &message);
            asst::parse_answer(
                &std::fs::read_to_string(dir.join("assistant-fake/answer.json"))
                    .unwrap_or_default(),
            )
        }
    };
    ticker.remove();
    let answer = match answer {
        Ok(a) => asst::settle(a, &unknown),
        Err(e) => {
            status(&e, "error");
            if let Some(b) = &form.ask {
                b.set_sensitive(true);
            }
            return;
        }
    };
    status("Checking the assistant's suggestions…", "dim-label");
    let mut picked = Vec::new();
    for s in answer.entries {
        let (ok, note) = match s.action {
            Action::Recipe => match index.recipes.get(&s.value) {
                Some(r) if asst::recipe_mentioned(&s.line, &s.value, r) => {
                    (true, format!("Gimbal recipe: {}", r.name))
                }
                Some(r) => (
                    true,
                    format!(
                        "Gimbal recipe: {}. This line doesn't mention {}, so it starts unticked: tick it only if you're sure.",
                        r.name, r.name
                    ),
                ),
                None => (false, "Gimbal has no such recipe, so it's left out.".into()),
            },
            Action::Package | Action::Library => match lookup_check(&source, &s.value).await {
                Some(c) if c.free && !c.broken => (true, format!("Checked: {}", c.name)),
                Some(c) if !c.free => (
                    false,
                    format!("{} isn't free software, so it's left out.", c.name),
                ),
                Some(c) => (
                    false,
                    format!("{} is marked broken, so it's left out.", c.name),
                ),
                None => (
                    false,
                    "Gimbal OS's software has no such package, so it's left out.".into(),
                ),
            },
            Action::NotNeeded => (
                false,
                "The assistant says Gimbal OS doesn't need this. Gimbal hasn't checked that."
                    .into(),
            ),
            Action::Unsupported => (false, "Gimbal can't set this up.".into()),
        };
        let title = match s.action {
            Action::Recipe => format!("Recipe: {}", s.value),
            Action::Package => format!("Package: {}", s.value),
            Action::Library => format!("Libraries for prebuilt programs: {}", s.value),
            Action::NotNeeded => "Not needed, says the assistant".to_string(),
            Action::Unsupported => "Can't set up".to_string(),
        };
        let r = row(&title, &format!("{}\n{}\n{note}", s.line, s.why));
        let check = if ok {
            let c = gtk::CheckButton::new();
            let unsure = s.action == Action::Recipe
                && index
                    .recipes
                    .get(&s.value)
                    .is_some_and(|r| !asst::recipe_mentioned(&s.line, &s.value, r));
            c.set_active(!unsure);
            r.add_prefix(&c);
            r.set_activatable_widget(Some(&c));
            let f = Rc::downgrade(form);
            c.connect_toggled(move |_| {
                if let Some(f) = f.upgrade() {
                    f.dialog.set_response_enabled("install", f.any());
                }
            });
            Some(c)
        } else {
            r.add_prefix(&gtk::Image::from_icon_name(match s.action {
                Action::NotNeeded => "object-select-symbolic",
                _ => "action-unavailable-symbolic",
            }));
            None
        };
        form.suggestion_list.append(&r);
        picked.push(Picked {
            suggestion: s,
            check,
            note,
        });
    }
    form.suggestion_list.set_visible(!picked.is_empty());
    *form.suggestions.borrow_mut() = picked;
    status(
        "The assistant's suggestions. Gimbal checked each package against Gimbal OS's software; untick any you don't want.",
        "dim-label",
    );
    form.dialog.set_response_enabled("install", form.any());
    if !form.report.installs_anything() {
        form.dialog.set_response_label("install", "Set up");
    }
}

/// What's left after the recipes: the home-folder part of the run.
struct CopyStep {
    work: Work,
    report: Report,
    name: String,
    own_folder: bool,
    shell: Vec<bool>,
    /// The choices to save once the system part worked (P6c3c).
    save: Vec<Choice>,
}

fn next_job(page: &Rc<AppsPage>, mut jobs: Vec<crate::apps_page::Job>, copy: CopyStep) {
    if jobs.is_empty() {
        return copy_home(page, copy);
    }
    let job = jobs.remove(0);
    let done = job.done(None);
    crate::apps_page::run_then(
        page,
        job,
        Some(Box::new(move |p, ok| {
            if ok && jobs.is_empty() {
                save_choices(p, &copy.save);
            }
            if ok && jobs.is_empty() && !copy.report.installs_anything() {
                // The system part was all there was: say it's done here.
                if let Some(text) = done {
                    crate::apps_page::confirm(p, &text);
                }
                sb::discard(&p.source.places(), &copy.work);
            } else if ok {
                next_job(p, jobs, copy);
            } else {
                // The system part failed and was put back; nothing is
                // copied either.
                sb::discard(&p.source.places(), &copy.work);
            }
        })),
    );
}

fn copy_home(page: &Rc<AppsPage>, copy: CopyStep) {
    let places = page.source.places();
    if !copy.report.installs_anything() {
        sb::discard(&places, &copy.work);
        return;
    }
    let own_folder = copy.own_folder;
    let any_shell = !own_folder && copy.shell.iter().any(|b| *b);
    let p = page.clone();
    page.install.set_sensitive(false);
    page.busy.set(true);
    set_note(
        page,
        &if own_folder {
            format!("Installing {}…", copy.name)
        } else {
            format!("Copying {} into your home folder…", copy.name)
        },
        false,
    );
    glib::spawn_future_local(async move {
        let pl = places.clone();
        let CopyStep {
            work,
            report,
            name,
            shell,
            ..
        } = copy;
        let w = work.clone();
        let result = gio::spawn_blocking(move || {
            if own_folder {
                sb::install_locker(&pl, &w, &report, &name)
            } else {
                sb::install(&pl, &w, &report, &name, &shell)
            }
        })
        .await
        .unwrap_or_else(|_| Err("Installing failed.".into()));
        sb::discard(&places, &work);
        p.install.set_sensitive(true);
        p.busy.set(false);
        match result {
            Ok(app) => {
                let more = if any_shell {
                    " Open a new terminal to use it."
                } else {
                    ""
                };
                let text = if own_folder {
                    format!("Installed {} in a folder of its own.", app.name)
                } else {
                    format!("Installed {} in your home folder.{more}", app.name)
                };
                set_note(&p, &text, false);
                crate::apps_page::confirm(&p, &text);
            }
            Err(e) => set_note(&p, &e, true),
        }
        crate::apps_page::refresh(&p);
    });
}

/// The "Installed by command" and "Found in your home folder" lists.
pub fn refresh_home(page: &Rc<AppsPage>) {
    let places = page.source.places();
    for list in [&page.home_list, &page.found_list] {
        while let Some(child) = list.first_child() {
            list.remove(&child);
        }
    }
    let record = match sb::read_record(&places) {
        Ok(r) => r,
        Err(e) => {
            set_note(page, &e, true);
            Default::default()
        }
    };
    for app in &record.apps {
        page.home_list.append(&home_row(page, app));
    }
    // Saved choices (P6c3c, C7): the group shows for them too.
    let choices = sb::read_choices(&places).unwrap_or_default();
    if !choices.is_empty() {
        let n = choices.len();
        let r = adw::ActionRow::builder()
            .title(format!("Saved choices ({n})"))
            .subtitle(format!(
                "{n} {} from install scripts that Gimbal sets up the way you chose",
                if n == 1 { "line" } else { "lines" }
            ))
            .activatable(true)
            .build();
        r.set_widget_name("saved-choices");
        r.add_prefix(&gtk::Image::from_icon_name("emblem-ok-symbolic"));
        r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let p = page.clone();
        r.connect_activated(move |_| show_choices(&p));
        page.home_list.append(&r);
    }
    page.home_group
        .set_visible(!record.apps.is_empty() || !choices.is_empty());
    let found = sb::found_in_home(&places, &record);
    for (name, file) in &found {
        let r = row(
            name,
            &format!("~/.local/share/applications/{file} · not installed by Gimbal"),
        );
        r.add_prefix(&gtk::Image::from_icon_name(
            "application-x-executable-symbolic",
        ));
        page.found_list.append(&r);
    }
    page.found_group.set_visible(!found.is_empty());
}

fn home_row(page: &Rc<AppsPage>, app: &HomeApp) -> adw::ActionRow {
    // Where it came from: the link's site (M47), else just "a command".
    let from = gm_core::command::parse(&app.command)
        .urls
        .first()
        .map(|u| gm_core::command::normalize(u))
        .and_then(|n| n.split('/').next().map(str::to_string))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "a command".to_string());
    let r = adw::ActionRow::builder()
        .title(&app.name)
        .subtitle(
            format!(
                "From {from} · {}{}",
                match (app.locker, app.files.len()) {
                    (true, _) => "in a folder of its own".to_string(),
                    (_, 1) => "1 file in your home folder".to_string(),
                    (_, n) => format!("{n} files in your home folder"),
                },
                if app.installed.is_empty() {
                    String::new()
                } else {
                    format!(" · installed {}", app.installed)
                }
            ) + &crate::screen_ui::kept(page, gm_core::screen::Kind::Command, &app.id)
                .map(|s| format!("\n{}", gm_core::screen::checked_line(&s)))
                .unwrap_or_default(),
        )
        .subtitle_lines(0)
        .tooltip_text(&app.command)
        .use_markup(false)
        .build();
    r.add_prefix(&gtk::Image::from_icon_name("utilities-terminal-symbolic"));
    let rename = gtk::Button::builder()
        .label("Rename")
        .valign(gtk::Align::Center)
        .build();
    rename.set_widget_name(&format!("rename-home-{}", app.id));
    let p = page.clone();
    let a = app.clone();
    rename.connect_clicked(move |_| ask_rename(&p, &a));
    r.add_suffix(&rename);
    if app.locker {
        let id = gm_core::rooms::command_room(&app.id);
        crate::room_ui::add_mark(page, &r, &id, &app.name);
        let b = gtk::Button::builder()
            .label("Room…")
            .valign(gtk::Align::Center)
            .build();
        b.set_widget_name(&format!("room-home-{}", app.id));
        let (p, name) = (page.clone(), app.name.clone());
        b.connect_clicked(move |_| crate::room_ui::open(&p, &id, &name));
        r.add_suffix(&b);
    }
    let button = gtk::Button::builder()
        .label("Remove")
        .valign(gtk::Align::Center)
        .build();
    button.set_widget_name(&format!("remove-home-{}", app.id));
    let p = page.clone();
    let app = app.clone();
    button.connect_clicked(move |_| confirm_remove(&p, &app));
    r.add_suffix(&button);
    r
}

/// Rename: a new name for the Library row (M47). Remove still finds its
/// files and shell lines, which go by the id.
fn ask_rename(page: &Rc<AppsPage>, app: &HomeApp) {
    let entry = adw::EntryRow::builder()
        .title("Name in the Library")
        .text(&app.name)
        .build();
    let list = boxed();
    list.append(&entry);
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Rename “{}”?", app.name))
        .body("Only the name in the Library changes. The app's files stay where they are.")
        .extra_child(&list)
        .default_response("rename")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("rename", "Rename");
    dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
    {
        let d = dialog.clone();
        entry.connect_changed(move |e| {
            d.set_response_enabled("rename", !e.text().trim().is_empty());
        });
    }
    let p = page.clone();
    let id = app.id.clone();
    let old = app.name.clone();
    let e = entry.clone();
    dialog.connect_response(None, move |_, response| {
        p.rename_home.replace(None);
        if response != "rename" {
            return;
        }
        match sb::rename(&p.source.places(), &id, &e.text()) {
            Ok(app) if app.name != old => {
                set_note(&p, &format!("Renamed {old} to {}.", app.name), false)
            }
            Ok(_) => {}
            Err(e) => set_note(&p, &e, true),
        }
        refresh_home(&p);
    });
    page.rename_home.replace(Some((dialog.clone(), entry)));
    present(page, &dialog);
}

fn confirm_remove(page: &Rc<AppsPage>, app: &HomeApp) {
    let shell: Vec<String> = app.shell.iter().map(|s| format!("~/{}", s.file)).collect();
    let lines = if shell.is_empty() {
        String::new()
    } else {
        format!(", and its lines in {}", shell.join(" and "))
    };
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Remove “{}”?", app.name))
        .body(if app.locker {
            format!(
                "This deletes {} and its whole folder: its settings and anything it saved there. Files it saved in your Documents, Downloads and other ordinary folders stay.",
                app.name
            )
        } else {
            format!(
                "This deletes the {} {} Gimbal copied into your home folder{lines}. Files the app made later, like its settings, stay.",
                app.files.len(),
                if app.files.len() == 1 { "file" } else { "files" }
            )
        })
        .default_response("cancel")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("remove", "Remove");
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let p = page.clone();
    let id = app.id.clone();
    dialog.connect_response(None, move |_, response| {
        p.remove_home.replace(None);
        if response != "remove" {
            return;
        }
        match sb::remove(&p.source.places(), &id) {
            Ok(app) => {
                set_note(&p, &format!("Removed {}.", app.name), false);
                if app.locker {
                    crate::room_ui::forget(&p, &gm_core::rooms::command_room(&app.id));
                }
            }
            Err(e) => set_note(&p, &e, true),
        }
        refresh_home(&p);
    });
    page.remove_home.replace(Some(dialog.clone()));
    present(page, &dialog);
}

// ---- Saved choices (P6c3c) ------------------------------------------------

/// The saved choices for a run's lines, checked again before the review
/// (C3): a package that's gone, unfree or broken after a Gimbal update, or
/// a recipe Gimbal no longer has, isn't offered.
#[derive(Default)]
pub struct SavedCheck {
    /// The ones that passed: what the translator may use.
    pub usable: Choices,
    /// The ones that didn't: the line and why.
    pub refused: Vec<(String, String)>,
}

/// Why a pick can't be used, or `None` when it can.
async fn pick_problem(
    source: &Source,
    index: &gm_core::nixindex::Index,
    pick: &Pick,
) -> Option<String> {
    match pick.action {
        Kind::Recipe => (!index.recipes.contains_key(&pick.value))
            .then(|| format!("Gimbal has no recipe called {} any more.", pick.value)),
        Kind::Package | Kind::Library => match lookup_check(source, &pick.value).await {
            Some(c) if c.free && !c.broken => None,
            Some(c) if !c.free => Some(format!("{} isn't free software.", c.name)),
            Some(c) => Some(format!("{} is marked broken.", c.name)),
            None => Some(format!(
                "Gimbal OS's software has no package called {}.",
                pick.value
            )),
        },
    }
}

async fn check_saved(page: &Rc<AppsPage>, lines: &[String]) -> SavedCheck {
    let all = match sb::read_choices(&page.source.places()) {
        Ok(c) => c,
        Err(e) => {
            set_note(page, &e, true);
            return SavedCheck::default();
        }
    };
    let mut out = SavedCheck::default();
    if all.is_empty() {
        return out;
    }
    let index = page.source.index();
    // Only lines nothing of Gimbal's covers.
    let plain = translate::translate(lines, &index);
    for line in plain.unknown() {
        let Some(choice) = all.find(line) else {
            continue;
        };
        let mut problem = None;
        for pick in &choice.picks {
            if let Some(why) = pick_problem(&page.source, &index, pick).await {
                problem = Some(why);
                break;
            }
        }
        match problem {
            None => out.usable.upsert(choice.clone()),
            Some(why) => out.refused.push((line.to_string(), why)),
        }
    }
    out
}

/// Saves the choices of an install whose system part worked (C1).
fn save_choices(page: &Rc<AppsPage>, save: &[Choice]) {
    if save.is_empty() {
        return;
    }
    let places = page.source.places();
    let result = sb::read_choices(&places).and_then(|mut all| {
        for c in save {
            all.upsert(c.clone());
        }
        sb::write_choices(&places, &all)
    });
    if let Err(e) = result {
        set_note(page, &e, true);
    }
    refresh_home(page);
}

/// The Choose… dialog: search Gimbal OS's software (and Gimbal's recipes)
/// for one line.
#[cfg_attr(not(test), allow(dead_code))]
pub struct ChooseForm {
    pub dialog: adw::AlertDialog,
    pub entry: gtk::SearchEntry,
    pub status: gtk::Label,
    pub list: gtk::ListBox,
    /// Each package found: its attribute, whether it's ticked, and program
    /// (0) or libraries (1).
    pub found: RefCell<Vec<(String, gtk::CheckButton, gtk::DropDown)>>,
    /// Gimbal's recipes: id and whether it's ticked.
    pub recipes: Vec<(String, gtk::CheckButton)>,
}

impl ChooseForm {
    fn picks(&self) -> Vec<Pick> {
        let mut out: Vec<Pick> = self
            .recipes
            .iter()
            .filter(|(_, c)| c.is_active())
            .map(|(id, _)| Pick::new(Kind::Recipe, id))
            .collect();
        for (attr, check, kind) in self.found.borrow().iter() {
            if check.is_active() {
                let k = if kind.selected() == 1 {
                    Kind::Library
                } else {
                    Kind::Package
                };
                out.push(Pick::new(k, attr));
            }
        }
        out
    }
}

/// What to search for first: the line's apt packages, or the command it
/// runs.
fn first_search(line: &str) -> String {
    let apt = asst::apt_packages(line);
    if !apt.is_empty() {
        return apt.join(" ");
    }
    String::new()
}

async fn search_into(source: &Source, form: &Rc<ChooseForm>, text: &str) {
    let terms: Vec<String> = text.split_whitespace().map(str::to_string).collect();
    if terms.is_empty() {
        return;
    }
    form.status.set_label("Searching Gimbal OS's software…");
    form.status.set_visible(true);
    let mut added = 0;
    for term in terms.iter().take(6) {
        let library = asst::looks_like_library(term);
        for word in asst::search_terms(term).iter().take(6) {
            for c in lookup_search(source, word).await {
                if form.found.borrow().iter().any(|(a, _, _)| *a == c.attr) {
                    continue;
                }
                let check = gtk::CheckButton::new();
                let kind = gtk::DropDown::from_strings(&["Program", "Libraries"]);
                kind.set_valign(gtk::Align::Center);
                kind.set_selected(u32::from(library));
                kind.set_tooltip_text(Some(
                    "Program: installed for everyone. Libraries: for prebuilt programs that need them.",
                ));
                let r = row(&format!("{} {}", c.attr, c.version), &c.description);
                r.add_prefix(&check);
                r.add_suffix(&kind);
                r.set_activatable_widget(Some(&check));
                form.list.append(&r);
                form.found.borrow_mut().push((c.attr.clone(), check, kind));
                added += 1;
            }
        }
    }
    form.list.set_visible(!form.found.borrow().is_empty());
    form.status.set_label(if added == 0 && form.found.borrow().is_empty() {
        "Nothing found. Try another word, like the program's name."
    } else {
        "Tick what this line needs. Programs are installed for everyone; libraries are for prebuilt programs."
    });
}

/// Choose… for the review's `i`th unsettled line (C5).
fn choose(page: &Rc<AppsPage>, review: &Rc<ReviewForm>, i: usize) {
    let Some(u) = review.unsettled.get(i) else {
        return;
    };
    let index = page.source.index();
    let dialog = adw::AlertDialog::builder()
        .heading("Choose what this line needs")
        .body(&u.line)
        .default_response("use")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let entry = gtk::SearchEntry::builder()
        .placeholder_text("Search Gimbal OS's software")
        .text(first_search(&u.line))
        .build();
    content.append(&entry);
    let status = small("", "dim-label");
    status.set_visible(false);
    content.append(&status);
    let list = boxed();
    list.set_visible(false);
    content.append(&list);
    let mut recipes = Vec::new();
    if !index.recipes.is_empty() {
        let rlist = boxed();
        let chosen: Vec<String> = u
            .picks
            .borrow()
            .iter()
            .filter(|p| p.action == Kind::Recipe)
            .map(|p| p.value.clone())
            .collect();
        for (id, r) in &index.recipes {
            let check = gtk::CheckButton::new();
            check.set_active(chosen.contains(id));
            let row = row(&r.name, &r.changes.join(" · "));
            row.add_prefix(&check);
            row.set_activatable_widget(Some(&check));
            rlist.append(&row);
            recipes.push((id.clone(), check));
        }
        content.append(
            &gtk::Expander::builder()
                .label("Gimbal's recipes")
                .child(&rlist)
                .build(),
        );
    }
    let scroller = gtk::ScrolledWindow::builder()
        .child(&content)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(420)
        .build();
    dialog.set_extra_child(Some(&scroller));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("use", "Use");
    dialog.set_response_appearance("use", adw::ResponseAppearance::Suggested);
    let form = Rc::new(ChooseForm {
        dialog: dialog.clone(),
        entry: entry.clone(),
        status,
        list,
        found: RefCell::default(),
        recipes,
    });
    let source = page.source.clone();
    let f = Rc::downgrade(&form);
    entry.connect_activate(move |e| {
        let (Some(f), text) = (f.upgrade(), e.text().to_string()) else {
            return;
        };
        let source = source.clone();
        glib::spawn_future_local(async move { search_into(&source, &f, &text).await });
    });
    let p = page.clone();
    let r = review.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.choose.replace(None);
        if response != "use" {
            return;
        }
        let picks = f.picks();
        let p = p.clone();
        let r = r.clone();
        glib::spawn_future_local(async move { use_picks(&p, &r, i, picks).await });
    });
    page.choose.replace(Some(form.clone()));
    present(page, &dialog);
    let text = entry.text().to_string();
    let source = page.source.clone();
    glib::spawn_future_local(async move { search_into(&source, &form, &text).await });
}

/// Checks what was chosen for a line and shows it on the line's row.
async fn use_picks(page: &Rc<AppsPage>, review: &Rc<ReviewForm>, i: usize, picks: Vec<Pick>) {
    let Some(u) = review.unsettled.get(i) else {
        return;
    };
    let refresh = |r: &ReviewForm| r.dialog.set_response_enabled("install", r.any());
    if picks.is_empty() {
        u.picks.replace(Vec::new());
        u.check.set_visible(false);
        u.check.set_active(false);
        u.row.set_subtitle("");
        u.button.set_label("Choose…");
        refresh(review);
        return;
    }
    u.row.set_subtitle("Checking…");
    let index = page.source.index();
    for pick in &picks {
        if let Some(why) = pick_problem(&page.source, &index, pick).await {
            u.row
                .set_subtitle(&format!("Can't use {}: {why}", pick.value));
            refresh(review);
            return;
        }
    }
    u.row
        .set_subtitle(&format!("Your choice: {}", ch::describe(&picks)));
    u.picks.replace(picks);
    u.check.set_visible(true);
    u.check.set_active(true);
    u.button.set_label("Change…");
    refresh(review);
    if !review.report.installs_anything() {
        review.dialog.set_response_label("install", "Set up");
    }
}

/// The Library's list of saved choices, with Forget (C7).
pub fn show_choices(page: &Rc<AppsPage>) {
    let places = page.source.places();
    let all = sb::read_choices(&places).unwrap_or_default();
    let dialog = adw::AlertDialog::builder()
        .heading("Saved choices")
        .body("When an install script has one of these lines, Gimbal sets it up the way you chose. Forget a choice and Gimbal no longer knows the line.")
        .close_response("close")
        .prefer_wide_layout(true)
        .build();
    let list = boxed();
    for (i, c) in all.choices.iter().enumerate() {
        let mut sub = c.line.clone();
        if !c.saved.is_empty() {
            sub.push_str(&format!("\nChosen {}", c.saved));
        }
        if !c.from.is_empty() {
            sub.push_str(&format!(" · for {}", c.from));
        }
        let r = row(&ch::describe(&c.picks), &sub);
        let forget = gtk::Button::builder()
            .label("Forget")
            .valign(gtk::Align::Center)
            .build();
        forget.set_widget_name(&format!("forget-choice-{i}"));
        let p = page.clone();
        let line = c.line.clone();
        let rr = r.clone();
        let l = list.clone();
        forget.connect_clicked(move |_| {
            let places = p.source.places();
            let result = sb::read_choices(&places).and_then(|mut all| {
                all.forget(&line);
                sb::write_choices(&places, &all)
            });
            match result {
                Ok(()) => l.remove(&rr),
                Err(e) => set_note(&p, &e, true),
            }
            refresh_home(&p);
        });
        r.add_suffix(&forget);
        list.append(&r);
    }
    let scroller = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(420)
        .build();
    dialog.set_extra_child(Some(&scroller));
    dialog.add_response("close", "Close");
    let p = page.clone();
    dialog.connect_response(None, move |_, _| {
        p.choices_dialog.replace(None);
    });
    page.choices_dialog.replace(Some(dialog.clone()));
    present(page, &dialog);
}

// ---- A project folder cloned by hand (M50 G) -------------------------------

/// `gimbal install FOLDER` and Gimbal Files' "Install with Gimbal
/// Manager…": a published folder goes as its clone command (or M49's flake
/// offer), one with unpublished changes runs its installer from a copy.
pub fn open_folder(page: &Rc<AppsPage>, folder: &std::path::Path) {
    set_note(page, "", false);
    let p = page.clone();
    let dir = folder.to_path_buf();
    glib::spawn_future_local(async move {
        let d = dir.clone();
        let facts = gio::spawn_blocking(move || gm_system::project_folder::facts(&d))
            .await
            .unwrap_or_default();
        folder_plan(&p, &dir, &facts, None);
    });
}

fn folder_plan(
    page: &Rc<AppsPage>,
    dir: &std::path::Path,
    facts: &gm_core::project_folder::Facts,
    chosen: Option<&str>,
) {
    use gm_core::project_folder::{Plan, local_command, plan};
    match plan(facts, chosen) {
        Plan::Command(cmd) => crate::apps_page::check_command(page, &cmd),
        Plan::Local(script) => {
            let rel = gm_system::project_folder::place_in_home(dir, &page.source.places().home);
            let cmd = local_command(&rel, &script);
            page.command_app.replace(Some(facts.name.clone()));
            page.from_folder
                .replace(Some((dir.to_path_buf(), cmd.clone())));
            start(page, &cmd, Distro::ThisSystem);
        }
        Plan::Choose(scripts) => choose_script(page, dir, facts, &scripts),
        Plan::Nothing => set_note(
            page,
            "Gimbal didn't find an installer in this folder.",
            true,
        ),
    }
}

/// Several installer scripts (G3): which one, with the README's install
/// lines.
fn choose_script(
    page: &Rc<AppsPage>,
    dir: &std::path::Path,
    facts: &gm_core::project_folder::Facts,
    scripts: &[String],
) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Which installer in “{}”?", facts.name))
        .body("This folder has more than one installer script. Gimbal tries the one you pick in the sandbox first.")
        .close_response("cancel")
        .default_response("go")
        .build();
    dialog.set_widget_name("folder-scripts");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let list = boxed();
    let mut first: Option<gtk::CheckButton> = None;
    let mut checks = Vec::new();
    for s in scripts {
        let check = gtk::CheckButton::new();
        match &first {
            Some(f) => check.set_group(Some(f)),
            None => {
                check.set_active(true);
                first = Some(check.clone());
            }
        }
        let r = row(s, "");
        r.add_prefix(&check);
        r.set_activatable_widget(Some(&check));
        list.append(&r);
        checks.push((s.clone(), check));
    }
    content.append(&list);
    let lines = gm_core::project_folder::readme_install_lines(&facts.readme);
    if !lines.is_empty() {
        content.append(&heading("Its README says to install with"));
        content.append(&mono(&lines.join("\n"), "dim-label"));
    }
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("go", "Try it");
    dialog.set_response_appearance("go", adw::ResponseAppearance::Suggested);
    let (p, dir, facts) = (page.clone(), dir.to_path_buf(), facts.clone());
    dialog.connect_response(Some("go"), move |_, _| {
        if let Some((s, _)) = checks.iter().find(|(_, c)| c.is_active()) {
            folder_plan(&p, &dir, &facts, Some(s));
        }
    });
    present(page, &dialog);
}
