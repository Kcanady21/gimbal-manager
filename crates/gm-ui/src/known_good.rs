// SPDX-License-Identifier: GPL-3.0-or-later
//! Systems marked as known good, in the window
//! (gimbal-manager-prompts/M55-known-good-systems.md): the question before an
//! update (KG3), and the tests' stand-in for gimbald's `SetKnownGood`. The
//! marks themselves are on Settings → History's list (history_page.rs); the
//! rules and their words are `gm_core::generations`'.

use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::generations::{self as gens, Having, Offer};
use gm_system::Outcome;

use crate::apps_page::{self, AppsPage, Job};
use crate::history_page::{Paths, State};

/// "Update Gimbal OS?", open; kept for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub struct UpdateQuestion {
    pub dialog: adw::AlertDialog,
    pub row: adw::ActionRow,
    /// Missing when there's nothing to mark.
    pub check: Option<gtk::CheckButton>,
}

/// Both update buttons ask this. One check, off every time: a mark that sets
/// itself soon means nothing (KG1).
pub fn ask_update(page: &Rc<AppsPage>, keep_kernel: bool) {
    let state = State::read(&Paths::of(&page.source));
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title_lines(0)
        .subtitle_lines(0)
        .build();
    row.set_widget_name("update-known-good");
    let mut check = None;
    let mut mark = None;
    match state.offer() {
        Offer::Mark { system, instead } => {
            row.set_title("Mark the system you have now as known good first");
            let mut words = Vec::new();
            if let Having::Started(n) = system {
                words.push(gens::started_words(&state.system_date(n)));
            }
            words.push("It stays in History and the boot menu until you remove the mark.".into());
            words.extend(instead.map(|n| state.gives_way_words(n)));
            row.set_subtitle(&words.join(" "));
            let c = gtk::CheckButton::builder()
                .valign(gtk::Align::Center)
                .build();
            c.set_widget_name("update-mark-good");
            row.add_prefix(&c);
            row.set_activatable_widget(Some(&c));
            check = Some(c);
            mark = Some((system.number(), instead));
        }
        Offer::Already => {
            row.set_title("The system you have now is marked as known good");
            row.add_prefix(&gtk::Image::from_icon_name("starred-symbolic"));
        }
        Offer::NotKept => {
            row.set_title("The system you have now can't be marked as known good");
            row.set_subtitle("It isn't in History any more.");
        }
    }
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    list.append(&row);
    let dialog = adw::AlertDialog::builder()
        .heading("Update Gimbal OS?")
        .extra_child(&list)
        .build();
    if keep_kernel {
        dialog.set_body("Your current kernel stays.");
    }
    dialog.add_responses(&[("cancel", "Cancel"), ("update", "Update")]);
    dialog.set_response_appearance("update", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("update"));
    dialog.set_close_response("cancel");
    let (p, c) = (page.clone(), check.clone());
    dialog.connect_response(None, move |_, response| {
        p.update_question.replace(None);
        if response == "update" {
            let mark = mark.filter(|_| c.as_ref().is_some_and(|c| c.is_active()));
            apps_page::run(&p, Job::SystemUpdate { keep_kernel, mark });
        }
    });
    page.update_question.replace(Some(Rc::new(UpdateQuestion {
        dialog: dialog.clone(),
        row,
        check,
    })));
    dialog.present(Some(&page.library_nav));
}

/// The stand-in's gimbald for `Job::KnownGood`: the marks' links beside the
/// stand-in's profile, as the real one makes them. `known-good-fails` makes
/// it answer as when the boot menu can't be written.
pub fn fake_mark(
    dir: &Path,
    generation: u32,
    date: &str,
    good: bool,
    instead: Option<u32>,
) -> Outcome {
    use std::os::unix::fs::symlink;
    let done = |ok, message: String| Outcome { ok, message };
    if dir.join("known-good-fails").exists() {
        return done(
            false,
            "The boot menu couldn't be updated, so the system wasn't marked. The log is under Details."
                .into(),
        );
    }
    let profile = dir.join("profiles/system");
    let kept = gens::kept(&profile);
    let marks = gens::marks(&profile);
    let Some(system) = kept
        .iter()
        .find(|g| g.number == generation)
        .map(|g| g.system.clone())
    else {
        return done(
            false,
            "That system is no longer kept, so it can't be marked.".into(),
        );
    };
    let remove = |n: u32| {
        let own = gens::mark_profile(&profile, n);
        let link = own.with_file_name(format!("{}{n}-1-link", gens::MARK_PREFIX));
        let _ = std::fs::remove_file(link);
        let _ = std::fs::remove_file(own);
    };
    if good {
        if let Some(old) = instead {
            remove(old);
        } else if let Some(oldest) = gens::gives_up(&marks) {
            return done(false, gens::marks_full(&oldest.number.to_string()));
        }
        let own = gens::mark_profile(&profile, generation);
        let link = format!("{}{generation}-1-link", gens::MARK_PREFIX);
        let _ = std::fs::create_dir_all(own.parent().unwrap_or(dir));
        let _ = symlink(system, own.with_file_name(&link));
        let _ = symlink(link, own);
        done(
            true,
            format!("Marked the system from {date} as known good."),
        )
    } else {
        if let Some(m) = gens::marked(&marks, &system) {
            remove(m.number);
        }
        done(true, "Removed the mark.".into())
    }
}
