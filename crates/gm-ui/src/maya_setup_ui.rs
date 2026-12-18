// SPDX-License-Identifier: GPL-3.0-or-later
//! Project Maya's setup (gimbal-nix-prompts/HANDOFF-17, Phase 2): "Where
//! should Maya keep its models?" with the computer's drives, then
//! `gimbal-maya setup --models DIR` as the person, which opens Maya's own
//! setup in a terminal (it asks the model, GPUs and context, and shows the
//! download first). The welcome asks before its installs; the Store asks
//! once the recipe is installed; the app page's "Move models…" asks again
//! and runs `gimbal-maya move`. The question is AI-D12's shared one
//! (`place_ui`) with Maya's needs (gm-core's maya_setup).

use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::maya_setup as ms;

use crate::apps_page::{self, AppsPage, Source};
pub use crate::place_ui::{Question, ask, load_drives};

fn home() -> PathBuf {
    glib::home_dir()
}

/// Maya's question: AI-D12's drive-then-folder one, with Maya's needs.
pub const SPEC: crate::place_ui::Spec = crate::place_ui::Spec {
    need: ms::NEED,
    explain: ms::EXPLAIN,
    prefix: "maya",
    chooser: "Folder for Maya's models",
};

/// The question for Local AI's recommended Maya model (AI7b): no size
/// check of Maya's own comes after it.
pub const SPEC_PICK: crate::place_ui::Spec = crate::place_ui::Spec {
    explain: ms::EXPLAIN_PICK,
    ..SPEC
};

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
    drives: Vec<gm_core::place::Drive>,
    saved: Option<&Path>,
    fake: Option<&Path>,
) -> Rc<Question> {
    crate::place_ui::question(heading, cancel, accept, drives, saved, fake, SPEC)
}

/// The question before Maya's setup for Local AI's recommended model.
pub fn question_for_pick(
    heading: &str,
    cancel: &str,
    accept: &str,
    drives: Vec<gm_core::place::Drive>,
    saved: Option<&Path>,
    fake: Option<&Path>,
) -> Rc<Question> {
    crate::place_ui::question(heading, cancel, accept, drives, saved, fake, SPEC_PICK)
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
    // AI7b: the Local AI card asked for Maya's pick: the same question
    // starts its setup in Downloads instead of the terminal.
    let card = crate::local_ai_install::take_card_maya();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let fake = fake_dir(&p);
        let drives = load_drives(fake.as_deref()).await;
        let accept = match &card {
            Some((_, pick)) => format!("Install {}", pick.title),
            None => "Use this folder".to_string(),
        };
        let ask_with = if card.is_some() {
            question_for_pick
        } else {
            question
        };
        let q = ask_with(
            &format!("Project Maya is installed. {}", ms::QUESTION),
            "Not now",
            &accept,
            drives,
            saved(fake.as_deref()).as_deref(),
            fake.as_deref(),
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
            if let Some((local, pick)) = &card {
                crate::local_ai_install::maya_one_click(local, dir, pick);
                return;
            }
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
            fake.as_deref(),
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
