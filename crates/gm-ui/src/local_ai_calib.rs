// SPDX-License-Identifier: GPL-3.0-or-later
//! Calibration in Local AI (AI4b T4): in an opened model row, under Context
//! size, **Find the largest size that fits…** with its dialog (Quick or
//! Thorough and their times), the run's progress and **Stop**, and the
//! result: the two sizes, Thorough's table, **Use this size** and **Run
//! again**. An old result is greyed with why. Engines Gimbal can't size
//! (Strata, vLLM) get their own line instead.
//!
//! The director does the work (`calibrate`, `calibrate.cancel`,
//! `calibration` on its socket); nothing changes until **Use this size**,
//! which sets the context size as Context size does. **D16:** every widget
//! is named `agent-local-calib-…`, and none is built with AI off (the
//! director's rows aren't).

use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gimbal_ai::calibration::{Calibration, Fit, minutes_words};
use gimbal_ai::client::Failed;
use gimbal_ai::memory::mem_words;
use gimbal_ai::protocol::{CalibInfo, CalibProgress, ModelInfo, Status};
use gimbal_ai::quant::context_words;

use crate::local_ai_page::LocalAi;

fn row(name: &str, title: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .subtitle_lines(0)
        .build();
    r.set_widget_name(name);
    r
}

fn button(label: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.set_widget_name(name);
    b.set_valign(gtk::Align::Center);
    b
}

/// "Calibrating… 64K fits, trying 128K", "Calibrating… paused while you
/// use it".
pub fn progress_words(p: &CalibProgress) -> String {
    let mut s = progress_only(p);
    if !p.paused
        && let Some(left) = p.left_s
    {
        s.push_str(&format!(" · {} left", minutes_words(left)));
    }
    s
}

fn progress_only(p: &CalibProgress) -> String {
    if p.paused {
        return match p.why.as_deref() {
            Some("a request came in") => "Calibrating… paused while you use it".into(),
            Some("waiting for mains power") => "Calibrating… waiting for mains power".into(),
            _ => "Calibrating… waiting for a quiet minute".into(),
        };
    }
    if p.phase == "thorough" {
        return format!(
            "Calibrating… filling {} tokens ({} of {})",
            context_words(p.size),
            p.step,
            p.of
        );
    }
    match (p.size, p.at_all) {
        (0, _) => "Calibrating… finding a first size".into(),
        (s, Some(f)) => format!(
            "Calibrating… {} fits, trying {}",
            context_words(f),
            context_words(s)
        ),
        (s, None) => format!("Calibrating… trying {}", context_words(s)),
    }
}

/// The status group's line about calibration, if any.
pub fn status_line(s: &Status) -> Option<(String, String)> {
    match (&s.calibration, s.calibration_waiting.is_empty()) {
        (Some(p), _) => {
            let mut sub = progress_words(p);
            if !s.calibration_waiting.is_empty() {
                sub.push_str(&format!(
                    " · Waiting to calibrate: {}",
                    s.calibration_waiting.join(", ")
                ));
            }
            Some((format!("Calibrating {}", p.name), sub))
        }
        (None, false) => Some((
            "Waiting to calibrate".into(),
            s.calibration_waiting.join(", "),
        )),
        (None, true) => None,
    }
}

fn bold(s: &str) -> String {
    format!("<b>{}</b>", glib::markup_escape_text(s))
}

/// "Fits on the graphics cards: **96K** (full speed). Fits at all:
/// **384K** (part of the model in RAM)." in Pango markup.
pub fn result_markup(r: &Calibration) -> String {
    let mut s = match (&r.on_cards, &r.at_all) {
        (Some(c), Some(a)) if c.context != a.context => format!(
            "Fits on the graphics cards: {} (full speed). Fits at all: {} (part of the model in RAM).",
            bold(&context_words(c.context)),
            bold(&context_words(a.context))
        ),
        (Some(c), _) => format!(
            "Fits on the graphics cards: {} (full speed).",
            bold(&context_words(c.context))
        ),
        (None, Some(a)) => format!(
            "Largest size that fits: {}.",
            bold(&context_words(a.context))
        ),
        (None, None) => "No size fitted.".into(),
    };
    let fits: Vec<&Fit> = r.on_cards.iter().chain(r.at_all.iter()).collect();
    if fits.iter().any(|f| f.estimated) {
        s.push_str(" Estimated from Project Maya's own numbers.");
    }
    if let Some(f) = fits.iter().find(|f| f.under_reserve)
        && let Some(free) = f.screens_free_mib
    {
        s.push_str(&glib::markup_escape_text(&format!(
            " At {} it leaves {} free on the screens' card, under the memory kept for them.",
            context_words(f.context),
            mem_words(free)
        )));
    }
    for n in r
        .notes
        .iter()
        .filter(|n| n.contains("doesn't say") || n.contains("Capped"))
    {
        s.push(' ');
        s.push_str(&glib::markup_escape_text(n));
    }
    if !r.finished {
        s.push_str(" Stopped before the end: these are the sizes measured so far.");
    }
    let date = glib::DateTime::from_unix_local(r.date as i64)
        .ok()
        .and_then(|d| d.format("%B %-d").ok())
        .map(|d| d.to_string())
        .unwrap_or_default();
    if !date.is_empty() {
        s.push_str(&format!(" Measured {}.", glib::markup_escape_text(&date)));
    }
    s
}

/// What Use this size offers: (words, size), the on-the-cards size first.
pub fn choices(r: &Calibration) -> Vec<(String, u64)> {
    let mut v = Vec::new();
    if let Some(c) = &r.on_cards {
        v.push((
            format!("On the graphics cards: {}", context_words(c.context)),
            c.context,
        ));
    }
    if let Some(a) = &r.at_all
        && r.on_cards.as_ref().is_none_or(|c| c.context != a.context)
    {
        let words = if r.on_cards.is_some() {
            format!("At all: {}", context_words(a.context))
        } else {
            context_words(a.context)
        };
        v.push((words, a.context));
    }
    v
}

/// Thorough's table: length, prompt speed, writing speed, answered.
fn table(r: &Calibration) -> gtk::ListBoxRow {
    let grid = gtk::Grid::builder()
        .column_spacing(18)
        .row_spacing(4)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(12)
        .margin_end(12)
        .build();
    grid.set_widget_name("agent-local-calib-table");
    let head = ["Length", "Reading", "Writing", "Answered"];
    for (c, h) in head.iter().enumerate() {
        let l = gtk::Label::builder().label(*h).xalign(0.0).build();
        l.add_css_class("heading");
        grid.attach(&l, c as i32, 0, 1, 1);
    }
    for (i, row) in r.rows.iter().enumerate() {
        let cells = [
            context_words(row.length),
            row.prefill_tps
                .map_or("–".into(), |x| format!("{x:.0} tokens/s")),
            row.generate_tps
                .map_or("–".into(), |x| format!("{x:.1} tokens/s")),
            match (&row.error, row.answered, row.found) {
                (Some(_), _, _) | (None, false, _) => "No: it didn't fit".to_string(),
                (None, true, true) => "Yes".into(),
                (None, true, false) => "Yes, but didn't find the detail at the start".into(),
            },
        ];
        for (c, text) in cells.iter().enumerate() {
            let l = gtk::Label::builder()
                .label(text)
                .xalign(0.0)
                .wrap(true)
                .build();
            l.set_widget_name(&format!("agent-local-calib-cell-{}-{c}", i + 1));
            grid.attach(&l, c as i32, i as i32 + 1, 1, 1);
        }
    }
    let r = gtk::ListBoxRow::builder()
        .child(&grid)
        .activatable(false)
        .build();
    r.set_widget_name("agent-local-calib-table-row");
    r
}

/// The calibration rows of an opened model row, under Context size.
pub fn rows(page: &Rc<LocalAi>, expander: &adw::ExpanderRow, info: &ModelInfo) {
    if let Some(why) = &info.calibration_off {
        let r = row("agent-local-calib-off", "Largest size that fits");
        r.set_subtitle(&format!("{why}."));
        expander.add_row(&r);
        return;
    }
    let calib = page.director.calibs.borrow().get(&info.name).cloned();
    let status = page.director.status.borrow().clone();
    let running = status
        .as_ref()
        .and_then(|s| s.calibration.clone())
        .filter(|p| p.name == info.name);
    let waiting = status
        .as_ref()
        .is_some_and(|s| s.calibration_waiting.contains(&info.name));
    let main = row("agent-local-calib", "Largest size that fits");
    let result = calib.as_ref().and_then(|c| c.result.clone());
    let old = calib.as_ref().and_then(|c| c.old.clone());
    if let Some(p) = &running {
        let mut sub = progress_words(p);
        if let Some(r) = &result
            && !r.tries.is_empty()
        {
            let so_far: Vec<String> = r
                .tries
                .iter()
                .map(|t| {
                    format!(
                        "{}: {}",
                        context_words(t.context),
                        match t.outcome {
                            gimbal_ai::calibration::Outcome::OnCards => "on the cards",
                            gimbal_ai::calibration::Outcome::PartInRam => "part in RAM",
                            gimbal_ai::calibration::Outcome::Fits => "fits",
                            gimbal_ai::calibration::Outcome::TooBig => "too big",
                        }
                    )
                })
                .collect();
            sub.push_str(&format!(". So far: {}.", so_far.join(", ")));
        }
        main.set_subtitle(&sub);
        expander.set_subtitle(&progress_words(p));
    } else if waiting {
        main.set_subtitle("Waiting to calibrate");
        expander.set_subtitle("Waiting to calibrate");
    } else if let Some(r) = &result {
        main.set_use_markup(true);
        main.set_title("Largest size that fits");
        main.set_subtitle(&result_markup(r));
    } else {
        main.set_subtitle("Gimbal can measure it on this computer.");
    }
    if running.is_some() || waiting {
        let stop = button("Stop", "agent-local-calib-stop");
        let (p, n) = (page.clone(), info.name.clone());
        stop.connect_clicked(move |_| cancel(&p, &n));
        main.add_suffix(&stop);
    } else if result.is_some() {
        let again = button("Run again", "agent-local-calib-again");
        let (p, i) = (page.clone(), info.clone());
        again.connect_clicked(move |_| dialog(&p, &i));
        main.add_suffix(&again);
    } else {
        let find = button("Find the largest size that fits…", "agent-local-calib-find");
        let (p, i) = (page.clone(), info.clone());
        find.connect_clicked(move |_| dialog(&p, &i));
        main.add_suffix(&find);
    }
    expander.add_row(&main);
    let Some(r) = result.filter(|_| running.is_none() && !waiting) else {
        return;
    };
    if let Some(why) = &old {
        main.set_subtitle(&format!("{why} {}", strip_markup(&result_markup(&r))));
        main.set_use_markup(false);
        main.add_css_class("dim-label");
        main.set_widget_name("agent-local-calib-old");
    }
    let choices = choices(&r);
    if !choices.is_empty() {
        let use_row = row("agent-local-calib-use", "Use this size");
        let mut sub = "Sets the context size.".to_string();
        if info.loaded {
            sub.push_str(" It applies the next time the model is used.");
        }
        use_row.set_subtitle(&sub);
        let pick = if choices.len() > 1 {
            let names: Vec<&str> = choices.iter().map(|(w, _)| w.as_str()).collect();
            let dd = gtk::DropDown::from_strings(&names);
            dd.set_widget_name("agent-local-calib-choice");
            dd.set_selected(0);
            dd.set_valign(gtk::Align::Center);
            use_row.add_suffix(&dd);
            Some(dd)
        } else {
            None
        };
        let b = button("Use this size", "agent-local-calib-use-button");
        b.add_css_class("suggested-action");
        b.set_sensitive(old.is_none());
        let (p, n, sizes) = (
            page.clone(),
            info.name.clone(),
            choices.iter().map(|(_, s)| *s).collect::<Vec<_>>(),
        );
        b.connect_clicked(move |_| {
            let at = pick.as_ref().map_or(0, |d| d.selected() as usize);
            if let Some(size) = sizes.get(at) {
                crate::local_ai_director::set(
                    &p,
                    serde_json::json!({ "models": { n.clone(): { "context": size } } }),
                );
                crate::local_ai_page::note_pub(
                    &p,
                    &format!("{n}'s context size is {} now.", context_words(*size)),
                );
            }
        });
        use_row.add_suffix(&b);
        if old.is_some() {
            use_row.set_sensitive(false);
        }
        expander.add_row(&use_row);
    }
    if !r.rows.is_empty() {
        let t = table(&r);
        if old.is_some() {
            t.set_sensitive(false);
        }
        expander.add_row(&t);
    }
}

fn strip_markup(s: &str) -> String {
    s.replace("<b>", "").replace("</b>", "")
}

// ---------------------------------------------------------------- the dialog

/// The dialog: what calibration does, Quick or Thorough with their times,
/// the size Thorough fills, Start and Cancel. On battery, Start is off.
pub fn dialog(page: &Rc<LocalAi>, info: &ModelInfo) {
    let calib = page.director.calibs.borrow().get(&info.name).cloned();
    let (quick_s, thorough_s, battery, estimated) =
        calib.as_ref().map_or((300.0, 1800.0, false, false), |c| {
            (c.quick_s, c.thorough_s, c.on_battery, c.estimated)
        });
    let d = adw::AlertDialog::builder()
        .heading("Find the largest size that fits")
        .body(if estimated {
            "Gimbal loads this model once and works out the largest size from Project Maya's own numbers. Your work comes first: it stops whenever you use a local model and carries on after a quiet minute."
        } else {
            "Gimbal loads this model at bigger and bigger sizes and measures how much memory each one takes. Your work comes first: it stops whenever you use a local model and carries on after a quiet minute."
        })
        .build();
    d.set_widget_name("agent-local-calib-dialog");
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let quick = gtk::CheckButton::with_label(&format!("Quick: {}", minutes_words(quick_s)));
    quick.set_widget_name("agent-local-calib-quick");
    quick.set_active(true);
    let thorough =
        gtk::CheckButton::with_label(&format!("Thorough: {} or more", minutes_words(thorough_s)));
    thorough.set_widget_name("agent-local-calib-thorough");
    thorough.set_group(Some(&quick));
    let what = gtk::Label::builder()
        .label("Also fills the context with text to check that answers still come back, and measures speed. Very long contexts can take over an hour.")
        .wrap(true)
        .xalign(0.0)
        .margin_start(28)
        .css_classes(["caption", "dim-label"])
        .build();
    b.append(&quick);
    b.append(&thorough);
    b.append(&what);
    // Thorough's size, once Quick has two.
    let result = calib
        .as_ref()
        .and_then(|c| c.result.clone())
        .filter(|_| calib.as_ref().is_some_and(|c| c.old.is_none()));
    let two = result.as_ref().map(choices).filter(|c| c.len() > 1);
    let size = two.as_ref().map(|c| {
        let names: Vec<String> = c
            .iter()
            .map(|(w, _)| format!("Fill {}", w.to_lowercase()))
            .collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let dd = gtk::DropDown::from_strings(&refs);
        dd.set_widget_name("agent-local-calib-size");
        dd.set_selected(0);
        dd.set_margin_start(28);
        dd.set_sensitive(false);
        b.append(&dd);
        dd
    });
    if let Some(dd) = &size {
        let dd = dd.clone();
        thorough.connect_toggled(move |t| dd.set_sensitive(t.is_active()));
    }
    if battery {
        let l = gtk::Label::builder()
            .label("Plug in to calibrate.")
            .xalign(0.0)
            .css_classes(["warning"])
            .build();
        l.set_widget_name("agent-local-calib-battery");
        b.append(&l);
    }
    d.set_extra_child(Some(&b));
    d.add_response("cancel", "Cancel");
    d.add_response("start", "Start");
    d.set_response_appearance("start", adw::ResponseAppearance::Suggested);
    d.set_response_enabled("start", !battery);
    d.set_default_response(Some(if battery { "cancel" } else { "start" }));
    d.set_close_response("cancel");
    let (p, n) = (page.clone(), info.name.clone());
    let (th, sz) = (thorough.clone(), size.clone());
    d.connect_response(None, move |_, r| {
        p.director.calib_dialog.replace(None);
        if r == "start" {
            let mode = if th.is_active() { "thorough" } else { "quick" };
            let at_all = th.is_active() && sz.as_ref().is_some_and(|d| d.selected() == 1);
            start(&p, &n, mode, at_all);
        }
    });
    page.director.calib_dialog.replace(Some(d.clone()));
    crate::local_ai_page::present_pub(page, &d);
}

// ---------------------------------------------------------------- the socket

fn call(
    page: &Rc<LocalAi>,
    method: &'static str,
    params: serde_json::Value,
    done: impl FnOnce(&Rc<LocalAi>, Result<serde_json::Value, Failed>) + 'static,
) {
    let backend = page.backend.clone();
    let connects = page.director.connects.clone();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || {
            connects.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut c = gimbal_ai::client::Client::connect(
                &backend.socket(),
                Some(Duration::from_secs(600)),
            )?;
            c.call_value(method, params)
        })
        .await
        .unwrap_or_else(|_| {
            Err(Failed {
                message: "It stopped.".into(),
                code: None,
                data: None,
            })
        });
        done(&p, r);
        crate::local_ai_director::refresh(&p);
    });
}

fn start(page: &Rc<LocalAi>, name: &str, mode: &str, at_all: bool) {
    let n = name.to_string();
    call(
        page,
        "calibrate",
        serde_json::json!({ "name": name, "mode": mode, "at_all": at_all }),
        move |p, r| match r {
            Ok(_) => crate::local_ai_page::note_pub(
                p,
                &format!("{n} will be calibrated while the computer is quiet."),
            ),
            Err(e) => crate::local_ai_page::note_pub(p, &e.message),
        },
    );
}

fn cancel(page: &Rc<LocalAi>, name: &str) {
    let n = name.to_string();
    call(
        page,
        "calibrate.cancel",
        serde_json::json!({ "name": name }),
        move |p, r| {
            if r.is_ok() {
                crate::local_ai_page::note_pub(
                    p,
                    &format!("{n}'s calibration is stopped; what was measured is kept."),
                );
            }
        },
    );
}

/// Each model's stored calibration, read with the status (blocking).
pub fn read_all(
    c: &mut gimbal_ai::client::Client,
    models: &[ModelInfo],
) -> std::collections::BTreeMap<String, CalibInfo> {
    models
        .iter()
        .filter(|m| !m.offline && m.calibration_off.is_none())
        .filter_map(|m| {
            c.call::<CalibInfo>("calibration", serde_json::json!({ "name": m.name }))
                .ok()
                .map(|i| (m.name.clone(), i))
        })
        .collect()
}
