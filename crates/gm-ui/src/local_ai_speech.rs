// SPDX-License-Identifier: GPL-3.0-or-later
//! Local AI → **Speech** (SCOPE-AI.md AI9, AI-D24): two switches, both off
//! out of the box.
//!
//! - **Speech to text**: apps send a recording to Local AI's address
//!   (`/v1/audio/transcriptions`) and get the words back, through
//!   whisper.cpp.
//! - **Read text aloud**: apps send text (`/v1/audio/speech`) and get
//!   spoken audio back, through sherpa-onnx (Kokoro's voices, or Piper's on
//!   slow computers).
//!
//! Turning one on says what it installs, asks where the model goes
//! (AI-D12), installs the program from NixOS through the Store's page, and
//! downloads the model the director's table picks for this computer (or
//! uses one already found). Its row then follows the director's status:
//! downloading, not installed, ready, running. **Test** records five
//! seconds and shows the words, or reads a sentence aloud, through the
//! same address apps use. Off stops it and keeps the model.
//!
//! **D16:** nothing here shows or runs with AI off. Widget names start
//! `agent-local-ai-speech-`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gimbal_ai::model::{Format, Model};
use gimbal_ai::protocol::SpeechLine;
use gimbal_ai::quant::size_words;
use gimbal_ai::recommend::SpeechPick;
use gm_core::local_ai as la;
use gm_core::place::{FirstPick, Need};
use serde_json::{Value, json};

use crate::local_ai_page::LocalAi;

/// Room kept free beyond the download (the director checks the same).
const SPARE: u64 = 2_000_000_000;

/// One switch's row and its Test.
pub struct Row {
    pub row: adw::ActionRow,
    pub switch: gtk::Switch,
    pub install: gtk::Button,
    pub test: gtk::Button,
    pub test_box: gtk::Box,
    /// Reading aloud's sentence.
    pub entry: Option<gtk::Entry>,
    pub result: gtk::Label,
}

pub struct Parts {
    pub group: adw::PreferencesGroup,
    pub to_text: Row,
    pub aloud: Row,
    /// The director's picks for this computer (`recommend`'s `speech`).
    pub picks: RefCell<(Option<SpeechPick>, Option<SpeechPick>)>,
    /// The Turn on dialog while it's open (tests).
    pub dialog: RefCell<Option<adw::AlertDialog>>,
    pub question: RefCell<Option<Rc<crate::place_ui::Question>>>,
}

fn which_id(to_text: bool) -> &'static str {
    if to_text { "to_text" } else { "aloud" }
}

fn make_row(to_text: bool) -> Row {
    let (id, title) = if to_text {
        ("to-text", "Speech to text")
    } else {
        ("aloud", "Read text aloud")
    };
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    row.set_widget_name(&format!("agent-local-ai-speech-{id}"));
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    switch.set_widget_name(&format!("agent-local-ai-speech-{id}-switch"));
    let install = gtk::Button::with_label("Install");
    install.set_widget_name(&format!("agent-local-ai-speech-{id}-install"));
    install.set_valign(gtk::Align::Center);
    install.set_visible(false);
    let test = gtk::Button::with_label(if to_text { "Record" } else { "Speak" });
    test.set_widget_name(&format!("agent-local-ai-speech-{id}-test"));
    test.set_valign(gtk::Align::Center);
    row.add_suffix(&install);
    row.add_suffix(&switch);
    row.set_activatable_widget(Some(&switch));
    let test_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    test_box.set_margin_start(12);
    test_box.set_margin_end(12);
    test_box.set_margin_top(6);
    test_box.set_widget_name(&format!("agent-local-ai-speech-{id}-testbox"));
    let entry = (!to_text).then(|| {
        let e = gtk::Entry::builder()
            .text("Hello! This is how I sound.")
            .hexpand(true)
            .build();
        e.set_widget_name("agent-local-ai-speech-aloud-text");
        test_box.append(&e);
        e
    });
    test_box.append(&test);
    let result = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .hexpand(to_text)
        .selectable(true)
        .build();
    result.set_widget_name(&format!("agent-local-ai-speech-{id}-result"));
    if to_text {
        test_box.prepend(&result);
    } else {
        test_box.append(&result);
    }
    test_box.set_visible(false);
    Row {
        row,
        switch,
        install,
        test,
        test_box,
        entry,
        result,
    }
}

pub fn build() -> Parts {
    let group = adw::PreferencesGroup::builder()
        .title("Speech")
        .description("Apps that use Local AI can send recordings to get the words, or text to hear it read aloud. Off until you turn it on; nothing is installed or running before.")
        .build();
    group.set_widget_name("agent-local-ai-speech");
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    let to_text = make_row(true);
    let aloud = make_row(false);
    list.append(&to_text.row);
    list.append(&aloud.row);
    group.add(&list);
    group.add(&to_text.test_box);
    group.add(&aloud.test_box);
    Parts {
        group,
        to_text,
        aloud,
        picks: RefCell::default(),
        dialog: RefCell::default(),
        question: RefCell::default(),
    }
}

fn row_of(page: &LocalAi, to_text: bool) -> &Row {
    if to_text {
        &page.speech.to_text
    } else {
        &page.speech.aloud
    }
}

pub fn connect(page: &Rc<LocalAi>) {
    for to_text in [true, false] {
        let r = row_of(page, to_text);
        let p = page.clone();
        r.switch.connect_state_set(move |sw, on| {
            // draw() sets the switch to what's saved: that's no change.
            let was = line(&p, to_text).map_or_else(|| saved_on(&p, to_text), |l| l.on);
            if on && !was {
                // Turning on asks first; the switch follows the answer.
                sw.set_state(false);
                ask_turn_on(&p, to_text);
                return glib::Propagation::Stop;
            }
            if !on && was {
                turn_off(&p, to_text);
            }
            glib::Propagation::Proceed
        });
        let p = page.clone();
        r.install
            .connect_clicked(move |_| install_program(&p, to_text));
        let p = page.clone();
        r.test.connect_clicked(move |_| {
            if to_text {
                test_record(&p);
            } else {
                test_speak(&p);
            }
        });
    }
}

/// The director's line for a switch (None while it isn't running).
pub fn line(page: &LocalAi, to_text: bool) -> Option<SpeechLine> {
    page.director.status.borrow().as_ref().map(|s| {
        if to_text {
            s.speech.to_text.clone()
        } else {
            s.speech.aloud.clone()
        }
    })
}

/// The settings file's switch, when the director doesn't run.
fn saved_on(page: &LocalAi, to_text: bool) -> bool {
    let s = gimbal_ai::Settings::load(&page.backend.dirs().settings());
    if to_text {
        s.speech.to_text.on
    } else {
        s.speech.aloud.on
    }
}

/// Either switch is on (the director must run for it).
pub fn any_on(page: &LocalAi) -> bool {
    saved_on(page, true) || saved_on(page, false)
}

/// The row's line in words.
pub fn row_words(l: Option<&SpeechLine>, saved: bool) -> String {
    let Some(l) = l else {
        return if saved {
            "Starting Local AI…".into()
        } else {
            "Off".into()
        };
    };
    if !l.on {
        return "Off".into();
    }
    if !l.ready {
        return l.why.clone().unwrap_or_else(|| "Not ready yet.".into());
    }
    let mut parts = vec!["Ready".to_string()];
    if let Some(m) = &l.model {
        parts.push(m.clone());
    }
    if let Some(v) = &l.voice {
        parts.push(format!("voice {v}"));
    }
    if l.running {
        parts.push(match l.device.as_deref() {
            Some("processor") => {
                "Running on the processor (slower): the graphics cards are full or there are none"
                    .into()
            }
            _ => "Running on the graphics card".into(),
        });
    }
    parts.join(" · ")
}

/// Redraws the two rows (after every status).
pub fn draw(page: &Rc<LocalAi>) {
    let on = crate::local_ai_page::ai_on_pub(page);
    page.speech.group.set_visible(on);
    if !on {
        return;
    }
    for to_text in [true, false] {
        let r = row_of(page, to_text);
        let l = line(page, to_text);
        let saved = saved_on(page, to_text);
        r.row.set_subtitle(&row_words(l.as_ref(), saved));
        let is_on = l.as_ref().map_or(saved, |l| l.on);
        if r.switch.state() != is_on || r.switch.is_active() != is_on {
            r.switch.set_state(is_on);
            r.switch.set_active(is_on);
        }
        let missing = l
            .as_ref()
            .and_then(|l| l.why.as_deref())
            .is_some_and(|w| w.contains("isn't installed"));
        r.install.set_visible(is_on && missing);
        r.test_box
            .set_visible(l.as_ref().is_some_and(|l| l.on && l.ready));
    }
}

fn note(page: &Rc<LocalAi>, text: &str) {
    crate::local_ai_page::note_pub(page, text);
}

/// The models already found for a switch, biggest first.
fn found_models(page: &LocalAi, to_text: bool) -> Vec<Model> {
    let mut v: Vec<Model> = page
        .found
        .borrow()
        .as_ref()
        .map(|f| {
            f.models
                .iter()
                .filter(|m| !m.offline)
                .filter(|m| {
                    if to_text {
                        m.format == Format::Whisper
                    } else {
                        matches!(m.format, Format::Kokoro | Format::Piper)
                    }
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|m| std::cmp::Reverse(m.size));
    v
}

/// The stable name the director knows a model by.
fn stable_name(page: &LocalAi, m: &Model) -> Option<String> {
    page.director
        .infos
        .borrow()
        .iter()
        .find(|i| i.key == m.key)
        .map(|i| i.name.clone())
}

/// The program is on this computer.
fn program_installed(page: &LocalAi, to_text: bool) -> bool {
    let program = if to_text {
        "whisper-server"
    } else {
        "sherpa-onnx-offline-tts"
    };
    if let Some(d) = &page.backend.fake {
        return d.join("bin").join(program).exists();
    }
    use gimbal_ai::sys::Runner;
    gimbal_ai::sys::System.find(program).is_some()
}

/// The Turn on dialog's body.
pub fn turn_on_words(
    to_text: bool,
    package: &str,
    have_program: bool,
    existing: Option<&str>,
    pick: Option<&SpeechPick>,
) -> String {
    let program = la::speech_program(to_text);
    let mut parts = Vec::new();
    if !have_program {
        parts.push(format!(
            "Gimbal installs {program} (from NixOS, the package {package})"
        ));
    }
    match (existing, pick) {
        (Some(name), _) => parts.push(format!("uses {name}, which is already on this computer")),
        (None, Some(p)) => parts.push(format!("downloads {} ({})", p.title, size_words(p.total()))),
        (None, None) => {}
    }
    let first = if parts.is_empty() {
        "Everything it needs is already on this computer.".to_string()
    } else {
        let mut s = parts.join(" and ");
        if have_program {
            s = format!("Gimbal {s}");
        }
        format!("{s}.")
    };
    let what = if to_text {
        "Apps that use Local AI can then send recordings and get the words back."
    } else {
        "Apps that use Local AI can then send text and hear it read aloud."
    };
    let expect = pick.map(|p| format!(" {}", p.expect)).unwrap_or_default();
    format!("{first} {what}{expect} Nothing is sent off this computer.")
}

/// Turning a switch on: what it installs, then (if a download is needed)
/// where the model goes.
pub fn ask_turn_on(page: &Rc<LocalAi>, to_text: bool) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        // The director must run to download and answer.
        crate::local_ai_director::set_service(&p, true, false);
        crate::local_ai_director::watch(&p);
        if let Ok(v) = crate::local_ai_install::call(&p, "recommend", json!({})).await {
            let pick = |k: &str| serde_json::from_value::<SpeechPick>(v["speech"][k].clone()).ok();
            p.speech.picks.replace((pick("to_text"), pick("aloud")));
        }
        let pick = {
            let picks = p.speech.picks.borrow();
            if to_text {
                picks.0.clone()
            } else {
                picks.1.clone()
            }
        };
        let existing = found_models(&p, to_text).into_iter().next();
        let package = la::speech_package(to_text, &p.gpus_pub());
        let have = program_installed(&p, to_text);
        let heading = if to_text {
            "Turn on speech to text?"
        } else {
            "Turn on reading aloud?"
        };
        let body = turn_on_words(
            to_text,
            package,
            have,
            existing.as_ref().map(|m| m.name.as_str()),
            pick.as_ref(),
        );
        let d = adw::AlertDialog::new(Some(heading), Some(&body));
        d.add_responses(&[("cancel", "Cancel"), ("on", "Turn On")]);
        d.set_response_appearance("on", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("on"));
        d.set_close_response("cancel");
        d.set_widget_name("agent-local-ai-speech-dialog");
        let pp = p.clone();
        d.connect_response(None, move |_, r| {
            pp.speech.dialog.replace(None);
            if r != "on" {
                draw(&pp);
                return;
            }
            turn_on(&pp, to_text, existing.clone(), pick.clone(), have);
        });
        p.speech.dialog.replace(Some(d.clone()));
        let parent = p.root.root().map(|r| r.upcast::<gtk::Widget>());
        d.present(parent.as_ref());
    });
}

fn turn_on(
    page: &Rc<LocalAi>,
    to_text: bool,
    existing: Option<Model>,
    pick: Option<SpeechPick>,
    have_program: bool,
) {
    let which = which_id(to_text);
    if !have_program {
        install_program(page, to_text);
    }
    if let Some(m) = existing {
        let mut sw = json!({"on": true});
        if let Some(n) = stable_name(page, &m) {
            sw["model"] = json!(n);
        }
        crate::local_ai_director::set(page, json!({"speech": {which: sw}}));
        note(page, "Turned on.");
        return;
    }
    let Some(pick) = pick else {
        crate::local_ai_director::set(page, json!({"speech": {which: {"on": true}}}));
        note(
            page,
            "Turned on, but Gimbal has no model to suggest for this computer.",
        );
        return;
    };
    let p = page.clone();
    ask_place(page, pick.total(), move |folder| {
        crate::local_ai_director::set(&p, json!({"speech": {which: {"on": true}}}));
        let mut params = json!({
            "repo": pick.repo, "revision": pick.revision, "folder": folder,
            "title": pick.title,
            "then": {"speech": which, "voice": pick.voice},
        });
        if pick.all {
            params["all"] = json!(true);
        } else {
            params["files"] = json!(pick.files);
        }
        let pp = p.clone();
        glib::spawn_future_local(async move {
            match crate::local_ai_install::call(&pp, "models.download", params).await {
                Ok(_) => note(
                    &pp,
                    "Downloading its model. It carries on with this window closed.",
                ),
                Err(e) => note(&pp, &e),
            }
            crate::local_ai_install::refresh_downloads(&pp);
            crate::local_ai_director::refresh(&pp);
        });
    });
}

/// AI-D12's question for the model.
fn ask_place(page: &Rc<LocalAi>, bytes: u64, done: impl FnOnce(PathBuf) + 'static) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        let fake = p.backend.fake.clone();
        let drives = crate::place_ui::load_drives(fake.as_deref()).await;
        let spec = crate::place_ui::Spec {
            need: Need {
                engine: "this model",
                whose: "the model",
                min_free: bytes + SPARE,
                hard_disk_ok: true,
                first: FirstPick::MainDrive,
            },
            explain: "Gimbal downloads it into a folder of its own there and adds that folder to the ones it looks in.",
            prefix: "agent-local-ai-speech-place",
            chooser: "Folder for models",
        };
        let q = crate::place_ui::question(
            &format!("Where should the model go? It needs {}.", size_words(bytes)),
            "Cancel",
            "Download",
            drives,
            None,
            fake.as_deref(),
            spec,
        );
        p.speech.question.replace(Some(q.clone()));
        let parent = p.root.root().map(|r| r.upcast::<gtk::Widget>());
        let pp = p.clone();
        crate::place_ui::ask(parent.as_ref(), &q, move |answer| {
            pp.speech.question.replace(None);
            match answer {
                Some(dir) => done(dir),
                None => draw(&pp),
            }
        });
    });
}

/// Install: the Store's page for the NixOS package (D13), as llama.cpp's
/// engine row does.
pub fn install_program(page: &Rc<LocalAi>, to_text: bool) {
    let attr = la::speech_package(to_text, &page.gpus_pub());
    if let Some(d) = &page.backend.fake {
        let _ = crate::apps_page::append_line(&d.join("ai-installs"), &format!("nix {attr}"));
        note(
            page,
            &format!("Installing {}…", la::speech_program(to_text)),
        );
        return;
    }
    crate::local_ai_page::install_package_pub(page, attr, la::speech_program(to_text));
}

/// Off: stops it (the director, at once) and keeps the model; a download
/// for it is cancelled.
fn turn_off(page: &Rc<LocalAi>, to_text: bool) {
    let which = which_id(to_text);
    crate::local_ai_director::set(page, json!({"speech": {which: {"on": false}}}));
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Ok(v) = crate::local_ai_install::call(&p, "models.downloads", json!({})).await {
            for j in v.as_array().into_iter().flatten() {
                let mine = j["then"]["speech"].as_str() == Some(which);
                let open = matches!(j["state"].as_str(), Some("running" | "paused" | "failed"));
                if mine
                    && open
                    && let Some(id) = j["job"].as_u64()
                {
                    let _ = crate::local_ai_install::call(
                        &p,
                        "models.download.cancel",
                        json!({ "job": id }),
                    )
                    .await;
                }
            }
        }
        crate::local_ai_install::refresh_downloads(&p);
        crate::local_ai_director::refresh(&p);
    });
}

/// After Remove: a switch whose model went is turned off.
pub fn model_removed(page: &Rc<LocalAi>, m: &Model) {
    if !m.format.speech() {
        return;
    }
    let Some(name) = stable_name(page, m) else {
        return;
    };
    let s = gimbal_ai::Settings::load(&page.backend.dirs().settings());
    for (to_text, sw) in [(true, &s.speech.to_text), (false, &s.speech.aloud)] {
        if sw.model.as_deref() == Some(name.as_str()) {
            crate::local_ai_director::set(
                page,
                json!({"speech": {which_id(to_text): {"on": false, "model": null}}}),
            );
            note(
                page,
                if to_text {
                    "Speech to text is off: its model was removed."
                } else {
                    "Reading aloud is off: its model was removed."
                },
            );
        }
    }
}

// ----------------------------------------------------------------- Test

/// Local AI's address (`http://127.0.0.1:13300`).
fn address(page: &LocalAi) -> String {
    page.director
        .status
        .borrow()
        .as_ref()
        .map(|s| s.address.trim_end_matches("/v1").to_string())
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", gimbal_ai::protocol::PORT))
}

fn scratch(page: &LocalAi, name: &str) -> PathBuf {
    let d = page.backend.dirs().runtime.join("gimbal-ai");
    let _ = std::fs::create_dir_all(&d);
    d.join(format!("{name}-{}", std::process::id()))
}

/// Runs a program to its end with a time limit; Err with its last line.
fn run(program: &str, args: &[&str], limit: Duration) -> Result<Vec<u8>, String> {
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| format!("{program} isn't installed."))?;
    let began = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if began.elapsed() > limit => {
                let _ = child.kill();
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(o.stdout)
    } else {
        let e = String::from_utf8_lossy(&o.stderr);
        Err(e
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("it stopped")
            .to_string())
    }
}

/// The words from an OpenAI-style answer, or its error in words.
pub fn answer_words(body: &[u8]) -> Result<String, String> {
    let v: Value = serde_json::from_slice(body)
        .map_err(|_| "Local AI's answer couldn't be read.".to_string())?;
    if let Some(m) = v.pointer("/error/message").and_then(|m| m.as_str()) {
        return Err(m.to_string());
    }
    let t = v["text"].as_str().unwrap_or_default().trim().to_string();
    if t.is_empty() {
        Ok("Nothing was heard. Is the microphone on?".into())
    } else {
        Ok(t)
    }
}

fn took(began: Instant) -> String {
    format!("Took {:.1} s.", began.elapsed().as_secs_f64())
}

/// Record: five seconds from the default microphone, then the words.
fn test_record(page: &Rc<LocalAi>) {
    let r = &page.speech.to_text;
    if page.backend.fake.is_some() {
        r.result.set_label("Recording isn't tried in tests.");
        return;
    }
    r.test.set_sensitive(false);
    r.result.set_label("Recording… speak now (5 seconds).");
    let file = scratch(page, "speech-test.wav");
    let url = format!("{}/v1/audio/transcriptions", address(page));
    let p = page.clone();
    glib::spawn_future_local(async move {
        let f = file.clone();
        let recorded = gio::spawn_blocking(move || {
            let path = f.display().to_string();
            // pw-record runs until stopped: 5 s, then it's killed.
            let _ = run(
                "timeout",
                &[
                    "5",
                    "pw-record",
                    "--rate",
                    "16000",
                    "--channels",
                    "1",
                    &path,
                ],
                Duration::from_secs(8),
            );
            std::fs::metadata(&f).is_ok_and(|m| m.len() > 1000)
        })
        .await
        .unwrap_or(false);
        let r = &p.speech.to_text;
        if !recorded {
            r.result
                .set_label("Nothing was recorded. Is a microphone connected?");
            r.test.set_sensitive(true);
            let _ = std::fs::remove_file(&file);
            return;
        }
        r.result.set_label("Writing it down…");
        let began = Instant::now();
        let f = file.clone();
        let sent = gio::spawn_blocking(move || {
            run(
                "curl",
                &[
                    "-s",
                    "--max-time",
                    "600",
                    "-F",
                    &format!("file=@{}", f.display()),
                    "-F",
                    "model=whisper-1",
                    &url,
                ],
                Duration::from_secs(620),
            )
        })
        .await
        .unwrap_or_else(|_| Err("It stopped.".into()));
        let _ = std::fs::remove_file(&file);
        let words = match sent.and_then(|b| answer_words(&b)) {
            Ok(t) => format!("“{t}” {}", took(began)),
            Err(e) => e,
        };
        r.result.set_label(&words);
        r.test.set_sensitive(true);
        crate::local_ai_director::refresh(&p);
    });
}

/// Speak: the sentence read aloud and played.
fn test_speak(page: &Rc<LocalAi>) {
    let r = &page.speech.aloud;
    let text = r
        .entry
        .as_ref()
        .map(|e| e.text().to_string())
        .unwrap_or_default();
    if text.trim().is_empty() {
        r.result.set_label("Type something to hear.");
        return;
    }
    if page.backend.fake.is_some() {
        r.result.set_label("Speaking isn't tried in tests.");
        return;
    }
    r.test.set_sensitive(false);
    r.result.set_label("Reading…");
    let file = scratch(page, "speech-test-aloud.wav");
    let url = format!("{}/v1/audio/speech", address(page));
    let p = page.clone();
    glib::spawn_future_local(async move {
        let began = Instant::now();
        let f = file.clone();
        let body = json!({"input": text, "response_format": "wav"}).to_string();
        let made = gio::spawn_blocking(move || {
            let path = f.display().to_string();
            let out = run(
                "curl",
                &[
                    "-s",
                    "--max-time",
                    "600",
                    "-o",
                    &path,
                    "-w",
                    "%{http_code}",
                    "-H",
                    "Content-Type: application/json",
                    "--data-binary",
                    &body,
                    &url,
                ],
                Duration::from_secs(620),
            )?;
            let code = String::from_utf8_lossy(&out).trim().to_string();
            if code != "200" {
                let b = std::fs::read(&f).unwrap_or_default();
                return Err(answer_words(&b)
                    .err()
                    .unwrap_or_else(|| format!("Local AI answered {code}.")));
            }
            Ok(())
        })
        .await
        .unwrap_or_else(|_| Err("It stopped.".into()));
        let r = &p.speech.aloud;
        match made {
            Ok(()) => {
                let t = took(began);
                r.result.set_label(&t);
                let f = file.clone();
                let _ = gio::spawn_blocking(move || {
                    let _ = run(
                        "pw-play",
                        &[&f.display().to_string()],
                        Duration::from_secs(600),
                    );
                })
                .await;
            }
            Err(e) => r.result.set_label(&e),
        }
        let _ = std::fs::remove_file(&file);
        r.test.set_sensitive(true);
        crate::local_ai_director::refresh(&p);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick() -> SpeechPick {
        serde_json::from_value(json!({
            "id": "whisper-large-v3-turbo", "title": "Whisper large-v3-turbo", "format": "whisper",
            "repo": "ggerganov/whisper.cpp", "revision": "x",
            "files": [{"path": "ggml-large-v3-turbo.bin", "bytes": 1624555275u64}],
            "expect": "On the graphics card: a 30-second recording takes about half a second."
        }))
        .unwrap()
    }

    #[test]
    fn the_dialog_says_what_it_installs() {
        assert_eq!(
            turn_on_words(true, "whisper-cpp-vulkan", false, None, Some(&pick())),
            "Gimbal installs whisper.cpp (from NixOS, the package whisper-cpp-vulkan) and downloads Whisper large-v3-turbo (1.6 GB). Apps that use Local AI can then send recordings and get the words back. On the graphics card: a 30-second recording takes about half a second. Nothing is sent off this computer."
        );
        assert!(
            turn_on_words(
                false,
                "sherpa-onnx",
                true,
                Some("kokoro-multi-lang-v1_0"),
                None
            )
            .starts_with("Gimbal uses kokoro-multi-lang-v1_0, which is already on this computer.")
        );
    }

    #[test]
    fn row_words_follow_the_status() {
        assert_eq!(row_words(None, false), "Off");
        let mut l = SpeechLine {
            on: true,
            why: Some("Speech to text is still being set up: Downloading the model: 41%.".into()),
            ..SpeechLine::default()
        };
        assert!(row_words(Some(&l), true).contains("41%"));
        l.ready = true;
        l.why = None;
        l.model = Some("whisper-large-v3-turbo".into());
        l.running = true;
        l.device = Some("0000:11:00.0".into());
        assert_eq!(
            row_words(Some(&l), true),
            "Ready · whisper-large-v3-turbo · Running on the graphics card"
        );
    }

    #[test]
    fn answers_in_words() {
        assert_eq!(answer_words(br#"{"text":"Hello."}"#).unwrap(), "Hello.");
        assert!(
            answer_words(br#"{"text":" "}"#)
                .unwrap()
                .contains("Nothing was heard")
        );
        assert_eq!(
            answer_words(br#"{"error":{"message":"Speech to text is off."}}"#).unwrap_err(),
            "Speech to text is off."
        );
    }
}
