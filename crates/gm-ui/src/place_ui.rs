// SPDX-License-Identifier: GPL-3.0-or-later
//! Where things go (SCOPE-AI.md, AI-D12): the drive first, then the folder,
//! both prefilled. The rows are the drives (the one used last offered
//! first; the first time, the engine's own pick), each with the models
//! folder used on it before, else a new `Models` at its top. Any other
//! folder can be typed or chosen. The rules are gm-core's `place`; the
//! answer joins `gimbal-ai`'s models folders, and is remembered as that
//! drive's folder and the drive used last.
//!
//! Project Maya's question (`maya_setup_ui`) and Strata's, after its
//! install, are uses of it.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::place::{self, Choice, Drive, Need};

/// What to do with the answer: the folder, or None for the way out.
type Answer = Box<dyn FnOnce(Option<PathBuf>)>;

/// What differs between engines.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    pub need: Need,
    /// The line under the heading.
    pub explain: &'static str,
    /// Widget names start with it (`maya-models-dialog`).
    pub prefix: &'static str,
    /// The folder chooser's title.
    pub chooser: &'static str,
}

/// The question, kept so tests can answer it.
pub struct Question {
    pub dialog: adw::AlertDialog,
    /// One row per drive, in the order shown.
    pub rows: Vec<(gtk::CheckButton, Choice)>,
    pub entry: gtk::Entry,
    pub error: gtk::Label,
    pub choose: gtk::Button,
    drives: Vec<Drive>,
    spec: Spec,
    /// Tests: folders are checked against the drives only, and the answer
    /// is kept in their scratch `gimbal-ai` settings.
    fake: Option<PathBuf>,
    answered: RefCell<Option<Answer>>,
}

fn home() -> PathBuf {
    glib::home_dir()
}

/// `gimbal-ai`'s folders: the person's, or the tests' scratch home.
pub fn ai_dirs(fake: Option<&Path>) -> gimbal_ai::Dirs {
    match fake {
        Some(dir) => gimbal_ai::Dirs::under(&dir.join("ai-home")),
        None => gimbal_ai::Dirs::from_env(),
    }
}

/// The question. `heading` is the question itself (or "… is installed.
/// …" after the fact); `cancel` names the way out and `accept` the button
/// that takes the folder; `saved` is the engine's own folder, offered first.
pub fn question(
    heading: &str,
    cancel: &str,
    accept: &str,
    drives: Vec<Drive>,
    saved: Option<&Path>,
    fake: Option<&Path>,
    spec: Spec,
) -> Rc<Question> {
    let p = spec.prefix;
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(spec.explain)
        .default_response("use")
        .close_response("cancel")
        .build();
    dialog.set_widget_name(&format!("{p}-models-dialog"));
    dialog.add_response("cancel", cancel);
    dialog.add_response("use", accept);
    dialog.set_response_appearance("use", adw::ResponseAppearance::Suggested);

    let settings = gimbal_ai::Settings::load(&ai_dirs(fake).settings());
    let per_drive = settings.per_drive.clone();
    // A drive offers the engine's own saved folder when that's on it (an
    // existing install keeps its folder), else the models folder used on it
    // before, else `Models`.
    let saved_on =
        saved.and_then(|s| place::drive_for(s, &drives).map(|d| (d.base.clone(), s.to_path_buf())));
    let folder_for = move |d: &Drive| -> Option<PathBuf> {
        saved_on
            .as_ref()
            .filter(|(base, _)| *base == d.base)
            .map(|(_, s)| s.clone())
            .or_else(|| d.uuid.as_ref().and_then(|u| per_drive.get(u).cloned()))
    };
    let choices = place::choices(&drives, &spec.need, &folder_for);
    let first = place::preselect(
        &choices,
        saved,
        settings.last_drive.as_deref(),
        spec.need.first,
    );
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    list.set_widget_name(&format!("{p}-drives"));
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
        row.set_widget_name(&format!("{p}-drive-{i}"));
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
        .unwrap_or_else(|| home().join(place::FOLDER));
    let entry = gtk::Entry::builder()
        .text(place::shown(&start, &home()))
        .hexpand(true)
        .activates_default(true)
        .build();
    entry.set_widget_name(&format!("{p}-models-folder"));
    let choose = gtk::Button::with_label("Choose another folder…");
    choose.set_widget_name(&format!("{p}-models-choose"));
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
    error.set_widget_name(&format!("{p}-models-error"));
    let drive_label = gtk::Label::new(Some("Drive"));
    drive_label.set_xalign(0.0);
    drive_label.add_css_class("heading");
    let folder_label = gtk::Label::new(Some("Folder"));
    folder_label.set_xalign(0.0);
    folder_label.add_css_class("heading");
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    column.append(&drive_label);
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
        spec,
        fake: fake.map(Path::to_path_buf),
        answered: RefCell::new(None),
    });
    for (check, c) in &q.rows {
        if c.folder == start {
            check.set_active(true);
        }
        let (p, folder) = (q.clone(), c.folder.clone());
        check.connect_toggled(move |b| {
            if b.is_active() {
                p.entry.set_text(&place::shown(&folder, &home()));
            }
        });
    }
    let p = q.clone();
    q.entry.connect_changed(move |_| check(&p));
    let p = q.clone();
    q.choose.connect_clicked(move |b| {
        let fd = gtk::FileDialog::builder()
            .title(p.spec.chooser)
            .modal(true)
            .build();
        let start = place::resolve(&p.entry.text(), &home(), &p.spec.need)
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
                p.entry.set_text(&place::shown(&path, &home()));
            }
        });
    });
    let p = q.clone();
    q.dialog.connect_response(None, move |_, response| {
        let answer = (response == "use")
            .then(|| place::resolve(&p.entry.text(), &home(), &p.spec.need).ok())
            .flatten();
        if let Some(f) = &answer {
            remember(&p, f);
        }
        if let Some(done) = p.answered.borrow_mut().take() {
            done(answer);
        }
    });
    q
}

/// The answer joins `gimbal-ai`'s models folders, and is that drive's
/// folder and the drive used last (AI-D12).
fn remember(q: &Question, folder: &Path) {
    let dirs = ai_dirs(q.fake.as_deref());
    let mut s = gimbal_ai::Settings::load(&dirs.settings());
    let uuid = place::drive_for(folder, &q.drives).and_then(|d| d.uuid.clone());
    s.chose(folder, uuid.as_deref());
    let _ = s.save(&dirs.settings());
}

/// Why the folder in the entry can't hold the files, or None.
fn folder_problem(q: &Question, folder: &Path) -> Option<String> {
    let (fs, writable, free) = if q.fake.is_some() {
        let free = place::drive_for(folder, &q.drives).map_or(u64::MAX, |d| d.free);
        ("local".to_string(), true, free)
    } else {
        gm_system::maya::folder_facts(folder)
    };
    place::folder_problem(folder, &q.drives, &fs, writable, free, &q.spec.need)
}

/// Enables the folder button only for a folder the rules take, says why
/// not, and keeps the drive rows in step with the entry.
fn check(q: &Question) {
    let result = place::resolve(&q.entry.text(), &home(), &q.spec.need).and_then(|f| {
        match folder_problem(q, &f) {
            Some(why) => Err(why),
            None => Ok(f),
        }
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

/// The drives, off the main thread. Tests read `maya-lsblk.json` from the
/// fake folder (every drive writable).
pub async fn load_drives(fake: Option<&Path>) -> Vec<Drive> {
    let home = home();
    if let Some(dir) = fake {
        let json = std::fs::read_to_string(dir.join("maya-lsblk.json")).unwrap_or_default();
        return place::parse_lsblk(&json, &home, &Default::default());
    }
    gio::spawn_blocking(move || gm_system::maya::drives(&home))
        .await
        .unwrap_or_default()
}

/// What Strata's question says (AI-D12): its data folder goes in a
/// `Strata` folder inside the folder chosen.
pub const STRATA: Spec = Spec {
    need: Need {
        engine: "Strata",
        whose: "Strata's models",
        // Strata's smallest models are about 20 GB (Qwen 3.6 35B-A3B at
        // 4 bits); its docs give no minimum of their own.
        min_free: 25_000_000_000,
        hard_disk_ok: false,
        first: place::FirstPick::MainDrive,
    },
    explain: "Strata keeps its models and its work in a Strata folder there. Each model is 15–30 GB.",
    prefix: "strata",
    chooser: "Folder for Strata's models",
};

pub const STRATA_QUESTION: &str = "Where should Strata keep its models?";

/// After Strata's AppImage is installed (the Engines row's Install): when
/// Strata has no data folder yet, the question, then Strata's `data_dir`
/// is set to a `Strata` folder in the folder chosen. An existing data
/// folder is left as it is.
pub fn strata_after_install(page: &Rc<crate::apps_page::AppsPage>) {
    let fake = match &page.source {
        crate::apps_page::Source::Fake(dir) => Some(dir.clone()),
        crate::apps_page::Source::System => None,
    };
    let dirs = ai_dirs(fake.as_deref());
    if gm_system::local_ai::strata_data_dir(&dirs.data_home).is_some() {
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        let drives = load_drives(fake.as_deref()).await;
        let q = question(
            &format!("Strata is installed. {STRATA_QUESTION}"),
            "Strata's own choice",
            "Use this folder",
            drives,
            None,
            fake.as_deref(),
            STRATA,
        );
        p.strata_question.replace(Some(q.clone()));
        let parent = p.root.root().map(|r| r.upcast::<gtk::Widget>());
        let pp = p.clone();
        ask(parent.as_ref(), &q, move |answer| {
            pp.strata_question.replace(None);
            let Some(dir) = answer else { return };
            let home = if fake.is_some() {
                dirs.home.clone()
            } else {
                home()
            };
            let data = dir.join("Strata");
            let now = glib::DateTime::now_utc()
                .map(|d| d.to_unix() as f64)
                .unwrap_or(0.0);
            let done = gm_system::local_ai::make_models_folder(&dir, &home).and_then(|()| {
                gm_system::local_ai::set_strata_data_dir(&dirs.data_home, &data, now)
            });
            match done {
                Ok(()) => crate::apps_page::confirm(
                    &pp,
                    &format!(
                        "Strata keeps its models in {}.",
                        place::shown(&data, &glib::home_dir())
                    ),
                ),
                Err(why) => {
                    crate::apps_page::confirm(&pp, &format!("Strata's folder wasn't set: {why}"))
                }
            }
        });
    });
}
