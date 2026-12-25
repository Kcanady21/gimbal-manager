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
//!
//! Both update buttons first ask whether to mark the system you have now as
//! known good (M55, known_good.rs).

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

/// The publishing job's status (HANDOFF-24 T1), from its status file
/// (`~/.local/state/gimbal-os-weekly/status.json`, written by
/// checks/os-weekly/run.sh). The job writes plain words; they're shown as
/// they are, so they never say "nixpkgs", "unstable" or "revision".
#[derive(Debug, Clone, PartialEq, Default, serde::Deserialize)]
pub struct OsJobStatus {
    /// "checking", "testing", "nothing-new", "published", "committed" or
    /// "failed".
    #[serde(default)]
    pub state: String,
    /// Unix seconds, when the job last wrote the file.
    #[serde(default)]
    pub at: u64,
    /// What moved, in plain words (informational; the row shows the states
    /// below).
    #[serde(default)]
    pub moved: Vec<String>,
    /// What's being tested, in plain words ("Noctalia 5.7.0", "the login
    /// screen 1.7.2").
    #[serde(default)]
    pub testing: Vec<String>,
    /// What was held back and why.
    #[serde(default)]
    pub held: Vec<OsJobHeld>,
    /// The published (or committed) revision.
    #[serde(default)]
    pub rev: String,
    /// Why a run stopped.
    #[serde(default)]
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Deserialize)]
pub struct OsJobHeld {
    /// What was held back, in plain words ("Noctalia 5.7.0 and the login
    /// screen 1.7.2").
    #[serde(default)]
    pub what: String,
    /// Why it didn't pass Gimbal's checks.
    #[serde(default)]
    pub why: String,
}

impl OsJobStatus {
    fn read(path: &std::path::Path) -> Option<OsJobStatus> {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<OsJobStatus>(&t).ok())
    }
}

/// HANDOFF-24 r1 F5: what this session knows about starting the job from a
/// click. `at` is the click's time (unix seconds); `unit_seen` says whether
/// the unit was seen activating or active since the click.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OsJobClick {
    pub at: u64,
    pub unit_seen: bool,
}

/// What the job's row says: a title, and (HANDOFF-24 r1 F4) a subtitle when
/// there's more to say under it.
#[derive(Debug, Clone, PartialEq)]
pub struct OsJobRow {
    pub title: String,
    pub subtitle: Option<String>,
}

const OS_JOB_CHECKING: &str = "Checking NixOS for new versions…";
/// HANDOFF-24 r1 F5: how long the row keeps saying the check is running
/// after a click, before it says the unit never started.
const OS_JOB_GRACE_S: u64 = 30;

/// A status whose run is over: its result won't change any more (HANDOFF-24
/// r1 F1 — the job writes it before the report's last steps).
fn is_result(st: &OsJobStatus) -> bool {
    !st.held.is_empty()
        || matches!(
            st.state.as_str(),
            "nothing-new" | "published" | "committed" | "failed"
        )
}

/// A status written by the run this session's click started (HANDOFF-24 r1
/// F1): written at or after the click, and the run is over.
fn from_this_run(st: &OsJobStatus, click: Option<&OsJobClick>) -> bool {
    click.is_some_and(|c| st.at >= c.at) && is_result(st)
}

/// The publishing job's unit (HANDOFF-24). `checks/os-weekly/install.sh`
/// installs it on computers that run the publisher (today, Kyle's desktop);
/// Gimbal Manager asks for the unit, no setting. Exactly two things start it:
/// Check for updates (`os_job_click`) or the weekly timer. Nothing else.
pub const OS_JOB_UNIT: &str = "gimbal-os-weekly.service";

/// The unit a click starts and the row follows. Normally `OS_JOB_UNIT`; a
/// test-only override (`GIMBAL_MANAGER_TEST_OS_JOB_UNIT`) points a test
/// build at a separate test unit, so live click tests never start or touch
/// Kyle's installed unit (HANDOFF-24 r1's testing rule).
fn os_job_unit() -> &'static str {
    static UNIT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    UNIT.get_or_init(|| {
        std::env::var("GIMBAL_MANAGER_TEST_OS_JOB_UNIT")
            .ok()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| OS_JOB_UNIT.to_string())
    })
    .as_str()
}

fn systemctl(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The job's folder: its status file lives here (the tests' stand-in keeps
/// its own copy).
fn os_job_dir(source: &Source) -> PathBuf {
    match source {
        Source::System => glib::user_state_dir().join("gimbal-os-weekly"),
        Source::Fake(dir) => dir.join("os-weekly"),
    }
}

/// Is the publishing job installed? Asked for the unit (the tests' stand-in:
/// an `os-weekly-installed` marker in its folder). Without it the click only
/// checks what's published, as before (HANDOFF-24 T1).
pub fn os_job_installed(source: &Source) -> bool {
    match source {
        Source::System => systemctl(&["show", "--property=LoadState", "--value", os_job_unit()])
            .is_some_and(|s| s.trim() == "loaded"),
        Source::Fake(dir) => dir.join("os-weekly-installed").exists(),
    }
}

/// Is the job's unit running? A oneshot unit is "activating" while its
/// run goes, so both count (HANDOFF-24 r1 F5's first poll lands there).
fn os_job_unit_active(source: &Source) -> bool {
    match source {
        Source::System => systemctl(&["show", "--property=ActiveState", "--value", os_job_unit()])
            .is_some_and(|s| matches!(s.trim(), "activating" | "active")),
        // The tests' stand-in: a marker file while its job "runs".
        Source::Fake(dir) => dir.join("os-weekly-running").exists(),
    }
}

/// The job's row's words for its status, or `None` when there's nothing to
/// say (no job installed, no status yet, a status too old to trust, or an
/// update that's already installed). `installed_rev` is the Gimbal OS the
/// computer runs; `now` is for the freshness checks; `click` is this
/// session's last Check for updates click (HANDOFF-24 r1 F5).
pub fn os_job_words(
    status: Option<&OsJobStatus>,
    running: bool,
    installed: bool,
    installed_rev: Option<&str>,
    now: u64,
    click: Option<&OsJobClick>,
) -> Option<OsJobRow> {
    if !installed {
        return None;
    }
    const TWO_WEEKS: u64 = 14 * 24 * 3600;
    // HANDOFF-24 r1 F5: right after a click the unit can take a moment to
    // appear, and the status file still holds the previous run's result.
    // Until a status from this run appears or the unit itself is seen
    // running, the row goes on saying the check is running — for up to 30
    // seconds. If the unit never starts in that time, the row says so.
    if let Some(c) = click {
        let newer = status.is_some_and(|st| st.at >= c.at);
        if !running && !c.unit_seen && !newer {
            return Some(OsJobRow {
                title: if now.saturating_sub(c.at) < OS_JOB_GRACE_S {
                    OS_JOB_CHECKING.into()
                } else {
                    "Couldn't start the update check.".into()
                },
                subtitle: None,
            });
        }
    }
    if running {
        // HANDOFF-24 r1 F1: the job writes its result before its last steps
        // (the report's behind-upstream list). A result written by this run
        // is shown at once, even while the unit still runs.
        return match status {
            Some(st) if from_this_run(st, click) => result_row(st, installed_rev),
            Some(st) if st.state == "testing" && !st.testing.is_empty() => {
                Some(testing_row(&st.testing))
            }
            _ => Some(checking_row()),
        };
    }
    let st = status?;
    let ongoing = matches!(st.state.as_str(), "checking" | "testing");
    if ongoing {
        if now.saturating_sub(st.at) > 120 {
            // The job stopped without finishing (its unit is gone): don't
            // keep saying it's checking or testing.
            return None;
        }
    } else if now.saturating_sub(st.at) > TWO_WEEKS {
        // Older than two weekly runs: not this computer's news any more.
        return None;
    }
    match st.state.as_str() {
        "failed" => Some(failed_row(st)),
        "testing" => {
            if st.testing.is_empty() {
                Some(checking_row())
            } else {
                Some(testing_row(&st.testing))
            }
        }
        "nothing-new" | "published" | "committed" => result_row(st, installed_rev),
        // "checking", or anything else.
        _ => Some(checking_row()),
    }
}

fn checking_row() -> OsJobRow {
    OsJobRow {
        title: OS_JOB_CHECKING.into(),
        subtitle: None,
    }
}

fn testing_row(testing: &[String]) -> OsJobRow {
    OsJobRow {
        title: format!(
            "Testing new versions: {}.",
            gm_core::auto_update::and_list(testing)
        ),
        subtitle: None,
    }
}

fn failed_row(st: &OsJobStatus) -> OsJobRow {
    let why = st.why.trim();
    OsJobRow {
        title: if why.is_empty() {
            "The update check couldn't finish.".into()
        } else {
            format!("The update check couldn't finish. {why}")
        },
        subtitle: None,
    }
}

/// The held line (HANDOFF-24 r1 F4): "<what> didn't pass Gimbal's checks,
/// so it's held back.", for every group held back.
fn held_words(st: &OsJobStatus) -> Option<String> {
    if st.held.is_empty() {
        return None;
    }
    let held: Vec<String> = st.held.iter().map(|h| h.what.clone()).collect();
    Some(format!(
        "{} didn't pass Gimbal's checks, so {} held back.",
        gm_core::auto_update::and_list(&held),
        if st.held.len() > 1 { "they're" } else { "it's" }
    ))
}

/// The result's row for a finished run: what it published or committed or
/// found, and — when a group was held back — the held line under it
/// (HANDOFF-24 r1 F4). `None` when the update is already installed: the
/// row's own words then say "This is the latest version."; the job has
/// nothing to add.
fn result_row(st: &OsJobStatus, installed_rev: Option<&str>) -> Option<OsJobRow> {
    let subtitle = held_words(st);
    if !matches!(st.state.as_str(), "published" | "committed") {
        // A held-only run (nothing else moved): the held line is the news.
        return Some(OsJobRow {
            title: subtitle.unwrap_or_else(|| "Nothing new".into()),
            subtitle: None,
        });
    }
    let updated = installed_rev.is_some_and(|rev| {
        rev.starts_with(&st.rev) || st.rev.starts_with(rev.get(..7).unwrap_or(rev))
    });
    if updated {
        return None;
    }
    Some(match st.state.as_str() {
        "published" => OsJobRow {
            title: format!("Published: Gimbal OS {}.", st.rev),
            subtitle,
        },
        _ => OsJobRow {
            title: format!(
                "A new version is ready but not published yet: Gimbal OS {}.",
                st.rev
            ),
            subtitle,
        },
    })
}

/// Check for updates (HANDOFF-24 T1): on a computer with the publishing job
/// installed, the click starts the job at that moment, so Gimbal OS's own
/// packages are checked right then; elsewhere nothing changes (the click
/// checks what's published, as before). The job's lock keeps a second start
/// from running twice.
pub fn os_job_click(page: &Rc<AppsPage>) {
    let source = &page.source;
    let installed = os_job_installed(source);
    page.system.job_installed.set(installed);
    if !installed {
        return;
    }
    match source {
        Source::System => {
            let _ = std::process::Command::new("systemctl")
                .args(["--user", "start", "--no-block", os_job_unit()])
                .status();
        }
        // The tests' stand-in: record the start in its folder.
        Source::Fake(dir) => {
            let _ = std::fs::create_dir_all(dir);
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("os-weekly-starts.log"))
            {
                let _ = writeln!(f, "{OS_JOB_UNIT}");
            }
        }
    }
    let s = &page.system;
    // HANDOFF-24 r1 F5: remember the click, so the row can tell a status
    // from this run apart from the previous run's result, and say so if the
    // unit never starts.
    s.job_click_at.set(now_secs());
    s.job_unit_seen.set(false);
    s.job_running.set(true);
    s.job_status.replace(None);
    os_job_watch(page);
    draw(page);
}

/// Reads the job's status and whether it's running, then redraws. Called
/// when the Library's tab is shown (the window builds and refreshes it too).
pub fn os_job_refresh(page: &Rc<AppsPage>) {
    let s = &page.system;
    s.job_installed.set(os_job_installed(&page.source));
    s.job_status.replace(OsJobStatus::read(
        &os_job_dir(&page.source).join("status.json"),
    ));
    if os_job_unit_active(&page.source) {
        s.job_running.set(true);
        s.job_unit_seen.set(true);
        os_job_watch(page);
    } else if !s.job_watching.get() {
        s.job_running.set(false);
    }
    draw(page);
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// While the job runs, its row follows it: the status file is read every
/// three seconds (the job writes it at every step). The watching stops when
/// the job is over. HANDOFF-24 r1 F5: right after a click the unit can take
/// a moment to appear; until a status from this run or the unit itself shows
/// up, the row keeps saying the check is running (up to 30 seconds), and if
/// the unit never starts, the row says so.
fn os_job_watch(page: &Rc<AppsPage>) {
    let s = &page.system;
    if s.job_watching.get() {
        return;
    }
    s.job_watching.set(true);
    let p = page.clone();
    let dir = os_job_dir(&page.source);
    let status_path = dir.join("status.json");
    glib::timeout_add_seconds_local(3, move || {
        let s = &p.system;
        let now = now_secs();
        let running = os_job_unit_active(&p.source);
        if running {
            s.job_unit_seen.set(true);
        }
        let status = OsJobStatus::read(&status_path);
        let click_at = s.job_click_at.get();
        let newer = click_at != 0 && status.as_ref().is_some_and(|st| st.at >= click_at);
        // F5's grace: the click's start can lag the first polls. Keep the
        // row on "Checking…" until this run's status or the unit appears.
        if click_at != 0 && !running && !s.job_unit_seen.get() && !newer {
            if now.saturating_sub(click_at) < OS_JOB_GRACE_S {
                draw(&p);
                return glib::ControlFlow::Continue;
            }
            // The unit never started: stop watching; the row says so.
            s.job_running.set(false);
            s.job_watching.set(false);
            draw(&p);
            return glib::ControlFlow::Break;
        }
        let done = !running
            && match &status {
                Some(st) => is_result(st) || now.saturating_sub(st.at) > 120,
                // No status file: the job never wrote one; stop once the
                // unit is gone.
                None => true,
            };
        {
            s.job_running.set(running);
            s.job_status.replace(status);
        }
        draw(&p);
        if done {
            s.job_watching.set(false);
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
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
    /// The publishing job's row (HANDOFF-24): what the weekly check's job
    /// is doing while it runs, and what it found after it.
    pub job: adw::ActionRow,
    job_spinner: gtk::Spinner,
    /// Is the publishing job installed? Asked for the unit at refresh and
    /// at a click (os_job_installed); the row only shows with it.
    job_installed: std::cell::Cell<bool>,
    pub job_running: std::cell::Cell<bool>,
    pub job_status: RefCell<Option<OsJobStatus>>,
    job_watching: std::cell::Cell<bool>,
    /// HANDOFF-24 r1 F5: when this session last clicked Check for updates
    /// (unix seconds; 0 = no click), and whether the unit was seen running
    /// since then. The row tells a status from that run apart from an older
    /// one, and says so if the unit never starts.
    job_click_at: std::cell::Cell<u64>,
    job_unit_seen: std::cell::Cell<bool>,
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
    /// "Show an icon in the bar when updates are ready" (M38 U6).
    pub update_icon: adw::SwitchRow,
    pub state: RefCell<SystemState>,
    /// Bumped by each read, so a slow `git ls-remote` can't overwrite a
    /// newer answer.
    generation: std::cell::Cell<u64>,
}

/// A row that says something (nothing opens on a click), so its text can be
/// selected and copied.
fn wrapping_row(title: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .title_lines(0)
        .title_selectable(true)
        .subtitle_selectable(true)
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
            .title_selectable(true)
            .subtitle_selectable(true)
            .use_markup(false)
            .build();
        version.add_prefix(&gtk::Image::from_icon_name("computer-symbolic"));
        version.add_suffix(&update);
        // HANDOFF-24: the publishing job's row, under the version.
        let job = wrapping_row("");
        job.set_widget_name("os-job");
        let job_spinner = gtk::Spinner::new();
        job_spinner.set_visible(false);
        job.add_prefix(&job_spinner);
        job.set_visible(false);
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
        // M38 U6: the tray icon that stays while updates wait.
        let update_icon = adw::SwitchRow::builder()
            .title("Show an icon in the bar when updates are ready")
            .subtitle("It stays until the updates are installed.")
            .active(true)
            .build();
        update_icon.set_widget_name("library-update-icon");
        let advanced = adw::ExpanderRow::builder().title("Advanced").build();
        advanced.add_row(&apply_row);
        let group = adw::PreferencesGroup::builder().title("Gimbal OS").build();
        group.add(&version);
        group.add(&job);
        group.add(&prepared);
        group.add(&failed);
        group.add(&kernel);
        group.add(&space);
        group.add(&firmware);
        group.add(&update_icon);
        group.add(&advanced);
        SystemUi {
            group,
            version,
            job,
            job_spinner,
            job_installed: std::cell::Cell::new(false),
            job_running: std::cell::Cell::new(false),
            job_status: RefCell::default(),
            job_watching: std::cell::Cell::new(false),
            job_click_at: std::cell::Cell::new(0),
            job_unit_seen: std::cell::Cell::new(false),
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
            update_icon,
            state: RefCell::default(),
            generation: std::cell::Cell::new(0),
        }
    }
}

/// Connects the buttons (once, after the page is built).
pub fn connect(page: &Rc<AppsPage>) {
    let p = page.clone();
    page.system
        .update
        .connect_clicked(move |_| crate::known_good::ask_update(&p, false));
    let p = page.clone();
    page.system
        .keep
        .connect_clicked(move |_| crate::known_good::ask_update(&p, true));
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
    page.system
        .update_icon
        .set_active(!crate::indicator::switched_off(&page.source));
    let source = page.source.clone();
    page.system.update_icon.connect_active_notify(move |row| {
        crate::indicator::set_switched_on(&source, row.is_active())
    });
    let p = page.clone();
    page.system.show_firmware.connect_clicked(move |_| {
        if let Some(f) = p.system.on_firmware.borrow().as_ref() {
            f();
        }
    });
}

pub(crate) fn lock_path(source: &Source) -> PathBuf {
    match source {
        Source::System => PathBuf::from("/etc/nixos/flake.lock"),
        Source::Fake(dir) => dir.join("flake.lock"),
    }
}

pub(crate) fn state_path(source: &Source) -> PathBuf {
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

/// The installed Gimbal OS, from `flake.lock`.
pub(crate) fn installed(source: &Source) -> Option<Locked> {
    std::fs::read_to_string(lock_path(source))
        .ok()
        .and_then(|t| su::parse_lock(&t))
}

/// Gimbal OS's line for the update icon (M38): what the nightly prepare
/// did for `rev`, the newer version.
pub(crate) fn os_line(source: &Source, rev: &str) -> gm_core::update_icon::OsLine {
    let record = prepared(source).filter(|p| p.rev == rev);
    let free = free_now(source);
    let space = record
        .as_ref()
        .and_then(|p| p.space)
        .filter(|s| s.short(free))
        .map(|s| {
            su::space_prepare_message(su::Space {
                need: s.need,
                free: free.unwrap_or(s.free),
            })
        });
    let kernel = record
        .as_ref()
        .and_then(|p| p.kernel.as_ref())
        .map(|k| su::kernel_message(k, &running_kernel(source)));
    gm_core::update_icon::OsLine::from_record(record.as_ref(), space, kernel)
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
    // HANDOFF-24: the publishing job's status and whether it's running. A
    // click's start can still be coming up, and the watcher is the source
    // of truth while it runs: the running flag is only cleared when no
    // watcher is pending.
    s.job_installed.set(os_job_installed(&page.source));
    s.job_status.replace(OsJobStatus::read(
        &os_job_dir(&page.source).join("status.json"),
    ));
    if os_job_unit_active(&page.source) {
        s.job_running.set(true);
        os_job_watch(page);
    } else if !s.job_watching.get() {
        s.job_running.set(false);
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
    out.extend(apps.tars.iter().map(|t| (t.id.clone(), t.name.clone())));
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
    // HANDOFF-24: the publishing job's row, while it runs and after it.
    let now = now_secs();
    let click_at = s.job_click_at.get();
    let click = (click_at != 0).then(|| OsJobClick {
        at: click_at,
        unit_seen: s.job_unit_seen.get(),
    });
    let row = os_job_words(
        s.job_status.borrow().as_ref(),
        s.job_running.get(),
        s.job_installed.get(),
        st.current.as_ref().map(|c| c.rev.as_str()),
        now,
        click.as_ref(),
    );
    s.job.set_visible(row.is_some());
    s.job
        .set_title(row.as_ref().map(|r| r.title.as_str()).unwrap_or(""));
    s.job.set_subtitle(
        row.as_ref()
            .and_then(|r| r.subtitle.as_deref())
            .unwrap_or(""),
    );
    // The spinner turns while the check is still going. HANDOFF-24 r1 F1: a
    // result written by this run means the answer is in, even while the unit
    // still runs its last steps.
    let status = s.job_status.borrow();
    let finished = status
        .as_ref()
        .is_some_and(|st| click_at != 0 && st.at >= click_at && is_result(st));
    let ongoing = !finished
        && (s.job_running.get()
            || status.as_ref().is_some_and(|st| {
                matches!(st.state.as_str(), "checking" | "testing")
                    && now.saturating_sub(st.at) <= 120
            }));
    drop(status);
    s.job_spinner.set_spinning(ongoing);
    s.job_spinner.set_visible(ongoing);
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
        // M38 U3: the prepare didn't run last night, and why.
        (Some(_), Some(p)) if p.skipped.is_some() => Some(su::skipped_message(
            p.skipped.unwrap_or(su::Skipped::Other),
        )),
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
