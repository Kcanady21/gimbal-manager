// SPDX-License-Identifier: GPL-3.0-or-later
//! Local AI's installs (SCOPE-AI.md AI6 + AI7):
//!
//! - **Recommended for this computer:** one card from the director's
//!   `recommend` (the tier table, `gimbal_ai::recommend`): the model, its
//!   download, what to expect, what Gimbal read of this computer, and
//!   Install. Tier 0 puts an online provider first and offers "Try a small
//!   model anyway". Once the pick is in Models: Installed, Load now and Set
//!   as default. **Hide this suggestion** (Advanced has **Show the
//!   suggestion again**).
//! - **Install a model…** (under Models): a Hugging Face link or
//!   `owner/name`, the repo's rows from `hf.repo` (one per quantization,
//!   with its size and whether it fits), a read token for gated repos (kept
//!   in the keyring), then AI-D12's drive and folder, then the download.
//! - **Downloads:** the director's download jobs, with progress, speed,
//!   time left, Pause, Resume and Cancel. They carry on with this window
//!   closed.
//!
//! The Maya tiers (4a–5b) don't download through Gimbal: Maya fetches and
//! prepares its own models. **AI7b:** Install asks Maya's folder question,
//! then the director runs Maya's own setup with the pick's model and Maya's
//! suggested answers (`models.download.maya`, gimbal-nix HANDOFF-25's
//! `gimbal-maya setup --yes`) as a Maya job in Downloads: Maya's newest
//! line, a bar (Maya's own download numbers, else pulsing), Pause / Resume
//! (the setup runs again and carries on), Stop (Maya keeps its files), and
//! "Open Maya's setup" when Maya finished without a model. A system whose
//! `gimbal-maya` can't do that (the director answers "old") gets Maya's
//! setup in a terminal with a line saying what to pick, as in 0.65.0. With
//! no Maya yet, Install installs its recipe first; the Store's question
//! afterwards then starts the same job (`take_card_maya`).
//!
//! **D16:** nothing here shows or runs with AI off. Widget names start
//! `agent-local-ai-`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use adw::prelude::*;
use gimbal_ai::EngineId;
use gimbal_ai::client::Client;
use gimbal_ai::hf::{self, Repo, Row};
use gimbal_ai::quant::size_words;
use gimbal_ai::recommend::{Pick, Recommendation};
use gm_core::local_ai::Install;
use gm_core::place::{FirstPick, Need};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::local_ai_page::{Backend, LocalAi};

/// Room kept free beyond the download (the director checks the same).
const SPARE: u64 = 2_000_000_000;

fn kind_hf() -> String {
    "hf".into()
}

/// One download as `models.downloads` lists it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Job {
    pub job: u64,
    /// "hf", or "maya": Project Maya's own setup (AI7b).
    #[serde(default = "kind_hf")]
    pub kind: String,
    #[serde(default)]
    pub maya_model: Option<String>,
    /// How Maya's setup ended (3: finished without a model).
    #[serde(default)]
    pub exit: Option<i32>,
    #[serde(default)]
    pub folder: Option<PathBuf>,
    pub repo: String,
    pub title: String,
    pub total: u64,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub speed: u64,
    #[serde(default)]
    pub eta: Option<u64>,
    pub state: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub models: Vec<String>,
}

/// The Install a model dialog (tests read its parts).
pub struct Dialog {
    pub dialog: adw::Dialog,
    pub entry: gtk::Entry,
    pub look: gtk::Button,
    pub status: gtk::Label,
    pub list: gtk::ListBox,
    pub rows: RefCell<Vec<(gtk::CheckButton, Row)>>,
    pub token_box: gtk::Box,
    pub token_line: gtk::Label,
    pub token: gtk::PasswordEntry,
    pub token_save: gtk::Button,
    pub download: gtk::Button,
    pub repo: RefCell<Option<Repo>>,
}

pub struct Parts {
    pub card_group: adw::PreferencesGroup,
    pub card_row: adw::ActionRow,
    pub card_expect: gtk::Label,
    pub card_why: gtk::Label,
    pub card_install: gtk::Button,
    pub card_load: gtk::Button,
    pub card_default: gtk::Button,
    pub card_hide: gtk::Button,
    pub card_other: gtk::Button,
    pub downloads_group: adw::PreferencesGroup,
    pub downloads_list: gtk::ListBox,
    /// Under Models.
    pub install_row: adw::ButtonRow,
    /// In Advanced, while the card is hidden.
    pub show_again: adw::ButtonRow,
    pub rec: RefCell<Option<Recommendation>>,
    pub hidden: Cell<bool>,
    pub jobs: RefCell<Vec<Job>>,
    pub job_rows: RefCell<Vec<(u64, adw::ActionRow)>>,
    pub dialog: RefCell<Option<Rc<Dialog>>>,
    pub question: RefCell<Option<Rc<crate::place_ui::Question>>>,
    pub cancel_dialog: RefCell<Option<(adw::AlertDialog, u64)>>,
    /// An engine is needed first (tests).
    pub engine_dialog: RefCell<Option<adw::AlertDialog>>,
}

fn label(name: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .build();
    l.set_widget_name(name);
    l
}

fn button(name: &str, text: &str) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.set_widget_name(name);
    b.set_valign(gtk::Align::Center);
    b
}

pub fn build(page_advanced: &adw::PreferencesGroup) -> Parts {
    let card_group = adw::PreferencesGroup::builder()
        .title("Recommended for this computer")
        .build();
    card_group.set_widget_name("agent-local-ai-recommend");
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    let card_row = adw::ActionRow::builder()
        .use_markup(false)
        .subtitle_lines(0)
        .build();
    card_row.set_widget_name("agent-local-ai-recommend-row");
    let card_install = button("agent-local-ai-recommend-install", "Install");
    card_install.add_css_class("suggested-action");
    let card_load = button("agent-local-ai-recommend-load", "Load now");
    let card_default = button("agent-local-ai-recommend-default", "Set as default");
    card_row.add_suffix(&card_load);
    card_row.add_suffix(&card_default);
    card_row.add_suffix(&card_install);
    list.append(&card_row);
    card_group.add(&list);
    let card_expect = label("agent-local-ai-recommend-expect");
    let card_why = label("agent-local-ai-recommend-why");
    card_why.add_css_class("dim-label");
    card_why.add_css_class("caption");
    card_group.add(&card_expect);
    card_group.add(&card_why);
    let links = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    links.set_margin_top(6);
    let card_other = button(
        "agent-local-ai-recommend-other",
        "Not right for you? Install a model…",
    );
    card_other.add_css_class("flat");
    let card_hide = button("agent-local-ai-recommend-hide", "Hide this suggestion");
    card_hide.add_css_class("flat");
    links.append(&card_other);
    links.append(&card_hide);
    card_group.add(&links);
    card_group.set_visible(false);

    let downloads_group = adw::PreferencesGroup::builder()
        .title("Downloads")
        .description("They carry on with this window closed.")
        .build();
    downloads_group.set_widget_name("agent-local-ai-downloads");
    let downloads_list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    downloads_list.add_css_class("boxed-list");
    downloads_group.add(&downloads_list);
    downloads_group.set_visible(false);

    let install_row = adw::ButtonRow::builder()
        .title("Install a model…")
        .start_icon_name("folder-download-symbolic")
        .build();
    install_row.set_widget_name("agent-local-ai-install");
    let show_again = adw::ButtonRow::builder()
        .title("Show the suggestion again")
        .build();
    show_again.set_widget_name("agent-local-ai-recommend-show");
    show_again.set_visible(false);
    page_advanced.add(&show_again);

    Parts {
        card_group,
        card_row,
        card_expect,
        card_why,
        card_install,
        card_load,
        card_default,
        card_hide,
        card_other,
        downloads_group,
        downloads_list,
        install_row,
        show_again,
        rec: RefCell::default(),
        hidden: Cell::new(false),
        jobs: RefCell::default(),
        job_rows: RefCell::default(),
        dialog: RefCell::default(),
        question: RefCell::default(),
        cancel_dialog: RefCell::default(),
        engine_dialog: RefCell::default(),
    }
}

pub fn connect(page: &Rc<LocalAi>) {
    let i = &page.install;
    let p = page.clone();
    i.card_install.connect_clicked(move |_| install_pick(&p));
    let p = page.clone();
    i.card_other.connect_clicked(move |_| open_dialog(&p));
    let p = page.clone();
    i.install_row.connect_activated(move |_| open_dialog(&p));
    let p = page.clone();
    i.card_hide.connect_clicked(move |_| set_hidden(&p, true));
    let p = page.clone();
    i.show_again
        .connect_activated(move |_| set_hidden(&p, false));
    let p = page.clone();
    i.card_load.connect_clicked(move |_| {
        let name = p
            .install
            .rec
            .borrow()
            .as_ref()
            .and_then(|r| r.installed.clone());
        if let Some(n) = name {
            crate::local_ai_director::load(&p, &n, false);
        }
    });
    let p = page.clone();
    i.card_default.connect_clicked(move |_| {
        let name = p
            .install
            .rec
            .borrow()
            .as_ref()
            .and_then(|r| r.installed.clone());
        if let Some(n) = name {
            crate::local_ai_director::set(&p, json!({ "default_model": n }));
            crate::local_ai_page::note_pub(
                &p,
                "New chats use this model when they don't name one.",
            );
        }
    });
}

fn set_hidden(page: &Rc<LocalAi>, hide: bool) {
    page.install.hidden.set(hide);
    crate::local_ai_director::set(page, json!({ "hide_recommendation": hide }));
    draw_card(page);
}

/// One call to the director, off the main thread.
pub async fn call(
    page: &Rc<LocalAi>,
    method: &'static str,
    params: Value,
) -> Result<Value, String> {
    call_coded(page, method, params).await.map_err(|(_, m)| m)
}

/// The same, with the failure's code (`models.download.maya`'s "old").
pub async fn call_coded(
    page: &Rc<LocalAi>,
    method: &'static str,
    params: Value,
) -> Result<Value, (Option<String>, String)> {
    let socket = page.backend.socket();
    let connects = page.director.connects.clone();
    // (Maya's check asks GitHub for its latest release: up to 10 s.)
    let timeout = if matches!(method, "hf.repo" | "models.download.maya") {
        60
    } else {
        15
    };
    gio::spawn_blocking(move || {
        connects.fetch_add(1, Ordering::SeqCst);
        let mut c = Client::connect(&socket, Some(Duration::from_secs(timeout)))
            .map_err(|e| (e.code, e.message))?;
        c.call_value(method, params)
            .map_err(|e| (e.code, e.message))
    })
    .await
    .unwrap_or_else(|_| Err((None, "It stopped.".into())))
}

/// The card and the downloads, from the director (after its status).
pub fn refresh(page: &Rc<LocalAi>) {
    if !crate::local_ai_page::ai_on_pub(page) {
        hide_all(page);
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Ok(v) = call(&p, "recommend", json!({})).await {
            let rec: Option<Recommendation> =
                serde_json::from_value(v["recommendation"].clone()).ok();
            p.install.hidden.set(v["hidden"].as_bool().unwrap_or(false));
            p.install.rec.replace(rec);
        }
        draw_card(&p);
        refresh_downloads(&p);
    });
}

/// The downloads only (each progress event).
pub fn refresh_downloads(page: &Rc<LocalAi>) {
    if !crate::local_ai_page::ai_on_pub(page) {
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        let jobs: Vec<Job> = call(&p, "models.downloads", json!({}))
            .await
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let finished_now = jobs.iter().any(|j| {
            j.state == "done"
                && p.install
                    .jobs
                    .borrow()
                    .iter()
                    .any(|o| o.job == j.job && o.state != "done")
        });
        p.install.jobs.replace(jobs);
        draw_downloads(&p);
        // The card follows the downloads (AI7b: right after Install, it
        // says Downloading rather than offering Install again); a pick that
        // just finished is asked about again, so it says Installed.
        draw_card(&p);
        if finished_now {
            refresh(&p);
        }
    });
}

fn hide_all(page: &LocalAi) {
    page.install.card_group.set_visible(false);
    page.install.downloads_group.set_visible(false);
    page.install.show_again.set_visible(false);
}

/// "Best plugged in.", "Newer models may exist." and the AVX2 note.
pub fn warning_words(w: &str) -> Option<&'static str> {
    match w {
        "battery" => Some("Best plugged in."),
        "old_table" => Some("Newer models may exist."),
        "no_avx2" => Some(
            "This processor lacks a feature (AVX2) that local models need to run at a usable speed.",
        ),
        _ => None,
    }
}

/// The card's subtitle: the download's size, or Maya's own choice.
pub fn download_words(pick: &Pick) -> String {
    if pick.engine == "maya" {
        "Runs with Project Maya, which picks the version that fits this computer and downloads it itself.".into()
    } else {
        format!("Download: {}", size_words(pick.bytes()))
    }
}

/// A pick's download is running (its Install gives way to Downloads); a
/// Maya pick's is Maya's setup for its model.
fn downloading(page: &LocalAi, pick: &Pick) -> bool {
    page.install.jobs.borrow().iter().any(|j| {
        let same = if pick.engine == "maya" {
            j.kind == "maya" && j.maya_model == pick.maya_model
        } else {
            j.kind != "maya" && Some(j.repo.as_str()) == pick.repo.as_deref()
        };
        same && matches!(j.state.as_str(), "running" | "paused")
    })
}

pub fn draw_card(page: &Rc<LocalAi>) {
    let i = &page.install;
    let on = crate::local_ai_page::ai_on_pub(page);
    let rec = i.rec.borrow().clone();
    i.show_again.set_visible(on && i.hidden.get());
    let Some(r) = rec.filter(|_| on && !i.hidden.get()) else {
        i.card_group.set_visible(false);
        return;
    };
    i.card_group.set_visible(true);
    i.card_group.set_description(if r.online_first {
        Some("An online provider in Assistant will work much better on this computer.")
    } else {
        None
    });
    i.card_row
        .set_title(&format!("{} · {}", r.pick.title, r.pick.quant));
    let mut sub = download_words(&r.pick);
    for w in &r.warnings {
        if let Some(t) = warning_words(w) {
            sub.push('\n');
            sub.push_str(t);
        }
    }
    let installed = r.installed.is_some();
    if installed {
        sub = format!("Installed\n{sub}");
    } else if downloading(page, &r.pick) {
        sub = format!("Downloading (see Downloads)\n{sub}");
    }
    i.card_row.set_subtitle(&sub);
    i.card_expect.set_label(&r.pick.expect);
    i.card_why.set_label(&format!("Gimbal read: {}.", r.why));
    i.card_install.set_label(if r.online_first {
        "Try a small model anyway"
    } else {
        "Install"
    });
    i.card_install
        .set_visible(!installed && !downloading(page, &r.pick));
    i.card_load.set_visible(installed);
    i.card_default.set_visible(installed);
}

fn time_words(secs: u64) -> String {
    if secs < 60 {
        "less than a minute left".into()
    } else if secs < 3600 {
        let m = secs.div_ceil(60);
        format!("about {m} minute{} left", if m == 1 { "" } else { "s" })
    } else {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if m == 0 {
            format!("about {h} hour{} left", if h == 1 { "" } else { "s" })
        } else {
            format!("about {h} h {m} min left")
        }
    }
}

/// A stopped Maya setup (AI7b: Gimbal deletes none of Maya's files).
pub const MAYA_STOPPED: &str =
    "Stopped. Maya kept what it had downloaded, and installing again carries on from there.";
pub const MAYA_PAUSED: &str = "Paused. Maya keeps what it downloaded.";

/// "4.2 GB of 20 GB, 85 MB/s, about 3 minutes left"; Maya's setup: its
/// newest line.
pub fn job_words(j: &Job) -> String {
    if j.kind == "maya" {
        return match j.state.as_str() {
            "done" => "Installed".into(),
            "cancelled" => MAYA_STOPPED.into(),
            "paused" => MAYA_PAUSED.into(),
            "failed" => j
                .message
                .clone()
                .unwrap_or_else(|| "Maya's setup stopped.".into()),
            _ => j
                .message
                .clone()
                .unwrap_or_else(|| "Starting Maya's setup".into()),
        };
    }
    match j.state.as_str() {
        "done" => "Installed".into(),
        "cancelled" => "Stopped and deleted".into(),
        "failed" => j
            .message
            .clone()
            .unwrap_or_else(|| "The download stopped.".into()),
        "paused" => format!(
            "Paused at {} of {}",
            size_words(j.bytes),
            size_words(j.total)
        ),
        _ => {
            let mut s = format!("{} of {}", size_words(j.bytes), size_words(j.total));
            if j.speed > 0 {
                s.push_str(&format!(", {}/s", size_words(j.speed)));
            }
            if let Some(e) = j.eta {
                s.push_str(&format!(", {}", time_words(e)));
            } else if j.bytes == 0 {
                s.push_str(", starting");
            }
            s
        }
    }
}

pub fn draw_downloads(page: &Rc<LocalAi>) {
    let i = &page.install;
    let jobs = i.jobs.borrow().clone();
    i.downloads_group
        .set_visible(crate::local_ai_page::ai_on_pub(page) && !jobs.is_empty());
    i.downloads_list.remove_all();
    let mut rows = Vec::new();
    for j in jobs {
        let row = adw::ActionRow::builder()
            .title(&j.title)
            .use_markup(false)
            .subtitle(job_words(&j))
            .subtitle_lines(0)
            .build();
        row.set_widget_name(&format!("agent-local-ai-download-{}", j.job));
        if matches!(j.state.as_str(), "running" | "paused") {
            let bar = gtk::ProgressBar::new();
            bar.set_valign(gtk::Align::Center);
            bar.set_width_request(120);
            if j.total > 0 {
                bar.set_fraction(j.bytes as f64 / j.total as f64);
            } else if j.kind == "maya" && j.state == "running" {
                // Maya's setup without download numbers (building): it
                // moves with each of Maya's lines.
                bar.set_pulse_step(0.2);
                bar.pulse();
            }
            row.add_suffix(&bar);
        }
        if j.kind == "maya" && j.state == "failed" && j.exit == Some(3) {
            let b = button(
                &format!("agent-local-ai-download-maya-setup-{}", j.job),
                "Open Maya's setup",
            );
            let p = page.clone();
            let folder = j.folder.clone();
            b.connect_clicked(move |_| open_maya_setup(&p, folder.clone()));
            row.add_suffix(&b);
        }
        let id = j.job;
        match j.state.as_str() {
            "running" => {
                let b = button(&format!("agent-local-ai-download-pause-{id}"), "Pause");
                let p = page.clone();
                b.connect_clicked(move |_| job_call(&p, "models.download.pause", id));
                row.add_suffix(&b);
            }
            "paused" | "failed" => {
                let b = button(
                    &format!("agent-local-ai-download-resume-{id}"),
                    if j.state == "failed" {
                        "Try again"
                    } else {
                        "Resume"
                    },
                );
                let p = page.clone();
                b.connect_clicked(move |_| job_call(&p, "models.download.resume", id));
                row.add_suffix(&b);
            }
            _ => {}
        }
        if matches!(j.state.as_str(), "running" | "paused" | "failed") {
            let b = button(&format!("agent-local-ai-download-cancel-{id}"), "Cancel");
            let p = page.clone();
            let title = j.title.clone();
            let maya = j.kind == "maya";
            if maya {
                b.set_label("Stop");
            }
            b.connect_clicked(move |_| ask_cancel(&p, id, &title, maya));
            row.add_suffix(&b);
        }
        i.downloads_list.append(&row);
        rows.push((id, row));
    }
    i.job_rows.replace(rows);
}

fn job_call(page: &Rc<LocalAi>, method: &'static str, id: u64) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Err(e) = call(&p, method, json!({ "job": id })).await {
            crate::local_ai_page::note_pub(&p, &e);
        }
        refresh_downloads(&p);
    });
}

fn ask_cancel(page: &Rc<LocalAi>, id: u64, title: &str, maya: bool) {
    let (heading, body, keep, stop) = if maya {
        (
            "Stop Maya's setup?",
            format!(
                "{title}: Maya keeps what it has downloaded, and installing again carries on from there."
            ),
            "Keep going",
            "Stop",
        )
    } else {
        (
            "Stop and delete this download?",
            format!(
                "{title}: what's been downloaded so far is deleted. You can download it again later."
            ),
            "Keep downloading",
            "Stop and delete",
        )
    };
    let d = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .default_response("keep")
        .close_response("keep")
        .build();
    d.set_widget_name("agent-local-ai-download-cancel-dialog");
    d.add_response("keep", keep);
    d.add_response("cancel", stop);
    d.set_response_appearance("cancel", adw::ResponseAppearance::Destructive);
    let p = page.clone();
    d.connect_response(None, move |_, r| {
        p.install.cancel_dialog.replace(None);
        if r == "cancel" {
            job_call(&p, "models.download.cancel", id);
        }
    });
    page.install.cancel_dialog.replace(Some((d.clone(), id)));
    crate::local_ai_page::present_pub(page, &d);
}

fn engine_installed(page: &LocalAi, id: EngineId) -> bool {
    page.found
        .borrow()
        .as_ref()
        .and_then(|f| f.engine(id))
        .is_some_and(|e| e.installed)
}

/// "Gimbal needs llama.cpp to run this model." with Install.
fn needs_engine(page: &Rc<LocalAi>, id: EngineId) -> bool {
    if engine_installed(page, id) {
        return false;
    }
    let gpus = page.gpus_pub();
    let how = gm_core::local_ai::install(id.id(), &gpus);
    let d = adw::AlertDialog::builder()
        .heading(format!("Gimbal needs {} to run this model", id.name()))
        .body(format!(
            "Install {} first, then come back and install the model.",
            id.name()
        ))
        .default_response("install")
        .close_response("cancel")
        .build();
    d.set_widget_name("agent-local-ai-needs-engine");
    d.add_response("cancel", "Not now");
    if !matches!(how, Install::No(_)) {
        d.add_response("install", &format!("Install {}", id.name()));
        d.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    }
    let p = page.clone();
    d.connect_response(None, move |_, r| {
        p.install.engine_dialog.replace(None);
        if r == "install" {
            crate::local_ai_page::install_engine_pub(&p, id, &how);
        }
    });
    page.install.engine_dialog.replace(Some(d.clone()));
    crate::local_ai_page::present_pub(page, &d);
    true
}

fn fake_dir(page: &LocalAi) -> Option<PathBuf> {
    page.backend.fake.clone()
}

/// AI-D12's question for a download of `bytes`; `done` gets the folder.
fn ask_place(page: &Rc<LocalAi>, bytes: u64, done: impl FnOnce(PathBuf) + 'static) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        let fake = fake_dir(&p);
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
            prefix: "agent-local-ai-place",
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
        p.install.question.replace(Some(q.clone()));
        let parent = p.root.root().map(|r| r.upcast::<gtk::Widget>());
        let pp = p.clone();
        crate::place_ui::ask(parent.as_ref(), &q, move |answer| {
            pp.install.question.replace(None);
            if let Some(dir) = answer {
                done(dir);
            }
        });
    });
}

fn start_download(page: &Rc<LocalAi>, params: Value) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        match call(&p, "models.download", params).await {
            Ok(_) => crate::local_ai_page::note_pub(
                &p,
                "Downloading. It carries on with this window closed.",
            ),
            Err(e) => crate::local_ai_page::note_pub(&p, &e),
        }
        refresh_downloads(&p);
        draw_card(&p);
    });
}

/// The card's Install: the pick's exact files, or Maya's own setup.
pub fn install_pick(page: &Rc<LocalAi>) {
    let Some(r) = page.install.rec.borrow().clone() else {
        return;
    };
    let pick = r.pick;
    if pick.engine == "maya" {
        return install_maya(page);
    }
    if needs_engine(page, EngineId::LlamaCpp) {
        return;
    }
    let p = page.clone();
    let bytes = pick.bytes();
    ask_place(page, bytes, move |folder| {
        let params = json!({
            "repo": pick.repo, "revision": pick.revision, "files": pick.files,
            "folder": folder, "title": format!("{} · {}", pick.title, pick.quant),
            "then": { "context": pick.context }
        });
        start_download(&p, params);
    });
}

/// What to pick in Maya's own setup.
pub const MAYA_PICK: &str =
    "In Maya's setup, choose Qwen4-35B-A3B and the version it suggests for this computer.";

fn install_maya(page: &Rc<LocalAi>) {
    let Some(pick) = page.install.rec.borrow().clone().map(|r| r.pick) else {
        return;
    };
    if !engine_installed(page, EngineId::Maya) {
        crate::local_ai_page::note_pub(
            page,
            &format!(
                "Install Project Maya first. Then choose where its models go, and {} downloads.",
                pick.title
            ),
        );
        set_card_maya(page, &pick);
        crate::local_ai_page::install_engine_pub(page, EngineId::Maya, &Install::Recipe("maya"));
        return;
    }
    let p = page.clone();
    glib::spawn_future_local(async move {
        let fake = fake_dir(&p);
        let drives = crate::place_ui::load_drives(fake.as_deref()).await;
        let saved = crate::maya_setup_ui::saved(fake.as_deref());
        let q = crate::maya_setup_ui::question_for_pick(
            "Where should Maya keep its models?",
            "Cancel",
            &format!("Install {}", pick.title),
            drives,
            saved.as_deref(),
            fake.as_deref(),
        );
        p.install.question.replace(Some(q.clone()));
        let parent = p.root.root().map(|r| r.upcast::<gtk::Widget>());
        let pp = p.clone();
        crate::place_ui::ask(parent.as_ref(), &q, move |answer| {
            pp.install.question.replace(None);
            let Some(dir) = answer else { return };
            maya_one_click(&pp, dir, &pick);
        });
    });
}

// The card asked for Maya's pick while Maya wasn't installed: the Store's
// question after the recipe's install starts it (an hour at most).
thread_local! {
    static CARD_MAYA: RefCell<Option<(std::rc::Weak<LocalAi>, Pick, std::time::Instant)>> =
        const { RefCell::new(None) };
}

pub(crate) fn set_card_maya(page: &Rc<LocalAi>, pick: &Pick) {
    CARD_MAYA.with(|c| {
        c.replace(Some((
            Rc::downgrade(page),
            pick.clone(),
            std::time::Instant::now(),
        )))
    });
}

/// The card's Maya pick waiting for Maya's recipe, once (the Store's
/// after-install question).
pub fn take_card_maya() -> Option<(Rc<LocalAi>, Pick)> {
    let (page, pick, at) = CARD_MAYA.with(|c| c.take())?;
    if at.elapsed() > Duration::from_secs(3600) {
        return None;
    }
    Some((page.upgrade()?, pick))
}

/// AI7b: Maya's own setup for the pick, as a director job in Downloads. An
/// older gimbal-maya (the director says "old") gets the terminal setup.
pub fn maya_one_click(page: &Rc<LocalAi>, dir: PathBuf, pick: &Pick) {
    let p = page.clone();
    let params = json!({
        "folder": dir, "model": pick.maya_model,
        "title": format!("{} · {}", pick.title, pick.quant),
        "then": { "context": pick.context }
    });
    glib::spawn_future_local(async move {
        match call_coded(&p, "models.download.maya", params).await {
            Ok(_) => crate::local_ai_page::note_pub(
                &p,
                "Downloading. It carries on with this window closed.",
            ),
            Err((Some(code), _)) if code == "old" => open_maya_setup(&p, Some(dir)),
            Err((_, e)) => crate::local_ai_page::note_pub(&p, &e),
        }
        refresh_downloads(&p);
        draw_card(&p);
    });
}

/// Maya's own setup in a terminal, with what to pick there (0.65.0's way:
/// an older gimbal-maya, or Maya finished without a model).
fn open_maya_setup(page: &Rc<LocalAi>, dir: Option<PathBuf>) {
    let p = page.clone();
    glib::spawn_future_local(async move {
        let fake = fake_dir(&p);
        let Some(dir) = dir.or_else(|| crate::maya_setup_ui::saved(fake.as_deref())) else {
            crate::local_ai_page::note_pub(
                &p,
                "To set up Maya, run gimbal-maya setup in a terminal.",
            );
            return;
        };
        match crate::maya_setup_ui::run_setup(fake.as_deref(), &dir).await {
            Ok(()) => crate::local_ai_page::note_pub(
                &p,
                &format!("{} {MAYA_PICK}", crate::maya_setup_ui::SETUP_OPEN),
            ),
            Err(e) => crate::local_ai_page::note_pub(&p, &e),
        }
    });
}

// ------------------------------------------------------------- the dialog

/// Opens **Install a model…**.
pub fn open_dialog(page: &Rc<LocalAi>) {
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_start(18);
    body.set_margin_end(18);
    body.set_margin_bottom(18);
    let intro = gtk::Label::builder()
        .label("Paste a Hugging Face link, or the model's owner/name.")
        .wrap(true)
        .xalign(0.0)
        .build();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let entry = gtk::Entry::builder()
        .hexpand(true)
        .placeholder_text("https://huggingface.co/owner/name")
        .build();
    entry.set_widget_name("agent-local-ai-install-entry");
    let look = button("agent-local-ai-install-look", "Look");
    line.append(&entry);
    line.append(&look);
    let status = gtk::Label::builder().wrap(true).xalign(0.0).build();
    status.set_widget_name("agent-local-ai-install-status");
    status.set_visible(false);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    list.set_widget_name("agent-local-ai-install-rows");
    list.set_visible(false);
    let token_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    token_box.set_widget_name("agent-local-ai-install-token-box");
    let token_line = gtk::Label::builder().wrap(true).xalign(0.0).build();
    let token_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let token = gtk::PasswordEntry::builder()
        .hexpand(true)
        .show_peek_icon(true)
        .placeholder_text("Read token (hf_…)")
        .build();
    token.set_widget_name("agent-local-ai-install-token");
    let token_save = button("agent-local-ai-install-token-save", "Save");
    token_row.append(&token);
    token_row.append(&token_save);
    let token_link = gtk::LinkButton::with_label(
        "https://huggingface.co/settings/tokens",
        "Make a read token on Hugging Face",
    );
    token_link.set_halign(gtk::Align::Start);
    token_box.append(&token_line);
    token_box.append(&token_row);
    token_box.append(&token_link);
    token_box.set_visible(false);
    let download = button("agent-local-ai-install-download", "Download…");
    download.add_css_class("suggested-action");
    download.set_halign(gtk::Align::End);
    download.set_sensitive(false);
    body.append(&intro);
    body.append(&line);
    body.append(&status);
    body.append(&token_box);
    body.append(&list);
    body.append(&download);
    // A fixed height: the rows arrive after the dialog is shown, and a
    // dialog sized to its first content would cut them off.
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&body)
        .build();
    tv.set_content(Some(&scroll));
    let dialog = adw::Dialog::builder()
        .title("Install a model")
        .content_width(600)
        .content_height(620)
        .child(&tv)
        .build();
    dialog.set_widget_name("agent-local-ai-install-dialog");
    let d = Rc::new(Dialog {
        dialog,
        entry,
        look,
        status,
        list,
        rows: RefCell::default(),
        token_box,
        token_line,
        token,
        token_save,
        download,
        repo: RefCell::default(),
    });
    let (p, dd) = (page.clone(), d.clone());
    d.look.connect_clicked(move |_| look_up(&p, &dd, false));
    let (p, dd) = (page.clone(), d.clone());
    d.entry.connect_activate(move |_| look_up(&p, &dd, false));
    let (p, dd) = (page.clone(), d.clone());
    d.token_save.connect_clicked(move |_| save_token(&p, &dd));
    let (p, dd) = (page.clone(), d.clone());
    d.download
        .connect_clicked(move |_| download_chosen(&p, &dd));
    let p = page.clone();
    d.dialog.connect_closed(move |_| {
        p.install.dialog.replace(None);
    });
    page.install.dialog.replace(Some(d.clone()));
    let parent = page.root.root().map(|r| r.upcast::<gtk::Widget>());
    d.dialog.present(parent.as_ref());
}

fn say(d: &Dialog, text: &str) {
    d.status.set_label(text);
    d.status.set_visible(!text.is_empty());
}

/// Reads the repo with `hf.repo`; `fresh` reads the keyring again (a
/// token just saved).
pub fn look_up(page: &Rc<LocalAi>, d: &Rc<Dialog>, fresh: bool) {
    let text = d.entry.text().to_string();
    if let Err(e) = hf::parse_ref(&text) {
        say(d, &e);
        return;
    }
    say(d, "Reading the model's files…");
    d.look.set_sensitive(false);
    d.download.set_sensitive(false);
    let (p, dd) = (page.clone(), d.clone());
    glib::spawn_future_local(async move {
        let got = call(&p, "hf.repo", json!({ "text": text, "fresh": fresh })).await;
        dd.look.set_sensitive(true);
        match got.and_then(|v| serde_json::from_value::<Repo>(v).map_err(|e| e.to_string())) {
            Ok(repo) => draw_repo(&p, &dd, repo),
            Err(e) => say(&dd, &e),
        }
    });
}

/// The words for a gated repo, by what the Hub said.
pub fn access_words(access: &str) -> &'static str {
    match access {
        "needs_token" => {
            "This model needs a Hugging Face sign-in. Paste a read token from your Hugging Face account; Gimbal keeps it in the keyring."
        }
        "token_rejected" => "Hugging Face didn't accept the saved token. Paste a new read token.",
        _ => {
            "Your account hasn't been given access to this model yet. Ask for it on the model's page, then try again."
        }
    }
}

fn draw_repo(page: &Rc<LocalAi>, d: &Rc<Dialog>, repo: Repo) {
    d.list.remove_all();
    d.rows.replace(Vec::new());
    let blocked_access = repo.access.clone();
    match &blocked_access {
        Some(a) => {
            d.token_line.set_label(access_words(a));
            d.token_box.set_visible(a != "no_access");
            say(d, "");
            if a == "no_access" {
                say(d, access_words(a));
            }
        }
        None => d.token_box.set_visible(false),
    }
    if let Some(problem) = &repo.problem {
        say(d, problem);
    } else if blocked_access.is_none() {
        say(
            d,
            "Choose a version. Smaller ones need less memory and are a little less accurate.",
        );
    }
    let mut first: Option<gtk::CheckButton> = None;
    let mut rows = Vec::new();
    for (n, r) in repo.rows.iter().enumerate() {
        let mut sub = r.fit_words.clone();
        if r.mmproj {
            sub.push_str("; with the picture reader");
        }
        if let Some(b) = &r.blocked {
            sub = b.clone();
        }
        let row = adw::ActionRow::builder()
            .title(r.words())
            .use_markup(false)
            .subtitle(sub)
            .subtitle_lines(0)
            .build();
        row.set_widget_name(&format!("agent-local-ai-install-row-{n}"));
        let check = gtk::CheckButton::new();
        if let Some(f) = &first {
            check.set_group(Some(f));
        } else {
            first = Some(check.clone());
        }
        check.set_sensitive(r.blocked.is_none());
        row.add_prefix(&check);
        row.set_activatable_widget(Some(&check));
        let dd = d.clone();
        check.connect_toggled(move |_| update_download(&dd));
        d.list.append(&row);
        rows.push((check, r.clone()));
    }
    d.list.set_visible(!rows.is_empty());
    d.rows.replace(rows);
    d.repo.replace(Some(repo));
    let pick = {
        let rows = d.rows.borrow();
        let only: Vec<Row> = rows.iter().map(|(_, r)| r.clone()).collect();
        best_row(&only).map(|i| rows[i].0.clone())
    };
    if let Some(c) = pick {
        c.set_active(true);
    }
    update_download(d);
    let _ = page;
}

/// The row chosen at first: the best quality that runs well here. On the
/// graphics card, the largest that fits (up to 8-bit); on the processor,
/// the largest at 4-bit or less, else the smallest that fits.
pub fn best_row(rows: &[Row]) -> Option<usize> {
    let ok = |r: &Row| r.blocked.is_none();
    let largest = |want: &dyn Fn(&Row) -> bool| {
        rows.iter()
            .enumerate()
            .filter(|(_, r)| ok(r) && want(r))
            .max_by_key(|(_, r)| r.bytes)
            .map(|(i, _)| i)
    };
    largest(&|r| r.fit == "gpu" && r.bits.is_none_or(|b| b <= 8))
        .or_else(|| largest(&|r| r.fit == "gpu"))
        .or_else(|| largest(&|r| r.fit == "partly" && r.bits.is_some_and(|b| b <= 4)))
        .or_else(|| {
            rows.iter()
                .enumerate()
                .filter(|(_, r)| ok(r) && r.fit == "partly")
                .min_by_key(|(_, r)| r.bytes)
                .map(|(i, _)| i)
        })
}

fn chosen(d: &Dialog) -> Option<Row> {
    d.rows
        .borrow()
        .iter()
        .find(|(c, _)| c.is_active())
        .map(|(_, r)| r.clone())
}

fn update_download(d: &Dialog) {
    let ok = d.repo.borrow().as_ref().is_some_and(|r| r.access.is_none());
    d.download
        .set_sensitive(ok && chosen(d).is_some_and(|r| r.blocked.is_none()));
}

fn save_token(page: &Rc<LocalAi>, d: &Rc<Dialog>) {
    let key = d.token.text().to_string();
    d.token.set_text("");
    if key.trim().is_empty() {
        return;
    }
    let backend = page.backend.clone();
    let (p, dd) = (page.clone(), d.clone());
    glib::spawn_future_local(async move {
        let saved = gio::spawn_blocking(move || store_token(&backend, key.trim()))
            .await
            .unwrap_or_else(|_| Err("It stopped.".into()));
        match saved {
            Ok(()) => look_up(&p, &dd, true),
            Err(e) => say(&dd, &e),
        }
    });
}

/// The read token into the keyring (tests: their scratch keyring folder).
fn store_token(backend: &Backend, key: &str) -> Result<(), String> {
    match &backend.fake {
        Some(dir) => {
            let p = dir.join("keyring/huggingface-HF_TOKEN");
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            std::fs::write(p, key).map_err(|e| e.to_string())
        }
        None => gimbal_ai::tools::key_store(
            "huggingface",
            "HF_TOKEN",
            "Gimbal: Hugging Face read token",
            key,
        ),
    }
}

fn download_chosen(page: &Rc<LocalAi>, d: &Rc<Dialog>) {
    let (Some(repo), Some(row)) = (d.repo.borrow().clone(), chosen(d)) else {
        return;
    };
    let engine = if row.kind == "gguf" {
        EngineId::LlamaCpp
    } else {
        EngineId::Vllm
    };
    if needs_engine(page, engine) {
        return;
    }
    let name = repo
        .repo
        .rsplit('/')
        .next()
        .unwrap_or(&repo.repo)
        .to_string();
    let words = row.words();
    let what = words
        .rsplit_once(", ")
        .map_or(words.as_str(), |(a, _)| a)
        .to_string();
    let p = page.clone();
    let dd = d.clone();
    ask_place(page, row.bytes, move |folder| {
        let params = json!({
            "repo": repo.repo, "revision": repo.revision, "files": row.files,
            "folder": folder, "title": format!("{name} · {what}")
        });
        dd.dialog.close();
        start_download(&p, params);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(quant: &str, bits: u8, gb: u64, fit: &str) -> Row {
        Row {
            id: quant.into(),
            kind: "gguf".into(),
            quant: quant.into(),
            bits: Some(bits),
            files: Vec::new(),
            bytes: gb * 1_000_000_000,
            mmproj: false,
            fit: fit.into(),
            fit_words: String::new(),
            blocked: None,
        }
    }

    #[test]
    fn the_first_choice_is_the_best_that_runs_well() {
        // Kyle's 40 GB of cards: the largest that fits, not the 1-bit.
        let rows = vec![
            row("UD-IQ1_S", 1, 22, "gpu"),
            row("UD-Q3_K_XL", 3, 31, "gpu"),
            row("UD-Q4_K_XL", 4, 36, "gpu"),
            row("UD-Q6_K", 6, 51, "partly"),
            row("BF16", 16, 113, "no"),
        ];
        assert_eq!(best_row(&rows), Some(2));
        // On the processor: the largest at 4-bit or less.
        let cpu = vec![row("Q4_K_M", 4, 5, "partly"), row("Q8_0", 8, 9, "partly")];
        assert_eq!(best_row(&cpu), Some(0));
        // Only bigger ones on the processor: the smallest.
        let big = vec![row("Q8_0", 8, 9, "partly"), row("F16", 16, 17, "partly")];
        assert_eq!(best_row(&big), Some(0));
        // Nothing fits: nothing is chosen.
        assert_eq!(best_row(&[row("Q8_0", 8, 90, "no")]), None);
        // A blocked row is never chosen.
        let mut b = row("x", 4, 1, "gpu");
        b.blocked = Some("needs vLLM".into());
        assert_eq!(best_row(&[b]), None);
    }

    #[test]
    fn progress_in_words() {
        let mut j = Job {
            job: 1,
            kind: "hf".into(),
            maya_model: None,
            exit: None,
            folder: None,
            repo: "a/b".into(),
            title: "B".into(),
            total: 20_000_000_000,
            bytes: 4_200_000_000,
            speed: 85_000_000,
            eta: Some(186),
            state: "running".into(),
            message: None,
            models: Vec::new(),
        };
        assert_eq!(
            job_words(&j),
            "4.2 GB of 20 GB, 85 MB/s, about 4 minutes left"
        );
        j.eta = Some(3 * 3600 + 120);
        assert!(job_words(&j).ends_with("about 3 h 2 min left"));
        j.eta = None;
        j.bytes = 0;
        j.speed = 0;
        assert_eq!(job_words(&j), "0 MB of 20 GB, starting");
        j.state = "done".into();
        assert_eq!(job_words(&j), "Installed");
    }
}
