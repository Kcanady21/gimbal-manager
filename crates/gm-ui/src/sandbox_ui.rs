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
}

/// The review of a finished run.
#[cfg_attr(not(test), allow(dead_code))]
pub struct ReviewForm {
    pub dialog: adw::AlertDialog,
    pub work: Work,
    pub report: Report,
    pub name: String,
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

    /// Whether Install has something to do.
    fn any(&self) -> bool {
        self.report.installs_anything()
            || self.recipes.iter().any(|(_, _, c)| c.is_active())
            || self.packages.as_ref().is_some_and(|c| c.is_active())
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

/// Starts a sandbox run of `command`, showing it the given Linux.
pub fn start(page: &Rc<AppsPage>, command: &str, distro: Distro) {
    set_note(page, "", false);
    let places = page.source.places();
    let work = match sb::prepare(&places, command, distro) {
        Ok(w) => w,
        Err(e) => return set_note(page, &e, true),
    };
    let dialog = adw::AlertDialog::builder()
        .heading("Trying the installer in a sandbox")
        .body(format!(
            "It runs in a throwaway home folder, with the rest of the system read-only and a fake sudo. Nothing on your computer changes yet. It can use the internet.{}",
            if distro == Distro::ThisSystem {
                String::new()
            } else {
                format!("\n\nThe script is told this is {}.", distro.label())
            }
        ))
        .close_response("stop")
        .prefer_wide_layout(true)
        .build();
    let bar = gtk::ProgressBar::new();
    let log = gtk::TextBuffer::new(None);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(&bar);
    content.append(&output_view(&log, false));
    dialog.set_extra_child(Some(&content));
    dialog.add_response("stop", "Stop");
    dialog.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
    let control: Rc<Control> = Rc::default();
    let form = Rc::new(RunForm {
        dialog: dialog.clone(),
        log: log.clone(),
    });
    let c = control.clone();
    dialog.connect_response(Some("stop"), move |_, _| c.stop());
    page.run.replace(Some(form.clone()));
    let pulse = glib::timeout_add_local(Duration::from_millis(150), move || {
        bar.pulse();
        glib::ControlFlow::Continue
    });
    present(page, &dialog);

    let p = page.clone();
    glib::spawn_future_local(async move {
        let l = form.log.clone();
        let on_line = move |line: &str| append(&l, line);
        let result = match &p.source {
            Source::System => sb::run(&work, &places, control, on_line).await,
            Source::Fake(dir) => fake(&work, &dir.join("sandbox-fixture"), on_line).await,
        };
        pulse.remove();
        p.run.replace(None);
        form.dialog.force_close();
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
                    Ok(report) => show_review(&p, work, report),
                    Err(_) => {
                        sb::discard(&places, &work);
                        set_note(&p, "Reading what the installer did failed.", true);
                    }
                }
            }
            Err(e) => {
                sb::discard(&places, &work);
                set_note(&p, &e, true);
            }
        }
    });
}

async fn fake(
    work: &Work,
    fixture: &std::path::Path,
    mut on_line: impl FnMut(&str),
) -> Result<(Ending, String), String> {
    on_line("Downloading the installer...");
    glib::timeout_future(Duration::from_millis(20)).await;
    let output = sb::fake_run(work, fixture)?;
    for line in output.lines() {
        on_line(line);
    }
    Ok((Ending::Finished, output))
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

fn ending_sentence(report: &Report) -> String {
    match report.ending {
        Ending::Finished => "The installer finished in the sandbox.".into(),
        Ending::Failed(code) => format!(
            "The installer stopped with an error (code {code}), so what it left may be incomplete. The output is under Details."
        ),
        Ending::TimedOut => format!(
            "The installer was stopped after {} minutes, so what it left may be incomplete.",
            sb::TIME_LIMIT.as_secs() / 60
        ),
        Ending::Stopped => "You stopped the installer, so what it left may be incomplete.".into(),
    }
}

/// Whether the script seems to want another Linux.
fn wants_other_linux(report: &Report) -> bool {
    const TOOLS: &[&str] = &[
        "apt", "apt-get", "dpkg", "dnf", "yum", "rpm", "zypper", "pacman",
    ];
    report
        .looked_for
        .iter()
        .any(|l| l.starts_with("Which Linux"))
        || report.missing.iter().any(|m| TOOLS.contains(&m.as_str()))
}

/// The review: what the run did, what Install copies, and what Gimbal
/// can't do yet.
pub fn show_review(page: &Rc<AppsPage>, work: Work, report: Report) {
    let link = gm_core::command::parse(&work.command)
        .urls
        .first()
        .cloned()
        .unwrap_or_default();
    let name = gm_core::sandbox::app_name(&report, &link);
    let places = page.source.places();
    let index = page.source.index();
    let translation = translate::translate(&report.system_lines, &index);
    let recipe_ids = translation.recipes();
    let recipe_names: Vec<String> = recipe_ids
        .iter()
        .map(|id| index.recipes.get(id).map_or(id.clone(), |r| r.name.clone()))
        .collect();
    let debs = translation.debs();
    let installs = report.installs_anything() || !recipe_ids.is_empty() || !debs.is_empty();
    let dialog = adw::AlertDialog::builder()
        .heading(if report.installs_anything() || !debs.is_empty() {
            format!("Install “{name}”?")
        } else if !recipe_ids.is_empty() {
            format!("Set up {}?", recipe_names.join(" and "))
        } else {
            "The installer didn't install anything here".to_string()
        })
        .body(ending_sentence(&report))
        .default_response(if installs { "install" } else { "cancel" })
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);

    if installs || !report.commands.is_empty() || !report.groups.is_empty() {
        content.append(&heading("What it installs in your home folder"));
        let list = boxed();
        for c in &report.commands {
            list.append(&row(
                &format!("Command: {}", c.name),
                &format!("~/{}", c.path),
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

    let mut shell = Vec::new();
    if !report.shell.is_empty() {
        content.append(&heading("Changes to your shell's start-up files"));
        let list = boxed();
        for edit in &report.shell {
            let check = gtk::CheckButton::new();
            // On by default where you have that file (your shell reads it).
            check.set_active(places.home.join(&edit.file).exists());
            let r = row(&format!("Add to ~/{}", edit.file), &edit.lines.join("\n"));
            r.add_prefix(&check);
            r.set_activatable_widget(Some(&check));
            list.append(&r);
            shell.push(check);
        }
        content.append(&list);
        content.append(&small(
            "Gimbal adds these lines at the end of the file in a marked block, and Remove takes them out again.",
            "dim-label",
        ));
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
    if !recipe_ids.is_empty() || !debs.is_empty() {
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
        content.append(&list);
        content.append(&small(
            "Gimbal sets these up with Gimbal OS settings instead of the lines below, which the script wrote for Debian or Ubuntu. Your password is asked for, and Remove undoes them.",
            "dim-label",
        ));
        let mut replaced: Vec<&str> = recipe_ids
            .iter()
            .flat_map(|id| translation.covered_by(id))
            .collect();
        for l in translation.package_lines() {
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
    if cant {
        content.append(&heading("What Gimbal can't do yet"));
        if !unknown.is_empty() {
            content.append(&small(
                "These lines need the system changed, and Gimbal doesn't know how to do that for them yet. They were written down, not run: Gimbal never runs install scripts as root.",
                "warning",
            ));
            content.append(&mono(&unknown.join("\n"), "dim-label"));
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

    // Show the script another Linux and run it again.
    let labels: Vec<&str> = Distro::ALL.iter().map(|d| d.label()).collect();
    let distro = adw::ComboRow::builder()
        .title("Tell the script this is")
        .model(&gtk::StringList::new(&labels))
        .selected(
            Distro::ALL
                .iter()
                .position(|d| *d == report.distro)
                .unwrap_or(0) as u32,
        )
        .build();
    if report.distro == Distro::ThisSystem && wants_other_linux(&report) && !installs {
        content.append(&small(
            "It may only support some other Linux versions. Run it again telling it this is Ubuntu to see what it would do there; Gimbal can translate its Ubuntu steps.",
            "accent",
        ));
    }
    let list = boxed();
    list.append(&distro);
    list.set_margin_top(6);
    content.append(&list);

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
    content.append(&details);

    let scroller = gtk::ScrolledWindow::builder()
        .child(&content)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(460)
        .build();
    dialog.set_extra_child(Some(&scroller));
    dialog.add_response("cancel", "Cancel");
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
        name,
        shell,
        distro,
        translation,
        recipes,
        packages,
        ask,
        ask_status,
        suggestion_list,
        suggestions: RefCell::default(),
    });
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
    // Install needs something to do: files, a recipe or the packages.
    let checks = form
        .recipes
        .iter()
        .map(|(_, _, c)| c)
        .chain(form.packages.as_ref());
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
            "install" => install(&p, &f),
            "again" => {
                sb::discard(&places, &f.work);
                let d = Distro::ALL
                    .get(f.distro.selected() as usize)
                    .copied()
                    .unwrap_or_default();
                start(&p, &f.work.command, d);
            }
            _ => sb::discard(&places, &f.work),
        }
    });
    page.review.replace(Some(form));
    present(page, &dialog);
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

/// Install: the chosen recipes, then the packages, through gimbald first
/// (password, rebuild), one after another; the home-folder files only once
/// they all worked.
fn install(page: &Rc<AppsPage>, form: &ReviewForm) {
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
            });
        }
    }
    let mut debs = form.translation.debs();
    if !form.packages.as_ref().is_some_and(|c| c.is_active()) {
        debs.clear();
    }
    let packages = form.picked(Action::Package);
    let libraries = form.picked(Action::Library);
    if !debs.is_empty() || !packages.is_empty() || !libraries.is_empty() {
        jobs.push(crate::apps_page::Job::Translated(
            gm_core::apps::TranslatedApp {
                id: format!("command-{}", gm_core::homeapps::slug(&form.name)),
                name: form.name.clone(),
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
        name: form.name.clone(),
        shell: form.shell.iter().map(|c| c.is_active()).collect(),
    };
    next_job(page, jobs, copy);
}

// ---- The assistant (P6c3) -------------------------------------------------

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
    let unknown: Vec<String> = form
        .translation
        .unknown()
        .iter()
        .map(|s| s.to_string())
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
    shell: Vec<bool>,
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
    let any_shell = copy.shell.iter().any(|b| *b);
    let p = page.clone();
    page.install.set_sensitive(false);
    glib::spawn_future_local(async move {
        let pl = places.clone();
        let CopyStep {
            work,
            report,
            name,
            shell,
        } = copy;
        let w = work.clone();
        let result = gio::spawn_blocking(move || sb::install(&pl, &w, &report, &name, &shell))
            .await
            .unwrap_or_else(|_| Err("Installing failed.".into()));
        sb::discard(&places, &work);
        p.install.set_sensitive(true);
        match result {
            Ok(app) => {
                let more = if any_shell {
                    " Open a new terminal to use it."
                } else {
                    ""
                };
                let text = format!("Installed {} in your home folder.{more}", app.name);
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
    page.home_group.set_visible(!record.apps.is_empty());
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
    let r = adw::ActionRow::builder()
        .title(&app.name)
        .subtitle(format!(
            "From a command · {} {} in your home folder{}",
            app.files.len(),
            if app.files.len() == 1 {
                "file"
            } else {
                "files"
            },
            if app.installed.is_empty() {
                String::new()
            } else {
                format!(" · installed {}", app.installed)
            }
        ))
        .tooltip_text(&app.command)
        .use_markup(false)
        .build();
    r.add_prefix(&gtk::Image::from_icon_name("utilities-terminal-symbolic"));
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

fn confirm_remove(page: &Rc<AppsPage>, app: &HomeApp) {
    let shell: Vec<String> = app.shell.iter().map(|s| format!("~/{}", s.file)).collect();
    let lines = if shell.is_empty() {
        String::new()
    } else {
        format!(", and its lines in {}", shell.join(" and "))
    };
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Remove “{}”?", app.name))
        .body(format!(
            "This deletes the {} {} Gimbal copied into your home folder{lines}. Files the app made later, like its settings, stay.",
            app.files.len(),
            if app.files.len() == 1 { "file" } else { "files" }
        ))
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
            Ok(app) => set_note(&p, &format!("Removed {}.", app.name), false),
            Err(e) => set_note(&p, &e, true),
        }
        refresh_home(&p);
    });
    page.remove_home.replace(Some(dialog.clone()));
    present(page, &dialog);
}
