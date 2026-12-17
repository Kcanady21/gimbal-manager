// SPDX-License-Identifier: GPL-3.0-or-later
//! The Ask page (AI8d decision 1, Kyle Dec 16: "Keep Ask page"): the first
//! entry in the AI tab. A question box, the answers, a plain line under each
//! answer for every tool the assistant used, and a card for each change it
//! wants to make (Once / Always / Not now / Never, with the exact change).
//! One conversation, held in memory only: New question clears it. The
//! director runs the question (`assistant.ask`); this page only talks to
//! its socket and shows its events.
//!
//! It's D16's `ask` function: with AI off, or the function switched off, the
//! sidebar doesn't offer it. Every widget is named `agent-ask-page-…`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gimbal_ai::client::Client as DirectorClient;
use gm_core::agents::{self, Web};
use gm_core::assistant::Provider;

use crate::apps_page::Source;
use crate::local_ai_page::Backend;

pub struct AskPage {
    pub root: gtk::Box,
    pub source: Source,
    pub backend: Backend,
    /// Who answers, and what the page may do, in one line.
    pub who: gtk::Label,
    pub conversation: gtk::Box,
    pub scroll: gtk::ScrolledWindow,
    pub entry: gtk::Entry,
    pub send: gtk::Button,
    pub stop: gtk::Button,
    pub new_question: gtk::Button,
    /// "Search the web" for this question (Web: Ask each time).
    pub web: gtk::Switch,
    pub web_box: gtk::Box,
    /// The conversation so far: (role, text).
    pub messages: RefCell<Vec<(String, String)>>,
    /// The running question's id.
    pub job: RefCell<Option<String>>,
    /// The answer being drawn: its steps box and answer label.
    turn: RefCell<Option<(gtk::Box, gtk::Label)>>,
    /// Waiting changes' cards, by ask id.
    pub cards: RefCell<Vec<(String, gtk::Box)>>,
    /// Bumped by New question, so a late event of an old question is
    /// dropped.
    generation: Cell<u64>,
}

/// The director's folders and socket for a source (the tests' fake one).
pub fn backend_for(source: &Source) -> Backend {
    Backend {
        fake: match source {
            Source::System => None,
            Source::Fake(d) => Some(d.clone()),
        },
    }
}

/// Gimbal's own search tool is there for the assistant: a search tool set
/// up, and `web_search` on for `gimbal` (AI8d decision 4).
pub fn gimbal_search(backend: &Backend) -> bool {
    let cfg = gimbal_ai::tools::Tools::load(&backend.dirs().tools());
    cfg.search_backend().is_some() && cfg.on_for(gimbal_ai::tools::ASSISTANT_APP, "web_search")
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .selectable(true)
        .build();
    for c in classes {
        l.add_css_class(c);
    }
    l
}

pub fn build(source: Source, backend: Backend) -> Rc<AskPage> {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.set_widget_name("agent-ask-page");
    let head = gtk::Box::new(gtk::Orientation::Vertical, 4);
    head.set_margin_top(18);
    head.set_margin_start(24);
    head.set_margin_end(24);
    head.set_margin_bottom(6);
    let title = label("Ask the assistant", &["title-2"]);
    title.set_selectable(false);
    let who = label("", &["dim-label"]);
    who.set_widget_name("agent-ask-page-who");
    head.append(&title);
    head.append(&who);
    root.append(&head);

    let conversation = gtk::Box::new(gtk::Orientation::Vertical, 12);
    conversation.set_widget_name("agent-ask-page-conversation");
    conversation.set_margin_start(24);
    conversation.set_margin_end(24);
    conversation.set_margin_top(6);
    conversation.set_margin_bottom(12);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&conversation)
        .build();
    root.append(&scroll);

    let bar = gtk::Box::new(gtk::Orientation::Vertical, 6);
    bar.set_margin_start(24);
    bar.set_margin_end(24);
    bar.set_margin_bottom(18);
    let web_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let web = gtk::Switch::builder().valign(gtk::Align::Center).build();
    web.set_widget_name("agent-ask-page-web");
    let web_label = gtk::Label::new(Some("Search the web for this question"));
    web_box.append(&web);
    web_box.append(&web_label);
    bar.append(&web_box);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let entry = gtk::Entry::builder()
        .placeholder_text("Ask about this computer…")
        .hexpand(true)
        .build();
    entry.set_widget_name("agent-ask-page-entry");
    let send = gtk::Button::builder().label("Ask").build();
    send.add_css_class("suggested-action");
    send.set_widget_name("agent-ask-page-send");
    let stop = gtk::Button::builder().label("Stop").visible(false).build();
    stop.set_widget_name("agent-ask-page-stop");
    let new_question = gtk::Button::builder().label("New question").build();
    new_question.set_widget_name("agent-ask-page-new");
    line.append(&entry);
    line.append(&send);
    line.append(&stop);
    line.append(&new_question);
    bar.append(&line);
    root.append(&bar);

    let page = Rc::new(AskPage {
        root,
        source,
        backend,
        who,
        conversation,
        scroll,
        entry,
        send,
        stop,
        new_question,
        web,
        web_box,
        messages: RefCell::new(Vec::new()),
        job: RefCell::new(None),
        turn: RefCell::new(None),
        cards: RefCell::new(Vec::new()),
        generation: Cell::new(0),
    });
    let p = page.clone();
    page.send.connect_clicked(move |_| ask(&p));
    let p = page.clone();
    page.entry.connect_activate(move |_| ask(&p));
    let p = page.clone();
    page.stop.connect_clicked(move |_| self::stop(&p));
    let p = page.clone();
    page.new_question
        .connect_clicked(move |_| self::new_question(&p));
    refresh(&page);
    page
}

/// Shown: who answers, and whether the web switch is offered.
pub fn refresh(page: &Rc<AskPage>) {
    let s = page.source.agents();
    let search = gimbal_search(&page.backend);
    let files = gimbal_ai::assistant::Files::load(&page.backend.dirs().assistant_files());
    let reads = if files.read_all {
        "It may read your files (not your secrets)."
    } else if files.any_access() {
        "It may read the folders you gave it."
    } else {
        "It can't see your files."
    };
    page.who.set_label(&format!(
        "{} answers. {reads} It asks before changing anything.",
        s.assistant.who()
    ));
    page.web_box.set_visible(search && s.web == Web::Ask);
    let busy = page.job.borrow().is_some();
    page.send.set_visible(!busy);
    page.stop.set_visible(busy);
    page.entry.set_sensitive(!busy);
}

/// Whether this question may use the web: Always, or Ask each time and
/// switched on; never without Gimbal's search tool.
fn web_for_question(page: &AskPage) -> bool {
    let s = page.source.agents();
    if !gimbal_search(&page.backend) {
        return false;
    }
    match s.web {
        Web::Always => true,
        Web::Ask => page.web.is_active(),
        Web::Never => false,
    }
}

fn scroll_down(page: &Rc<AskPage>) {
    let p = page.clone();
    glib::idle_add_local_once(move || {
        let a = p.scroll.vadjustment();
        a.set_value(a.upper() - a.page_size());
    });
}

fn ask(page: &Rc<AskPage>) {
    if page.job.borrow().is_some() {
        return;
    }
    let text = page.entry.text().trim().to_string();
    if text.is_empty() {
        return;
    }
    if page.source.agent_allowed(agents::ASK).is_none() {
        return;
    }
    page.entry.set_text("");
    let you = label(&text, &["heading"]);
    you.set_widget_name("agent-ask-page-question");
    page.conversation.append(&you);
    let turn = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let steps = gtk::Box::new(gtk::Orientation::Vertical, 2);
    steps.set_widget_name("agent-ask-page-steps");
    let answer = label("Thinking…", &["dim-label"]);
    answer.set_widget_name("agent-ask-page-answer");
    turn.append(&steps);
    turn.append(&answer);
    page.conversation.append(&turn);
    page.turn.replace(Some((steps, answer)));
    page.messages.borrow_mut().push(("user".into(), text));
    let messages: Vec<serde_json::Value> = page
        .messages
        .borrow()
        .iter()
        .map(|(r, t)| serde_json::json!({ "role": r, "text": t }))
        .collect();
    let web = web_for_question(page);
    page.job.replace(Some(String::new()));
    refresh(page);
    scroll_down(page);
    let socket = page.backend.socket();
    let generation = page.generation.get();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || {
            DirectorClient::connect(&socket, Some(Duration::from_secs(20)))
                .and_then(|mut c| {
                    c.call_value(
                        "assistant.ask",
                        serde_json::json!({ "messages": messages, "web": web }),
                    )
                })
                .map_err(|e| {
                    if e.code.as_deref() == Some("connect") {
                        "Gimbal's AI service isn't answering, so the assistant can't start. It starts with AI: try again in a moment.".to_string()
                    } else {
                        e.message
                    }
                })
        })
        .await
        .unwrap_or_else(|_| Err("The question stopped unexpectedly.".into()));
        if p.generation.get() != generation {
            return;
        }
        match r {
            Ok(v) => {
                let id = v["id"].as_str().unwrap_or("").to_string();
                p.job.replace(Some(id.clone()));
                watch(&p, id, generation);
            }
            Err(e) => finish(&p, Err(e)),
        }
    });
}

/// Follows the question's events on a thread of their own.
fn watch(page: &Rc<AskPage>, id: String, generation: u64) {
    let (tx, rx) = async_channel::unbounded::<serde_json::Value>();
    let sock = page.backend.socket();
    let want = id.clone();
    std::thread::spawn(move || {
        if let Ok(c) = DirectorClient::connect(&sock, None) {
            let _ = c.events(|v| {
                let ev = v.get("event").and_then(|e| e.as_str()).unwrap_or("");
                // A Local AI model getting ready for the question (AI8e F3).
                if ev == "loading" || ev == "loaded" {
                    let _ = tx.send_blocking(v);
                    return true;
                }
                if !ev.starts_with("assistant.")
                    || v.get("id").and_then(|x| x.as_str()) != Some(want.as_str())
                {
                    return true;
                }
                let end = ev == "assistant.done" || ev == "assistant.failed";
                let _ = tx.send_blocking(v);
                !end
            });
        }
    });
    let p = page.clone();
    glib::spawn_future_local(async move {
        while let Ok(v) = rx.recv().await {
            if p.generation.get() != generation {
                return;
            }
            on_event(&p, &v);
        }
    });
}

/// One event of the running question.
pub fn on_event(page: &Rc<AskPage>, v: &serde_json::Value) {
    match v["event"].as_str().unwrap_or("") {
        "assistant.step" => {
            if let Some((steps, _)) = page.turn.borrow().as_ref() {
                let l = label(
                    &format!("· {}", v["line"].as_str().unwrap_or("")),
                    &["dim-label", "caption"],
                );
                l.set_widget_name("agent-ask-page-step");
                steps.append(&l);
            }
        }
        "loading" | "loaded" => getting_ready(page, v),
        "assistant.approve" => approval_card(page, v),
        "assistant.answered" => {
            let ask = v["ask"].as_str().unwrap_or("");
            let mut cards = page.cards.borrow_mut();
            if let Some(i) = cards.iter().position(|(a, _)| a == ask) {
                let (_, card) = cards.remove(i);
                page.conversation.remove(&card);
            }
        }
        "assistant.done" => {
            let text = v["text"].as_str().unwrap_or("").to_string();
            finish(page, Ok(text));
        }
        "assistant.failed" => {
            let m = v["message"].as_str().unwrap_or("It stopped.").to_string();
            finish(page, Err(m));
        }
        _ => {}
    }
    scroll_down(page);
}

/// "Getting <model> ready…" while the Local AI model this question uses
/// loads (AI8e F3): one line, updated with the load's step.
fn getting_ready(page: &Rc<AskPage>, v: &serde_json::Value) {
    let a = page.source.agents().assistant;
    let model = v["model"].as_str().unwrap_or("");
    if a.provider != Provider::LocalAi || a.model != model {
        return;
    }
    let Some((steps, _)) = page.turn.borrow().clone() else {
        return;
    };
    let text = if v["event"] == "loaded" {
        format!("· {model} is ready")
    } else {
        let step: Option<gimbal_ai::protocol::LoadStep> = v
            .get("step")
            .is_some()
            .then(|| serde_json::from_value(v.clone()).ok())
            .flatten();
        match step.map(|s| crate::local_ai_director::step_words(&s)) {
            Some(w) if !w.is_empty() => format!("· Getting {model} ready… {w}"),
            _ => format!("· Getting {model} ready…"),
        }
    };
    let mut child = steps.first_child();
    while let Some(c) = child {
        if c.widget_name() == "agent-ask-page-ready"
            && let Ok(l) = c.clone().downcast::<gtk::Label>()
        {
            l.set_label(&text);
            return;
        }
        child = c.next_sibling();
    }
    let l = label(&text, &["dim-label", "caption"]);
    l.set_widget_name("agent-ask-page-ready");
    steps.append(&l);
}

fn finish(page: &Rc<AskPage>, result: Result<String, String>) {
    if let Some((_, answer)) = page.turn.take() {
        match &result {
            Ok(text) => {
                answer.set_label(if text.trim().is_empty() {
                    "(The assistant gave no answer.)"
                } else {
                    text
                });
                answer.remove_css_class("dim-label");
            }
            Err(e) => {
                answer.set_label(e);
                answer.remove_css_class("dim-label");
                answer.add_css_class("error");
            }
        }
    }
    match result {
        Ok(text) => page.messages.borrow_mut().push(("assistant".into(), text)),
        // A question that wasn't answered is dropped from what's sent next
        // time, so the conversation stays question, answer, question.
        Err(_) => {
            page.messages.borrow_mut().pop();
        }
    }
    for (_, card) in page.cards.take() {
        page.conversation.remove(&card);
    }
    page.job.replace(None);
    refresh(page);
}

/// The folders a change's Always or Never may cover: the file's own folder,
/// then each folder above it up to the home folder.
pub fn folder_choices(folder: &Path, home: &Path) -> Vec<PathBuf> {
    let mut out = vec![folder.to_path_buf()];
    if folder.starts_with(home) {
        let mut f = folder.to_path_buf();
        while f != home && f.pop() {
            out.push(f.clone());
            if f == home {
                break;
            }
        }
    }
    out
}

fn approval_card(page: &Rc<AskPage>, v: &serde_json::Value) {
    let ask = v["ask"].as_str().unwrap_or("").to_string();
    let path = v["path"].as_str().unwrap_or("").to_string();
    let folder = PathBuf::from(v["folder"].as_str().unwrap_or("/"));
    let home = PathBuf::from(v["home"].as_str().unwrap_or("/"));
    let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    card.add_css_class("card");
    card.set_widget_name("agent-ask-page-approve");
    let inner = gtk::Box::new(gtk::Orientation::Vertical, 8);
    inner.set_margin_top(12);
    inner.set_margin_bottom(12);
    inner.set_margin_start(12);
    inner.set_margin_end(12);
    let heading = if v["new"].as_bool().unwrap_or(false) {
        format!("The assistant wants to make {path}")
    } else {
        format!("The assistant wants to change {path}")
    };
    inner.append(&label(&heading, &["heading"]));
    let diff = gtk::TextView::builder()
        .editable(false)
        .monospace(true)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::None)
        .build();
    diff.buffer().set_text(v["diff"].as_str().unwrap_or(""));
    diff.set_widget_name("agent-ask-page-diff");
    let diff_scroll = gtk::ScrolledWindow::builder()
        .child(&diff)
        .min_content_height(120)
        .max_content_height(320)
        .propagate_natural_height(true)
        .build();
    inner.append(&diff_scroll);
    let choices = folder_choices(&folder, &home);
    let names: Vec<String> = choices.iter().map(|p| p.display().to_string()).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let pick = gtk::DropDown::from_strings(&refs);
    pick.set_widget_name("agent-ask-page-folder");
    let for_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    for_line.append(&gtk::Label::new(Some("Always and Never apply to")));
    for_line.append(&pick);
    inner.append(&for_line);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    for (id, text) in [
        ("once", "Once"),
        ("always", "Always"),
        ("not_now", "Not now"),
        ("never", "Never"),
    ] {
        let b = gtk::Button::with_label(text);
        b.set_widget_name(&format!("agent-ask-page-approve-{id}"));
        if id == "once" {
            b.add_css_class("suggested-action");
        }
        let (p, ask, pick, choices) = (page.clone(), ask.clone(), pick.clone(), choices.clone());
        b.connect_clicked(move |_| {
            let folder = choices
                .get(pick.selected() as usize)
                .cloned()
                .unwrap_or_default();
            answer(&p, &ask, id, &folder);
        });
        buttons.append(&b);
    }
    inner.append(&buttons);
    card.append(&inner);
    page.conversation.append(&card);
    page.cards.borrow_mut().push((ask, card));
}

/// Sends the person's answer to a change. The card goes when the director
/// says it was answered.
pub fn answer(page: &Rc<AskPage>, ask: &str, answer: &str, folder: &Path) {
    let job = page.job.borrow().clone().unwrap_or_default();
    let params = serde_json::json!({ "id": job, "ask": ask, "answer": answer,
                                     "folder": folder.display().to_string() });
    if let Some((_, card)) = page.cards.borrow().iter().find(|(a, _)| a == ask) {
        card.set_sensitive(false);
    }
    let socket = page.backend.socket();
    glib::spawn_future_local(async move {
        let _ = gio::spawn_blocking(move || {
            DirectorClient::connect(&socket, Some(Duration::from_secs(10)))
                .and_then(|mut c| c.call_value("assistant.answer", params))
        })
        .await;
    });
}

fn stop(page: &Rc<AskPage>) {
    let Some(id) = page.job.borrow().clone() else {
        return;
    };
    let socket = page.backend.socket();
    glib::spawn_future_local(async move {
        let _ = gio::spawn_blocking(move || {
            DirectorClient::connect(&socket, Some(Duration::from_secs(10)))
                .and_then(|mut c| c.call_value("assistant.stop", serde_json::json!({ "id": id })))
        })
        .await;
    });
}

/// Clears the conversation (stopping a running question first).
pub fn new_question(page: &Rc<AskPage>) {
    if page.job.borrow().as_ref().is_some_and(|j| !j.is_empty()) {
        stop(page);
    }
    page.generation.set(page.generation.get() + 1);
    page.job.replace(None);
    page.turn.replace(None);
    page.cards.replace(Vec::new());
    page.messages.replace(Vec::new());
    while let Some(c) = page.conversation.first_child() {
        page.conversation.remove(&c);
    }
    page.web.set_active(false);
    refresh(page);
}

/// One fixed job through the director (`assistant.run`) when it may use the
/// web through Gimbal's tools (decision 4): blocking, for
/// `gio::spawn_blocking`. Waits for its `done` or `failed` event.
pub fn run_via_director(
    socket: &Path,
    system: &str,
    schema: &serde_json::Value,
    user: &str,
    web: bool,
) -> Result<serde_json::Value, String> {
    let (tx, rx) = std::sync::mpsc::channel::<serde_json::Value>();
    let events = DirectorClient::connect(socket, None).map_err(|e| e.message)?;
    std::thread::spawn(move || {
        let _ = events.events(|v| tx.send(v).is_ok());
    });
    // Subscribed before the job starts, so its first event isn't missed.
    std::thread::sleep(Duration::from_millis(200));
    let mut c =
        DirectorClient::connect(socket, Some(Duration::from_secs(20))).map_err(|e| e.message)?;
    let r = c
        .call_value(
            "assistant.run",
            serde_json::json!({ "system": system, "schema": schema, "user": user, "web": web }),
        )
        .map_err(|e| e.message)?;
    let id = r["id"].as_str().unwrap_or("").to_string();
    let started = std::time::Instant::now();
    loop {
        let left = Duration::from_secs(11 * 60).saturating_sub(started.elapsed());
        let v = rx
            .recv_timeout(left)
            .map_err(|_| "The assistant didn't answer in time.".to_string())?;
        if v["id"].as_str() != Some(id.as_str()) {
            continue;
        }
        match v["event"].as_str().unwrap_or("") {
            "assistant.done" => return Ok(v["value"].clone()),
            "assistant.failed" => {
                return Err(v["message"].as_str().unwrap_or("It stopped.").to_string());
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn always_and_never_may_cover_a_folder_up_to_home() {
        let home = Path::new("/home/p");
        assert_eq!(
            folder_choices(Path::new("/home/p/.config/mango"), home),
            [
                PathBuf::from("/home/p/.config/mango"),
                PathBuf::from("/home/p/.config"),
                PathBuf::from("/home/p"),
            ]
        );
        assert_eq!(
            folder_choices(Path::new("/run/media/p/D/x"), home),
            [PathBuf::from("/run/media/p/D/x")],
            "outside the home folder: only its own folder"
        );
    }
}
