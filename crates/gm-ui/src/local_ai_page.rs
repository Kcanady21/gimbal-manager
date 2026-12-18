// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI tab's Local AI section (SCOPE-AI.md, AI2 + AI3): every model on
//! the computer, on any drive and any engine, and the engines out of the
//! box. Finding models and talking to engines is the `gimbal-ai` crate
//! (the director's start, AI-D11); this page shows what it finds.
//!
//! - **Models:** one row per model (loaded first, then by name): size and
//!   bits, the drive, the engines that have it, the context size, Loaded.
//!   A row opens to its files, format and engines, with Show in Files and
//!   Remove (AI-D9: deleted for good, after a dialog that names the files,
//!   the drive and the size). Models on a drive that isn't connected show
//!   greyed, from the last scan. The folders Gimbal looks in are listed,
//!   with **Add a folder…** and, for those added by hand, **Stop looking
//!   here** (the files stay).
//! - **Engines:** all six with their version, Running or Not running and
//!   how many models they have; Install by D13's order where Gimbal has a
//!   way (gm-core's `local_ai`).
//!
//! The scan runs off the main thread when the section opens and when a
//! drive is mounted or unmounted; rows show as they're found. With AI off
//! (D16) nothing here shows and no scan runs. Every widget's name starts
//! `agent-local-`.
//!
//! AI4 adds the director's parts (local_ai_director.rs): the status at the
//! top, Load now, Set as default, Context size and the switches in an
//! opened row, and Advanced at the bottom.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gimbal_ai::drives::Drives;
use gimbal_ai::engines::{self, EngineState};
use gimbal_ai::remove::{self, How, Plan};
use gimbal_ai::sys::{Recorded, Sys, System};
use gimbal_ai::{EngineId, Found, Model, Settings};
use gm_core::local_ai::{self as la, Gpu, Install};
use gm_core::place;

use crate::apps_page::{AppsPage, Source};

/// Where `gimbal-ai` reads and writes, and what it runs: the real computer,
/// or the tests' scratch folder (`ai-home` for its files, `ai-rec` for
/// recorded engine answers).
#[derive(Debug, Clone)]
pub struct Backend {
    pub fake: Option<PathBuf>,
}

impl Backend {
    pub fn dirs(&self) -> gimbal_ai::Dirs {
        crate::place_ui::ai_dirs(self.fake.as_deref())
    }

    pub fn apps_json(&self) -> PathBuf {
        match &self.fake {
            Some(d) => d.join("apps.json"),
            None => PathBuf::from("/etc/nixos/apps.json"),
        }
    }

    /// Runs `f` with the adapters' runner and fetch.
    pub fn with_sys<R>(&self, f: impl FnOnce(&Sys) -> R) -> R {
        let dirs = self.dirs();
        match &self.fake {
            None => f(&Sys {
                run: &System,
                http: &System,
                dirs: &dirs,
                apps_json: self.apps_json(),
            }),
            Some(d) => {
                let r = Recorded::new(&d.join("ai-rec"));
                f(&Sys {
                    run: &r,
                    http: &r,
                    dirs: &dirs,
                    apps_json: self.apps_json(),
                })
            }
        }
    }

    /// The mounts, with each drive's name as Settings → Drives says it.
    fn drives(&self) -> Drives {
        let home = self.dirs().home;
        let (mut d, list) = match &self.fake {
            None => (Drives::read(), gm_system::maya::drives(&glib::home_dir())),
            Some(dir) => {
                let mounts = std::fs::read_to_string(dir.join("ai-mountinfo")).unwrap_or_default();
                let uuids = std::fs::read_to_string(dir.join("ai-uuids"))
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|l| l.split_once(' '))
                    .map(|(dev, u)| (dev.to_string(), u.to_string()))
                    .collect();
                let json = std::fs::read_to_string(dir.join("maya-lsblk.json")).unwrap_or_default();
                (
                    Drives {
                        mounts: gimbal_ai::drives::parse_mountinfo(&mounts),
                        uuids,
                        names: Default::default(),
                    },
                    place::parse_lsblk(&json, &home, &Default::default()),
                )
            }
        };
        for drive in list {
            if let Some(u) = drive.uuid.clone() {
                d.names.insert(u, drive_name(&drive));
            }
        }
        d
    }

    fn home_snapshots(&self) -> bool {
        match &self.fake {
            Some(d) => gm_system::local_ai::home_snapshots(&d.join("gimbal-snapshots")),
            None => gm_system::local_ai::home_snapshots(Path::new("/var/lib/gimbal-snapshots")),
        }
    }

    fn gpus(&self) -> Vec<Gpu> {
        match &self.fake {
            // The stand-in computer: one RX 7900 (gfx1100).
            Some(_) => vec![Gpu {
                vendor: la::AMD,
                gfx: Some("gfx1100".into()),
            }],
            None => gm_system::local_ai::system_gpus(),
        }
    }

    /// The director's control socket.
    pub fn socket(&self) -> PathBuf {
        match &self.fake {
            Some(d) => crate::local_ai_director::fake_socket(d),
            None => self.dirs().socket(),
        }
    }

    /// Where `/proc` and `/sys` are read (a laptop's battery).
    pub fn root(&self) -> PathBuf {
        match &self.fake {
            Some(d) => d.join("ai-root"),
            None => PathBuf::from("/"),
        }
    }

    /// `systemctl --user ARGS` (tests record it in `ai-systemctl`, never
    /// touching the real user manager).
    pub fn systemctl(&self, args: &[&str]) -> bool {
        match &self.fake {
            Some(d) => {
                use std::io::Write;
                let line = format!("systemctl --user {}\n", args.join(" "));
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(d.join("ai-systemctl"))
                    .and_then(|mut f| f.write_all(line.as_bytes()))
                    .is_ok()
            }
            None => std::process::Command::new("systemctl")
                .arg("--user")
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success()),
        }
    }

    /// The director's last 20 lines in the journal.
    pub fn journal(&self) -> String {
        match &self.fake {
            Some(d) => std::fs::read_to_string(d.join("ai-journal")).unwrap_or_default(),
            None => std::process::Command::new("journalctl")
                .args([
                    "--user",
                    "-u",
                    "gimbal-ai.service",
                    "-n",
                    "20",
                    "--no-pager",
                    "-o",
                    "cat",
                ])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default(),
        }
    }

    /// Maya's models folder, as gimbal-maya saved it.
    fn maya_folder(&self) -> Option<PathBuf> {
        match &self.fake {
            Some(d) => gm_system::maya::saved_folder(d),
            None => gm_system::maya::saved_folder(&glib::user_config_dir()),
        }
    }
}

/// A drive's name as the drive question and Settings → Drives say it.
pub fn drive_name(d: &place::Drive) -> String {
    if !d.label.is_empty() && !d.system {
        format!("{} ({})", d.label, d.model)
    } else {
        d.model.clone()
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub struct LocalAi {
    pub root: adw::PreferencesPage,
    pub models_group: adw::PreferencesGroup,
    /// One row per model.
    pub models_list: gtk::ListBox,
    /// "No models yet."
    pub empty: adw::ActionRow,
    /// The folders Gimbal looks in.
    pub folders_row: adw::ExpanderRow,
    pub add_folder: adw::ButtonRow,
    pub engines_group: adw::PreferencesGroup,
    pub engines_list: gtk::ListBox,
    /// The rows as drawn, with their models, for tests.
    pub model_rows: RefCell<Vec<(Model, adw::ExpanderRow)>>,
    pub engine_rows: RefCell<Vec<(EngineId, adw::ActionRow)>>,
    pub found: RefCell<Option<Found>>,
    /// How many scans have started (D16's test: none with AI off).
    pub scans: Cell<u32>,
    pub scanning: Cell<bool>,
    again: Cell<bool>,
    pub backend: Backend,
    source: Source,
    gpus: RefCell<Option<Vec<Gpu>>>,
    /// The Store, for an engine's Install (set by the window).
    pub apps: RefCell<Option<Rc<AppsPage>>>,
    pub tabs: RefCell<Option<adw::ViewStack>>,
    /// The Remove dialog while it's open, with its plan (tests).
    pub remove_dialog: RefCell<Option<(adw::AlertDialog, Plan)>>,
    /// What the last action said (tests read it; the person sees a toast).
    pub last_note: RefCell<String>,
    /// Maya's downloads no model runs from (AI8e F5), when its
    /// gimbal-maya can say; the dialog while it's open (tests).
    pub maya_leftovers: RefCell<Vec<gimbal_ai::engines::maya::Leftover>>,
    pub leftovers_dialog: RefCell<Option<adw::AlertDialog>>,
    /// An engine's Remove dialog while it's open, with Maya's "Also
    /// delete its models" box (AI8e F6; tests).
    pub engine_dialog: RefCell<Option<(adw::AlertDialog, Option<gtk::CheckButton>)>>,
    /// The director's parts (AI4).
    pub director: crate::local_ai_director::Parts,
    /// AI5: Use from other apps and devices.
    pub devices: crate::other_devices::Devices,
    /// AI6 + AI7: the recommendation, Install a model… and Downloads.
    pub install: crate::local_ai_install::Parts,
    /// AI9: the Speech section.
    pub speech: crate::local_ai_speech::Parts,
    /// AI9: speech models, under their own heading in Models.
    pub speech_models: gtk::ListBox,
    pub speech_heading: gtk::Label,
}

fn boxed_list(name: &str) -> gtk::ListBox {
    let l = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    l.add_css_class("boxed-list");
    l.set_widget_name(name);
    l
}

pub fn build(source: Source) -> Rc<LocalAi> {
    let backend = Backend {
        fake: match &source {
            Source::Fake(d) => Some(d.clone()),
            Source::System => None,
        },
    };
    let models_group = adw::PreferencesGroup::builder().title("Models").build();
    models_group.set_widget_name("agent-local-models");
    let models_list = boxed_list("agent-local-model-list");
    models_group.add(&models_list);
    // AI9: speech models (Remove only).
    let speech_heading = gtk::Label::builder()
        .label("Speech")
        .xalign(0.0)
        .margin_top(18)
        .margin_bottom(6)
        .build();
    speech_heading.add_css_class("heading");
    speech_heading.set_widget_name("agent-local-ai-speech-models-heading");
    speech_heading.set_visible(false);
    let speech_models = boxed_list("agent-local-ai-speech-models");
    speech_models.set_visible(false);
    models_group.add(&speech_heading);
    models_group.add(&speech_models);
    let empty = adw::ActionRow::builder()
        .title("No models yet.")
        .subtitle("Models you install with any engine show up here, on any drive. Or use Install a model… below.")
        .build();
    empty.set_widget_name("agent-local-empty");
    let extra = boxed_list("agent-local-folder-list");
    extra.set_margin_top(12);
    let folders_row = adw::ExpanderRow::builder()
        .title("Folders Gimbal looks in")
        .build();
    folders_row.set_widget_name("agent-local-folders");
    let add_folder = adw::ButtonRow::builder()
        .title("Add a folder…")
        .start_icon_name("folder-new-symbolic")
        .build();
    add_folder.set_widget_name("agent-local-add-folder");
    extra.append(&folders_row);
    extra.append(&add_folder);
    models_group.add(&extra);

    let engines_group = adw::PreferencesGroup::builder()
        .title("Engines")
        .description("The programs that run models. Gimbal starts them when a model is needed.")
        .build();
    engines_group.set_widget_name("agent-local-engines");
    let engines_list = boxed_list("agent-local-engine-list");
    engines_group.add(&engines_list);

    let director = crate::local_ai_director::build(&backend);
    let install = crate::local_ai_install::build(&director.advanced);
    extra.append(&install.install_row);
    let devices = crate::other_devices::build();
    let root = adw::PreferencesPage::new();
    root.set_widget_name("agent-local");
    root.add(&director.status_group);
    root.add(&install.card_group);
    root.add(&install.downloads_group);
    root.add(&models_group);
    root.add(&engines_group);
    let speech = crate::local_ai_speech::build();
    root.add(&speech.group);
    root.add(&devices.group);
    root.add(&director.advanced);

    let page = Rc::new(LocalAi {
        root,
        models_group,
        models_list,
        empty,
        folders_row,
        add_folder,
        engines_group,
        engines_list,
        model_rows: RefCell::default(),
        engine_rows: RefCell::default(),
        found: RefCell::default(),
        scans: Cell::new(0),
        scanning: Cell::new(false),
        again: Cell::new(false),
        backend,
        source,
        gpus: RefCell::default(),
        apps: RefCell::default(),
        tabs: RefCell::default(),
        remove_dialog: RefCell::default(),
        last_note: RefCell::default(),
        maya_leftovers: RefCell::default(),
        leftovers_dialog: RefCell::default(),
        engine_dialog: RefCell::default(),
        director,
        devices,
        install,
        speech,
        speech_models,
        speech_heading,
    });
    crate::local_ai_director::connect(&page);
    crate::local_ai_install::connect(&page);
    crate::other_devices::connect(&page);
    crate::local_ai_speech::connect(&page);
    {
        let p = page.clone();
        page.add_folder
            .connect_activated(move |b| choose_folder(&p, b.upcast_ref()));
    }
    // A drive mounted or unmounted: look again while the section is shown.
    if matches!(page.source, Source::System) {
        let monitor = gio::VolumeMonitor::get();
        let w = Rc::downgrade(&page);
        monitor.connect_mount_added(move |_, _| {
            if let Some(p) = w.upgrade()
                && p.root.is_mapped()
            {
                scan(&p);
            }
        });
        let w = Rc::downgrade(&page);
        monitor.connect_mount_removed(move |_, _| {
            if let Some(p) = w.upgrade()
                && p.root.is_mapped()
            {
                scan(&p);
            }
        });
    }
    page
}

/// Whether AI is on (D16): nothing here runs otherwise.
fn ai_on(page: &LocalAi) -> bool {
    page.source.agents().enabled
}

pub fn ai_on_pub(page: &LocalAi) -> bool {
    ai_on(page)
}

impl LocalAi {
    /// The desktop keyring (or the tests' file stand-in).
    pub fn keyring(&self) -> gm_system::assistant::Keyring {
        self.source.keyring()
    }

    /// The apps' real folders (or a scratch home when this is the fake
    /// source).
    pub fn connect_env(&self) -> gm_system::other_apps::Env {
        match &self.source {
            Source::Fake(_) => gm_system::other_apps::Env::scratch(&self.backend.dirs().home),
            Source::System => gm_system::other_apps::Env::from_env(),
        }
    }
}

pub fn note_pub(page: &LocalAi, text: &str) {
    note(page, text);
}

pub fn present_pub(page: &LocalAi, d: &adw::AlertDialog) {
    present(page, d);
}

/// An engine's Install, as its row does it (AI6 + AI7).
pub fn install_engine_pub(page: &Rc<LocalAi>, id: EngineId, how: &Install) {
    install_engine(page, id, how);
}

/// AI9: a NixOS package's page in the Store (Speech's programs).
pub fn install_package_pub(page: &Rc<LocalAi>, attr: &str, name: &str) {
    let Some(apps) = page.apps.borrow().clone() else {
        return;
    };
    let Some(ix) = apps.search.index.borrow().clone() else {
        note(
            page,
            "The Store is still loading its list. Try again in a moment.",
        );
        return;
    };
    match ix
        .for_attr(attr)
        .cloned()
        .or_else(|| ix.package(attr).map(|p| ix.app_for_package(p)))
    {
        Some(app) => {
            if let Some(t) = page.tabs.borrow().as_ref() {
                t.set_visible_child_name("store");
            }
            crate::app_page::open(&apps, app);
        }
        None => note(
            page,
            &format!("{name} isn't in the Store's list on this computer."),
        ),
    }
}

impl LocalAi {
    /// The graphics cards as last read (llama.cpp's package per card).
    pub fn gpus_pub(&self) -> Vec<Gpu> {
        self.gpus.borrow().clone().unwrap_or_default()
    }
}

/// The AI switch changed (D16): off stops the director and hides it all;
/// on looks for models, which starts it when there's one.
pub fn ai_switched(page: &Rc<LocalAi>) {
    if ai_on(page) {
        if page.root.is_mapped() {
            scan(page);
        }
    } else {
        crate::local_ai_director::sync(page);
        crate::local_ai_install::draw_card(page);
        crate::local_ai_install::draw_downloads(page);
    }
}

fn note(page: &LocalAi, text: &str) {
    page.last_note.replace(text.to_string());
    if let Some(apps) = page.apps.borrow().as_ref() {
        crate::apps_page::confirm(apps, text);
    }
}

/// Looks for models (off the main thread) and redraws as they're found.
pub fn scan(page: &Rc<LocalAi>) {
    if !ai_on(page) {
        return;
    }
    if page.scanning.get() {
        page.again.set(true);
        return;
    }
    page.scans.set(page.scans.get() + 1);
    page.scanning.set(true);
    if page.gpus.borrow().is_none() {
        page.gpus.replace(Some(page.backend.gpus()));
    }
    draw(page);
    let backend = page.backend.clone();
    let (tx, rx) = async_channel::unbounded::<Found>();
    gio::spawn_blocking(move || {
        let dirs = backend.dirs();
        let mut settings = Settings::load(&dirs.settings());
        // AI-D12: Maya's existing folder (Kyle's ~/Maya-models) joins the
        // models folders once, so nothing moves.
        if !settings.maya_folder_added
            && let Some(f) = backend.maya_folder()
        {
            settings.add_folder(&f, false);
            settings.maya_folder_added = true;
            let _ = settings.save(&dirs.settings());
        }
        let drives = backend.drives();
        let catalog = dirs.catalog();
        backend.with_sys(|sys| {
            gimbal_ai::find(sys, &settings, &drives, Some(&catalog), &mut |f| {
                let _ = tx.send_blocking(f.clone());
            });
        });
    });
    let p = page.clone();
    glib::spawn_future_local(async move {
        while let Ok(f) = rx.recv().await {
            let done = f.done;
            p.found.replace(Some(f));
            draw(&p);
            if done {
                break;
            }
        }
        p.scanning.set(false);
        draw(&p);
        check_leftovers(&p);
        // The director's unit follows "AI on and at least one model", and
        // it looks again too (Add a folder…, Remove, an install).
        crate::local_ai_director::sync(&p);
        if p.director.up.get() {
            let (b, c) = (p.backend.clone(), p.director.connects.clone());
            gio::spawn_blocking(move || {
                c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if let Ok(mut cl) = gimbal_ai::client::Client::connect(
                    &b.socket(),
                    Some(std::time::Duration::from_secs(120)),
                ) {
                    let _ = cl.call_value("rescan", serde_json::json!({}));
                }
            });
        }
        if p.again.replace(false) {
            scan(&p);
        }
    });
}

// ------------------------------------------------ AI8e F6: Remove an engine

/// An installed engine Gimbal didn't install, in words: where it came
/// from, and that it's removed there.
pub fn outside_words(place: Option<&Path>, home: &Path) -> String {
    match place {
        Some(at)
            if ["/run/current-system/", "/nix/store/", "/etc/profiles/"]
                .iter()
                .any(|p| at.starts_with(p)) =>
        {
            " · Installed in the system's own settings, not through Gimbal: remove it there"
                .to_string()
        }
        Some(at) => format!(
            " · Installed outside Gimbal ({}): remove it the way it was installed",
            place::shown(at, home)
        ),
        None => " · Installed outside Gimbal: remove it the way it was installed".to_string(),
    }
}

/// What removing `id` means, in words (tests read them too): the
/// heading, the body, and Maya's box's label when it has models.
pub fn engine_dialog_lines(page: &LocalAi, id: EngineId) -> (String, String, Option<String>) {
    let name = id.name();
    let mut body =
        vec!["It's taken out of the system at the next rebuild, which starts now.".to_string()];
    let infos = page.director.infos.borrow().clone();
    let ours: Vec<&gimbal_ai::protocol::ModelInfo> = infos
        .iter()
        .filter(|i| i.engine.as_deref() == Some(id.id()))
        .collect();
    let loaded: Vec<&str> = ours
        .iter()
        .filter(|i| i.loaded)
        .map(|i| i.name.as_str())
        .collect();
    if !loaded.is_empty() {
        body.push(format!(
            "{} {} loaded now: {} unloaded first.",
            loaded.join(" and "),
            if loaded.len() == 1 { "is" } else { "are" },
            if loaded.len() == 1 { "it's" } else { "they're" }
        ));
    }
    let models = engine_models(page, id);
    let bytes: u64 = models.iter().map(|m| m.size).sum();
    let size = gimbal_ai::quant::size_words(bytes);
    let one = models.len() == 1;
    let mut boxed = None;
    if !models.is_empty() {
        let (them, n) = if one {
            ("it", format!("model ({size})"))
        } else {
            ("them", format!("{} models ({size})", models.len()))
        };
        let stay = if one { "stays" } else { "stay" };
        if id == EngineId::Maya {
            body.push(format!(
                "Its {n} {stay} on the drive unless you choose to delete {them} below. Maya's models can be deleted only while Maya is installed."
            ));
            boxed = Some(format!("Also delete its {n}"));
        } else {
            body.push(format!(
                "Its {n} {stay} on the drive. {} under Models, where you can delete {them}.",
                if one { "It's" } else { "They're" }
            ));
        }
    }
    if let Some(d) = ours.iter().find(|i| i.default) {
        body.push(format!(
            "{} is your default: choose another after this.",
            d.name
        ));
    }
    (format!("Remove {name}?"), body.join(" "), boxed)
}

/// The models `id` keeps for itself (registered with it), on this computer.
fn engine_models(page: &LocalAi, id: EngineId) -> Vec<Model> {
    page.found
        .borrow()
        .as_ref()
        .map(|f| {
            f.models
                .iter()
                .filter(|m| !m.offline && m.registered_with(id).is_some())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn engine_dialog(page: &Rc<LocalAi>, id: EngineId, entry: &str) {
    let (heading, body, boxed) = engine_dialog_lines(page, id);
    let d = adw::AlertDialog::builder()
        .heading(&heading)
        .body(&body)
        .default_response("cancel")
        .close_response("cancel")
        .build();
    d.set_widget_name("agent-local-engine-remove-dialog");
    d.add_response("cancel", "Cancel");
    d.add_response("remove", "Remove");
    d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let check = boxed.map(|label| {
        let c = gtk::CheckButton::with_label(&label);
        c.set_widget_name("agent-local-remove-engine-models");
        d.set_extra_child(Some(&c));
        c
    });
    let (p, entry, c) = (page.clone(), entry.to_string(), check.clone());
    d.connect_response(None, move |_, r| {
        p.engine_dialog.replace(None);
        if r == "remove" {
            remove_engine(&p, id, &entry, c.as_ref().is_some_and(|c| c.is_active()));
        }
    });
    page.engine_dialog.replace(Some((d.clone(), check)));
    present(page, &d);
}

/// Unloads its loaded models through the director, deletes Maya's models
/// first when asked (all of them, or the engine stays), then removes the
/// engine through the Library's own Remove; then looks again.
fn remove_engine(page: &Rc<LocalAi>, id: EngineId, entry: &str, delete_models: bool) {
    let Some(apps) = page.apps.borrow().clone() else {
        return;
    };
    let name = id.name();
    let loaded: Vec<String> = page
        .director
        .infos
        .borrow()
        .iter()
        .filter(|i| i.engine.as_deref() == Some(id.id()) && i.loaded)
        .map(|i| i.name.clone())
        .collect();
    let was_default = page
        .director
        .infos
        .borrow()
        .iter()
        .any(|i| i.engine.as_deref() == Some(id.id()) && i.default);
    let models = if delete_models {
        engine_models(page, id)
    } else {
        Vec::new()
    };
    let st = page
        .found
        .borrow()
        .as_ref()
        .and_then(|f| f.engine(id).cloned())
        .unwrap_or_else(|| EngineState::missing(id));
    let (backend, connects) = (page.backend.clone(), page.director.connects.clone());
    note(page, &format!("Getting {name} ready to remove…"));
    let (p, entry) = (page.clone(), entry.to_string());
    glib::spawn_future_local(async move {
        let first = gio::spawn_blocking(move || {
            for n in &loaded {
                connects.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                gimbal_ai::client::Client::connect(&backend.socket(), None)
                    .and_then(|mut c| c.call_value("unload", serde_json::json!({ "name": n })))
                    .map_err(|e| format!("{n} couldn't be unloaded: {}", e.message))?;
            }
            let dirs = backend.dirs();
            backend.with_sys(|sys| {
                let a = engines::adapter(id);
                for m in &models {
                    let plan = a
                        .plan(sys, &st, m)
                        .unwrap_or_else(|| Err("It has no plan to delete it.".into()))
                        .map_err(|e| format!("{} wasn't deleted: {e}", m.name))?;
                    let done = a
                        .remove(sys, &st, m, &plan)
                        .map_err(|e| format!("{} wasn't deleted: {e}", m.name))?;
                    remove::log(&dirs.log(), &m.name, &done);
                }
                Ok::<(), String>(())
            })
        })
        .await
        .unwrap_or_else(|_| Err("It stopped unexpectedly.".into()));
        if let Err(why) = first {
            note(&p, &format!("{why} {name} stays installed."));
            scan(&p);
            return;
        }
        note(&p, &format!("Removing {name}…"));
        let pp = p.clone();
        crate::apps_page::run_then(
            &apps,
            crate::apps_page::Job::Remove(entry),
            Some(Box::new(move |_, ok| {
                if ok {
                    if was_default {
                        crate::local_ai_director::set(
                            &pp,
                            serde_json::json!({ "default_model": null }),
                        );
                    }
                    note(&pp, &format!("{name} is removed."));
                } else {
                    note(&pp, &format!("{name} wasn't removed."));
                }
                scan(&pp);
            })),
        );
    });
}

// ------------------------------------------------- AI8e F5: Maya leftovers

/// Asks Maya (through gimbal-maya) for downloads no model runs from; the
/// Maya row offers them when there are some.
pub fn check_leftovers(page: &Rc<LocalAi>) {
    let Some(st) = page
        .found
        .borrow()
        .as_ref()
        .and_then(|f| f.engine(EngineId::Maya).cloned())
        .filter(|s| s.installed)
    else {
        return;
    };
    let backend = page.backend.clone();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let got = gio::spawn_blocking(move || {
            backend.with_sys(|sys| gimbal_ai::engines::maya::leftovers(sys, &st))
        })
        .await
        .ok()
        .flatten()
        .and_then(Result::ok)
        .unwrap_or_default();
        let changed = *p.maya_leftovers.borrow() != got;
        p.maya_leftovers.replace(got);
        if changed {
            draw(&p);
        }
    });
}

/// Small sizes in words too ("9 KB", not "0 MB").
fn size_words(b: u64) -> String {
    match b {
        0..1000 => format!("{b} bytes"),
        1000..1_000_000 => format!("{} KB", (b as f64 / 1e3).round() as u64),
        _ => gimbal_ai::quant::size_words(b),
    }
}

fn leftovers_dialog(page: &Rc<LocalAi>) {
    let items = page.maya_leftovers.borrow().clone();
    let home = page.backend.dirs().home;
    let d = adw::AlertDialog::builder()
        .heading("Files no Maya model uses")
        .body("These are in Maya's models folders, but none of your Maya models runs from them. They may be left from an earlier download or setup.")
        .close_response("close")
        .default_response("close")
        .build();
    d.set_widget_name("agent-local-leftovers-dialog");
    d.add_response("close", "Close");
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    for (i, it) in items.iter().enumerate() {
        let row = adw::ActionRow::builder()
            .title(place::shown(&it.path, &home))
            .subtitle(format!("{}, {}", it.words(), size_words(it.bytes)))
            .use_markup(false)
            .build();
        let b = gtk::Button::with_label("Delete");
        b.set_widget_name(&format!("agent-local-leftover-delete-{i}"));
        b.set_valign(gtk::Align::Center);
        b.add_css_class("destructive-action");
        let (p, it, dlg) = (page.clone(), it.clone(), d.clone());
        b.connect_clicked(move |_| confirm_leftover(&p, &it, &dlg));
        row.add_suffix(&b);
        list.append(&row);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(320)
        .child(&list)
        .build();
    d.set_extra_child(Some(&scroll));
    let p = page.clone();
    d.connect_response(None, move |_, _| {
        p.leftovers_dialog.replace(None);
    });
    page.leftovers_dialog.replace(Some(d.clone()));
    present(page, &d);
}

fn confirm_leftover(
    page: &Rc<LocalAi>,
    it: &gimbal_ai::engines::maya::Leftover,
    list: &adw::AlertDialog,
) {
    let name = if it.name.is_empty() {
        it.path.display().to_string()
    } else {
        it.name.clone()
    };
    let d = adw::AlertDialog::builder()
        .heading(format!("Delete {name}?"))
        .body(format!(
            "{}, {}. This deletes it for good. It can't be undone.",
            it.words(),
            size_words(it.bytes)
        ))
        .default_response("cancel")
        .close_response("cancel")
        .build();
    d.set_widget_name("agent-local-leftover-confirm");
    page.leftovers_dialog.replace(Some(d.clone()));
    d.add_response("cancel", "Cancel");
    d.add_response("delete", "Delete");
    d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    let (p, it, list) = (page.clone(), it.clone(), list.clone());
    d.connect_response(None, move |_, r| {
        if r != "delete" {
            return;
        }
        list.close();
        let Some(st) = p
            .found
            .borrow()
            .as_ref()
            .and_then(|f| f.engine(EngineId::Maya).cloned())
        else {
            return;
        };
        let (backend, path, name) = (p.backend.clone(), it.path.clone(), name.clone());
        let p = p.clone();
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                backend.with_sys(|sys| gimbal_ai::engines::maya::delete_leftover(sys, &st, &path))
            })
            .await
            .unwrap_or_else(|_| Err("It stopped.".into()));
            match r {
                Ok(freed) => note(
                    &p,
                    &format!("{name} is deleted: {} freed.", size_words(freed)),
                ),
                Err(e) => note(&p, &format!("{name} wasn't deleted: {e}")),
            }
            check_leftovers(&p);
        });
    });
    present(page, &d);
}

/// The section was opened.
pub fn shown(page: &Rc<LocalAi>) {
    scan(page);
}

fn label_row(title: &str, value: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder()
        .title(title)
        .subtitle(value)
        .subtitle_selectable(true)
        .use_markup(false)
        .build();
    r.add_css_class("property");
    r
}

/// A row's second line.
/// AI9: what a speech model is for.
fn speech_use(m: &Model) -> &'static str {
    if m.format == gimbal_ai::model::Format::Whisper {
        "For speech to text"
    } else {
        "For reading aloud"
    }
}

fn model_line(m: &Model) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(p) = &m.problem {
        parts.push(p.words());
    }
    parts.push(m.size_line());
    if m.offline {
        parts.push("on a drive that isn't connected".into());
    } else if let Some(d) = &m.drive
        && !d.name.is_empty()
    {
        parts.push(d.name.clone());
    }
    if m.format.speech() {
        parts.push(speech_use(m).into());
        return parts.join(" · ");
    }
    parts.push(
        m.engines_line()
            .unwrap_or_else(|| "No installed engine runs it".into()),
    );
    if let Some(c) = m.context_line() {
        parts.push(c);
    }
    parts.join(" · ")
}

/// Whether `m` is loaded now (AI8e F4): the director's answer while it
/// runs (it follows loads and unloads, its own and outside ones); the
/// page's own scan only when it doesn't, or doesn't know the model.
pub fn loaded_now(page: &LocalAi, m: &Model) -> bool {
    if page.director.up.get()
        && let Some(i) = page.director.infos.borrow().iter().find(|x| x.key == m.key)
    {
        return i.loaded;
    }
    m.loaded
}

fn model_row(page: &Rc<LocalAi>, i: usize, m: &Model) -> adw::ExpanderRow {
    let home = page.backend.dirs().home;
    let shown_home = if page.backend.fake.is_some() {
        home.clone()
    } else {
        glib::home_dir()
    };
    let row = adw::ExpanderRow::builder()
        .title(&m.name)
        .subtitle(model_line(m))
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    row.set_widget_name(&format!("agent-local-model-{i}"));
    if loaded_now(page, m) {
        let l = gtk::Label::new(Some("Loaded"));
        l.add_css_class("accent");
        l.add_css_class("caption-heading");
        l.set_widget_name("agent-local-loaded");
        row.add_suffix(&l);
    }
    if m.offline {
        row.set_sensitive(false);
        return row;
    }
    row.add_row(&label_row("Files", &place::shown(&m.folder, &shown_home)));
    let format = match &m.quant {
        Some(q) => format!("{}, {q}", m.format.words()),
        None => m.format.words().to_string(),
    };
    row.add_row(&label_row("Format", &format));
    if m.format.speech() {
        row.add_row(&label_row("Used", speech_use(m)));
    } else {
        row.add_row(&label_row(
            "Engines",
            &m.engines_line()
                .unwrap_or_else(|| "None installed that can run it".into()),
        ));
    }
    let actions = adw::ActionRow::new();
    let show = gtk::Button::with_label("Show in Files");
    show.set_widget_name("agent-local-show");
    show.set_valign(gtk::Align::Center);
    let remove_b = gtk::Button::with_label("Remove…");
    remove_b.set_widget_name("agent-local-remove");
    remove_b.add_css_class("destructive-action");
    remove_b.set_valign(gtk::Align::Center);
    actions.add_suffix(&show);
    actions.add_suffix(&remove_b);
    row.add_row(&actions);
    // Speech models have no context, loads or calibration (AI9).
    if !m.format.speech() {
        crate::local_ai_director::rows(page, &row, &actions, m);
    }
    let (p, folder) = (page.clone(), m.main.clone());
    show.connect_clicked(move |_| show_in_files(&p, &folder));
    let (p, model) = (page.clone(), m.clone());
    remove_b.connect_clicked(move |_| ask_remove(&p, &model));
    row
}

fn engine_line(e: &EngineState, gpus: &[Gpu]) -> (String, Option<Install>) {
    if e.installed {
        let mut parts = Vec::new();
        if let Some(v) = &e.version {
            parts.push(format!("Version {}", v.trim_start_matches('v')));
        }
        parts.push(if e.running { "Running" } else { "Not running" }.to_string());
        parts.push(match e.models {
            0 => "No models".to_string(),
            1 => "1 model".to_string(),
            n => format!("{n} models"),
        });
        parts.push(la::updates_line(e.id.id()).to_string());
        return (parts.join(" · "), None);
    }
    match la::install(e.id.id(), gpus) {
        Install::No(why) => (format!("Not installed. {why}"), None),
        Install::Nix("lmstudio") => (
            "Not installed · Not open source".to_string(),
            Some(Install::Nix("lmstudio")),
        ),
        i => ("Not installed".to_string(), Some(i)),
    }
}

/// Redraws from what's found so far.
pub fn draw(page: &Rc<LocalAi>) {
    let found = page.found.borrow().clone();
    let done = found.as_ref().is_some_and(|f| f.done) && !page.scanning.get();
    page.models_group.set_description(if done {
        None
    } else {
        Some("Looking for models…")
    });
    // Rows that were open stay open (the director's events redraw them).
    let open: Vec<String> = page
        .model_rows
        .borrow()
        .iter()
        .filter(|(_, r)| r.is_expanded())
        .map(|(m, _)| m.key.clone())
        .collect();
    page.models_list.remove_all();
    page.speech_models.remove_all();
    let models = found.as_ref().map(|f| f.models.clone()).unwrap_or_default();
    let mut rows = Vec::new();
    let mut chat = 0;
    let mut speech = 0;
    for (i, m) in models.iter().enumerate() {
        let r = model_row(page, i, m);
        r.set_expanded(open.contains(&m.key));
        if m.format.speech() {
            page.speech_models.append(&r);
            speech += 1;
        } else {
            page.models_list.append(&r);
            chat += 1;
        }
        rows.push((m.clone(), r));
    }
    page.speech_models.set_visible(speech > 0);
    page.speech_heading.set_visible(speech > 0);
    page.models_list.set_visible(chat > 0 || done);
    if chat == 0 && done {
        page.models_list.append(&page.empty);
    }
    page.model_rows.replace(rows);
    draw_folders(page, found.as_ref());

    page.engines_list.remove_all();
    let gpus = page.gpus.borrow().clone().unwrap_or_default();
    let installed_apps = gm_core::apps::Apps::parse(
        std::fs::read_to_string(page.backend.apps_json())
            .ok()
            .as_deref(),
    )
    .unwrap_or_default();
    let mut erows = Vec::new();
    for id in EngineId::ALL {
        let state = found.as_ref().and_then(|f| f.engine(id).cloned());
        let row = adw::ActionRow::builder()
            .title(id.name())
            .subtitle_lines(0)
            .build();
        row.set_widget_name(&format!("agent-local-engine-{}", id.id()));
        match &state {
            None => row.set_subtitle("Looking…"),
            Some(st) => {
                let (mut line, install) = engine_line(st, &gpus);
                // AI8e F6: Remove… for an engine Gimbal installed; one it
                // didn't is removed the way it was installed.
                if st.installed {
                    match la::library_entry(id.id(), &installed_apps) {
                        Some(entry) => {
                            let b = gtk::Button::with_label("Remove…");
                            b.set_widget_name(&format!("agent-local-remove-engine-{}", id.id()));
                            b.set_valign(gtk::Align::Center);
                            let p = page.clone();
                            b.connect_clicked(move |_| engine_dialog(&p, id, &entry));
                            row.add_suffix(&b);
                        }
                        None => line.push_str(&outside_words(
                            st.place.as_deref(),
                            &page.backend.dirs().home,
                        )),
                    }
                }
                row.set_subtitle(&line);
                if id == EngineId::Maya && st.installed && !page.maya_leftovers.borrow().is_empty()
                {
                    let b = gtk::Button::with_label("Files no model uses…");
                    b.set_widget_name("agent-local-maya-leftovers");
                    b.set_valign(gtk::Align::Center);
                    let p = page.clone();
                    b.connect_clicked(move |_| leftovers_dialog(&p));
                    row.add_suffix(&b);
                }
                if let Some(i) = install {
                    let b = gtk::Button::with_label("Install");
                    b.set_widget_name(&format!("agent-local-install-{}", id.id()));
                    b.set_valign(gtk::Align::Center);
                    let p = page.clone();
                    b.connect_clicked(move |_| install_engine(&p, id, &i));
                    row.add_suffix(&b);
                }
            }
        }
        page.engines_list.append(&row);
        erows.push((id, row));
    }
    page.engine_rows.replace(erows);
    crate::other_devices::draw(page);
}

fn draw_folders(page: &Rc<LocalAi>, found: Option<&Found>) {
    // ExpanderRow has no "remove all": rebuild its rows.
    let old: Vec<gtk::Widget> = {
        let mut v = Vec::new();
        let mut w = Vec::new();
        collect_rows(page.folders_row.upcast_ref(), &mut w);
        v.extend(w);
        v
    };
    for w in old {
        page.folders_row.remove(&w);
    }
    let Some(f) = found else {
        page.folders_row.set_subtitle("");
        return;
    };
    let home = if page.backend.fake.is_some() {
        page.backend.dirs().home
    } else {
        glib::home_dir()
    };
    let n = f.places.len();
    page.folders_row.set_subtitle(&match n {
        0 => "None yet".to_string(),
        1 => "1 folder".to_string(),
        n => format!("{n} folders"),
    });
    for (i, place_) in f.places.iter().enumerate() {
        let what = if !place_.exists {
            "Not there now"
        } else if place_.store {
            "An engine's own folder"
        } else if place_.by_hand {
            "Added by hand"
        } else {
            "Chosen for an install"
        };
        let row = adw::ActionRow::builder()
            .title(place::shown(&place_.path, &home))
            .subtitle(what)
            .use_markup(false)
            .build();
        row.set_widget_name(&format!("agent-local-folder-{i}"));
        if place_.by_hand {
            let stop = gtk::Button::with_label("Stop looking here");
            stop.set_widget_name("agent-local-stop-looking");
            let pop = gtk::Popover::builder().child(&stop).build();
            let menu = gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .popover(&pop)
                .valign(gtk::Align::Center)
                .tooltip_text("More")
                .build();
            menu.add_css_class("flat");
            menu.set_widget_name("agent-local-folder-menu");
            let (p, path) = (page.clone(), place_.path.clone());
            stop.connect_clicked(move |_| {
                pop.popdown();
                stop_looking(&p, &path);
            });
            row.add_suffix(&menu);
        }
        page.folders_row.add_row(&row);
    }
}

/// The rows added to an ExpanderRow (inside its list).
fn collect_rows(w: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
    let mut c = w.first_child();
    while let Some(x) = c {
        if x.is::<adw::ActionRow>() && x.widget_name().starts_with("agent-local-folder-") {
            out.push(x.clone());
        } else {
            collect_rows(&x, out);
        }
        c = x.next_sibling();
    }
}

/// Add a folder…: a folder chooser; the folder joins the scan.
fn choose_folder(page: &Rc<LocalAi>, from: &gtk::Widget) {
    let fd = gtk::FileDialog::builder()
        .title("Add a folder with models")
        .modal(true)
        .build();
    let window = from.root().and_downcast::<gtk::Window>();
    let p = page.clone();
    fd.select_folder(window.as_ref(), gio::Cancellable::NONE, move |r| {
        if let Ok(f) = r
            && let Some(path) = f.path()
        {
            add_folder(&p, &path);
        }
    });
}

/// Adds a folder to look in (by hand) and looks again.
pub fn add_folder(page: &Rc<LocalAi>, path: &Path) {
    let dirs = page.backend.dirs();
    let mut s = Settings::load(&dirs.settings());
    if s.add_folder(path, true) {
        let _ = s.save(&dirs.settings());
    }
    scan(page);
}

/// Stop looking here: the folder leaves the scan; its files stay.
pub fn stop_looking(page: &Rc<LocalAi>, path: &Path) {
    let dirs = page.backend.dirs();
    let mut s = Settings::load(&dirs.settings());
    if s.stop_looking(path) {
        let _ = s.save(&dirs.settings());
    }
    scan(page);
}

fn show_in_files(page: &LocalAi, path: &Path) {
    if let Some(dir) = &page.backend.fake {
        let _ = crate::apps_page::append_line(&dir.join("ai-shown"), &path.display().to_string());
        return;
    }
    let uri = gio::File::for_path(path).uri().to_string();
    glib::spawn_future_local(async move {
        if let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await {
            let _ = bus
                .call_future(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1",
                    "ShowItems",
                    Some(&(vec![uri], "").to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    10_000,
                )
                .await;
        }
    });
}

/// The engine whose own removal a model goes through, if any.
fn owner(m: &Model) -> Option<EngineId> {
    m.registered.first().map(|r| r.engine)
}

/// Works out the plan (off the main thread), then the dialog.
pub fn ask_remove(page: &Rc<LocalAi>, model: &Model) {
    let backend = page.backend.clone();
    let found = page.found.borrow().clone().unwrap_or_default();
    let m = model.clone();
    let snapshots = backend.home_snapshots();
    let home = if backend.fake.is_some() {
        backend.dirs().home
    } else {
        glib::home_dir()
    };
    let p = page.clone();
    glib::spawn_future_local(async move {
        let mm = m.clone();
        let fnd = found.clone();
        let h = home.clone();
        let plan = gio::spawn_blocking(move || {
            let mut plan = match owner(&mm) {
                Some(id) => {
                    let st = fnd
                        .engine(id)
                        .cloned()
                        .unwrap_or_else(|| EngineState::missing(id));
                    let a = engines::adapter(id);
                    backend
                        .with_sys(|sys| a.plan(sys, &st, &mm))
                        .unwrap_or_else(|| remove::files_plan(&mm, &fnd.models, &fnd.chosen()))
                }
                None => remove::files_plan(&mm, &fnd.models, &fnd.chosen()),
            }?;
            if plan.how == How::Files {
                remove::check(&plan)?;
            }
            remove::mark_later(&mut plan, &h, snapshots);
            Ok::<Plan, String>(plan)
        })
        .await
        .unwrap_or_else(|_| Err("Gimbal couldn't work out what to delete.".into()));
        match plan {
            Ok(plan) => remove_dialog(&p, &m, plan, &home),
            Err(why) => cant_remove(&p, &m.name, &why),
        }
    });
}

fn present(page: &LocalAi, d: &adw::AlertDialog) {
    match page.apps.borrow().as_ref() {
        Some(apps) => crate::apps_page::present(apps, d),
        None => d.present(Some(&page.root)),
    }
}

fn cant_remove(page: &Rc<LocalAi>, name: &str, why: &str) {
    let d = adw::AlertDialog::builder()
        .heading(format!("{name} can't be deleted"))
        .body(why)
        .build();
    d.set_widget_name("agent-local-cant-remove");
    d.add_response("ok", "OK");
    page.last_note.replace(why.to_string());
    present(page, &d);
}

/// The words the dialog says, in order (tests read them too).
pub fn dialog_lines(m: &Model, plan: &Plan) -> (String, String) {
    let drive = if m.offline {
        "a drive that isn't connected".to_string()
    } else {
        m.drive
            .as_ref()
            .map(|d| d.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "this computer".into())
    };
    let heading = if plan.whole {
        format!("Delete {} and everything downloaded with it?", m.name)
    } else {
        format!("Delete {}?", m.name)
    };
    let mut body = format!("{} on {drive}.", plan.count_line());
    if m.loaded {
        body.push_str(" It's loaded now: its engine unloads it first.");
    }
    (heading, body)
}

/// The dialog's list (AI8e F5): each item (with its words, such as "its
/// log"), what a folder holds indented under it, then what else goes.
pub fn item_lines(plan: &Plan, home: &Path) -> Vec<String> {
    // Small files too: "9 KB", not "0 MB".
    let words = |b: u64| match b {
        0..1000 => format!("{b} bytes"),
        1000..1_000_000 => format!("{} KB", (b as f64 / 1e3).round() as u64),
        _ => gimbal_ai::quant::size_words(b),
    };
    let mut out = Vec::new();
    for it in &plan.items {
        let shown = place::shown(&it.path, home);
        let size = words(it.bytes);
        match plan.item_words.iter().find(|(p, _)| *p == it.path) {
            Some((_, w)) => out.push(format!("{w}: {shown}  ({size})")),
            None => out.push(format!("{shown}  ({size})")),
        }
        for part in plan.parts.iter().filter(|p| p.under == it.path) {
            out.push(format!("    {}, {}", part.words, words(part.bytes)));
        }
    }
    out.extend(plan.also.iter().cloned());
    out
}

fn remove_dialog(page: &Rc<LocalAi>, m: &Model, plan: Plan, home: &Path) {
    let mut now = m.clone();
    now.loaded = loaded_now(page, m);
    let (heading, body) = dialog_lines(&now, &plan);
    let d = adw::AlertDialog::builder()
        .heading(&heading)
        .body(&body)
        .default_response("cancel")
        .close_response("cancel")
        .build();
    d.set_widget_name("agent-local-remove-dialog");
    d.add_response("cancel", "Cancel");
    d.add_response("delete", "Delete");
    d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let goes = gtk::Label::new(Some(&match plan.items.len() {
        1 => "This goes:".to_string(),
        n => format!("These {n} go:"),
    }));
    goes.set_xalign(0.0);
    goes.add_css_class("heading");
    column.append(&goes);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
    list.set_widget_name("agent-local-remove-list");
    for line in item_lines(&plan, home) {
        let l = gtk::Label::new(Some(&line));
        l.set_xalign(0.0);
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_selectable(true);
        if line.starts_with("    ") {
            l.add_css_class("dim-label");
        }
        list.append(&l);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(200)
        .child(&list)
        .build();
    column.append(&scroll);
    for k in &plan.keeps {
        let l = gtk::Label::new(Some(k));
        l.set_xalign(0.0);
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.add_css_class("dim-label");
        column.append(&l);
    }
    if plan.later {
        let l = gtk::Label::new(Some(
            "The space comes back as the home folder's hourly snapshots expire.",
        ));
        l.set_xalign(0.0);
        l.set_wrap(true);
        l.set_widget_name("agent-local-remove-later");
        column.append(&l);
    }
    let last = gtk::Label::new(Some("This deletes them for good. It can't be undone."));
    last.set_xalign(0.0);
    last.set_wrap(true);
    last.add_css_class("heading");
    column.append(&last);
    d.set_extra_child(Some(&column));
    let (p, model, pl) = (page.clone(), m.clone(), plan.clone());
    d.connect_response(None, move |_, response| {
        p.remove_dialog.replace(None);
        if response == "delete" {
            delete(&p, &model, &pl);
        }
    });
    page.remove_dialog.replace(Some((d.clone(), plan)));
    present(page, &d);
}

/// Unloads (if loaded), then the engine's own removal or the files, off the
/// main thread; then says what went and looks again.
fn delete(page: &Rc<LocalAi>, m: &Model, plan: &Plan) {
    let backend = page.backend.clone();
    let found = page.found.borrow().clone().unwrap_or_default();
    // AI4: a loaded model the director knows is unloaded through it first.
    let through = page
        .director
        .up
        .get()
        .then(|| {
            page.director
                .infos
                .borrow()
                .iter()
                .find(|i| i.key == m.key && i.loaded)
                .map(|i| i.name.clone())
        })
        .flatten();
    let loaded = loaded_now(page, m);
    let connects = page.director.connects.clone();
    let (m, plan) = (m.clone(), plan.clone());
    let p = page.clone();
    glib::spawn_future_local(async move {
        let name = m.name.clone();
        let removed_model = m.clone();
        let result = gio::spawn_blocking(move || {
            let dirs = backend.dirs();
            backend.with_sys(|sys| {
                if let Some(name) = &through {
                    connects.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    gimbal_ai::client::Client::connect(&backend.socket(), None)
                        .and_then(|mut c| {
                            c.call_value("unload", serde_json::json!({ "name": name }))
                        })
                        .map_err(|e| format!("{} Nothing was deleted.", e.message))?;
                }
                // Loaded: its engine unloads it first; if it can't, nothing
                // is deleted.
                if loaded && through.is_none() {
                    for id in &m.engines {
                        let st = found
                            .engine(*id)
                            .cloned()
                            .unwrap_or_else(|| EngineState::missing(*id));
                        engines::adapter(*id)
                            .unload(sys, &st, &m)
                            .map_err(|e| format!("{e} Nothing was deleted."))?;
                    }
                }
                let removed = match plan.how {
                    How::Engine(id) => {
                        let st = found
                            .engine(id)
                            .cloned()
                            .unwrap_or_else(|| EngineState::missing(id));
                        engines::adapter(id).remove(sys, &st, &m, &plan)?
                    }
                    How::Files => {
                        let (done, failed) = remove::delete(&plan);
                        remove::log(&dirs.log(), &m.name, &done);
                        if !failed.is_empty() {
                            let gone: Vec<String> = done
                                .gone
                                .iter()
                                .map(|(p, _)| p.display().to_string())
                                .collect();
                            let bad: Vec<String> = failed
                                .iter()
                                .map(|(p, e)| format!("{} ({e})", p.display()))
                                .collect();
                            return Err(format!(
                                "Not everything was deleted. Deleted: {}. Not deleted: {}.",
                                if gone.is_empty() {
                                    "nothing".to_string()
                                } else {
                                    gone.join(", ")
                                },
                                bad.join(", ")
                            ));
                        }
                        return Ok(done);
                    }
                };
                remove::log(&dirs.log(), &m.name, &removed);
                Ok(removed)
            })
        })
        .await
        .unwrap_or_else(|_| Err("Deleting stopped unexpectedly.".into()));
        match result {
            Ok(done) => {
                note(
                    &p,
                    &format!(
                        "{name} is deleted: {} freed.",
                        gimbal_ai::quant::size_words(done.freed)
                    ),
                );
                crate::local_ai_speech::model_removed(&p, &removed_model);
            }
            Err(why) => cant_remove(&p, &name, &why),
        }
        scan(&p);
    });
}

/// Install, by D13's order, through what Gimbal Manager already has.
fn install_engine(page: &Rc<LocalAi>, id: EngineId, how: &Install) {
    let Some(apps) = page.apps.borrow().clone() else {
        return;
    };
    let tabs = page.tabs.borrow().clone();
    let open = |found: Option<gm_core::search::App>, what: &str| match found {
        Some(app) => {
            if let Some(t) = &tabs {
                t.set_visible_child_name("store");
            }
            crate::app_page::open(&apps, app);
        }
        None => note(page, what),
    };
    let index = apps.search.index.borrow().clone();
    match how {
        Install::Recipe(rid) => match index {
            Some(ix) => open(
                ix.for_recipe(rid).cloned(),
                &format!("{} isn't in the Store's list on this computer.", id.name()),
            ),
            None => note(
                page,
                "The Store is still loading its list. Try again in a moment.",
            ),
        },
        Install::Nix(attr) => match index {
            Some(ix) => open(
                ix.for_attr(attr)
                    .cloned()
                    .or_else(|| ix.package(attr).map(|p| ix.app_for_package(p))),
                &format!("{} isn't in the Store's list on this computer.", id.name()),
            ),
            None => note(
                page,
                "The Store is still loading its list. Try again in a moment.",
            ),
        },
        Install::AppImage { repo, asset } => install_appimage(page, &apps, repo, asset),
        Install::No(why) => note(page, why),
    }
}

/// The developer's latest AppImage (Strata), downloaded and opened in the
/// Store's AppImage preview, whose Install goes through gimbald (P5a).
fn install_appimage(
    page: &Rc<LocalAi>,
    apps: &Rc<AppsPage>,
    repo: &'static str,
    asset: &'static str,
) {
    if let Some(dir) = &page.backend.fake {
        let _ = crate::apps_page::append_line(
            &dir.join("ai-installs"),
            &format!("appimage {repo} {asset}"),
        );
        note(page, "Downloading Strata…");
        return;
    }
    note(page, "Downloading Strata…");
    let (p, apps) = (page.clone(), apps.clone());
    let tabs = page.tabs.borrow().clone();
    glib::spawn_future_local(async move {
        let url = format!("https://api.github.com/repos/{repo}/releases/latest");
        let available = gio::spawn_blocking(move || {
            gm_system::appimage_update::fetch(&url, None)
                .and_then(|body| gm_core::appimage_update::from_github_release(&body, asset, false))
        })
        .await
        .unwrap_or_else(|_| Err("Couldn't ask GitHub.".into()));
        let dir = glib::user_cache_dir()
            .join("gimbal-manager")
            .join("downloads");
        let file = match available {
            Ok(a) => gm_system::appimage_update::download(&a, &dir, |_| {}).await,
            Err(e) => Err(e),
        };
        match file {
            Ok(path) => {
                if let Some(t) = &tabs {
                    t.set_visible_child_name("store");
                }
                crate::apps_page::open_appimage(&apps, &path);
            }
            Err(why) => note(&p, &format!("Strata wasn't downloaded: {why}")),
        }
    });
}
