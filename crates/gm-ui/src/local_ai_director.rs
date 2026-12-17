// SPDX-License-Identifier: GPL-3.0-or-later
//! Local AI's director parts (AI4 T7): the status group at the top, the
//! opened model row's Load now / Unload, Set as default, Context size, the
//! two switches and the stable name; Advanced at the bottom; the memory
//! dialog (AI-D13); and the user unit and its marker (decision 4).
//!
//! Gimbal Manager talks to the director through its control socket
//! (`gimbal_ai::client`) on `gio::spawn_blocking`; its events are read on a
//! thread into an `async-channel`. Finding models and Remove stay on the
//! library: they work with no director running.
//!
//! **D16:** with AI off, the unit is stopped, the marker removed, no socket
//! connection is made and nothing here shows. Every widget is named
//! `agent-local-…`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use adw::prelude::*;
use gimbal_ai::client::{Client, Failed};
use gimbal_ai::memory::mem_words;
use gimbal_ai::protocol::{self, MemoryCheck, ModelInfo, Status};
use gimbal_ai::quant::context_words;
use gimbal_ai::{EngineId, Model};

use crate::local_ai_page::{Backend, LocalAi};

/// The context presets (AI-D14), up to the trained maximum.
pub const PRESETS: [u64; 6] = [8192, 32_768, 65_536, 131_072, 262_144, 1_048_576];

/// The director's parts of the page.
pub struct Parts {
    pub status_group: adw::PreferencesGroup,
    pub loaded_row: adw::ActionRow,
    pub unload: gtk::Button,
    pub memory_row: adw::ActionRow,
    pub queue_row: adw::ActionRow,
    pub swap_row: adw::ActionRow,
    pub down_row: adw::ActionRow,
    pub start: gtk::Button,
    pub details: adw::ExpanderRow,
    pub details_text: gtk::Label,
    pub advanced: adw::PreferencesGroup,
    pub idle: adw::ComboRow,
    pub reserve: adw::SpinRow,
    pub slow: adw::SwitchRow,
    pub address: adw::ActionRow,
    /// What the director said last.
    pub status: RefCell<Option<Status>>,
    pub infos: RefCell<Vec<ModelInfo>>,
    pub up: Cell<bool>,
    /// The memory dialog while it's open, with the model (tests).
    pub memory_dialog: RefCell<Option<(adw::AlertDialog, String)>>,
    /// Connections made to the socket (D16's test: none with AI off).
    pub connects: Arc<AtomicU32>,
    /// The unit and marker as last set (None: not yet).
    pub service: Cell<Option<bool>>,
    events: RefCell<Option<Arc<AtomicBool>>>,
    /// Advanced is being drawn from the settings (no writes back).
    drawing: Cell<bool>,
    /// Whether this computer has a battery (Unload after idle's default).
    laptop: bool,
    /// AI4b: the status group's calibration line, each model's stored
    /// calibration, and the dialog while it's open (tests).
    pub calib_row: adw::ActionRow,
    pub calibs: RefCell<std::collections::BTreeMap<String, protocol::CalibInfo>>,
    pub calib_dialog: RefCell<Option<adw::AlertDialog>>,
    /// Each refresh's number, and the newest one drawn: an older answer
    /// that comes back last is dropped (AI4b: progress redraws often).
    refreshes: Cell<u64>,
    drawn: Cell<u64>,
    /// A Load now or Unload clicked here and not answered yet (AI8e F3):
    /// the page shows it at once, before the director's events.
    pub pending: RefCell<Option<Pending>>,
}

/// A load or unload this page asked for (AI8e F3).
#[derive(Debug, Clone)]
pub struct Pending {
    pub name: String,
    pub unloading: bool,
    pub since: std::time::Instant,
}

fn row(name: &str, title: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .subtitle_lines(0)
        .build();
    r.set_widget_name(name);
    r
}

fn copy_button(name: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name("edit-copy-symbolic");
    b.set_widget_name(name);
    b.set_tooltip_text(Some("Copy"));
    b.set_valign(gtk::Align::Center);
    b.add_css_class("flat");
    b
}

/// The idle choices: a laptop's default first ("On battery: …").
fn idle_choices(laptop: bool) -> Vec<(&'static str, Option<u32>)> {
    let mut v = Vec::new();
    if laptop {
        v.push(("On battery: after 15 minutes", None));
        v.push(("Off", Some(0)));
    } else {
        v.push(("Off", None));
    }
    v.extend([
        ("After 5 minutes", Some(5)),
        ("After 15 minutes", Some(15)),
        ("After 30 minutes", Some(30)),
        ("After 60 minutes", Some(60)),
    ]);
    v
}

pub fn build(backend: &Backend) -> Parts {
    let status_group = adw::PreferencesGroup::builder().title("Status").build();
    status_group.set_widget_name("agent-local-status");
    let loaded_row = row("agent-local-status-loaded", "No model loaded");
    let unload = gtk::Button::with_label("Unload");
    unload.set_widget_name("agent-local-status-unload");
    unload.set_valign(gtk::Align::Center);
    loaded_row.add_suffix(&unload);
    let memory_row = row("agent-local-status-memory", "Memory");
    memory_row.add_css_class("property");
    let queue_row = row("agent-local-status-queue", "");
    let swap_row = row("agent-local-status-swap", "");
    let calib_row = row("agent-local-status-calib", "");
    let down_row = row("agent-local-status-down", "Local AI isn't running");
    down_row.set_subtitle("Apps can't use the local models until it starts.");
    let start = gtk::Button::with_label("Start");
    start.set_widget_name("agent-local-start");
    start.set_valign(gtk::Align::Center);
    start.add_css_class("suggested-action");
    down_row.add_suffix(&start);
    let details = adw::ExpanderRow::builder().title("Details").build();
    details.set_widget_name("agent-local-details");
    let details_text = gtk::Label::builder()
        .wrap(true)
        .selectable(true)
        .xalign(0.0)
        .css_classes(["monospace", "caption"])
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(12)
        .margin_end(12)
        .build();
    details_text.set_widget_name("agent-local-details-text");
    details.add_row(&details_text);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    list.set_widget_name("agent-local-status-list");
    for r in [
        &loaded_row,
        &memory_row,
        &queue_row,
        &swap_row,
        &calib_row,
        &down_row,
    ] {
        list.append(r);
    }
    list.append(&details);
    status_group.add(&list);
    status_group.set_visible(false);

    let laptop = gimbal_ai::memory::on_battery(&backend.root()).is_some();
    let advanced = adw::PreferencesGroup::builder().title("Advanced").build();
    advanced.set_widget_name("agent-local-advanced");
    let names: Vec<&str> = idle_choices(laptop).iter().map(|(n, _)| *n).collect();
    let idle = adw::ComboRow::builder()
        .title("Unload after idle")
        .subtitle("Frees the memory when no app has used the model for a while.")
        .model(&gtk::StringList::new(&names))
        .build();
    idle.set_widget_name("agent-local-idle");
    let reserve = adw::SpinRow::with_range(0.0, 64.0, 0.5);
    reserve.set_title("Keep free for the screens");
    reserve.set_subtitle("GB of graphics memory kept free on the card that drives the screens.");
    reserve.set_digits(1);
    reserve.set_value(3.5);
    reserve.set_widget_name("agent-local-reserve");
    let slow = adw::SwitchRow::builder()
        .title("Let local AI slow down when the computer is busy")
        .subtitle("Other work gets the processor first. Applies the next time a model loads.")
        .build();
    slow.set_widget_name("agent-local-slow");
    let address = row("agent-local-address", "Address for apps");
    address.set_subtitle(protocol::ADDRESS);
    address.set_subtitle_selectable(true);
    address.add_suffix(&copy_button("agent-local-copy-address"));
    for w in [
        idle.upcast_ref::<gtk::Widget>(),
        reserve.upcast_ref(),
        slow.upcast_ref(),
        address.upcast_ref(),
    ] {
        advanced.add(w);
    }
    Parts {
        status_group,
        loaded_row,
        unload,
        memory_row,
        queue_row,
        swap_row,
        down_row,
        start,
        details,
        details_text,
        advanced,
        idle,
        reserve,
        slow,
        address,
        status: RefCell::default(),
        infos: RefCell::default(),
        up: Cell::new(false),
        memory_dialog: RefCell::default(),
        connects: Arc::new(AtomicU32::new(0)),
        service: Cell::new(None),
        events: RefCell::default(),
        drawing: Cell::new(false),
        laptop,
        calib_row,
        calibs: RefCell::default(),
        calib_dialog: RefCell::default(),
        refreshes: Cell::new(0),
        drawn: Cell::new(0),
        pending: RefCell::default(),
    }
}

/// Wires the buttons and Advanced's rows (after the page exists).
pub fn connect(page: &Rc<LocalAi>) {
    let d = &page.director;
    {
        let p = page.clone();
        d.unload.connect_clicked(move |_| {
            let name = p
                .director
                .status
                .borrow()
                .as_ref()
                .and_then(|s| s.loaded.first().map(|l| l.name.clone()));
            if let Some(n) = name {
                unload(&p, &n);
            }
        });
    }
    {
        let p = page.clone();
        d.start.connect_clicked(move |_| {
            set_service(&p, true, true);
            let p = p.clone();
            glib::timeout_add_local_once(Duration::from_millis(1500), move || refresh(&p));
        });
    }
    {
        let p = page.clone();
        d.address.activatable_widget();
        let copy = find_child(d.address.upcast_ref(), "agent-local-copy-address");
        if let Some(b) = copy.and_then(|w| w.downcast::<gtk::Button>().ok()) {
            b.connect_clicked(move |b| {
                b.clipboard().set_text(protocol::ADDRESS);
                crate::local_ai_page::note_pub(&p, "The address is copied.");
            });
        }
    }
    {
        let p = page.clone();
        d.idle.connect_selected_notify(move |c| {
            if p.director.drawing.get() {
                return;
            }
            let choices = idle_choices(p.director.laptop);
            let Some((_, v)) = choices.get(c.selected() as usize) else {
                return;
            };
            set(&p, serde_json::json!({ "idle_unload_min": v }));
        });
    }
    {
        let p = page.clone();
        d.reserve.connect_notify_local(Some("value"), move |s, _| {
            if p.director.drawing.get() {
                return;
            }
            let mib = (s.value() * 1024.0).round() as u64;
            set(&p, serde_json::json!({ "reserve_mib": mib }));
        });
    }
    {
        let p = page.clone();
        d.slow.connect_active_notify(move |s| {
            if p.director.drawing.get() {
                return;
            }
            set(&p, serde_json::json!({ "slow_when_busy": s.is_active() }));
        });
    }
    draw_advanced(
        page,
        &gimbal_ai::Settings::load(&page.backend.dirs().settings()),
    );
}

fn find_child(w: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if w.widget_name() == name {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(f) = find_child(&x, name) {
            return Some(f);
        }
        c = x.next_sibling();
    }
    None
}

fn ai_on(page: &LocalAi) -> bool {
    crate::local_ai_page::ai_on_pub(page)
}

/// The settings into Advanced, without writing them back.
pub fn draw_advanced(page: &Rc<LocalAi>, s: &gimbal_ai::Settings) {
    let d = &page.director;
    d.drawing.set(true);
    let choices = idle_choices(d.laptop);
    let at = choices
        .iter()
        .position(|(_, v)| *v == s.idle_unload_min)
        .or_else(|| (s.idle_unload_min == Some(0)).then_some(0))
        .unwrap_or(0);
    d.idle.set_selected(at as u32);
    d.reserve
        .set_value((s.reserve_mib as f64 / 1024.0 * 10.0).round() / 10.0);
    d.slow.set_active(s.slow_when_busy);
    d.drawing.set(false);
}

// ------------------------------------------------------------ talking to it

fn client(
    backend: &Backend,
    connects: &AtomicU32,
    timeout: Option<Duration>,
) -> Result<Client, Failed> {
    connects.fetch_add(1, Ordering::SeqCst);
    Client::connect(&backend.socket(), timeout)
}

/// Reads the status and the models (off the main thread) and redraws.
pub fn refresh(page: &Rc<LocalAi>) {
    if !ai_on(page) {
        return;
    }
    let backend = page.backend.clone();
    let connects = page.director.connects.clone();
    let p = page.clone();
    let n = page.director.refreshes.get() + 1;
    page.director.refreshes.set(n);
    glib::spawn_future_local(async move {
        let got = gio::spawn_blocking(move || {
            let mut c = client(&backend, &connects, Some(Duration::from_secs(10)))?;
            let s: Status = c.call("status", serde_json::json!({}))?;
            let m: Vec<ModelInfo> = c.call("models", serde_json::json!({}))?;
            let cal = crate::local_ai_calib::read_all(&mut c, &m);
            Ok::<_, Failed>((s, m, cal))
        })
        .await
        .unwrap_or_else(|_| {
            Err(Failed {
                message: "It stopped.".into(),
                code: None,
                data: None,
            })
        });
        if n < p.director.drawn.get() {
            // A newer refresh has been drawn already.
            return;
        }
        p.director.drawn.set(n);
        let journal = if got.is_err() {
            let b = p.backend.clone();
            gio::spawn_blocking(move || b.journal())
                .await
                .unwrap_or_default()
        } else {
            String::new()
        };
        match got {
            Ok((s, m, cal)) => {
                p.director.up.set(true);
                draw_advanced(&p, &s.settings);
                let calib_changed = p.director.status.borrow().as_ref().is_none_or(|old| {
                    old.calibration != s.calibration
                        || old.calibration_waiting != s.calibration_waiting
                });
                p.director.status.replace(Some(s));
                let changed = *p.director.infos.borrow() != m
                    || *p.director.calibs.borrow() != cal
                    || calib_changed;
                p.director.infos.replace(m);
                p.director.calibs.replace(cal);
                if changed {
                    crate::local_ai_page::draw(&p);
                }
            }
            Err(_) => {
                let was = p.director.up.replace(false);
                p.director.status.replace(None);
                p.director.details_text.set_label(if journal.is_empty() {
                    "Its log is empty."
                } else {
                    &journal
                });
                if was || !p.director.infos.borrow().is_empty() {
                    p.director.infos.replace(Vec::new());
                    crate::local_ai_page::draw(&p);
                }
            }
        }
        draw_status(&p);
    });
}

/// The status group from what the director said.
pub fn draw_status(page: &Rc<LocalAi>) {
    let d = &page.director;
    let on = ai_on(page);
    let has_models = page
        .found
        .borrow()
        .as_ref()
        .is_some_and(|f| f.models.iter().any(|m| !m.offline));
    d.status_group.set_visible(on && (d.up.get() || has_models));
    let st = d.status.borrow().clone();
    let up = d.up.get() && st.is_some();
    for w in [
        d.loaded_row.upcast_ref::<gtk::Widget>(),
        d.memory_row.upcast_ref(),
    ] {
        w.set_visible(up);
    }
    d.down_row.set_visible(!up);
    d.details.set_visible(!up);
    let Some(s) = st.filter(|_| up) else {
        d.queue_row.set_visible(false);
        d.swap_row.set_visible(false);
        d.calib_row.set_visible(false);
        return;
    };
    match crate::local_ai_calib::status_line(&s) {
        Some((title, sub)) => {
            d.calib_row.set_title(&title);
            d.calib_row.set_subtitle(&sub);
            d.calib_row.set_visible(true);
        }
        None => d.calib_row.set_visible(false),
    }
    let pending = d.pending.borrow().clone();
    // Loading: what the director says, else what was clicked here.
    let loading = s.loading.clone().or_else(|| {
        pending
            .as_ref()
            .filter(|p| !p.unloading)
            .map(|p| p.name.clone())
    });
    match (&loading, s.loaded.first()) {
        _ if pending.as_ref().is_some_and(|p| p.unloading) => {
            let p = pending.as_ref().unwrap();
            d.loaded_row.set_title(&format!("Unloading {}…", p.name));
            d.loaded_row.set_subtitle("");
            d.unload.set_visible(false);
        }
        (Some(m), _) => {
            let mut title = format!("Loading {m}…");
            if let Some(p) = pending.as_ref().filter(|p| p.name == *m) {
                let secs = p.since.elapsed().as_secs();
                if secs >= 1 {
                    title.push_str(&format!(" {secs} s"));
                }
            }
            d.loaded_row.set_title(&title);
            d.loaded_row.set_subtitle(
                &s.load_step
                    .as_ref()
                    .filter(|st| st.model == *m)
                    .map(step_words)
                    .unwrap_or_default(),
            );
            d.unload.set_visible(false);
        }
        (None, Some(l)) => {
            let engine = EngineId::ALL
                .iter()
                .find(|e| e.id() == l.engine)
                .map_or(l.engine.as_str(), |e| e.name());
            let mut title = format!("Loaded: {} · {engine}", l.name);
            if l.context > 0 {
                title.push_str(&format!(" · {} context", context_words(l.context)));
            }
            d.loaded_row.set_title(&title);
            let others: Vec<&str> = s.loaded.iter().skip(1).map(|o| o.name.as_str()).collect();
            let mut sub = Vec::new();
            if let Some(u) = l.uses_mib {
                sub.push(format!("Uses about {}", mem_words(u)));
            }
            if l.outside {
                sub.push("Loaded outside Gimbal".into());
            }
            if !others.is_empty() {
                sub.push(format!("Also loaded: {}", others.join(", ")));
            }
            d.loaded_row.set_subtitle(&sub.join(" · "));
            d.unload.set_visible(true);
        }
        (None, None) => {
            d.loaded_row.set_title("No model loaded");
            d.loaded_row.set_subtitle("");
            d.unload.set_visible(false);
        }
    }
    let mut mem = vec![format!("RAM {} free", mem_words(s.memory.ram_free_mib))];
    for c in &s.memory.cards {
        mem.push(format!(
            "{}graphics card {} free of {}",
            if c.display { "screens' " } else { "" },
            mem_words(c.free_mib),
            mem_words(c.total_mib)
        ));
    }
    d.memory_row.set_subtitle(&mem.join(" · "));
    let waiting: Vec<String> = s
        .queue
        .iter()
        .map(|w| format!("{} waiting for {}", w.count, w.model))
        .collect();
    d.queue_row.set_title(&waiting.join(" · "));
    d.queue_row.set_visible(!waiting.is_empty());
    match &s.last_swap {
        Some(sw) => {
            d.swap_row
                .set_title(&format!("Last swap: {} s", sw.seconds.round()));
            d.swap_row.set_visible(true);
        }
        None => d.swap_row.set_visible(false),
    }
}

/// A load's step in words (AI8e F3).
pub fn step_words(st: &protocol::LoadStep) -> String {
    let other = st.other.as_deref().unwrap_or("the model in use");
    match st.step.as_str() {
        "queued" => format!("Waiting for {other} to finish an answer"),
        "unloading" => format!("Unloading {other} first"),
        "memory" => "Checking memory…".into(),
        "starting" => "Starting it…".into(),
        _ => String::new(),
    }
}

/// Shows a load or unload at once (AI8e F3), and counts its seconds
/// until it's answered.
fn begin(page: &Rc<LocalAi>, name: &str, unloading: bool) {
    page.director.pending.replace(Some(Pending {
        name: name.to_string(),
        unloading,
        since: std::time::Instant::now(),
    }));
    crate::local_ai_page::draw(page);
    draw_status(page);
    let w = Rc::downgrade(page);
    glib::timeout_add_seconds_local(1, move || {
        let Some(p) = w.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if p.director.pending.borrow().is_none() {
            return glib::ControlFlow::Break;
        }
        draw_status(&p);
        glib::ControlFlow::Continue
    });
}

/// The load or unload was answered: back to what the director says.
fn end(page: &Rc<LocalAi>) {
    page.director.pending.replace(None);
    crate::local_ai_page::draw(page);
    draw_status(page);
}

/// Reads events on a thread; each one refreshes. Started once while AI is
/// on; ends when AI goes off.
pub fn watch(page: &Rc<LocalAi>) {
    if !ai_on(page) || page.director.events.borrow().is_some() {
        return;
    }
    let alive = Arc::new(AtomicBool::new(true));
    page.director.events.replace(Some(alive.clone()));
    let (tx, rx) = async_channel::unbounded::<()>();
    let backend = page.backend.clone();
    let connects = page.director.connects.clone();
    std::thread::spawn(move || {
        while alive.load(Ordering::SeqCst) {
            if let Ok(c) = client(&backend, &connects, None) {
                let _ = tx.send_blocking(());
                let a = alive.clone();
                let t = tx.clone();
                let _ = c.events(|_| {
                    let _ = t.send_blocking(());
                    a.load(Ordering::SeqCst)
                });
                let _ = tx.send_blocking(());
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    let w = Rc::downgrade(page);
    glib::spawn_future_local(async move {
        while rx.recv().await.is_ok() {
            let Some(p) = w.upgrade() else { return };
            if !ai_on(&p) {
                continue;
            }
            refresh(&p);
        }
    });
}

fn stop_watching(page: &LocalAi) {
    if let Some(a) = page.director.events.take() {
        a.store(false, Ordering::SeqCst);
    }
}

/// `settings.set`, through the director when it runs, else straight into
/// the file under its lock (the director reads it again within seconds).
pub fn set(page: &Rc<LocalAi>, params: serde_json::Value) {
    if !ai_on(page) {
        return;
    }
    let backend = page.backend.clone();
    let connects = page.director.connects.clone();
    let up = page.director.up.get();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || {
            if up {
                let mut c = client(&backend, &connects, Some(Duration::from_secs(10)))?;
                c.call_value("settings.set", params).map(|_| ())
            } else {
                gimbal_ai::settings::update(&backend.dirs().settings(), |s| apply(s, &params))
                    .map(|_| ())
                    .map_err(|e| Failed {
                        message: format!("The setting couldn't be saved ({e})."),
                        code: None,
                        data: None,
                    })
            }
        })
        .await
        .unwrap_or(Ok(()));
        if let Err(e) = r {
            crate::local_ai_page::note_pub(&p, &e.message);
        }
        refresh(&p);
    });
}

/// `settings.set`'s params applied to the file (the director isn't
/// running).
pub fn apply(s: &mut gimbal_ai::Settings, p: &serde_json::Value) {
    if let Some(d) = p.get("default_model") {
        s.default_model = d.as_str().map(str::to_string);
    }
    if let Some(v) = p.get("idle_unload_min") {
        s.idle_unload_min = v.as_u64().map(|m| m as u32);
    }
    if let Some(r) = p.get("reserve_mib").and_then(|r| r.as_u64()) {
        s.reserve_mib = r.min(64 * 1024);
    }
    if let Some(b) = p.get("slow_when_busy").and_then(|b| b.as_bool()) {
        s.slow_when_busy = b;
    }
    if let Some(ms) = p.get("models").and_then(|m| m.as_object()) {
        for (n, v) in ms {
            let e = s.models.entry(n.clone()).or_default();
            if let Some(c) = v.get("context") {
                e.context = c.as_u64();
            }
            if let Some(b) = v.get("always_load").and_then(|b| b.as_bool()) {
                e.always_load = b;
            }
            if let Some(b) = v.get("beside_others").and_then(|b| b.as_bool()) {
                e.beside_others = b;
            }
        }
    }
}

// ---------------------------------------------------------- load / unload

pub fn load(page: &Rc<LocalAi>, name: &str, anyway: bool) {
    if !ai_on(page) {
        return;
    }
    begin(page, name, false);
    let backend = page.backend.clone();
    let connects = page.director.connects.clone();
    let n = name.to_string();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let name = n.clone();
        let r = gio::spawn_blocking(move || {
            let mut c = client(&backend, &connects, None)?;
            c.call_value("load", serde_json::json!({ "name": n, "anyway": anyway }))
        })
        .await
        .unwrap_or_else(|_| {
            Err(Failed {
                message: "It stopped.".into(),
                code: None,
                data: None,
            })
        });
        match r {
            Ok(_) => crate::local_ai_page::note_pub(&p, &format!("{name} is loaded.")),
            Err(e) if e.code.as_deref() == Some("memory") => {
                let check: Option<MemoryCheck> =
                    e.data.and_then(|d| serde_json::from_value(d).ok());
                memory_dialog(&p, &name, check.map_or(e.message.clone(), |c| c.sentence));
            }
            Err(e) => alert(
                &p,
                &format!("{name} couldn't load"),
                &e.message,
                "agent-local-load-failed",
            ),
        }
        end(&p);
        refresh(&p);
    });
}

pub fn unload(page: &Rc<LocalAi>, name: &str) {
    if !ai_on(page) {
        return;
    }
    begin(page, name, true);
    let backend = page.backend.clone();
    let connects = page.director.connects.clone();
    let n = name.to_string();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let name = n.clone();
        let r = gio::spawn_blocking(move || {
            let mut c = client(&backend, &connects, None)?;
            c.call_value("unload", serde_json::json!({ "name": n }))
        })
        .await
        .unwrap_or(Ok(serde_json::Value::Null));
        match r {
            Ok(_) => crate::local_ai_page::note_pub(&p, &format!("{name} is unloaded.")),
            Err(e) => alert(
                &p,
                &format!("{name} couldn't unload"),
                &e.message,
                "agent-local-unload-failed",
            ),
        }
        end(&p);
        refresh(&p);
    });
}

fn alert(page: &Rc<LocalAi>, heading: &str, body: &str, name: &str) {
    let d = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    d.set_widget_name(name);
    d.add_response("ok", "OK");
    crate::local_ai_page::note_pub(page, body);
    crate::local_ai_page::present_pub(page, &d);
}

/// AI-D13: "Needs about 34 GB; 28 GB is free …" with Load anyway and
/// Cancel. Load anyway loads once with no check.
pub fn memory_dialog(page: &Rc<LocalAi>, name: &str, sentence: String) {
    let d = adw::AlertDialog::builder()
        .heading(format!("{name} may not fit"))
        .body(format!(
            "{sentence} Loading it anyway may slow the computer down, or the engine may move part of it to the processor."
        ))
        .build();
    d.set_widget_name("agent-local-memory-dialog");
    d.add_response("cancel", "Cancel");
    d.add_response("anyway", "Load anyway");
    d.set_response_appearance("anyway", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let p = page.clone();
    let n = name.to_string();
    d.connect_response(None, move |_, r| {
        p.director.memory_dialog.replace(None);
        if r == "anyway" {
            load(&p, &n, true);
        }
    });
    page.director
        .memory_dialog
        .replace(Some((d.clone(), name.to_string())));
    crate::local_ai_page::present_pub(page, &d);
}

// ---------------------------------------------------------- the model row

/// The opened row's director parts, when the director runs and knows the
/// model.
pub fn rows(page: &Rc<LocalAi>, expander: &adw::ExpanderRow, actions: &adw::ActionRow, m: &Model) {
    if !page.director.up.get() {
        return;
    }
    let Some(info) = page
        .director
        .infos
        .borrow()
        .iter()
        .find(|i| i.key == m.key)
        .cloned()
    else {
        return;
    };
    // Load now / Unload, first in the actions; "Loading…" with a spinner
    // from the click until it's answered (AI8e F3).
    let busy = page
        .director
        .pending
        .borrow()
        .as_ref()
        .filter(|p| p.name == info.name)
        .map(|p| p.unloading);
    let lu = gtk::Button::with_label(if info.loaded { "Unload" } else { "Load now" });
    if let Some(unloading) = busy {
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        b.append(&adw::Spinner::new());
        b.append(&gtk::Label::new(Some(if unloading {
            "Unloading…"
        } else {
            "Loading…"
        })));
        lu.set_child(Some(&b));
        lu.set_sensitive(false);
    }
    lu.set_widget_name(if info.loaded {
        "agent-local-unload"
    } else {
        "agent-local-load"
    });
    lu.set_valign(gtk::Align::Center);
    if !info.loaded {
        lu.add_css_class("suggested-action");
    }
    actions.add_prefix(&lu);
    {
        let (p, n, loaded) = (page.clone(), info.name.clone(), info.loaded);
        lu.connect_clicked(move |_| {
            if loaded {
                unload(&p, &n);
            } else {
                load(&p, &n, false);
            }
        });
    }
    // The stable name, with Copy.
    let name_row = row("agent-local-name", "Name for apps");
    name_row.set_subtitle(&info.name);
    name_row.set_subtitle_selectable(true);
    name_row.add_css_class("property");
    let copy = copy_button("agent-local-copy-name");
    name_row.add_suffix(&copy);
    {
        let (p, n) = (page.clone(), info.name.clone());
        copy.connect_clicked(move |b| {
            b.clipboard().set_text(&n);
            crate::local_ai_page::note_pub(&p, &format!("{n} is copied."));
        });
    }
    expander.add_row(&name_row);
    // Set as default.
    let def = row("agent-local-default", "Set as default");
    def.set_subtitle("Apps that don't name a model get this one.");
    let check = gtk::CheckButton::new();
    check.set_widget_name("agent-local-default-check");
    check.set_active(info.default);
    check.set_valign(gtk::Align::Center);
    def.add_prefix(&check);
    def.set_activatable_widget(Some(&check));
    {
        let (p, n) = (page.clone(), info.name.clone());
        check.connect_toggled(move |c| {
            let v = if c.is_active() {
                serde_json::json!(n)
            } else {
                serde_json::Value::Null
            };
            set(&p, serde_json::json!({ "default_model": v }));
        });
    }
    expander.add_row(&def);
    // Context size, and calibration under it (AI4b).
    expander.add_row(&context_row(page, m, &info));
    crate::local_ai_calib::rows(page, expander, &info);
    // The two switches.
    let always = adw::SwitchRow::builder()
        .title("Always load this model")
        .subtitle("Skips the memory check, for a model you know runs fine.")
        .active(info.settings.always_load)
        .build();
    always.set_widget_name("agent-local-always");
    {
        let (p, n) = (page.clone(), info.name.clone());
        always.connect_active_notify(move |s| {
            set(
                &p,
                serde_json::json!({ "models": { n.clone(): { "always_load": s.is_active() } } }),
            );
        });
    }
    expander.add_row(&always);
    let beside = adw::SwitchRow::builder()
        .title("May stay loaded beside others")
        .subtitle("For small models: it loads without unloading the model in use, and stays.")
        .active(info.settings.beside_others)
        .build();
    beside.set_widget_name("agent-local-beside");
    {
        let (p, n) = (page.clone(), info.name.clone());
        beside.connect_active_notify(move |s| {
            set(
                &p,
                serde_json::json!({ "models": { n.clone(): { "beside_others": s.is_active() } } }),
            );
        });
    }
    expander.add_row(&beside);
}

/// "About X GB at this size; up to Y fits (estimate)."
pub fn context_line(m: &Model, info: &ModelInfo, context: u64) -> String {
    let need = gimbal_ai::memory::estimate(m, context)
        .or_else(|| (context == info.context).then_some(info.need_mib).flatten());
    let maya = m.format == gimbal_ai::Format::Maya;
    let mut s = match (need, info.fits_context) {
        (None, _) if maya => "Project Maya checks its own memory.".to_string(),
        (Some(n), Some(f)) => format!(
            "About {} at this size; up to {} fits (estimate).",
            mem_words(n),
            context_words(f)
        ),
        (Some(n), None) => format!("About {} at this size (estimate).", mem_words(n)),
        (None, Some(f)) => format!("Up to {} fits (estimate).", context_words(f)),
        (None, _) => "Gimbal can't estimate its memory.".to_string(),
    };
    if info.loaded {
        s.push_str(" A change applies the next time it's used.");
    }
    s
}

fn context_row(page: &Rc<LocalAi>, m: &Model, info: &ModelInfo) -> adw::SpinRow {
    let top = info
        .trained_context
        .unwrap_or(info.context.max(1_048_576))
        .max(info.context)
        .max(2048) as f64;
    let spin = adw::SpinRow::with_range(2048.0, top, 1024.0);
    spin.set_widget_name("agent-local-context");
    spin.set_title("Context size");
    // AI4b T6: Ollama's size is the model's own; with none, Ollama's own
    // default (4,096 in 0.40).
    let ollama = info.engine.as_deref() == Some("ollama");
    let shown = if ollama && info.context == 0 {
        4096
    } else {
        info.context
    };
    spin.set_value(shown.max(2048) as f64);
    let line = move |m: &Model, info: &ModelInfo, c: u64| {
        let mut l = context_line(m, info, c);
        if ollama {
            if info.context == 0 && c == shown {
                l = format!("Ollama's own default. {l}");
            }
            l.push_str(" Sets this model's size in Ollama, for every app that uses it.");
        }
        l
    };
    spin.set_subtitle(&line(m, info, shown));
    if let Some(why) = &info.context_fixed {
        spin.set_sensitive(false);
        spin.set_subtitle(why);
        return spin;
    }
    // The presets, up to the trained maximum.
    let menu = gtk::MenuButton::builder()
        .label("Presets")
        .valign(gtk::Align::Center)
        .build();
    menu.add_css_class("flat");
    menu.set_widget_name("agent-local-context-presets");
    let pop_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    for p in PRESETS.iter().filter(|p| **p as f64 <= top) {
        let b = gtk::Button::with_label(&context_words(*p));
        b.add_css_class("flat");
        b.set_widget_name(&format!("agent-local-context-{}", context_words(*p)));
        let (s, m2) = (spin.clone(), menu.clone());
        let v = *p;
        b.connect_clicked(move |_| {
            s.set_value(v as f64);
            m2.popdown();
        });
        pop_box.append(&b);
    }
    let pop = gtk::Popover::builder().child(&pop_box).build();
    menu.set_popover(Some(&pop));
    spin.add_suffix(&menu);
    // Use Ollama's own size: only once Gimbal has changed it.
    if ollama && info.settings.ollama_own_ctx.is_some() {
        let own = gtk::Button::with_label("Use Ollama's own size");
        own.set_widget_name("agent-local-ollama-own");
        own.set_valign(gtk::Align::Center);
        own.add_css_class("flat");
        let (p, n) = (page.clone(), info.name.clone());
        own.connect_clicked(move |_| {
            set(
                &p,
                serde_json::json!({ "models": { n.clone(): { "context": null } } }),
            );
        });
        spin.add_suffix(&own);
    }
    let pending: Rc<Cell<Option<glib::SourceId>>> = Rc::default();
    let (p, n, model, inf) = (page.clone(), info.name.clone(), m.clone(), info.clone());
    spin.connect_notify_local(Some("value"), move |s, _| {
        let v = s.value() as u64;
        s.set_subtitle(&line(&model, &inf, v));
        if let Some(id) = pending.take() {
            id.remove();
        }
        let (p, n, pend) = (p.clone(), n.clone(), pending.clone());
        let id = glib::timeout_add_local_once(Duration::from_millis(600), move || {
            pend.set(None);
            set(
                &p,
                serde_json::json!({ "models": { n.clone(): { "context": v } } }),
            );
        });
        pending.set(Some(id));
    });
    spin
}

// ------------------------------------------------- the unit and its marker

/// Decision 4: the marker and the unit follow "AI on and at least one
/// model". `force` applies it even when it's what was set last.
pub fn set_service(page: &Rc<LocalAi>, on: bool, force: bool) {
    if !force && page.director.service.get() == Some(on) {
        return;
    }
    page.director.service.set(Some(on));
    let backend = page.backend.clone();
    let marker = backend.dirs().marker();
    if on {
        if let Some(d) = marker.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&marker, "");
    } else {
        let _ = std::fs::remove_file(&marker);
        stop_watching(page);
        page.director.up.set(false);
        page.director.status.replace(None);
    }
    gio::spawn_blocking(move || {
        backend.systemctl(&[if on { "start" } else { "stop" }, "gimbal-ai.service"]);
    });
}

/// AI8d: the Ask function may run (D16's settings for this source).
fn assistant_needs_director(backend: &Backend) -> bool {
    let (path, old) = match &backend.fake {
        Some(d) => (d.join("agents.json"), d.join("assistant.json")),
        None => (
            gm_system::assistant::settings_path(),
            gm_system::assistant::old_settings_path(),
        ),
    };
    gm_system::assistant::load_agents(&path, &old).allowed(gm_core::agents::ASK)
}

/// After a scan or the AI switch: what the unit should be now.
pub fn sync(page: &Rc<LocalAi>) {
    let on = ai_on(page);
    // AI8's local services follow AI and their recipe; the director follows
    // AI and (at least one model, at least one tool, or Gimbal's assistant
    // able to answer: AI8d runs its questions).
    crate::ai_tools::sync_units(&page.backend, on);
    let tools = crate::ai_tools::any_tool_set_up(&crate::ai_tools::configured_tools(&page.backend))
        || assistant_needs_director(&page.backend);
    let models = page
        .found
        .borrow()
        .as_ref()
        .filter(|f| f.done)
        .map(|f| f.models.iter().any(|m| !m.offline));
    match (on, models) {
        (false, _) => set_service(page, false, false),
        (true, _) if tools => {
            set_service(page, true, false);
            watch(page);
            refresh(page);
        }
        (true, Some(any)) => {
            set_service(page, any, false);
            if any {
                watch(page);
                refresh(page);
            }
        }
        (true, None) => {}
    }
    draw_status(page);
}

/// The socket in a test's scratch folder: its path is written in
/// `ai-socket` (a socket's path is at most 108 bytes).
pub fn fake_socket(dir: &std::path::Path) -> PathBuf {
    std::fs::read_to_string(dir.join("ai-socket"))
        .map(|s| PathBuf::from(s.trim()))
        .unwrap_or_else(|_| dir.join("no-director.sock"))
}
