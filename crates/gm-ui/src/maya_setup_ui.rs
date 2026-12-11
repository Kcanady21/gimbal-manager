// SPDX-License-Identifier: GPL-3.0-or-later
//! Project Maya's setup (gimbal-nix-prompts/HANDOFF-17, Phase 2): "Where
//! should Maya keep its models?" with the computer's drives, then
//! `gimbal-maya setup --models DIR` as the person, which opens Maya's own
//! setup in a terminal (it asks the model, GPUs and context, and shows the
//! download first). The welcome asks before its installs; the Store asks
//! once the recipe is installed; the app page's "Move models…" asks again
//! and runs `gimbal-maya move`. The rules are gm-core's maya_setup.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::maya_setup::{self as ms, Choice, Drive};

use crate::apps_page::{self, AppsPage, Source};

/// What to do with the answer: the folder, or None for the way out.
type Answer = Box<dyn FnOnce(Option<PathBuf>)>;

/// The question, kept so tests can answer it.
pub struct Question {
    pub dialog: adw::AlertDialog,
    /// One row per drive, in the order shown.
    pub rows: Vec<(gtk::CheckButton, Choice)>,
    pub entry: gtk::Entry,
    pub error: gtk::Label,
    pub choose: gtk::Button,
    drives: Vec<Drive>,
    /// Tests: folders are checked against the drives only.
    fake: bool,
    answered: RefCell<Option<Answer>>,
}

fn home() -> PathBuf {
    glib::home_dir()
}

/// The drives, off the main thread. Tests read `maya-lsblk.json` from the
/// fake folder (every drive writable).
pub async fn load_drives(fake: Option<&Path>) -> Vec<Drive> {
    let home = home();
    if let Some(dir) = fake {
        let json = std::fs::read_to_string(dir.join("maya-lsblk.json")).unwrap_or_default();
        return ms::parse_lsblk(&json, &home, &Default::default());
    }
    gio::spawn_blocking(move || gm_system::maya::drives(&home))
        .await
        .unwrap_or_default()
}

/// The folder gimbal-maya saved last time (tests: the fake folder's
/// gimbal-maya/settings.json).
pub fn saved(fake: Option<&Path>) -> Option<PathBuf> {
    match fake {
        Some(dir) => gm_system::maya::saved_folder(dir),
        None => gm_system::maya::saved_folder(&glib::user_config_dir()),
    }
}

/// The question. `heading` is the question itself, or "Project Maya is
/// installed. …" after the fact; `cancel` names the way out and `accept`
/// the button that takes the folder.
pub fn question(
    heading: &str,
    cancel: &str,
    accept: &str,
    drives: Vec<Drive>,
    saved: Option<&Path>,
    fake: bool,
) -> Rc<Question> {
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(ms::EXPLAIN)
        .default_response("use")
        .close_response("cancel")
        .build();
    dialog.set_widget_name("maya-models-dialog");
    dialog.add_response("cancel", cancel);
    dialog.add_response("use", accept);
    dialog.set_response_appearance("use", adw::ResponseAppearance::Suggested);

    let choices = ms::choices(&drives);
    let first = ms::preselect(&choices, saved);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    list.set_widget_name("maya-drives");
    let mut rows = Vec::new();
    let mut group: Option<gtk::CheckButton> = None;
    for (i, c) in choices.iter().enumerate() {
        let check = gtk::CheckButton::new();
        check.set_valign(gtk::Align::Center);
        if let Some(g) = &group {
            check.set_group(Some(g));
        } else {
            group = Some(check.clone());
        }
        let subtitle = match &c.problem {
            Some(why) => format!("{}\n{why}", c.subtitle),
            None => c.subtitle.clone(),
        };
        let row = adw::ActionRow::builder()
            .title(&c.title)
            .subtitle(subtitle)
            .subtitle_lines(0)
            .use_markup(false)
            .build();
        row.set_widget_name(&format!("maya-drive-{i}"));
        row.add_prefix(&check);
        row.set_activatable_widget(Some(&check));
        row.set_sensitive(c.problem.is_none());
        list.append(&row);
        rows.push((check, c.clone()));
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(360)
        .child(&list)
        .build();

    let start = saved
        .map(Path::to_path_buf)
        .or_else(|| first.map(|i| choices[i].folder.clone()))
        .unwrap_or_else(|| home().join(ms::FOLDER));
    let entry = gtk::Entry::builder()
        .text(ms::shown(&start, &home()))
        .hexpand(true)
        .activates_default(true)
        .build();
    entry.set_widget_name("maya-models-folder");
    let choose = gtk::Button::with_label("Choose another folder…");
    choose.set_widget_name("maya-models-choose");
    // The folder gets the dialog's whole width (paths are long); the
    // button goes under it.
    choose.set_halign(gtk::Align::End);
    let line = gtk::Box::new(gtk::Orientation::Vertical, 6);
    line.append(&entry);
    line.append(&choose);
    let error = gtk::Label::new(None);
    error.set_wrap(true);
    error.set_xalign(0.0);
    error.add_css_class("error");
    error.set_visible(false);
    error.set_widget_name("maya-models-error");
    let folder_label = gtk::Label::new(Some("Folder"));
    folder_label.set_xalign(0.0);
    folder_label.add_css_class("heading");
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    column.append(&scroll);
    column.append(&folder_label);
    column.append(&line);
    column.append(&error);
    dialog.set_extra_child(Some(&column));

    let q = Rc::new(Question {
        dialog,
        rows,
        entry,
        error,
        choose,
        drives,
        fake,
        answered: RefCell::new(None),
    });
    for (check, c) in &q.rows {
        if c.folder == start {
            check.set_active(true);
        }
        let (p, folder) = (q.clone(), c.folder.clone());
        check.connect_toggled(move |b| {
            if b.is_active() {
                p.entry.set_text(&ms::shown(&folder, &home()));
            }
        });
    }
    let p = q.clone();
    q.entry.connect_changed(move |_| check(&p));
    let p = q.clone();
    q.choose.connect_clicked(move |b| {
        let fd = gtk::FileDialog::builder()
            .title("Folder for Maya's models")
            .modal(true)
            .build();
        let start = ms::resolve(&p.entry.text(), &home())
            .ok()
            .map(|s| {
                let mut s = s;
                while !s.exists() && s.pop() {}
                s
            })
            .filter(|s| s.is_dir())
            .unwrap_or_else(home);
        fd.set_initial_folder(Some(&gio::File::for_path(start)));
        let window = b.root().and_downcast::<gtk::Window>();
        let p = p.clone();
        fd.select_folder(window.as_ref(), gio::Cancellable::NONE, move |r| {
            if let Ok(f) = r
                && let Some(path) = f.path()
            {
                p.entry.set_text(&ms::shown(&path, &home()));
            }
        });
    });
    let p = q.clone();
    q.dialog.connect_response(None, move |_, response| {
        let answer = (response == "use")
            .then(|| ms::resolve(&p.entry.text(), &home()).ok())
            .flatten();
        if let Some(done) = p.answered.borrow_mut().take() {
            done(answer);
        }
    });
    q
}

/// Why the folder in the entry can't hold the models, or None.
fn folder_problem(q: &Question, folder: &Path) -> Option<String> {
    let (fs, writable, free) = if q.fake {
        let free = ms::drive_for(folder, &q.drives).map_or(u64::MAX, |d| d.free);
        ("local".to_string(), true, free)
    } else {
        gm_system::maya::folder_facts(folder)
    };
    ms::folder_problem(folder, &q.drives, &fs, writable, free)
}

/// Enables the folder button only for a folder the rules take, says why
/// not, and keeps the drive rows in step with the entry.
fn check(q: &Question) {
    let result = ms::resolve(&q.entry.text(), &home()).and_then(|f| match folder_problem(q, &f) {
        Some(why) => Err(why),
        None => Ok(f),
    });
    match &result {
        Ok(f) => {
            q.error.set_visible(false);
            q.dialog.set_response_enabled("use", true);
            for (check, c) in &q.rows {
                if &c.folder == f && !check.is_active() {
                    check.set_active(true);
                }
            }
        }
        Err(e) => {
            q.error.set_label(e);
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

async fn run(fake: Option<&Path>, args: &[String]) -> Result<(), String> {
    if let Some(fake) = fake {
        let _ = apps_page::append_line(&fake.join("maya-calls"), &args.join(" "));
        if fake.join(format!("maya-{}-fails", args[0])).exists() {
            return Err("That drive has 50 GB free. Maya's models need at least 100 GB.".into());
        }
        return Ok(());
    }
    if !Path::new(ms::GIMBAL_MAYA).exists() {
        return Err("Project Maya's tools aren't on this system yet.".into());
    }
    let mut argv: Vec<&std::ffi::OsStr> = vec![std::ffi::OsStr::new(ms::GIMBAL_MAYA)];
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
        Err(ms::failure_line(out.as_deref().unwrap_or("")))
    }
}

/// Checks the folder with gimbal-maya, then opens Maya's own setup in a
/// terminal (`gimbal-maya setup --models DIR`, not waited for: the person
/// answers Maya there). The tests' fake records both in `maya-calls`.
pub async fn run_setup(fake: Option<&Path>, dir: &Path) -> Result<(), String> {
    let dir_s = dir.display().to_string();
    run(fake, &["check".into(), "--models".into(), dir_s]).await?;
    let args = ms::setup_args(dir);
    if fake.is_some() {
        return run(fake, &args).await;
    }
    let mut argv: Vec<&std::ffi::OsStr> = vec![std::ffi::OsStr::new(ms::GIMBAL_MAYA)];
    argv.extend(args.iter().map(std::ffi::OsStr::new));
    gio::Subprocess::newv(
        &argv,
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// `gimbal-maya move --models DIR`, waited for.
pub async fn run_move(fake: Option<&Path>, dir: &Path) -> Result<(), String> {
    run(fake, &ms::move_args(dir)).await
}

fn fake_dir(page: &AppsPage) -> Option<PathBuf> {
    match &page.source {
        Source::Fake(dir) => Some(dir.clone()),
        Source::System => None,
    }
}

/// What the welcome and the Store say once the setup is open.
pub const SETUP_OPEN: &str = "Maya's setup is open in a terminal window. It asks which model to use and shows its size before downloading anything.";

/// After the Store (or anything else) set up the Maya recipe: the drive
/// question, then Maya's own setup in a terminal.
pub fn after_install(page: &Rc<AppsPage>) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        let fake = fake_dir(&p);
        let drives = load_drives(fake.as_deref()).await;
        let q = question(
            &format!("Project Maya is installed. {}", ms::QUESTION),
            "Not now",
            "Use this folder",
            drives,
            saved(fake.as_deref()).as_deref(),
            fake.is_some(),
        );
        p.maya_question.replace(Some(q.clone()));
        let parent = p.root.root().map(|r| r.upcast::<gtk::Widget>());
        let pp = p.clone();
        ask(parent.as_ref(), &q, move |answer| {
            pp.maya_question.replace(None);
            let Some(dir) = answer else {
                apps_page::confirm(
                    &pp,
                    "Project Maya is installed. To choose where its models go later, run gimbal-maya setup in a terminal.",
                );
                return;
            };
            let p = pp.clone();
            glib::spawn_future_local(async move {
                match run_setup(fake_dir(&p).as_deref(), &dir).await {
                    Ok(()) => apps_page::confirm(&p, SETUP_OPEN),
                    Err(why) => failed(&p, "Maya's setup didn't start", &why, "gimbal-maya setup"),
                }
            });
        });
    });
}

fn failed(page: &Rc<AppsPage>, heading: &str, why: &str, command: &str) {
    let d = adw::AlertDialog::builder()
        .heading(heading)
        .body(format!("{why} To try again, run {command} in a terminal."))
        .build();
    d.add_response("ok", "OK");
    apps_page::present(page, &d);
}

/// The app page's "Move models…": the question again, then
/// `gimbal-maya move` (Maya is stopped first and started again after).
pub fn move_models(page: &Rc<AppsPage>) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        let fake = fake_dir(&p);
        let current = saved(fake.as_deref());
        let drives = load_drives(fake.as_deref()).await;
        let heading = match &current {
            Some(c) => format!(
                "Move Maya's models? They're in {} now.",
                ms::shown(c, &home())
            ),
            None => ms::QUESTION.to_string(),
        };
        let q = question(
            &heading,
            "Cancel",
            "Move here",
            drives,
            None,
            fake.is_some(),
        );
        p.maya_question.replace(Some(q.clone()));
        let parent = p.root.root().map(|r| r.upcast::<gtk::Widget>());
        let pp = p.clone();
        ask(parent.as_ref(), &q, move |answer| {
            pp.maya_question.replace(None);
            let Some(dir) = answer else { return };
            if current.as_deref() == Some(dir.as_path()) {
                apps_page::confirm(&pp, "Maya's models are already there.");
                return;
            }
            let p = pp.clone();
            glib::spawn_future_local(async move {
                apps_page::set_note(&p, "Moving Maya's models… This can take a while.", false);
                let result = run_move(fake_dir(&p).as_deref(), &dir).await;
                apps_page::set_note(&p, "", false);
                match result {
                    Ok(()) => apps_page::confirm(
                        &p,
                        &format!("Maya's models are now in {}.", ms::shown(&dir, &home())),
                    ),
                    Err(why) => failed(&p, "Maya's models weren't moved", &why, "gimbal-maya move"),
                }
            });
        });
    });
}
