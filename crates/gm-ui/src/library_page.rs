// SPDX-License-Identifier: GPL-3.0-or-later
//! The Library tab (P5e, S4; Kyle named it Dec 5): Gimbal OS at the top,
//! with "Update now", the kernel guard's "Keep my current kernel and
//! update" and "Apply my changes"; under it, everything installed (the
//! list, "Check for updates", "Update all" and the home-folder groups,
//! built in apps_page.rs and placed here).
//!
//! What it shows about Gimbal OS comes from three places, read as the user:
//! the installed `flake.lock` (the version you have), `git ls-remote` of the
//! branch it follows (the newest; no root and no D-Bus call needed, the same
//! way `gimbal status` asks), and the nightly prepare's
//! `/var/lib/gimbal/prepared/state.json`. The tests' stand-in folder has
//! `flake.lock`, `remote-rev`, `prepared/state.json` and `free-bytes` (the
//! free space M37's row compares with).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::sysupdate::{self as su, Locked, Prepared};

use crate::apps_page::{AppsPage, Job, Source};

/// What the newest Gimbal OS is, as far as we know.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Latest {
    #[default]
    Checking,
    Known(String),
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct SystemState {
    pub current: Option<Locked>,
    pub latest: Latest,
    pub prepared: Option<Prepared>,
    /// The kernel guard's message from the last "Update now".
    pub kernel: Option<String>,
    /// "Not enough free space for this update" from the last "Update now"
    /// (M37).
    pub space: Option<String>,
}

impl SystemState {
    /// A newer Gimbal OS than the one installed.
    pub fn newer(&self) -> Option<&str> {
        match (&self.latest, &self.current) {
            (Latest::Known(rev), Some(cur)) if *rev != cur.rev => Some(rev),
            _ => None,
        }
    }

    /// The prepare's record, when it's for the newest version.
    fn prepared_for_latest(&self) -> Option<&Prepared> {
        let rev = self.newer()?;
        self.prepared.as_ref().filter(|p| p.rev == rev)
    }

    /// App updates ready to install (M40 Part C): built into the prepared
    /// system, for the newest Gimbal OS or, when there's nothing newer, for
    /// the installed one.
    pub fn apps_ready(&self) -> Vec<gm_core::auto_update::ReadyApp> {
        let p = match self.newer() {
            Some(_) => self.prepared_for_latest(),
            None => {
                let cur = self.current.as_ref();
                self.prepared
                    .as_ref()
                    .filter(|p| cur.is_some_and(|c| c.rev == p.rev))
            }
        };
        p.filter(|p| p.ok)
            .map(|p| p.apps.clone())
            .unwrap_or_default()
    }
}

/// The Gimbal OS group's widgets.
pub struct SystemUi {
    pub group: adw::PreferencesGroup,
    pub version: adw::ActionRow,
    pub update: gtk::Button,
    pub prepared: adw::ActionRow,
    pub failed: adw::ExpanderRow,
    pub failed_log: gtk::Label,
    pub kernel: adw::ActionRow,
    pub keep: gtk::Button,
    /// Not enough free space for the next Gimbal OS, with "Free up space…"
    /// (M37).
    pub space: adw::ActionRow,
    pub free_up: gtk::Button,
    /// Opens Settings → Storage at "Free up space" (set by the window).
    pub on_free_space: RefCell<Option<Box<dyn Fn()>>>,
    pub apply: gtk::Button,
    /// "A firmware update is ready for …" with "Show" (M15 AF4).
    pub firmware: adw::ActionRow,
    pub show_firmware: gtk::Button,
    /// Opens Settings → About (set by the window).
    pub on_firmware: RefCell<Option<Box<dyn Fn()>>>,
    pub state: RefCell<SystemState>,
    /// Bumped by each read, so a slow `git ls-remote` can't overwrite a
    /// newer answer.
    generation: std::cell::Cell<u64>,
}

fn wrapping_row(title: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .title_lines(0)
        .build()
}

impl SystemUi {
    pub fn new() -> SystemUi {
        let update = gtk::Button::builder()
            .label("Update now")
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        update.add_css_class("suggested-action");
        update.set_widget_name("update-system");
        let version = adw::ActionRow::builder()
            .title("Gimbal OS")
            .use_markup(false)
            .build();
        version.add_prefix(&gtk::Image::from_icon_name("computer-symbolic"));
        version.add_suffix(&update);
        let prepared = wrapping_row("");
        prepared.set_visible(false);
        let failed_log = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .selectable(true)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(12)
            .margin_end(12)
            .build();
        failed_log.add_css_class("monospace");
        let failed = adw::ExpanderRow::builder()
            .title("")
            .subtitle("Details")
            .use_markup(false)
            .title_lines(0)
            .visible(false)
            .build();
        failed.add_row(&failed_log);
        let keep = gtk::Button::builder()
            .label("Keep my current kernel and update")
            .valign(gtk::Align::Center)
            .build();
        keep.set_widget_name("keep-kernel");
        let kernel = wrapping_row("");
        // A warning icon, not the error style: that would colour the button
        // red too (seen in the build VM).
        kernel.add_prefix(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        kernel.add_suffix(&keep);
        kernel.set_visible(false);
        let free_up = gtk::Button::builder()
            .label("Free up space…")
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        free_up.set_widget_name("free-up-space");
        let space = wrapping_row("");
        space.add_prefix(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        space.add_suffix(&free_up);
        space.set_visible(false);
        space.set_widget_name("library-space");
        let apply = gtk::Button::builder()
            .label("Apply")
            .valign(gtk::Align::Center)
            .build();
        apply.set_widget_name("apply-changes");
        let apply_row = adw::ActionRow::builder()
            .title("Apply my changes")
            .subtitle(
                "Rebuilds the system with your own edits to custom.nix and configuration.nix.",
            )
            .use_markup(false)
            .build();
        apply_row.add_suffix(&apply);
        let show_firmware = gtk::Button::builder()
            .label("Show")
            .valign(gtk::Align::Center)
            .build();
        show_firmware.set_widget_name("library-firmware-show");
        let firmware = wrapping_row("");
        firmware.add_prefix(&gtk::Image::from_icon_name(
            "application-x-firmware-symbolic",
        ));
        firmware.add_suffix(&show_firmware);
        firmware.set_subtitle("Firmware is updated from Settings → About.");
        firmware.set_visible(false);
        firmware.set_widget_name("library-firmware");
        let advanced = adw::ExpanderRow::builder().title("Advanced").build();
        advanced.add_row(&apply_row);
        let group = adw::PreferencesGroup::builder().title("Gimbal OS").build();
        group.add(&version);
        group.add(&prepared);
        group.add(&failed);
        group.add(&kernel);
        group.add(&space);
        group.add(&firmware);
        group.add(&advanced);
        SystemUi {
            group,
            version,
            update,
            prepared,
            failed,
            failed_log,
            kernel,
            keep,
            space,
            free_up,
            on_free_space: RefCell::default(),
            apply,
            firmware,
            show_firmware,
            on_firmware: RefCell::default(),
            state: RefCell::default(),
            generation: std::cell::Cell::new(0),
        }
    }
}

/// Connects the buttons (once, after the page is built).
pub fn connect(page: &Rc<AppsPage>) {
    let p = page.clone();
    page.system.update.connect_clicked(move |_| {
        crate::apps_page::run(&p, Job::SystemUpdate { keep_kernel: false })
    });
    let p = page.clone();
    page.system.keep.connect_clicked(move |_| {
        crate::apps_page::run(&p, Job::SystemUpdate { keep_kernel: true })
    });
    let p = page.clone();
    page.system
        .apply
        .connect_clicked(move |_| crate::apps_page::run(&p, Job::Apply));
    let p = page.clone();
    page.system.free_up.connect_clicked(move |_| {
        if let Some(f) = p.system.on_free_space.borrow().as_ref() {
            f();
        }
    });
    let p = page.clone();
    page.system.show_firmware.connect_clicked(move |_| {
        if let Some(f) = p.system.on_firmware.borrow().as_ref() {
            f();
        }
    });
}

fn lock_path(source: &Source) -> PathBuf {
    match source {
        Source::System => PathBuf::from("/etc/nixos/flake.lock"),
        Source::Fake(dir) => dir.join("flake.lock"),
    }
}

fn state_path(source: &Source) -> PathBuf {
    match source {
        Source::System => PathBuf::from("/var/lib/gimbal/prepared/state.json"),
        Source::Fake(dir) => dir.join("prepared").join("state.json"),
    }
}

/// The nightly prepare's record, as anyone may read it.
pub(crate) fn prepared(source: &Source) -> Option<Prepared> {
    std::fs::read_to_string(state_path(source))
        .ok()
        .and_then(|t| serde_json::from_str::<Prepared>(&t).ok())
}

/// The app updates built into the prepared system (M40 Part C), for the
/// notification.
pub(crate) fn prepared_apps(source: &Source) -> Vec<gm_core::auto_update::ReadyApp> {
    prepared(source)
        .filter(|p| p.ok)
        .map(|p| p.apps)
        .unwrap_or_default()
}

/// Free bytes on the store's drive now, as the user (M37). The tests'
/// stand-in folder has `free-bytes`; `None` when it can't be told.
fn free_now(source: &Source) -> Option<u64> {
    match source {
        Source::Fake(dir) => std::fs::read_to_string(dir.join("free-bytes"))
            .ok()
            .and_then(|t| t.trim().parse().ok()),
        Source::System => gio::File::for_path("/nix")
            .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
            .ok()
            .map(|i| i.attribute_uint64("filesystem::free")),
    }
}

/// The nightly prepare stopped for space for `rev`, and it's still short
/// (M37; the Saturday notification asks).
pub(crate) fn needs_space(source: &Source, rev: &str) -> bool {
    std::fs::read_to_string(state_path(source))
        .ok()
        .and_then(|t| serde_json::from_str::<Prepared>(&t).ok())
        .filter(|p| p.rev == rev)
        .and_then(|p| p.space)
        .is_some_and(|s| s.short(free_now(source)))
}

/// The running kernel's version ("7.3.6").
fn running_kernel(source: &Source) -> String {
    let path = match source {
        Source::System => PathBuf::from("/proc/sys/kernel/osrelease"),
        Source::Fake(dir) => dir.join("osrelease"),
    };
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| "7.3.6-gimbal".into());
    su::running_version(&text)
}

/// `git ls-remote` of the followed branch, as the user, off the main thread.
pub(crate) async fn latest(source: &Source, current: Option<&Locked>) -> Latest {
    if let Source::Fake(dir) = source {
        return match std::fs::read_to_string(dir.join("remote-rev")) {
            Ok(rev) => Latest::Known(rev.trim().to_string()),
            Err(_) => Latest::Failed("Couldn't check for a newer version: no connection.".into()),
        };
    }
    let Some(origin) = current.and_then(|c| c.origin.clone()) else {
        return Latest::Failed(
            "Couldn't check for a newer version: the system's flake.lock doesn't say where Gimbal OS comes from."
                .into(),
        );
    };
    let (url, branch) = origin.remote();
    let answer = gio::spawn_blocking(move || {
        std::process::Command::new("git")
            .args(["ls-remote", &url, &branch])
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
    })
    .await;
    let rev = match answer {
        Ok(Ok(out)) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()
            .map(str::to_string),
        _ => None,
    };
    match rev {
        Some(rev) if rev.len() >= 7 => Latest::Known(rev),
        _ => Latest::Failed("Couldn't check for a newer version. Check your connection.".into()),
    }
}

/// Reads everything again and redraws the group. The newest version is
/// asked for with every refresh: after a change, on "Check for updates",
/// and when the tab is built.
pub fn refresh(page: &Rc<AppsPage>) {
    let s = &page.system;
    let generation = s.generation.get() + 1;
    s.generation.set(generation);
    let current = std::fs::read_to_string(lock_path(&page.source))
        .ok()
        .and_then(|t| su::parse_lock(&t));
    let prepared = std::fs::read_to_string(state_path(&page.source))
        .ok()
        .and_then(|t| serde_json::from_str::<Prepared>(&t).ok());
    {
        let mut st = s.state.borrow_mut();
        // A different installed version means an update happened: the
        // guard's message was about the old one.
        if st.current.as_ref().map(|c| &c.rev) != current.as_ref().map(|c| &c.rev) {
            st.kernel = None;
            st.space = None;
        }
        st.current = current.clone();
        st.prepared = prepared;
        if st.latest == Latest::Checking || matches!(st.latest, Latest::Failed(_)) {
            st.latest = Latest::Checking;
        }
    }
    draw(page);
    // Firmware waiting (AF4), from fwupd's last check; nothing if it isn't there.
    let p = page.clone();
    glib::spawn_future_local(async move {
        let waiting = crate::about_page::waiting(&p.source).await;
        let refs: Vec<&gm_core::firmware::Device> = waiting.iter().collect();
        let words = gm_core::firmware::library_words(&refs);
        p.system.firmware.set_visible(words.is_some());
        p.system.firmware.set_title(words.as_deref().unwrap_or(""));
    });
    let p = page.clone();
    glib::spawn_future_local(async move {
        let found = latest(&p.source, current.as_ref()).await;
        if p.system.generation.get() != generation {
            return;
        }
        p.system.state.borrow_mut().latest = found;
        draw(&p);
        crate::apps_page::draw_badge(&p);
    });
}

fn date(seconds: Option<i64>) -> Option<String> {
    let d = glib::DateTime::from_unix_local(seconds?).ok()?;
    d.format("%b %-d, %Y").ok().map(|s| s.to_string())
}

fn short(rev: &str) -> &str {
    rev.get(..7).unwrap_or(rev)
}

/// "Ready to install: prepared last night", or the day it was.
fn prepared_text(p: &Prepared) -> String {
    let now = glib::DateTime::now_local()
        .map(|d| d.to_unix())
        .unwrap_or(0);
    if now - p.time < 24 * 3600 {
        "Ready to install: prepared last night.".into()
    } else {
        match date(Some(p.time)) {
            Some(day) => format!("Ready to install: prepared {day}."),
            None => "Ready to install.".into(),
        }
    }
}

/// The installed imports, (id, name on the screen), to name a failed build.
fn imports(page: &AppsPage) -> Vec<(String, String)> {
    let apps = page.apps.borrow();
    let mut out: Vec<(String, String)> = apps
        .debs
        .iter()
        .map(|d| {
            let name = if d.summary.is_empty() {
                d.id.clone()
            } else {
                d.summary.clone()
            };
            (d.id.clone(), name)
        })
        .collect();
    out.extend(
        apps.appimages
            .iter()
            .map(|a| (a.id.clone(), a.name.clone())),
    );
    out
}

/// S7: "Zoom doesn't build with this update yet. …"
fn failed_text(names: &[String]) -> String {
    let (who, verb) = match names {
        [one] => (one.clone(), "doesn't"),
        [rest @ .., last] => (format!("{} and {last}", rest.join(", ")), "don't"),
        [] => return String::new(),
    };
    format!(
        "{who} {verb} build with this update yet. Updating anyway will try it in compatibility mode."
    )
}

pub fn draw(page: &Rc<AppsPage>) {
    let s = &page.system;
    let st = s.state.borrow().clone();
    match &st.current {
        Some(c) => {
            let title = match date(c.last_modified) {
                Some(d) => format!("Gimbal OS {} ({d})", c.short()),
                None => format!("Gimbal OS {}", c.short()),
            };
            s.version.set_title(&title);
        }
        None => s.version.set_title("Gimbal OS"),
    }
    let newer = st.newer().map(str::to_string);
    let subtitle = match (&st.latest, &newer, &st.current) {
        (_, _, None) => "Gimbal Manager can't read this system's version.".to_string(),
        (Latest::Checking, ..) => "Checking for a newer version…".to_string(),
        (Latest::Failed(why), ..) => why.clone(),
        (Latest::Known(_), Some(rev), _) => {
            format!("A newer version is available: {}.", short(rev))
        }
        (Latest::Known(_), None, _) => "This is the latest version.".to_string(),
    };
    s.version.set_subtitle(&subtitle);
    // Offered when there's something newer, or when we couldn't tell (the
    // update itself finds out).
    let apps_ready = st.apps_ready();
    let offer = st.current.is_some()
        && (newer.is_some() || matches!(st.latest, Latest::Failed(_)) || !apps_ready.is_empty());
    s.update.set_visible(offer);

    let ready = st.prepared_for_latest().cloned();
    // The guard: from the last "Update now", or found by the prepare.
    let kernel = st.kernel.clone().or_else(|| {
        ready
            .as_ref()
            .and_then(|p| p.kernel.as_ref())
            .map(|k| su::kernel_message(k, &running_kernel(&page.source)))
    });
    // M37: too little room, from the last "Update now" or the nightly
    // prepare, while it's still short (freeing space hides it at once).
    let space = if kernel.is_some() || newer.is_none() {
        None
    } else {
        let free = free_now(&page.source);
        st.space.clone().or_else(|| {
            let rec = ready.as_ref()?.space?;
            rec.short(free).then(|| {
                su::space_prepare_message(su::Space {
                    need: rec.need,
                    free: free.unwrap_or(rec.free),
                })
            })
        })
    };
    let names: Vec<String> = apps_ready
        .iter()
        .map(|a| format!("{} {}", a.name, a.version))
        .collect();
    let apps_words = gm_core::auto_update::and_list(&names);
    let prepared_line = match (&newer, &ready) {
        // M40: app updates alone, with the installed Gimbal OS.
        (None, _) if !apps_ready.is_empty() => Some(format!(
            "App updates are ready to install: {apps_words}."
        )),
        (None, _) => None,
        // The guard's row says what happens instead.
        (Some(_), _) if kernel.is_some() => None,
        // So does the space row.
        (Some(_), _) if space.is_some() => None,
        (Some(_), Some(p)) if p.ok && !apps_ready.is_empty() => Some(format!(
            "{} It includes updates for {apps_words}.",
            prepared_text(p)
        )),
        (Some(_), Some(p)) if p.ok => Some(prepared_text(p)),
        (Some(_), _) => Some(
            "It will be downloaded and built during the update. That can take a while; the computer stays usable."
                .to_string(),
        ),
    };
    s.prepared.set_visible(prepared_line.is_some());
    s.prepared.set_title(prepared_line.as_deref().unwrap_or(""));

    let imports = imports(page);
    let failed: Vec<String> = ready
        .as_ref()
        .map(|p| {
            p.failed
                .iter()
                .map(|f| {
                    su::failed_app(f, &imports)
                        .map(str::to_string)
                        .unwrap_or_else(|| f.clone())
                })
                .collect()
        })
        .unwrap_or_default();
    s.failed.set_visible(!failed.is_empty());
    s.failed.set_title(&failed_text(&failed));
    s.failed_log
        .set_label(ready.as_ref().map(|p| p.message.as_str()).unwrap_or(""));

    s.kernel.set_visible(kernel.is_some() && newer.is_some());
    s.kernel.set_title(kernel.as_deref().unwrap_or(""));

    // Without Settings → Storage to open, the row says what to do instead.
    let can_free = s.on_free_space.borrow().is_some();
    s.free_up.set_visible(can_free);
    let space_title = space.map(|m| {
        if can_free {
            return m;
        }
        let instead = "Delete files you don't need, then try again.";
        match m.strip_suffix("Free up space, then try again.") {
            Some(head) => format!("{head}{instead}"),
            None => format!("{m} {instead}"),
        }
    });
    s.space.set_visible(space_title.is_some());
    s.space.set_title(space_title.as_deref().unwrap_or(""));
}

/// After an update: the guard's message gets its button.
pub fn after_update(page: &Rc<AppsPage>, ok: bool, message: &str) {
    let kernel =
        (!ok && message.starts_with(su::KERNEL_MESSAGE_START)).then(|| message.to_string());
    let space = (!ok && message.starts_with(su::SPACE_MESSAGE_START)).then(|| message.to_string());
    {
        let mut st = page.system.state.borrow_mut();
        st.kernel = kernel;
        st.space = space;
    }
    draw(page);
}

/// 1 when a newer Gimbal OS is out, for the tab's badge.
pub fn waiting(page: &AppsPage) -> u32 {
    u32::from(page.system.state.borrow().newer().is_some())
}
