// SPDX-License-Identifier: GPL-3.0-or-later
//! Apps from a project's own flake (M49;
//! gimbal-manager-prompts/M49-apps-from-a-flake.md): the choice screen
//! (A2), locking and building as the user before any password (B), the
//! review (C1, C2), the install through gimbald (C3), and updates by hand
//! and by branch (D3, D4). The weekly run's part is in weekly.rs.
//!
//! The tests' stand-in (`Source::Fake`) reads `flake-fake/` in the fake
//! folder: `metadata.json` (flake reference -> `nix flake metadata`'s
//! answer, or "noflake"), `show.json` (locked reference -> `nix flake
//! show`'s answer), `build.json` (`locked#attr` -> a folder standing in for
//! the result, or "fail"), `branches.json` (git URL -> branch names).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gm_core::apps::{FlakeApp, FlakeMenu};
use gm_core::flake::{self as fl, Found, Metadata};
use gm_core::pinned::{PinnedApp, PinnedCheck};

use crate::apps_page::{AppsPage, Job, Source, present, set_note, small};
use crate::pinned_ui::PinnedResult;

const NIX: &str = "nix";

fn fake_file(dir: &std::path::Path, name: &str) -> serde_json::Value {
    std::fs::read_to_string(dir.join("flake-fake").join(name))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// Locks `reference` (a flake address with its branch).
async fn lock(source: &Source, reference: &str) -> Result<Metadata, gm_system::flake::LockError> {
    use gm_system::flake::LockError;
    match source {
        Source::System => gm_system::flake::lock(NIX, reference).await,
        Source::Fake(dir) => match &fake_file(dir, "metadata.json")[reference] {
            serde_json::Value::String(s) if s == "noflake" => Err(LockError::NoFlake),
            serde_json::Value::Null => Err(LockError::Failed("Couldn't reach it.".into())),
            v => fl::parse_metadata(&v.to_string())
                .ok_or_else(|| LockError::Failed("Nix's answer had no commit.".into())),
        },
    }
}

async fn show(source: &Source, locked: &str) -> Result<String, String> {
    match source {
        Source::System => gm_system::flake::show(NIX, locked).await,
        Source::Fake(dir) => match &fake_file(dir, "show.json")[locked] {
            serde_json::Value::Null => Err("No answer.".into()),
            v => Ok(v.to_string()),
        },
    }
}

async fn has_nix_config(source: &Source, locked: &str) -> bool {
    match source {
        Source::System => gm_system::flake::has_nix_config(NIX, locked).await,
        Source::Fake(dir) => dir.join("flake-fake/nixconfig").exists(),
    }
}

async fn build(
    source: &Source,
    locked: &str,
    attr: &str,
    cancel: &gio::Cancellable,
    on_line: impl FnMut(&str),
) -> Result<PathBuf, String> {
    match source {
        Source::System => gm_system::flake::build(NIX, locked, attr, cancel, on_line).await,
        Source::Fake(dir) => {
            let mut on_line = on_line;
            on_line("building the stand-in…");
            glib::timeout_future(std::time::Duration::from_millis(30)).await;
            if cancel.is_cancelled() {
                return Err("Stopped.".into());
            }
            match fake_file(dir, "build.json")[format!("{locked}#{attr}")].as_str() {
                Some("fail") | None => Err("error: builder for the package failed".into()),
                Some(p) => Ok(PathBuf::from(p)),
            }
        }
    }
}

async fn sizes(source: &Source, out: &std::path::Path) -> (u64, u64) {
    match source {
        Source::System => gm_system::flake::sizes(NIX, out).await,
        Source::Fake(_) => (120_000_000, 45_000_000),
    }
}

async fn branches(source: &Source, url: &str) -> Result<Vec<String>, String> {
    let Some(git) = fl::git_url(url) else {
        return Err("Gimbal can't list this project's branches.".into());
    };
    match source {
        Source::System => {
            let out = gio::spawn_blocking(move || {
                std::process::Command::new("git")
                    .args(["ls-remote", "--heads", &git])
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .output()
            })
            .await
            .map_err(|_| "The list failed.".to_string())?
            .map_err(|e| format!("Couldn't run git: {e}"))?;
            if !out.status.success() {
                return Err("Couldn't reach the project.".into());
            }
            Ok(fl::branches(&String::from_utf8_lossy(&out.stdout)))
        }
        Source::Fake(dir) => Ok(fake_file(dir, "branches.json")[git.as_str()]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|b| b.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()),
    }
}

// ---- Checking for updates (D1, D3) ----------------------------------------

/// The newest commit of a flake app's branch.
pub async fn newest(source: &Source, f: &FlakeApp) -> Result<Metadata, String> {
    let r = (!f.r#ref.is_empty()).then_some(f.r#ref.as_str());
    lock(source, &fl::with_ref(&f.url, r))
        .await
        .map_err(|e| match e {
            gm_system::flake::LockError::NoFlake => "The project has no recipe any more".into(),
            gm_system::flake::LockError::Failed(why) => why,
        })
}

/// A check's answer (D1): up to date, a later commit, or a rewritten
/// history, which Gimbal doesn't follow by itself.
pub fn check_result(f: &FlakeApp, m: &Metadata) -> PinnedResult {
    let check = if m.locked.rev == f.rev {
        PinnedCheck::UpToDate {
            version: f.version(),
        }
    } else if m.last_modified > f.last_modified {
        PinnedCheck::Available {
            from: f.version(),
            to: m.locked.rev.chars().take(7).collect(),
            next: Some(PinnedApp {
                rev: m.locked.rev.clone(),
                nar_hash: m.locked.nar_hash.clone(),
                version: m.locked.rev.chars().take(7).collect(),
            }),
        }
    } else {
        PinnedCheck::Failed(
            "the project rewrote its history, so Gimbal doesn't update it by itself".into(),
        )
    };
    PinnedResult {
        check,
        available: None,
    }
}

/// The newer commits checks found, by app id (the app page's rows).
pub fn found_versions(page: &AppsPage) -> BTreeMap<String, String> {
    let apps = page.apps.borrow();
    page.pinned_checks
        .borrow()
        .iter()
        .filter(|(id, _)| apps.flake(id).is_some())
        .filter_map(|(id, r)| match &r.check {
            PinnedCheck::Available { to, .. } => Some((id.clone(), to.clone())),
            _ => None,
        })
        .collect()
}

// ---- From a command to a build (A, B) -------------------------------------

/// What's being installed or updated.
#[derive(Clone)]
struct Plan {
    /// The entry it becomes (rev, hash and attr filled in).
    app: FlakeApp,
    locked: String,
    radicle: bool,
    nix_config: bool,
    description: String,
    /// An update of an installed app.
    update: bool,
}

/// The command or link names a flake (M49 A1): look for its recipe and
/// offer it. Returns false when it names none, so the caller goes on.
pub fn offer(page: &Rc<AppsPage>, command: &str) -> bool {
    let Some(found) = fl::recognise(command) else {
        return false;
    };
    set_note(page, "Looking for the project's own recipe…", false);
    let (p, command) = (page.clone(), command.to_string());
    glib::spawn_future_local(async move {
        let r = found.r#ref.as_deref();
        match lock(&p.source, &fl::with_ref(&found.url, r)).await {
            Ok(m) => {
                set_note(&p, "", false);
                show_choice(&p, found, m, command).await;
            }
            Err(gm_system::flake::LockError::NoFlake) if !found.sure => {
                set_note(&p, "", false);
                crate::apps_page::show_unknown_command(&p, command);
            }
            Err(gm_system::flake::LockError::NoFlake) => set_note(
                &p,
                "That project has no recipe Gimbal can build (no flake.nix).",
                true,
            ),
            Err(gm_system::flake::LockError::Failed(why)) if !found.sure => {
                // Not reachable as a flake: the command may still be a script.
                set_note(&p, &format!("Couldn't read the project: {why}"), true);
                crate::apps_page::show_unknown_command(&p, command);
            }
            Err(gm_system::flake::LockError::Failed(why)) => {
                set_note(&p, &format!("Couldn't read the project: {why}"), true)
            }
        }
    });
    true
}

/// A2: the ways to install it, in D13's order: the NixOS version when there
/// is one, the project's own recipe, the script in a sandbox when the
/// command is one.
async fn show_choice(page: &Rc<AppsPage>, found: Found, m: Metadata, command: String) {
    let locked = fl::locked(&found.url, &m.locked.rev);
    let packages = match show(&page.source, &locked).await {
        Ok(json) => fl::packages(&json, "x86_64-linux"),
        Err(why) => {
            return set_note(
                page,
                &format!("Couldn't read the project's recipe: {why}"),
                true,
            );
        }
    };
    if packages.is_empty() {
        return set_note(
            page,
            "The project's recipe has no app for this computer.",
            true,
        );
    }
    let name = fl::guess_name(
        &command,
        &found,
        &m.description,
        found.attr.as_deref().unwrap_or(&packages[0].attr),
    );
    // D13: a NixOS package of the same name first, when there is one.
    let nixos = {
        let guess = name.to_lowercase();
        if guess.len() >= 4 && gm_core::assistant::plain_attr(&guess) {
            crate::sandbox_ui::lookup_check_pub(&page.source, &guess)
                .await
                .filter(|c| c.free && !c.broken)
                .map(|c| (guess.clone(), c.name))
        } else {
            None
        }
    };
    let script = !found.sure && command.trim().contains(' ');

    let dialog = adw::AlertDialog::builder()
        .heading(format!("“{name}” has its own recipe"))
        .body(format!(
            "From {}.{}",
            fl::from_words(&found.url, &name),
            if m.description.is_empty() {
                String::new()
            } else {
                format!(" {}", m.description)
            }
        ))
        .close_response("cancel")
        .default_response("continue")
        .prefer_wide_layout(true)
        .build();
    dialog.set_widget_name("flake-choice");
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let mut group: Option<gtk::CheckButton> = None;
    let mut add = |title: &str, subtitle: &str, widget: &str| {
        let check = gtk::CheckButton::new();
        if let Some(g) = &group {
            check.set_group(Some(g));
        } else {
            check.set_active(true);
            group = Some(check.clone());
        }
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(subtitle)
            .subtitle_lines(0)
            .use_markup(false)
            .activatable_widget(&check)
            .build();
        row.add_prefix(&check);
        row.set_widget_name(widget);
        list.append(&row);
        check
    };
    let nix_check = nixos.as_ref().map(|(_, version)| {
        add(
            &format!("NixOS version — {version} · Recommended"),
            "Comes from NixOS, uses the system's own libraries, and is packaged and tested by NixOS.",
            "flake-choice-nixos",
        )
    });
    let flake_check = add(
        "Build from the project's own recipe",
        "Builds on this computer from the project's own recipe. Not checked by NixOS.",
        "flake-choice-flake",
    );
    let script_check = script.then(|| {
        add(
            "The project's installer, in a sandbox",
            "Runs the command in a throwaway home folder first and shows you what it would install.",
            "flake-choice-script",
        )
    });
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(&list);
    if found.radicle {
        content.append(&small(
            "From Radicle: Gimbal reads it from a public seed over HTTPS, so Radicle's own signature check isn't done here.",
            "dim-label",
        ));
    }
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("continue", "Continue");
    dialog.set_response_appearance("continue", adw::ResponseAppearance::Suggested);
    let p = page.clone();
    dialog.connect_response(None, move |_, response| {
        p.flake_choice.replace(None);
        if response != "continue" {
            return;
        }
        if nix_check.as_ref().is_some_and(|c| c.is_active()) {
            if let Some((attr, version)) = &nixos {
                crate::apps_page::run(
                    &p,
                    Job::Nix {
                        attr: attr.clone(),
                        name: name.clone(),
                        version: version.clone(),
                        instead_of: command.clone(),
                        channel: crate::versions_ui::default_channel(&p),
                    },
                );
            }
        } else if script_check.as_ref().is_some_and(|c| c.is_active()) {
            crate::sandbox_ui::start(&p, &command, gm_core::sandbox::Distro::ThisSystem);
        } else if flake_check.is_active() {
            let attr = match fl::pick(&packages, found.attr.as_deref()) {
                Some(a) => a,
                None => return choose_package(&p, &found, &m, &name, &command, &packages),
            };
            prepare(&p, &found, &m, &name, &command, &attr);
        }
    });
    page.flake_choice.replace(Some(dialog.clone()));
    present(page, &dialog);
}

/// B1: the flake offers several apps and none is the default.
fn choose_package(
    page: &Rc<AppsPage>,
    found: &Found,
    m: &Metadata,
    name: &str,
    command: &str,
    packages: &[fl::Package],
) {
    let dialog = adw::AlertDialog::builder()
        .heading("Which app?")
        .body("The project's recipe has more than one. Choose the one to install.")
        .close_response("cancel")
        .default_response("continue")
        .build();
    dialog.set_widget_name("flake-packages");
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let mut checks: Vec<(String, gtk::CheckButton)> = Vec::new();
    for pk in packages {
        let check = gtk::CheckButton::new();
        if let Some((_, first)) = checks.first() {
            check.set_group(Some(first));
        } else {
            check.set_active(true);
        }
        let row = adw::ActionRow::builder()
            .title(&pk.attr)
            .subtitle(&pk.description)
            .use_markup(false)
            .activatable_widget(&check)
            .build();
        row.add_prefix(&check);
        list.append(&row);
        checks.push((pk.attr.clone(), check));
    }
    dialog.set_extra_child(Some(&list));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("continue", "Continue");
    dialog.set_response_appearance("continue", adw::ResponseAppearance::Suggested);
    let (p, found, m, name, command) = (
        page.clone(),
        found.clone(),
        m.clone(),
        name.to_string(),
        command.to_string(),
    );
    dialog.connect_response(None, move |_, response| {
        if response == "continue"
            && let Some((attr, _)) = checks.iter().find(|(_, c)| c.is_active())
        {
            prepare(&p, &found, &m, &name, &command, attr);
        }
    });
    present(page, &dialog);
}

fn prepare(
    page: &Rc<AppsPage>,
    found: &Found,
    m: &Metadata,
    name: &str,
    command: &str,
    attr: &str,
) {
    let app = FlakeApp {
        id: fl::app_id(name),
        name: name.to_string(),
        url: found.url.clone(),
        r#ref: found.r#ref.clone().unwrap_or_default(),
        rev: m.locked.rev.clone(),
        nar_hash: m.locked.nar_hash.clone(),
        last_modified: m.last_modified,
        attr: attr.to_string(),
        menu: None,
        instead_of: command.to_string(),
    };
    let locked = fl::locked(&app.url, &app.rev);
    let (p, radicle, description) = (page.clone(), found.radicle, m.description.clone());
    glib::spawn_future_local(async move {
        let nix_config = has_nix_config(&p.source, &locked).await;
        start_build(
            &p,
            Plan {
                app,
                locked,
                radicle,
                nix_config,
                description,
                update: false,
            },
        );
    });
}

/// The build's dialog while it runs (B4).
#[cfg_attr(not(test), allow(dead_code))]
pub struct BuildForm {
    pub dialog: adw::AlertDialog,
    pub cancel: gio::Cancellable,
    pub log: gtk::TextBuffer,
}

fn start_build(page: &Rc<AppsPage>, plan: Plan) {
    let dialog = adw::AlertDialog::builder()
        .heading(if plan.update {
            format!("Building {}'s update", plan.app.name)
        } else {
            format!("Building {}", plan.app.name)
        })
        .body("It builds on this computer from the project's own recipe, as you, before anything is installed. Nothing on your computer changes yet. This can take a long time.")
        .close_response("stop")
        .prefer_wide_layout(true)
        .build();
    dialog.set_widget_name("flake-build");
    let bar = gtk::ProgressBar::new();
    let elapsed = small("", "dim-label");
    let log = gtk::TextBuffer::new(None);
    let view = gtk::TextView::builder()
        .buffer(&log)
        .editable(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&view)
        .min_content_height(180)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(&bar);
    content.append(&elapsed);
    content.append(&scroller);
    dialog.set_extra_child(Some(&content));
    dialog.add_response("stop", "Stop");
    dialog.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
    let cancel = gio::Cancellable::new();
    let done = Rc::new(Cell::new(false));
    {
        // Stop counts only while it builds: closing the dialog afterwards
        // sends the same response.
        let (c, done) = (cancel.clone(), done.clone());
        dialog.connect_response(None, move |_, r| {
            if r == "stop" && !done.get() {
                c.cancel();
            }
        });
    }
    let form = Rc::new(BuildForm {
        dialog: dialog.clone(),
        cancel: cancel.clone(),
        log: log.clone(),
    });
    page.flake_build.replace(Some(form.clone()));
    present(page, &dialog);
    let started = Instant::now();
    {
        let (done, elapsed) = (done.clone(), elapsed.clone());
        glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
            if done.get() {
                return glib::ControlFlow::Break;
            }
            bar.pulse();
            let s = started.elapsed().as_secs();
            elapsed.set_label(&format!("{}:{:02} so far", s / 60, s % 60));
            glib::ControlFlow::Continue
        });
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        let lines: Rc<RefCell<Vec<String>>> = Rc::default();
        let l = lines.clone();
        let buffer = form.log.clone();
        // The newest line stays in sight (seen in the live check: the log
        // sat at its first lines while the build went on).
        let end_mark = buffer.create_mark(None, &buffer.end_iter(), false);
        let view = view.clone();
        let result = build(
            &p.source,
            &plan.locked,
            &plan.app.attr,
            &cancel,
            move |line| {
                let mut end = buffer.end_iter();
                buffer.insert(&mut end, &format!("{line}\n"));
                buffer.move_mark(&end_mark, &buffer.end_iter());
                view.scroll_mark_onscreen(&end_mark);
                let mut l = l.borrow_mut();
                l.push(line.to_string());
                if l.len() > 400 {
                    l.remove(0);
                }
            },
        )
        .await;
        let seconds = started.elapsed().as_secs();
        let stopped = cancel.is_cancelled();
        done.set(true);
        p.flake_build.replace(None);
        form.dialog.force_close();
        match result {
            Ok(out) => {
                let (total, extra) = sizes(&p.source, &out).await;
                // M50: the built app's trial and the screener's label.
                let input = gm_core::screen::Input::from_link(
                    gm_core::screen::Kind::Flake,
                    &plan.app.name,
                    Some(&plan.app.url),
                );
                let mut o =
                    crate::screen_ui::screen_built(&p, input, Ok(out.clone()), &plan.app.name)
                        .await;
                // F2: an update worse than what's installed says so.
                if plan.update
                    && let Some(old) =
                        crate::screen_ui::kept(&p, gm_core::screen::Kind::Flake, &plan.app.id)
                    && let Some(why) = gm_core::screen::worse(
                        Some(&old.screened),
                        &old.hosts,
                        &o.screened,
                        &gm_core::screen::hosts_of(&o.connections),
                    )
                {
                    o.notes.insert(0, why);
                }
                show_review(&p, plan, out, seconds, total, extra, Some(o));
            }
            Err(why) => {
                let saved = save_log(&p, &plan.app, &lines.borrow());
                show_failed(&p, &plan, &why, stopped, saved);
            }
        }
    });
}

fn save_log(page: &AppsPage, app: &FlakeApp, lines: &[String]) -> Option<PathBuf> {
    let folder = match &page.source {
        Source::System => glib::user_state_dir().join("gimbal-manager").join("flake"),
        Source::Fake(dir) => dir.join("flake-logs"),
    };
    std::fs::create_dir_all(&folder).ok()?;
    let time = glib::DateTime::now_local()
        .and_then(|d| d.format("%Y%m%d-%H%M%S"))
        .map(|t| t.to_string())
        .unwrap_or_default();
    let path = folder.join(format!("{}-{time}.log", app.id));
    let text = format!(
        "{} from {} at {}, package {}\n\n{}\n",
        app.name,
        app.url,
        app.rev,
        app.attr,
        lines.join("\n")
    );
    std::fs::write(&path, text).ok()?;
    Some(path)
}

fn show_failed(page: &Rc<AppsPage>, plan: &Plan, why: &str, stopped: bool, saved: Option<PathBuf>) {
    let heading = if stopped {
        format!("You stopped {}'s build", plan.app.name)
    } else {
        format!("{} didn't build", plan.app.name)
    };
    let mut body = String::from("Nothing on your computer has changed.");
    if !stopped {
        body.push_str(&format!(" The build said: {why}"));
    }
    if let Some(p) = saved {
        body.push_str(&format!(" What it printed is saved in {}.", p.display()));
    }
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .close_response("ok")
        .build();
    dialog.set_widget_name("flake-failed");
    dialog.add_response("ok", "OK");
    page.flake_review.replace(None);
    page.flake_failed.replace(Some(dialog.clone()));
    present(page, &dialog);
}

// ---- The review and the install (C) --------------------------------------

/// The review while it's open (C1, C2).
#[cfg_attr(not(test), allow(dead_code))]
pub struct ReviewForm {
    pub dialog: adw::AlertDialog,
    pub app: FlakeApp,
    /// Add to the app menu (when the package has no menu entry).
    pub menu: Option<gtk::Switch>,
    pub menu_name: gtk::Entry,
    pub menu_program: gtk::DropDown,
    pub programs: Vec<String>,
    pub menu_args: gtk::Entry,
    pub icon: String,
    /// M50: the screener's result.
    pub screen: Option<crate::screen_ui::Outcome>,
}

impl ReviewForm {
    /// The entry Install sends, with the menu entry as filled in.
    pub fn entry(&self) -> FlakeApp {
        let mut app = self.app.clone();
        if self.menu.as_ref().is_some_and(|s| s.is_active()) {
            let program = self
                .programs
                .get(self.menu_program.selected() as usize)
                .cloned()
                .unwrap_or_default();
            app.menu = Some(FlakeMenu {
                name: {
                    let n = self.menu_name.text().trim().to_string();
                    if n.is_empty() { app.name.clone() } else { n }
                },
                program,
                args: self
                    .menu_args
                    .text()
                    .split_whitespace()
                    .map(str::to_string)
                    .collect(),
                icon: self.icon.clone(),
            });
        } else if self.menu.is_some() {
            app.menu = None;
        }
        app
    }
}

fn minutes(seconds: u64) -> String {
    match seconds {
        0..=59 => "under a minute".into(),
        60..=119 => "1 min".into(),
        s => format!("{} min", s / 60),
    }
}

fn review_row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build()
}

fn show_review(
    page: &Rc<AppsPage>,
    plan: Plan,
    out: PathBuf,
    seconds: u64,
    total: u64,
    extra: u64,
    screen: Option<crate::screen_ui::Outcome>,
) {
    let app = plan.app.clone();
    let programs = gm_system::flake::programs(&out);
    let entries = gm_system::flake::menu_entries(&out);
    let icons = gm_system::flake::icons(&out);
    let dialog = adw::AlertDialog::builder()
        .heading(if plan.update {
            format!("Update “{}”?", app.name)
        } else {
            format!("Install “{}”?", app.name)
        })
        .body(format!(
            "Built here in {}. Adds {}{}.",
            minutes(seconds),
            gm_core::sandbox::human_size(extra),
            if total > extra {
                format!(
                    " ({} with what it shares with the system)",
                    gm_core::sandbox::human_size(total)
                )
            } else {
                String::new()
            }
        ))
        .close_response("cancel")
        .default_response("install")
        .prefer_wide_layout(true)
        .build();
    dialog.set_widget_name("flake-review");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    if let Some(o) = &screen {
        content.append(&crate::screen_ui::section(page, o));
    }
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let when = glib::DateTime::from_unix_local(app.last_modified as i64)
        .ok()
        .and_then(|d| d.format("%B %-d, %Y").ok())
        .map(|d| format!(", {d}"))
        .unwrap_or_default();
    let from = review_row(
        &format!("From {}", fl::from_words(&app.url, &app.name)),
        &format!(
            "Commit {}{when}{}",
            app.version(),
            if app.r#ref.is_empty() {
                String::new()
            } else {
                format!(" · branch {}", app.r#ref)
            }
        ),
    );
    from.set_widget_name("flake-from");
    list.append(&from);
    if !plan.description.is_empty() {
        list.append(&review_row("About it", &plan.description));
    }
    if !programs.is_empty() {
        list.append(&review_row(
            if programs.len() == 1 {
                "Program"
            } else {
                "Programs"
            },
            &programs.join(", "),
        ));
    }
    for e in &entries {
        list.append(&review_row("Menu entry", e));
    }
    content.append(&list);
    let warn = small(
        "Written by the project's developers. NixOS hasn't checked it.",
        "warning",
    );
    warn.set_widget_name("flake-unchecked");
    content.append(&warn);
    if plan.radicle {
        content.append(&small(
            "Radicle's own signature check isn't done here: it's read from the seed over HTTPS.",
            "dim-label",
        ));
    }
    if plan.nix_config {
        let l = small(
            "The project's recipe asks Nix to use its own settings, such as its own download server. Gimbal doesn't use them: everything was built here.",
            "dim-label",
        );
        l.set_widget_name("flake-nixconfig");
        content.append(&l);
    }
    // C2: a menu entry made by Gimbal, when the package has none.
    let menu_name = gtk::Entry::builder().text(&app.name).hexpand(true).build();
    let model = gtk::StringList::new(&programs.iter().map(String::as_str).collect::<Vec<_>>());
    let menu_program = gtk::DropDown::builder().model(&model).build();
    let menu_args = gtk::Entry::builder()
        .placeholder_text("Words after it, for example gui")
        .hexpand(true)
        .build();
    let existing_menu = app.menu.clone();
    let mut menu = None;
    if entries.is_empty() && !programs.is_empty() && !plan.update {
        content.append(&crate::sandbox_ui::heading_pub("The app menu"));
        let box_list = gtk::ListBox::new();
        box_list.add_css_class("boxed-list");
        box_list.set_selection_mode(gtk::SelectionMode::None);
        let switch = gtk::Switch::builder()
            .valign(gtk::Align::Center)
            .active(true)
            .build();
        let row = review_row(
            "Add to the app menu",
            "The package has no menu entry of its own; Gimbal makes one.",
        );
        row.add_suffix(&switch);
        row.set_activatable_widget(Some(&switch));
        row.set_widget_name("flake-menu");
        box_list.append(&row);
        let name_row = review_row("Name", "");
        name_row.add_suffix(&menu_name);
        box_list.append(&name_row);
        let prog_row = review_row("Runs", "");
        prog_row.add_suffix(&menu_program);
        prog_row.add_suffix(&menu_args);
        box_list.append(&prog_row);
        for w in [name_row.upcast_ref::<gtk::Widget>(), prog_row.upcast_ref()] {
            switch
                .bind_property("active", w, "sensitive")
                .sync_create()
                .build();
        }
        content.append(&box_list);
        menu = Some(switch);
    }
    let icon = icons
        .iter()
        .find(|i| programs.iter().any(|p| p == *i) || i.eq_ignore_ascii_case(&app.name))
        .cloned()
        .unwrap_or_default();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&content)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(460)
        .build();
    dialog.set_extra_child(Some(&scroller));
    dialog.add_response(
        "cancel",
        if plan.update {
            "Not now"
        } else {
            "Don't install"
        },
    );
    dialog.add_response("install", if plan.update { "Update" } else { "Install" });
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    let form = Rc::new(ReviewForm {
        dialog: dialog.clone(),
        app: FlakeApp {
            menu: existing_menu,
            ..app
        },
        menu,
        menu_name,
        menu_program,
        programs,
        menu_args,
        icon,
        screen,
    });
    let (p, f) = (page.clone(), form.clone());
    dialog.connect_response(None, move |_, response| {
        p.flake_review.replace(None);
        if response == "install" {
            let (p1, f1) = (p.clone(), f.clone());
            crate::screen_ui::confirm_install(
                &p,
                f.screen.as_ref().map(|o| &o.screened),
                &f.app.name,
                move || {
                    let id = f1.app.id.clone();
                    if let Some(o) = &f1.screen {
                        crate::screen_ui::keep(
                            &p1,
                            gm_core::screen::Kind::Flake,
                            &id,
                            o,
                            &f1.app.version(),
                        );
                    }
                    let p2 = p1.clone();
                    crate::apps_page::run_then(
                        &p1,
                        Job::Flake(f1.entry()),
                        Some(Box::new(move |_, ok| {
                            if ok {
                                p2.pinned_checks.borrow_mut().remove(&id);
                            }
                        })),
                    );
                },
                || {},
            );
        }
    });
    page.flake_review.replace(Some(form));
    present(page, &dialog);
}

// ---- Updates by hand and by branch (D3, D4) -------------------------------

/// D3: the branch's newest commit, built as the user, then reviewed.
pub fn update(page: &Rc<AppsPage>, id: &str) {
    update_to(page, id, None);
}

fn update_to(page: &Rc<AppsPage>, id: &str, branch: Option<String>) {
    let Some(f) = page.apps.borrow().flake(id).cloned() else {
        return;
    };
    let p = page.clone();
    glib::spawn_future_local(async move {
        let mut f = f;
        if let Some(b) = branch {
            f.r#ref = b;
        }
        let m = match newest(&p.source, &f).await {
            Ok(m) => m,
            Err(why) => return set_note(&p, &format!("Couldn't check {}: {why}", f.name), true),
        };
        if m.locked.rev == f.rev
            && p.apps
                .borrow()
                .flake(&f.id)
                .is_some_and(|o| o.r#ref == f.r#ref)
        {
            return set_note(&p, &format!("{} is up to date.", f.name), false);
        }
        let locked = fl::locked(&f.url, &m.locked.rev);
        let nix_config = has_nix_config(&p.source, &locked).await;
        let app = FlakeApp {
            rev: m.locked.rev.clone(),
            nar_hash: m.locked.nar_hash.clone(),
            last_modified: m.last_modified,
            ..f
        };
        start_build(
            &p,
            Plan {
                app,
                locked,
                radicle: false,
                nix_config,
                description: m.description,
                update: true,
            },
        );
    });
}

/// D4: the project's branches; choosing one updates to its newest commit.
pub fn follow_branch(page: &Rc<AppsPage>, id: &str) {
    let Some(f) = page.apps.borrow().flake(id).cloned() else {
        return;
    };
    let p = page.clone();
    glib::spawn_future_local(async move {
        let list = match branches(&p.source, &f.url).await {
            Ok(l) if !l.is_empty() => l,
            Ok(_) => return set_note(&p, "The project lists no branches.", true),
            Err(why) => return set_note(&p, &why, true),
        };
        let dialog = adw::AlertDialog::builder()
            .heading(format!("Which branch should {} follow?", f.name))
            .body("Gimbal builds that branch's newest commit, and later updates follow it.")
            .close_response("cancel")
            .default_response("follow")
            .build();
        dialog.set_widget_name("flake-branch");
        let names: Vec<&str> = list.iter().map(String::as_str).collect();
        let drop = gtk::DropDown::from_strings(&names);
        let current = if f.r#ref.is_empty() {
            "main"
        } else {
            f.r#ref.as_str()
        };
        if let Some(i) = list.iter().position(|b| b == current) {
            drop.set_selected(i as u32);
        }
        dialog.set_extra_child(Some(&drop));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("follow", "Follow");
        dialog.set_response_appearance("follow", adw::ResponseAppearance::Suggested);
        let (p2, id) = (p.clone(), f.id.clone());
        dialog.connect_response(None, move |_, r| {
            if r == "follow"
                && let Some(b) = list.get(drop.selected() as usize)
            {
                update_to(&p2, &id, Some(b.clone()));
            }
        });
        p.flake_branch.replace(Some(dialog.clone()));
        present(&p, &dialog);
    });
}
