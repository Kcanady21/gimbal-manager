// SPDX-License-Identifier: GPL-3.0-or-later
//! R's setup (gimbal-nix-prompts/HANDOFF-16, Phase 4): "Where will your R
//! projects be?", then `gimbal-r setup --projects DIR` as the person (it
//! makes the folder, points RStudio at it and builds their R profile). The
//! welcome asks before its installs; the Store, an install command's recipe
//! and switching NixOS's R to Gimbal's ask once the R recipe is installed.
//! The rules are gm-core's r_setup.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::r_setup as rc;

use crate::apps_page::{self, AppsPage, Source};

/// What to do with the answer: the folder, or None for the way out.
type Answer = Box<dyn FnOnce(Option<PathBuf>)>;

/// The question, kept so tests can answer it.
pub struct Question {
    pub dialog: adw::AlertDialog,
    pub entry: gtk::Entry,
    pub error: gtk::Label,
    pub choose: gtk::Button,
    answered: RefCell<Option<Answer>>,
}

fn home() -> PathBuf {
    glib::home_dir()
}

/// The folder question. `heading` is the question itself, or "R is
/// installed. …" after the fact; `cancel` names the way out.
pub fn question(heading: &str, cancel: &str) -> Rc<Question> {
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(rc::EXPLAIN)
        .default_response("use")
        .close_response("cancel")
        .build();
    dialog.set_widget_name("r-projects-dialog");
    dialog.add_response("cancel", cancel);
    dialog.add_response("use", "Use this folder");
    dialog.set_response_appearance("use", adw::ResponseAppearance::Suggested);
    let entry = gtk::Entry::builder()
        .text(rc::DEFAULT_PROJECTS)
        .hexpand(true)
        .activates_default(true)
        .build();
    entry.set_widget_name("r-projects-folder");
    let choose = gtk::Button::with_label("Choose…");
    choose.set_widget_name("r-projects-choose");
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    line.append(&entry);
    line.append(&choose);
    let error = gtk::Label::new(None);
    error.set_wrap(true);
    error.set_xalign(0.0);
    error.add_css_class("error");
    error.set_visible(false);
    error.set_widget_name("r-projects-error");
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&line);
    column.append(&error);
    dialog.set_extra_child(Some(&column));
    let q = Rc::new(Question {
        dialog,
        entry,
        error,
        choose,
        answered: RefCell::new(None),
    });
    let p = q.clone();
    q.entry.connect_changed(move |_| check(&p));
    let p = q.clone();
    q.choose.connect_clicked(move |b| {
        let fd = gtk::FileDialog::builder()
            .title("Folder for your R projects")
            .modal(true)
            .build();
        let start = rc::resolve(&p.entry.text(), &home()).ok();
        if let Some(start) = start.filter(|s| s.exists()) {
            fd.set_initial_folder(Some(&gio::File::for_path(start)));
        } else {
            fd.set_initial_folder(Some(&gio::File::for_path(home())));
        }
        let window = b.root().and_downcast::<gtk::Window>();
        let p = p.clone();
        fd.select_folder(window.as_ref(), gio::Cancellable::NONE, move |r| {
            if let Ok(f) = r
                && let Some(path) = f.path()
            {
                p.entry.set_text(&rc::shown(&path, &home()));
            }
        });
    });
    let p = q.clone();
    q.dialog.connect_response(None, move |_, response| {
        let answer = (response == "use")
            .then(|| rc::resolve(&p.entry.text(), &home()).ok())
            .flatten();
        if let Some(done) = p.answered.borrow_mut().take() {
            done(answer);
        }
    });
    q
}

/// Enables "Use this folder" only for a folder the rules take, and says
/// why not.
fn check(q: &Question) {
    match rc::resolve(&q.entry.text(), &home()) {
        Ok(_) => {
            q.error.set_visible(false);
            q.dialog.set_response_enabled("use", true);
        }
        Err(e) => {
            q.error.set_label(&e);
            q.error.set_visible(true);
            q.dialog.set_response_enabled("use", false);
        }
    }
}

/// Asks over `parent`; `done` gets the folder, or None for the way out.
pub fn ask(
    parent: Option<&gtk::Widget>,
    q: &Rc<Question>,
    done: impl FnOnce(Option<PathBuf>) + 'static,
) {
    q.answered.replace(Some(Box::new(done)));
    check(q);
    q.dialog.present(parent);
}

/// Runs `gimbal-r setup --projects DIR` as the person. The tests' fake
/// records it in `r-setup` (and fails with a `r-setup-fails` file).
pub async fn run_setup(fake: Option<&Path>, dir: &Path) -> Result<(), String> {
    let args = rc::setup_args(dir);
    if let Some(fake) = fake {
        let _ = apps_page::append_line(&fake.join("r-setup"), &args.join(" "));
        if fake.join("r-setup-fails").exists() {
            return Err("the R profile couldn't be built; nothing changed.".into());
        }
        return Ok(());
    }
    if !Path::new(rc::GIMBAL_R).exists() {
        return Err("Gimbal's R isn't on this system yet.".into());
    }
    let mut argv: Vec<&std::ffi::OsStr> = vec![std::ffi::OsStr::new(rc::GIMBAL_R)];
    argv.extend(args.iter().map(std::ffi::OsStr::new));
    let child = gio::Subprocess::newv(
        &argv,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
    )
    .map_err(|e| e.to_string())?;
    let (out, _) = child
        .communicate_utf8_future(None)
        .await
        .map_err(|e| e.to_string())?;
    if child.is_successful() {
        Ok(())
    } else {
        Err(rc::failure_line(out.as_deref().unwrap_or("")))
    }
}

fn fake_dir(page: &AppsPage) -> Option<PathBuf> {
    match &page.source {
        Source::Fake(dir) => Some(dir.clone()),
        Source::System => None,
    }
}

/// After the Store (or anything else) set up the R recipe: the folder
/// question, then R's setup, said in a toast or a dialog.
pub fn after_install(page: &Rc<AppsPage>) {
    let q = question(&format!("R is installed. {}", rc::QUESTION), "Not now");
    page.r_question.replace(Some(q.clone()));
    let p = page.clone();
    let parent = page.root.root().map(|r| r.upcast::<gtk::Widget>());
    ask(parent.as_ref(), &q, move |answer| {
        p.r_question.replace(None);
        let Some(dir) = answer else {
            apps_page::confirm(
                &p,
                "R is installed. To choose its projects folder later, run gimbal-r setup in a terminal.",
            );
            return;
        };
        let p = p.clone();
        glib::spawn_future_local(async move {
            apps_page::set_note(&p, "Setting up R…", false);
            let result = run_setup(fake_dir(&p).as_deref(), &dir).await;
            apps_page::set_note(&p, "", false);
            match result {
                Ok(()) => apps_page::confirm(
                    &p,
                    &format!(
                        "R is set up. Your R projects are in {}.",
                        rc::shown(&dir, &home())
                    ),
                ),
                Err(why) => {
                    let d = adw::AlertDialog::builder()
                        .heading("R's setup didn't finish")
                        .body(format!(
                            "R is installed, but setting it up for you stopped: {why} To try again, run gimbal-r setup in a terminal."
                        ))
                        .build();
                    d.add_response("ok", "OK");
                    apps_page::present(&p, &d);
                }
            }
        });
    });
}
