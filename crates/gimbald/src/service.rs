// SPDX-License-Identifier: GPL-3.0-or-later
//! The D-Bus object and the jobs behind it.
//!
//! Interface `io.github.kcanady21.Gimbal1` at `/io/github/kcanady21/Gimbal1`:
//! - `InstallDeb(h deb, s url) -> u job`: the `.deb` arrives as an open file
//!   descriptor, so gimbald never opens a path the caller names;
//! - `InstallAppImage(h appimage, s url, s file_name) -> u job`: an
//!   AppImage, as a file descriptor like a `.deb` (P5a): checked, stored in
//!   the Nix store with a GC root, and built by gimbal-nix's
//!   `lib/appimage-app.nix`. `file_name` is only the last place a version
//!   is read from, when the AppImage itself states none;
//! - `InstallNixpkgs(s attr, s instead_of, s channel) -> u job`: the NixOS
//!   version of an app instead of its `.deb` (A10); only attributes in
//!   gimbal-nix's index or package list. `channel` (M41) is `latest`
//!   ("Most up to date", NixOS's rolling builds) or `stable`;
//! - `InstallRecipe(s id, s instead_of, s channel) -> u job`: turns a
//!   verified recipe (gimbal-nix `recipes/`, P6c1) on for the calling user;
//!   only ids in the index. `channel` is kept for recipes whose module
//!   takes a package (M41) when the recipe is first set up;
//! - `SetChannels(a(ss) apps, b apply) -> u job` (M41): each installed
//!   NixOS app or recipe with a package (by id) to `latest` or `stable`, in
//!   `apps.json`; with `apply` a rebuild, undone when it fails; without, the
//!   next Gimbal OS update installs them (the Library's card);
//! - `InstallMany(a(sss) packages, a(hsss) files, s updated_by) -> u job`
//!   (M29; `updated_by` is the apt bridge's app, M30, or empty): the
//!   welcome's starter apps in one rebuild: packages as (`nix` | `recipe`,
//!   id, channel) with each one's usual checks, files as (fd, `deb` | `appimage`,
//!   url, file name); a failed rebuild is retried one item at a time, so
//!   the rest still go in (many.rs);
//! - `StageUpdates(a(hsss) files) -> u job` (M40 Part C): the weekly run's
//!   `.deb` and AppImage downloads, as (fd, `deb` | `appimage`, url, file
//!   name), checked like an install, added to the store and kept in
//!   `prepared/staged.json` for the nightly prepare; only newer versions of
//!   installed apps; nothing installs until "Update now" (staged.rs);
//! - `InstallTranslated(s id, s name, s instead_of, as debs, as packages,
//!   as libraries) -> u job`: an install command's translated packages: by
//!   Debian name (P6c2, only names in the index's `debPackages`), and
//!   nixpkgs attributes the assistant picked (P6c3), each checked with `nix
//!   eval` against the system's nixpkgs: it must exist, be free software
//!   and not be marked broken;
//! - `InstallFlake(s entry) -> u job` (M49): an app from a project's own
//!   flake, the `apps.json` entry as JSON (gm-core `apps::FlakeApp`); every
//!   field checked (`flake::entry_problem`), then a rebuild, undone when it
//!   fails. The caller built it as the user first;
//! - `StageFlakes(s entries) -> u job` (M49 D2): the weekly run's flake
//!   updates, a JSON list of entries: only newer commits of installed flake
//!   apps, kept in `prepared/staged.json` like `StageUpdates`' files;
//! - `Remove(s id) -> u job`: an imported `.deb` (by package name) or
//!   AppImage (by its desktop id), a
//!   nixpkgs app (by attribute), or a recipe (by id; the caller is taken
//!   off it, and it goes with its last user);
//! - `Apply() -> u job`: rebuild with no data change;
//! - `Update(b keep_kernel) -> u job` (P5e): move the installed flake's
//!   `gimbal` input to the followed branch's newest commit and switch, with
//!   the kernel guard first (a kernel cache.nixos.org hasn't built stops the
//!   update; `keep_kernel` keeps the running one instead). Any failure puts
//!   `flake.lock` and `kernel-skip.json` back;
//! - `Prepare() -> u job` (P5e): build that next system ahead of time, with
//!   no switch, at low priority, when on AC, unmetered and with 10 GB free,
//!   recording the result in `prepared/state.json`. Any other call cancels
//!   a running prepare first;
//! - `GoBack(u generation) -> u job` (H1, H3): a new generation with that
//!   generation's system, switched to, and its recorded `flake.lock`,
//!   `apps.json` and `kernel-skip.json` put back (history.rs);
//! - `SetKnownGood(u generation, b on, u instead) -> u job` (M55): marks a
//!   system as known good, or takes the mark off: it stays in History and
//!   the boot menu whatever is cleaned up. No rebuild. `instead` is the mark
//!   that gives way when there are three already, or 0 (known_good.rs);
//! - `SetHistory(b on) -> u job`, `DeleteHistory() -> u job` (H8): D2's
//!   history of the config folder, kept in a bare repo outside it;
//! - `AddDrive(s uuid, s mount_point, b read_only, s password) -> u job`,
//!   `RemoveDrive(s uuid) -> u job` (M3): drives mounted at start, through
//!   `drives.json` (drives.rs). The password (encrypted drives) only ever
//!   reaches `cryptsetup`'s standard input;
//! - `SetKeyboard(s layout, s variant) -> u job` (M6): the main keyboard
//!   layout, through `keyboard.json` (keyboard.rs), checked against
//!   xkeyboard-config's list;
//! - `SetPower(s json) -> u job` (M9): what the lid, the power button and
//!   a long sleep do, through `power.json` (power.rs);
//! - `SetUsers(s json, h passwords, as delete_homes, as expire) -> u job`
//!   (M11): people, your name and automatic login through `users.json`
//!   (users.rs); passwords on the file descriptor, set with chpasswd;
//! - `SetComputer(s json) -> u job` (M12): the automatic time zone, the
//!   language and formats and the computer's name, through `computer.json`
//!   (computer.rs);
//! - `SetSharing(s json) -> u job` (M21): remote login, shared folders and
//!   remote desktop, through `sharing.json` (sharing.rs);
//! - `SetGaming(s json) -> u job` (M28): GameMode, the Steam overlay,
//!   GE-Proton and Gamescope, through `gaming.json` (gaming.rs);
//! - `SetFirewall(s json) -> u job` (M26): the person's firewall openings,
//!   on every network or home networks only, through `firewall.json`
//!   (firewall.rs);
//! - `SetSharingPassword(h password) -> u job` (M21): the caller's Samba
//!   password, on the file descriptor, with `smbpasswd`;
//! - `RestoreChoices(a{sh} choices, ah apps) -> u job` (M24): an export's
//!   choice files and imported apps' files, as file descriptors, checked,
//!   merged and rebuilt once (restore.rs);
//! - after every job that switched, a record of the generation in use, and
//!   with history on, a commit (H1, H6);
//! - signals `Progress(u job, d fraction, s stage)`, `Log(u job, s line)`,
//!   `Finished(u job, b ok, s message)`;
//! - property `Busy` (b).
//!
//! A method returns once polkit agreed and the job took the lock; the job
//! then runs and reports through the signals. Clients subscribe before
//! calling.
//!
//! A new gimbald takes over after an update (gimbal-manager-prompts/
//! P1b-gimbald-restart-after-update.md). gimbald exits, status 0, when it's
//! idle (no call between arrival and its end, which covers a job and a
//! password prompt) and one of these happened:
//! - `Retire()` was called (root only): the module's `ExecReload`, when a
//!   switch changed gimbald's unit (a newer gimbald is installed), and its
//!   `ExecStop` (a stop, shutdown or reboot), which then waits for gimbald,
//!   so a running job finishes first, rollback included. glib 0.22 has no
//!   Unix signal source, so this is a D-Bus call instead of SIGHUP/SIGTERM;
//! - `idle_exit` seconds passed with nothing to do.
//!
//! It then releases its name and keeps answering for a second: a call that
//! was already on its way gets `Error.Restarting` and no job, and the
//! client asks once more, which starts the new gimbald (D-Bus activation).
//! Job numbers continue across restarts (the highest `logs/job-N.log` + 1),
//! so no log is overwritten.

use std::cell::Cell;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gio::prelude::*;
use gm_core::apps::{self, AppImageApp, Apps, Channel, DebApp, Mode, NixApp, TranslatedApp};
use gm_core::deb;
use gm_core::nixindex::Index;

use crate::{Config, polkit, run};

pub const NAME: &str = "io.github.kcanady21.Gimbal1";
pub const PATH: &str = "/io/github/kcanady21/Gimbal1";
const ERROR_BUSY: &str = "io.github.kcanady21.Gimbal1.Error.Busy";
const ERROR_NOT_AUTHORIZED: &str = "io.github.kcanady21.Gimbal1.Error.NotAuthorized";
const ERROR_FAILED: &str = "io.github.kcanady21.Gimbal1.Error.Failed";
/// gimbald is exiting: nothing was done, try again (P1b, R3).
pub const ERROR_RESTARTING: &str = "io.github.kcanady21.Gimbal1.Error.Restarting";

/// How long a closing gimbald keeps answering `Error.Restarting`.
const DRAIN: std::time::Duration = std::time::Duration::from_secs(1);

/// The largest `.deb` taken. Claude Desktop is about 120 MB.
const MAX_DEB: u64 = 4 << 30;

const XML: &str = r#"
<node>
  <interface name="io.github.kcanady21.Gimbal1">
    <method name="InstallDeb">
      <arg type="h" name="deb" direction="in"/>
      <arg type="s" name="url" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="InstallAppImage">
      <arg type="h" name="appimage" direction="in"/>
      <arg type="s" name="url" direction="in"/>
      <arg type="s" name="file_name" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="InstallTar">
      <arg type="h" name="tar" direction="in"/>
      <arg type="s" name="url" direction="in"/>
      <arg type="s" name="fields" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="InstallNixpkgs">
      <arg type="s" name="attr" direction="in"/>
      <arg type="s" name="instead_of" direction="in"/>
      <arg type="s" name="channel" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="InstallRecipe">
      <arg type="s" name="id" direction="in"/>
      <arg type="s" name="instead_of" direction="in"/>
      <arg type="s" name="channel" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetChannels">
      <arg type="a(ss)" name="apps" direction="in"/>
      <arg type="b" name="apply" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetPinned">
      <arg type="a(ss)" name="apps" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetRooms">
      <arg type="s" name="changes" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="UpdatePinned">
      <arg type="s" name="id" direction="in"/>
      <arg type="s" name="rev" direction="in"/>
      <arg type="s" name="nar_hash" direction="in"/>
      <arg type="s" name="version" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="StageUpdates">
      <arg type="a(hsss)" name="files" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="InstallMany">
      <arg type="a(sss)" name="packages" direction="in"/>
      <arg type="a(hsss)" name="files" direction="in"/>
      <arg type="s" name="updated_by" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="InstallTranslated">
      <arg type="s" name="id" direction="in"/>
      <arg type="s" name="name" direction="in"/>
      <arg type="s" name="instead_of" direction="in"/>
      <arg type="as" name="debs" direction="in"/>
      <arg type="as" name="packages" direction="in"/>
      <arg type="as" name="libraries" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="InstallFlake">
      <arg type="s" name="entry" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="StageFlakes">
      <arg type="s" name="entries" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="Remove">
      <arg type="s" name="id" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetDebMode">
      <arg type="s" name="id" direction="in"/>
      <arg type="s" name="mode" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="Apply">
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="Update">
      <arg type="b" name="keep_kernel" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="Prepare">
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="GoBack">
      <arg type="u" name="generation" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetKnownGood">
      <arg type="u" name="generation" direction="in"/>
      <arg type="b" name="on" direction="in"/>
      <arg type="u" name="instead" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetHistory">
      <arg type="b" name="on" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="DeleteHistory">
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="AddDrive">
      <arg type="s" name="uuid" direction="in"/>
      <arg type="s" name="mount_point" direction="in"/>
      <arg type="b" name="read_only" direction="in"/>
      <arg type="s" name="password" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="RemoveDrive">
      <arg type="s" name="uuid" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetKeyboard">
      <arg type="s" name="layout" direction="in"/>
      <arg type="s" name="variant" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetPower">
      <arg type="s" name="json" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetComputer">
      <arg type="s" name="json" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="RestoreChoices">
      <arg name="choices" type="a{sh}" direction="in"/>
      <arg name="apps" type="ah" direction="in"/>
      <arg name="job" type="u" direction="out"/>
    </method>
    <method name="SetSharing">
      <arg type="s" name="json" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetGaming">
      <arg type="s" name="json" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetFirewall">
      <arg type="s" name="json" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetAiLocalPages">
      <arg type="b" name="on" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetAiUnsandboxed">
      <arg type="s" name="id" direction="in"/>
      <arg type="s" name="pin" direction="in"/>
      <arg type="b" name="on" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetSharingPassword">
      <arg type="h" name="password" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="SetUsers">
      <arg type="s" name="json" direction="in"/>
      <arg type="h" name="passwords" direction="in"/>
      <arg type="as" name="delete_homes" direction="in"/>
      <arg type="as" name="expire" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="RemoveSystems">
      <arg type="u" name="keep" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="CollectGarbage">
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="FreeSnapshots">
      <arg type="s" name="folder" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="Retire"/>
    <signal name="Progress">
      <arg type="u" name="job"/>
      <arg type="d" name="fraction"/>
      <arg type="s" name="stage"/>
    </signal>
    <signal name="Log">
      <arg type="u" name="job"/>
      <arg type="s" name="line"/>
    </signal>
    <signal name="Finished">
      <arg type="u" name="job"/>
      <arg type="b" name="ok"/>
      <arg type="s" name="message"/>
    </signal>
    <signal name="PinnedFailed">
      <arg type="u" name="job"/>
      <arg type="a(ss)" name="failed"/>
    </signal>
    <property name="Busy" type="b" access="read"/>
  </interface>
</node>
"#;

struct Daemon {
    config: Config,
    bus: gio::DBusConnection,
    busy: Cell<bool>,
    next_job: Cell<u32>,
    /// Calls between arrival and the end of their `dispatch` (a password
    /// prompt, then the job): gimbald never exits while any is open.
    in_flight: Cell<u32>,
    /// Exit once idle: a newer gimbald is installed, or a stop was asked.
    stale: Cell<bool>,
    /// Exiting: the name is being given up; calls get `Error.Restarting`.
    closing: Cell<bool>,
    /// The idle timer's generation: a timer only fires if nothing happened
    /// since it was armed.
    idle_generation: Cell<u64>,
    main_loop: glib::MainLoop,
    /// The running prepare's stop switch (P5e), while one runs.
    preparing: std::cell::RefCell<Option<gio::Cancellable>>,
}

pub fn run(config: Config) -> Result<(), String> {
    let bus_type = if config.test_session {
        gio::BusType::Session
    } else {
        gio::BusType::System
    };
    let bus = gio::bus_get_sync(bus_type, gio::Cancellable::NONE).map_err(|e| e.to_string())?;
    let node = gio::DBusNodeInfo::for_xml(XML).map_err(|e| e.to_string())?;
    let interface = node.lookup_interface(NAME).ok_or("no interface")?;
    let next_job = next_job_number(&config.state_dir);
    let daemon = Rc::new(Daemon {
        config,
        bus: bus.clone(),
        busy: Cell::new(false),
        next_job: Cell::new(next_job),
        in_flight: Cell::new(0),
        stale: Cell::new(false),
        closing: Cell::new(false),
        idle_generation: Cell::new(0),
        main_loop: glib::MainLoop::new(None, false),
        preparing: std::cell::RefCell::default(),
    });
    let d = daemon.clone();
    let d2 = daemon.clone();
    let _registration = bus
        .register_object(PATH, &interface)
        .method_call(move |_, sender, _, _, method, params, invocation| {
            let d = d.clone();
            let sender = sender.unwrap_or_default().to_string();
            let method = method.to_string();
            if d.closing.get() {
                invocation.return_dbus_error(ERROR_RESTARTING, "gimbald is restarting; try again.");
                return;
            }
            if d.config.test_closing {
                // Tests: a call that lands just as gimbald exits.
                invocation.return_dbus_error(ERROR_RESTARTING, "gimbald is restarting; try again.");
                d.stale.set(true);
                d.check_idle();
                return;
            }
            if method == "Retire" {
                glib::spawn_future_local(async move {
                    d.retire(invocation, &sender).await;
                });
                return;
            }
            d.in_flight.set(d.in_flight.get() + 1);
            // Something to do: any idle timer is now out of date.
            d.idle_generation.set(d.idle_generation.get() + 1);
            glib::spawn_future_local(async move {
                d.dispatch(&method, &params, invocation, &sender).await;
                d.in_flight.set(d.in_flight.get().saturating_sub(1));
                d.check_idle();
            });
        })
        .property(move |_, _, _, _, property| match property {
            "Busy" => d2.busy.get().to_variant(),
            _ => false.to_variant(),
        })
        .build()
        .map_err(|e| e.to_string())?;
    let d = daemon.clone();
    let _owner = gio::bus_own_name_on_connection(
        &bus,
        NAME,
        gio::BusNameOwnerFlags::NONE,
        |_, _| {},
        move |_, name| {
            // Giving the name up on purpose: the drain ends the loop.
            if d.closing.get() {
                return;
            }
            eprintln!("gimbald: lost the bus name {name}");
            d.main_loop.quit();
        },
    );
    daemon.check_idle();
    daemon.main_loop.run();
    Ok(())
}

/// The number after the highest `logs/job-N.log`, so a restarted gimbald
/// never overwrites a log (R6).
fn next_job_number(state_dir: &Path) -> u32 {
    std::fs::read_dir(state_dir.join("logs"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| {
                    e.file_name()
                        .to_str()?
                        .strip_prefix("job-")?
                        .strip_suffix(".log")?
                        .parse::<u32>()
                        .ok()
                })
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0)
        .saturating_add(1)
}

/// gimbald's one job lock from the moment a call has it until its job
/// starts: a call that ends before that gives it back.
struct Claim(Option<Rc<Daemon>>);

impl Claim {
    fn new(d: &Rc<Daemon>) -> Claim {
        d.busy.set(true);
        Claim(Some(d.clone()))
    }

    /// The job starts, and gives the lock back itself when it ends.
    fn started(mut self) {
        self.0 = None;
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(d) = &self.0 {
            d.busy.set(false);
        }
    }
}

/// One running job: its id, its log file, and the signals it sends.
pub(crate) struct Job {
    d: Rc<Daemon>,
    id: u32,
    log: Option<File>,
    built: Cell<u32>,
    /// Units a switch left not started (gm_core::switch): the change is in,
    /// and the job's message says which.
    pub(crate) failed_units: Vec<String>,
    /// The system the switch started activating, from its log.
    switched_to: Option<String>,
    /// The switch ended with an error after that system was in place: the
    /// change is kept and the message says so.
    pub(crate) rough_switch: bool,
    /// The last rebuild's error lines and the file locations under them,
    /// for what stopped it (`gm_core::switch::blocker`).
    pub(crate) build_errors: Vec<String>,
}

impl Job {
    /// What stopped the last rebuild while Nix read the configuration (an
    /// unfree package not allowed, one marked insecure, a failed check), if
    /// that's why it failed: trying again can't help.
    pub(crate) fn blocker(&self) -> Option<gm_core::switch::Blocker> {
        gm_core::switch::blocker(&self.build_errors)
    }

    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    pub(crate) fn config(&self) -> &Config {
        &self.d.config
    }

    pub(crate) fn bus(&self) -> &gio::DBusConnection {
        &self.d.bus
    }
}

impl Job {
    fn signal(&self, name: &str, args: glib::Variant) {
        let _ = self.d.bus.emit_signal(None, PATH, NAME, name, Some(&args));
    }

    pub(crate) fn progress(&self, fraction: f64, stage: &str) {
        self.signal("Progress", (self.id, fraction, stage).to_variant());
    }

    pub(crate) fn log(&mut self, line: &str) {
        if let Some(f) = self.log.as_mut() {
            let _ = writeln!(f, "{line}");
        }
        self.signal("Log", (self.id, line).to_variant());
    }
}

impl Daemon {
    /// Cancels a running prepare and waits (up to a minute) for it to let go
    /// of the job lock.
    async fn stop_prepare(&self) {
        let cancel = self.preparing.borrow().clone();
        let Some(cancel) = cancel else {
            return;
        };
        eprintln!("gimbald: a call arrived; stopping the prepare");
        cancel.cancel();
        for _ in 0..600 {
            if !self.busy.get() {
                return;
            }
            glib::timeout_future(std::time::Duration::from_millis(100)).await;
        }
    }

    /// `Retire()`: exit once idle. Root only (the module's reload and stop
    /// commands); anyone in `--test-session`.
    async fn retire(self: &Rc<Self>, invocation: gio::DBusMethodInvocation, sender: &str) {
        if !self.config.test_session {
            let uid = self
                .bus
                .call_future(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    "org.freedesktop.DBus",
                    "GetConnectionUnixUser",
                    Some(&(sender,).to_variant()),
                    Some(glib::VariantTy::new("(u)").expect("type")),
                    gio::DBusCallFlags::NONE,
                    10_000,
                )
                .await
                .ok()
                .and_then(|r| r.child_value(0).get::<u32>());
            if uid != Some(0) {
                invocation
                    .return_dbus_error(ERROR_NOT_AUTHORIZED, "Only the system may retire gimbald.");
                return;
            }
        }
        eprintln!("gimbald: asked to retire; exiting once idle");
        invocation.return_value(None);
        self.stale.set(true);
        self.check_idle();
    }

    /// After any call ends, and when retired: exit if it's time, else arm
    /// the idle timer.
    fn check_idle(self: &Rc<Self>) {
        if self.closing.get() || self.in_flight.get() > 0 {
            return;
        }
        if self.stale.get() {
            self.close();
            return;
        }
        let seconds = self.config.idle_exit;
        if seconds == 0 {
            return;
        }
        let generation = self.idle_generation.get() + 1;
        self.idle_generation.set(generation);
        let d = self.clone();
        glib::timeout_add_seconds_local_once(seconds, move || {
            if d.idle_generation.get() == generation && d.in_flight.get() == 0 {
                eprintln!("gimbald: idle for {seconds} s; exiting");
                d.close();
            }
        });
    }

    /// Gives the name up, answers late calls with `Error.Restarting` for a
    /// moment, then ends the main loop (R3).
    fn close(self: &Rc<Self>) {
        if self.closing.replace(true) {
            return;
        }
        let d = self.clone();
        glib::spawn_future_local(async move {
            let released = d
                .bus
                .call_future(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    "org.freedesktop.DBus",
                    "ReleaseName",
                    Some(&(NAME,).to_variant()),
                    Some(glib::VariantTy::new("(u)").expect("type")),
                    gio::DBusCallFlags::NONE,
                    10_000,
                )
                .await;
            if let Err(e) = released {
                eprintln!("gimbald: couldn't release {NAME}: {e}");
            }
            glib::timeout_future(DRAIN).await;
            let _ = d.bus.flush_future().await;
            d.main_loop.quit();
        });
    }

    fn set_busy(&self, busy: bool) {
        self.busy.set(busy);
        let changed = glib::VariantDict::new(None);
        changed.insert_value("Busy", &busy.to_variant());
        let args = glib::Variant::tuple_from_iter([
            NAME.to_variant(),
            changed.end(),
            Vec::<String>::new().to_variant(),
        ]);
        let _ = self.bus.emit_signal(
            None,
            PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            Some(&args),
        );
    }

    async fn authorized(&self, sender: &str, action: &str) -> Result<bool, String> {
        if self.config.test_session {
            // Tests: a password prompt that takes a while.
            let delay = self.config.test_auth_delay_ms;
            if delay > 0 {
                glib::timeout_future(std::time::Duration::from_millis(delay)).await;
            }
            return Ok(true);
        }
        polkit::check(&self.bus, sender, action).await
    }

    async fn dispatch(
        self: &Rc<Self>,
        method: &str,
        params: &glib::Variant,
        invocation: gio::DBusMethodInvocation,
        sender: &str,
    ) {
        let busy = || "Gimbal is already making a change to this computer. Wait for it to finish, then try again.";
        // A prepare steps aside for anything the user asks (S5).
        if method != "Prepare" {
            self.stop_prepare().await;
        }
        if self.busy.get() {
            invocation.return_dbus_error(ERROR_BUSY, busy());
            return;
        }
        let action = match method {
            "Apply" => polkit::APPLY,
            "Update" | "Prepare" => polkit::UPDATE,
            "GoBack" => polkit::GO_BACK,
            "SetHistory" | "DeleteHistory" => polkit::HISTORY,
            "AddDrive" | "RemoveDrive" => polkit::DRIVES,
            "SetKeyboard" => polkit::KEYBOARD,
            "SetPower" => polkit::POWER,
            "SetUsers" => polkit::USERS,
            "SetComputer" => polkit::COMPUTER,
            "SetSharing" | "SetSharingPassword" => polkit::SHARING,
            "SetFirewall" => polkit::FIREWALL,
            "SetAiLocalPages" => polkit::AI_LOCAL_PAGES,
            "SetAiUnsandboxed" => polkit::AI_UNSANDBOXED_TOOL,
            "SetGaming" => polkit::GAMING,
            "RestoreChoices" => polkit::RESTORE,
            "RemoveSystems" | "CollectGarbage" | "FreeSnapshots" => polkit::CLEANUP,
            "StageUpdates" | "StageFlakes" => polkit::STAGE_UPDATES,
            "SetPinned" => polkit::PIN_APPS,
            "SetKnownGood" => polkit::KNOWN_GOOD,
            "SetRooms" => polkit::SET_ROOMS,
            _ => polkit::MANAGE_APPS,
        };
        match self.authorized(sender, action).await {
            Ok(true) => {}
            Ok(false) => {
                invocation.return_dbus_error(
                    ERROR_NOT_AUTHORIZED,
                    "Not allowed: the password wasn't given, or this account can't change the system.",
                );
                return;
            }
            Err(e) => {
                invocation.return_dbus_error(ERROR_FAILED, &e);
                return;
            }
        }
        // The password prompt can take a while; another job may have
        // started meanwhile. Claimed at once: reading who's asking waits for
        // answers, and another call may come in between.
        if self.busy.get() {
            invocation.return_dbus_error(ERROR_BUSY, busy());
            return;
        }
        let claim = Claim::new(self);
        let work = match method {
            "InstallDeb" => {
                let handle = params.child_value(0).get::<glib::variant::Handle>();
                let url = params.child_value(1).str().unwrap_or_default().to_string();
                let fd = handle.and_then(|h| {
                    invocation
                        .message()
                        .unix_fd_list()
                        .and_then(|list| list.get(h.0).ok())
                });
                let Some(fd) = fd else {
                    invocation.return_dbus_error(ERROR_FAILED, "No file was passed.");
                    return;
                };
                Work::Install(fd, url)
            }
            "InstallAppImage" => {
                let handle = params.child_value(0).get::<glib::variant::Handle>();
                let url = params.child_value(1).str().unwrap_or_default().to_string();
                let fd = handle.and_then(|h| {
                    invocation
                        .message()
                        .unix_fd_list()
                        .and_then(|list| list.get(h.0).ok())
                });
                let Some(fd) = fd else {
                    invocation.return_dbus_error(ERROR_FAILED, "No file was passed.");
                    return;
                };
                let name = params.child_value(2).str().unwrap_or_default().to_string();
                Work::InstallAppImage(fd, url, name)
            }
            "InstallTar" => {
                let handle = params.child_value(0).get::<glib::variant::Handle>();
                let url = params.child_value(1).str().unwrap_or_default().to_string();
                let fd = handle.and_then(|h| {
                    invocation
                        .message()
                        .unix_fd_list()
                        .and_then(|list| list.get(h.0).ok())
                });
                let Some(fd) = fd else {
                    invocation.return_dbus_error(ERROR_FAILED, "No file was passed.");
                    return;
                };
                let fields = params.child_value(2).str().unwrap_or_default().to_string();
                Work::InstallTar(fd, url, fields)
            }
            "InstallNixpkgs" => {
                let Some(channel) = channel_arg(&params.child_value(2)) else {
                    invocation.return_dbus_error(ERROR_FAILED, "Unknown version choice.");
                    return;
                };
                Work::InstallNix(
                    params.child_value(0).str().unwrap_or_default().to_string(),
                    params.child_value(1).str().unwrap_or_default().to_string(),
                    channel,
                )
            }
            "SetChannels" => {
                let mut apps = Vec::new();
                for (id, c) in params
                    .child_value(0)
                    .get::<Vec<(String, String)>>()
                    .unwrap_or_default()
                {
                    let Some(channel) = Channel::parse(&c) else {
                        invocation.return_dbus_error(ERROR_FAILED, "Unknown version choice.");
                        return;
                    };
                    apps.push((id, channel));
                }
                let apply = params.child_value(1).get::<bool>().unwrap_or(true);
                Work::SetChannels(apps, apply)
            }
            "SetPinned" => {
                let mut apps = Vec::new();
                for (id, what) in params
                    .child_value(0)
                    .get::<Vec<(String, String)>>()
                    .unwrap_or_default()
                {
                    let op = match what.as_str() {
                        "pin" => crate::pinned::PinOp::Pin,
                        "unpin" => crate::pinned::PinOp::Unpin,
                        "mask-flatpak" => crate::pinned::PinOp::MaskFlatpak,
                        "unmask-flatpak" => crate::pinned::PinOp::UnmaskFlatpak,
                        _ => {
                            invocation.return_dbus_error(ERROR_FAILED, "Unknown pin choice.");
                            return;
                        }
                    };
                    apps.push((id, op));
                }
                Work::SetPinned(apps)
            }
            "SetRooms" => {
                Work::SetRooms(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "UpdatePinned" => Work::UpdatePinned(
                params.child_value(0).str().unwrap_or_default().to_string(),
                params.child_value(1).str().unwrap_or_default().to_string(),
                params.child_value(2).str().unwrap_or_default().to_string(),
                params.child_value(3).str().unwrap_or_default().to_string(),
            ),
            // Recipes are per account: who is asking comes from the bus,
            // never from the caller's arguments. Removing a .deb or a
            // nixpkgs app doesn't need an account.
            "InstallRecipe" => {
                let user = match caller_user(&self.bus, sender).await {
                    Ok(u) => u,
                    Err(e) => {
                        invocation.return_dbus_error(ERROR_FAILED, &e);
                        return;
                    }
                };
                let Some(channel) = channel_arg(&params.child_value(2)) else {
                    invocation.return_dbus_error(ERROR_FAILED, "Unknown version choice.");
                    return;
                };
                Work::InstallRecipe(
                    params.child_value(0).str().unwrap_or_default().to_string(),
                    params.child_value(1).str().unwrap_or_default().to_string(),
                    user,
                    channel,
                )
            }
            // The welcome's starter apps (M29): NixOS packages and recipes
            // by name, `.deb`s and AppImages as file descriptors, one
            // rebuild. Recipes are set up for the caller, from the bus.
            "InstallMany" => {
                let user = match caller_user(&self.bus, sender).await {
                    Ok(u) => u,
                    Err(e) => {
                        invocation.return_dbus_error(ERROR_FAILED, &e);
                        return;
                    }
                };
                let packages = params
                    .child_value(0)
                    .get::<Vec<(String, String, String)>>()
                    .unwrap_or_default();
                let list = invocation.message().unix_fd_list();
                let mut files = Vec::new();
                for v in params.child_value(1).iter() {
                    let Some((h, kind, url, file_name)) =
                        v.get::<(glib::variant::Handle, String, String, String)>()
                    else {
                        invocation.return_dbus_error(ERROR_FAILED, "A file entry is malformed.");
                        return;
                    };
                    let Some(fd) = list.as_ref().and_then(|l| l.get(h.0).ok()) else {
                        invocation.return_dbus_error(ERROR_FAILED, "No file was passed.");
                        return;
                    };
                    files.push(crate::many::ManyFile {
                        fd,
                        kind,
                        url,
                        file_name,
                    });
                }
                let updated_by = params.child_value(2).str().unwrap_or_default().to_string();
                Work::InstallMany(packages, files, user, updated_by)
            }
            // M40 Part C: the weekly run's downloads, for the next Gimbal
            // OS update. Files as file descriptors, like InstallMany's.
            "StageUpdates" => {
                let list = invocation.message().unix_fd_list();
                let mut files = Vec::new();
                for v in params.child_value(0).iter() {
                    let Some((h, kind, url, file_name)) =
                        v.get::<(glib::variant::Handle, String, String, String)>()
                    else {
                        invocation.return_dbus_error(ERROR_FAILED, "A file entry is malformed.");
                        return;
                    };
                    let Some(fd) = list.as_ref().and_then(|l| l.get(h.0).ok()) else {
                        invocation.return_dbus_error(ERROR_FAILED, "No file was passed.");
                        return;
                    };
                    files.push(crate::many::ManyFile {
                        fd,
                        kind,
                        url,
                        file_name,
                    });
                }
                Work::StageUpdates(files)
            }
            "InstallFlake" => {
                Work::InstallFlake(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "StageFlakes" => {
                Work::StageFlakes(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "InstallTranslated" => Work::InstallTranslated(TranslatedApp {
                id: params.child_value(0).str().unwrap_or_default().to_string(),
                name: params.child_value(1).str().unwrap_or_default().to_string(),
                instead_of: params.child_value(2).str().unwrap_or_default().to_string(),
                debs: params
                    .child_value(3)
                    .get::<Vec<String>>()
                    .unwrap_or_default(),
                packages: params
                    .child_value(4)
                    .get::<Vec<String>>()
                    .unwrap_or_default(),
                libraries: params
                    .child_value(5)
                    .get::<Vec<String>>()
                    .unwrap_or_default(),
            }),
            "Remove" => Work::Remove(
                params.child_value(0).str().unwrap_or_default().to_string(),
                caller_user(&self.bus, sender).await.ok(),
            ),
            "SetDebMode" => Work::SetDebMode(
                params.child_value(0).str().unwrap_or_default().to_string(),
                params.child_value(1).str().unwrap_or_default().to_string(),
            ),
            "Apply" => Work::Apply,
            "Update" => Work::Update(params.child_value(0).get::<bool>().unwrap_or(false)),
            "Prepare" => Work::Prepare,
            "GoBack" => Work::GoBack(params.child_value(0).get::<u32>().unwrap_or(0)),
            "SetKnownGood" => Work::SetKnownGood(
                params.child_value(0).get::<u32>().unwrap_or(0),
                params.child_value(1).get::<bool>().unwrap_or(false),
                params.child_value(2).get::<u32>().unwrap_or(0),
            ),
            "SetHistory" => Work::SetHistory(params.child_value(0).get::<bool>().unwrap_or(false)),
            "DeleteHistory" => Work::DeleteHistory,
            "RemoveSystems" => {
                Work::RemoveSystems(params.child_value(0).get::<u32>().unwrap_or(12))
            }
            "CollectGarbage" => Work::CollectGarbage,
            "FreeSnapshots" => {
                Work::FreeSnapshots(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "AddDrive" => {
                let who = match caller_uid(&self.bus, sender).await {
                    Some(uid) if uid != 0 => crate::drives::caller(uid).await,
                    _ => Err(
                        "Drives are mounted for a person's own account, not this one.".to_string(),
                    ),
                };
                let who = match who {
                    Ok(w) => w,
                    Err(e) => {
                        invocation.return_dbus_error(ERROR_FAILED, &e);
                        return;
                    }
                };
                Work::AddDrive(
                    crate::drives::Wanted {
                        uuid: params.child_value(0).str().unwrap_or_default().to_string(),
                        mount_point: params.child_value(1).str().unwrap_or_default().to_string(),
                        read_only: params.child_value(2).get::<bool>().unwrap_or(false),
                        password: params.child_value(3).str().unwrap_or_default().to_string(),
                    },
                    who,
                )
            }
            "RemoveDrive" => {
                Work::RemoveDrive(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "SetKeyboard" => Work::SetKeyboard(
                params.child_value(0).str().unwrap_or_default().to_string(),
                params.child_value(1).str().unwrap_or_default().to_string(),
            ),
            "SetPower" => {
                Work::SetPower(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "SetComputer" => {
                Work::SetComputer(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "SetSharing" => {
                Work::SetSharing(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "SetFirewall" => {
                Work::SetFirewall(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "SetAiLocalPages" => {
                Work::SetAiLocalPages(params.child_value(0).get::<bool>().unwrap_or(false))
            }
            "SetAiUnsandboxed" => Work::SetAiUnsandboxed(
                params.child_value(0).str().unwrap_or_default().to_string(),
                params.child_value(1).str().unwrap_or_default().to_string(),
                params.child_value(2).get::<bool>().unwrap_or(false),
            ),
            "SetGaming" => {
                Work::SetGaming(params.child_value(0).str().unwrap_or_default().to_string())
            }
            "SetSharingPassword" => {
                let fd = params
                    .child_value(0)
                    .get::<glib::variant::Handle>()
                    .and_then(|h| {
                        invocation
                            .message()
                            .unix_fd_list()
                            .and_then(|list| list.get(h.0).ok())
                    });
                let caller = match caller_uid(&self.bus, sender).await {
                    Some(uid) if uid != 0 => crate::drives::caller(uid)
                        .await
                        .map(|c| c.name)
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                Work::SetSharingPassword(fd, caller)
            }
            "RestoreChoices" => {
                let list = invocation.message().unix_fd_list();
                let fd_at = |h: glib::variant::Handle| list.as_ref().and_then(|l| l.get(h.0).ok());
                let mut choices: Vec<(String, OwnedFd)> = Vec::new();
                let dict = params.child_value(0);
                for i in 0..dict.n_children() {
                    let e = dict.child_value(i);
                    let name = e.child_value(0).str().unwrap_or_default().to_string();
                    if let Some(fd) = e
                        .child_value(1)
                        .get::<glib::variant::Handle>()
                        .and_then(fd_at)
                    {
                        choices.push((name, fd));
                    }
                }
                let arr = params.child_value(1);
                let apps: Vec<OwnedFd> = (0..arr.n_children())
                    .filter_map(|i| {
                        arr.child_value(i)
                            .get::<glib::variant::Handle>()
                            .and_then(fd_at)
                    })
                    .collect();
                let caller = match caller_uid(&self.bus, sender).await {
                    Some(uid) if uid != 0 => crate::drives::caller(uid).await.ok(),
                    _ => None,
                };
                let Some(caller) = caller else {
                    invocation
                        .return_dbus_error(ERROR_FAILED, "Couldn't tell which account is asking.");
                    return;
                };
                Work::RestoreChoices(choices, apps, caller)
            }
            "SetUsers" => {
                let fd = params
                    .child_value(1)
                    .get::<glib::variant::Handle>()
                    .and_then(|h| {
                        invocation
                            .message()
                            .unix_fd_list()
                            .and_then(|list| list.get(h.0).ok())
                    });
                let caller = match caller_uid(&self.bus, sender).await {
                    Some(uid) if uid != 0 => crate::drives::caller(uid)
                        .await
                        .map(|c| c.name)
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                Work::SetUsers(
                    params.child_value(0).str().unwrap_or_default().to_string(),
                    fd,
                    params
                        .child_value(2)
                        .get::<Vec<String>>()
                        .unwrap_or_default(),
                    params
                        .child_value(3)
                        .get::<Vec<String>>()
                        .unwrap_or_default(),
                    caller,
                )
            }
            other => {
                invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.UnknownMethod",
                    &format!("no method {other}"),
                );
                return;
            }
        };
        // Who asked, for the record (H1); the nightly prepare is root's.
        let user = if matches!(work, Work::Prepare) {
            String::new()
        } else {
            caller_name(&self.bus, sender).await
        };
        let id = self.next_job.get();
        self.next_job.set(id + 1);
        claim.started();
        self.set_busy(true);
        invocation.return_value(Some(&(id,).to_variant()));

        let log = open_log(&self.config.state_dir, id);
        let mut job = Job {
            d: self.clone(),
            id,
            log,
            built: Cell::new(0),
            failed_units: Vec::new(),
            switched_to: None,
            rough_switch: false,
            build_errors: Vec::new(),
        };
        // What the record and history get after the job (H1, H6): whether
        // it can switch, and whether its line is added to an unchanged
        // system's record.
        let (records, append) = match &work {
            Work::Prepare
            | Work::StageUpdates(_)
            | Work::StageFlakes(_)
            | Work::SetHistory(_)
            | Work::DeleteHistory
            | Work::SetKnownGood(..)
            | Work::RemoveSystems(_)
            | Work::CollectGarbage
            | Work::FreeSnapshots(_)
            | Work::SetSharingPassword(..)
            | Work::SetAiLocalPages(_)
            | Work::SetAiUnsandboxed(..)
            | Work::SetChannels(_, false) => (false, false),
            Work::Apply | Work::Update(_) => (true, false),
            _ => (true, true),
        };
        if records {
            crate::history::before_job(&mut job).await;
        }
        let before = crate::history::current(&self.config);
        // Apply's message says the system matches its configuration; the
        // record says what happened (seen in the build VM).
        let applied = matches!(work, Work::Apply);
        let mut went_back = None;
        let mut pinned_failed: Vec<(String, String)> = Vec::new();
        let result = match work {
            Work::Install(fd, url) => install(&mut job, fd, &url).await,
            Work::InstallAppImage(fd, url, name) => {
                install_appimage(&mut job, fd, &url, &name).await
            }
            Work::InstallTar(fd, url, fields) => install_tar(&mut job, fd, &url, &fields).await,
            Work::InstallNix(attr, instead_of, channel) => {
                install_nix(&mut job, &attr, &instead_of, channel).await
            }
            Work::InstallRecipe(id, instead_of, user, channel) => {
                install_recipe(&mut job, &id, &instead_of, &user, channel).await
            }
            Work::SetChannels(apps, apply) => {
                crate::held::set_channels(&mut job, apps, apply).await
            }
            Work::SetPinned(apps) => {
                let total = apps.len();
                match crate::pinned::set_pinned(&mut job, apps).await {
                    Ok((message, failed)) => {
                        let all_failed = total > 0 && failed.len() == total;
                        pinned_failed = failed;
                        if all_failed {
                            Err(message)
                        } else {
                            Ok(message)
                        }
                    }
                    Err(e) => Err(e),
                }
            }
            Work::SetRooms(changes) => crate::rooms::set(&mut job, &changes),
            Work::UpdatePinned(id, rev, nar_hash, version) => {
                crate::pinned::update_pinned(&mut job, &id, &rev, &nar_hash, &version).await
            }
            Work::InstallTranslated(app) => install_translated(&mut job, app).await,
            Work::InstallFlake(entry) => install_flake(&mut job, &entry).await,
            Work::StageFlakes(entries) => crate::staged::stage_flakes(&mut job, &entries).await,
            Work::InstallMany(packages, files, user, updated_by) => {
                crate::many::install_many(&mut job, packages, files, &user, &updated_by).await
            }
            Work::StageUpdates(files) => crate::staged::stage(&mut job, files).await,
            Work::Remove(app, user) => {
                let done = remove(&mut job, &app, user.as_deref()).await;
                if done.is_ok() {
                    crate::rooms::forget(&mut job, &app);
                }
                done
            }
            Work::SetDebMode(app, mode) => set_deb_mode(&mut job, &app, &mode).await,
            Work::Apply => apply(&mut job).await,
            Work::Update(keep_kernel) => crate::update::update(&mut job, keep_kernel).await,
            Work::Prepare => {
                let cancel = gio::Cancellable::new();
                self.preparing.replace(Some(cancel.clone()));
                let r = crate::update::prepare(&mut job, &cancel).await;
                self.preparing.replace(None);
                r
            }
            Work::GoBack(target) => match crate::history::go_back(&mut job, target).await {
                Ok((message, back)) => {
                    went_back = Some(back);
                    Ok(message)
                }
                Err(e) => Err(e),
            },
            Work::SetKnownGood(n, on, instead) => {
                crate::known_good::set(&mut job, n, on, instead).await
            }
            Work::SetHistory(on) => crate::history::set_history(&mut job, on).await,
            Work::DeleteHistory => crate::history::delete_history(&mut job).await,
            Work::RemoveSystems(keep) => crate::cleanup::remove_systems(&mut job, keep).await,
            Work::CollectGarbage => crate::cleanup::collect_garbage(&mut job).await,
            Work::FreeSnapshots(folder) => crate::cleanup::free_snapshots(&mut job, &folder).await,
            Work::AddDrive(wanted, who) => crate::drives::add(&mut job, wanted, who).await,
            Work::RemoveDrive(uuid) => crate::drives::remove(&mut job, &uuid).await,
            Work::SetKeyboard(layout, variant) => {
                crate::keyboard::set(&mut job, &layout, &variant).await
            }
            Work::SetPower(json) => crate::power::set(&mut job, &json).await,
            Work::SetComputer(json) => crate::computer::set(&mut job, &json).await,
            Work::SetSharing(json) => crate::sharing::set(&mut job, &json).await,
            Work::SetFirewall(json) => crate::firewall::set(&mut job, &json).await,
            Work::SetAiLocalPages(on) => crate::ai_tools::set(&mut job, on).await,
            Work::SetAiUnsandboxed(id, pin, on) => {
                crate::ai_tools::set_unsandboxed(&mut job, &id, &pin, on).await
            }
            Work::SetGaming(json) => crate::gaming::set(&mut job, &json).await,
            Work::RestoreChoices(choices, apps, caller) => {
                crate::restore::restore_choices(&mut job, choices, apps, caller).await
            }
            Work::SetSharingPassword(fd, caller) => {
                crate::sharing::set_password(&mut job, fd, &caller).await
            }
            Work::SetUsers(json, fd, delete, expire, caller) => {
                crate::users::set(&mut job, &json, fd, &delete, &expire, &caller).await
            }
        };
        if records && let Ok(message) = &result {
            let what = if applied {
                "Applied changes to the system's configuration."
            } else {
                message.as_str()
            };
            crate::history::after_job(&mut job, what, &user, before, append, went_back).await;
        }
        let (ok, message) = match result {
            Ok(m) => (true, m),
            Err(m) => (false, m),
        };
        let message = if ok && !job.failed_units.is_empty() {
            let file = gm_core::drives::DrivesFile::parse(
                std::fs::read_to_string(self.config.config_dir.join(gm_core::drives::FILE_NAME))
                    .ok()
                    .as_deref(),
            )
            .unwrap_or_default();
            format!(
                "{message} {}",
                gm_core::switch::failed_words(&job.failed_units, &file)
            )
        } else {
            message
        };
        let message = if ok && job.rough_switch {
            format!("{message} {}", gm_core::switch::ROUGH_SWITCH)
        } else {
            message
        };
        // A failed job says what stopped its build, also when that's an
        // app already installed rather than the one asked for.
        let message = match job.blocker().filter(|_| !ok) {
            Some(b) if !message.contains(&b.name) => format!("{message} {}", b.sentence()),
            _ => message,
        };
        job.log(&message);
        if !pinned_failed.is_empty() {
            job.signal(
                "PinnedFailed",
                (job.id(), pinned_failed.clone()).to_variant(),
            );
        }
        job.progress(1.0, if ok { "Done" } else { "Failed" });
        // Not busy before Finished goes out: a client that answers Finished
        // with its next call (gimbal-client, the tests) must not find this
        // job still holding the lock while the flush below runs (the old
        // order was a race: "Gimbal is already making a change").
        self.set_busy(false);
        job.signal("Finished", (id, ok, message.as_str()).to_variant());
        // Out before gimbald may exit (it can, right after this).
        let _ = self.bus.flush_future().await;
    }
}

enum Work {
    Update(bool),
    Prepare,
    Install(OwnedFd, String),
    InstallAppImage(OwnedFd, String, String),
    InstallTar(OwnedFd, String, String),
    InstallNix(String, String, Channel),
    InstallRecipe(String, String, String, Channel),
    /// M41: (id, track) pairs, and whether to rebuild now.
    SetChannels(Vec<(String, Channel)>, bool),
    /// M45: (id, operation) pairs, written to `apps-pinned.json` and system
    /// Flatpak masks; no rebuild.
    SetPinned(Vec<(String, crate::pinned::PinOp)>),
    SetRooms(String),
    /// M45: a pinned app to a newer package set, then a rebuild.
    UpdatePinned(String, String, String, String),
    /// Packages (kind, id, track), files, the calling user (M29) and the
    /// bridged app that asked (M30, or empty).
    InstallMany(
        Vec<(String, String, String)>,
        Vec<crate::many::ManyFile>,
        String,
        String,
    ),
    InstallTranslated(TranslatedApp),
    /// M49: a flake app's `apps.json` entry, as JSON.
    InstallFlake(String),
    /// M49 D2: flake apps' updates, a JSON list of entries.
    StageFlakes(String),
    /// `.deb` and AppImage updates for the next Gimbal OS update (M40).
    StageUpdates(Vec<crate::many::ManyFile>),
    Remove(String, Option<String>),
    SetDebMode(String, String),
    Apply,
    GoBack(u32),
    /// M55: the system, marked or not, and the mark that gives way (or 0).
    SetKnownGood(u32, bool, u32),
    SetHistory(bool),
    DeleteHistory,
    RemoveSystems(u32),
    CollectGarbage,
    FreeSnapshots(String),
    AddDrive(crate::drives::Wanted, crate::drives::Caller),
    RemoveDrive(String),
    SetKeyboard(String, String),
    SetPower(String),
    SetComputer(String),
    SetSharing(String),
    SetFirewall(String),
    /// AI8: the local-pages switch (decision 6), root-owned.
    SetAiLocalPages(bool),
    /// AI8b: one exact added-tool pin outside the sandbox, root-owned.
    SetAiUnsandboxed(String, String, bool),
    SetGaming(String),
    RestoreChoices(Vec<(String, OwnedFd)>, Vec<OwnedFd>, crate::drives::Caller),
    SetSharingPassword(Option<OwnedFd>, String),
    SetUsers(String, Option<OwnedFd>, Vec<String>, Vec<String>, String),
}

/// The uid behind a bus name.
async fn caller_uid(bus: &gio::DBusConnection, sender: &str) -> Option<u32> {
    bus.call_future(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetConnectionUnixUser",
        Some(&(sender,).to_variant()),
        Some(glib::VariantTy::new("(u)").expect("type")),
        gio::DBusCallFlags::NONE,
        10_000,
    )
    .await
    .ok()
    .and_then(|r| r.child_value(0).get::<u32>())
}

/// The account behind a bus name, for records: its name, or "root".
async fn caller_name(bus: &gio::DBusConnection, sender: &str) -> String {
    let uid = bus
        .call_future(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixUser",
            Some(&(sender,).to_variant()),
            Some(glib::VariantTy::new("(u)").expect("type")),
            gio::DBusCallFlags::NONE,
            10_000,
        )
        .await
        .ok()
        .and_then(|r| r.child_value(0).get::<u32>());
    let Some(uid) = uid else {
        return String::new();
    };
    if uid == 0 {
        return "root".into();
    }
    run::checked(&["getent", "passwd", &uid.to_string()])
        .await
        .ok()
        .and_then(|e| e.split(':').next().map(str::to_string))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| format!("user {uid}"))
}

/// The account behind a bus name: its uid from the bus, its name from the
/// password database. Only plain account names are accepted (they end up
/// in the Nix configuration).
async fn caller_user(bus: &gio::DBusConnection, sender: &str) -> Result<String, String> {
    let reply = bus
        .call_future(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixUser",
            Some(&(sender,).to_variant()),
            Some(glib::VariantTy::new("(u)").expect("type")),
            gio::DBusCallFlags::NONE,
            10_000,
        )
        .await
        .map_err(|e| format!("Couldn't tell which account is asking: {e}"))?;
    let uid = reply.child_value(0).get::<u32>().unwrap_or(u32::MAX);
    let entry = run::checked(&["getent", "passwd", &uid.to_string()]).await?;
    let name = entry.split(':').next().unwrap_or("").trim().to_string();
    let plain = !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && !name.starts_with('-');
    if !plain || uid == 0 {
        return Err("Recipes are set up for a person's own account, not this one.".into());
    }
    Ok(name)
}

fn open_log(state_dir: &Path, id: u32) -> Option<File> {
    let dir = state_dir.join("logs");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("job-{id}.log"));
    let file = File::create(&path).ok()?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
    Some(file)
}

fn apps_path(config: &Config) -> PathBuf {
    config.config_dir.join(apps::FILE_NAME)
}

/// The current `apps.json` text, if there is one.
pub(crate) fn read_apps(config: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(apps_path(config)) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read apps.json: {e}")),
    }
}

/// Writes `apps.json` (or removes it for `None`) through a temporary file,
/// so a crash never leaves half a file.
pub(crate) fn write_apps(config: &Config, text: Option<&str>) -> Result<(), String> {
    let path = apps_path(config);
    let Some(text) = text else {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove apps.json: {e}")),
        };
    };
    let tmp = config.config_dir.join(".apps.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write apps.json: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("couldn't write apps.json: {e}"))
}

/// Runs the rebuild, streaming its output to the job's log. True when the
/// system switched, also when the switch left some units not started (the
/// job's `failed_units`; the change is in, so its files are kept).
///
/// Each rebuild is judged on its own output. A job can rebuild several
/// times (InstallMany's one-at-a-time pass), and an earlier rebuild's switch
/// or failed units must never make a later failed build look like a switch
/// that hiccupped: on Kyle's desktop (Dec 9) every app after one that
/// failed to build was kept as installed, and the next install then failed
/// on them.
pub(crate) async fn rebuild(job: &mut Job) -> Result<bool, String> {
    job.switched_to = None;
    job.build_errors.clear();
    let units_before = job.failed_units.len();
    job.progress(0.2, "Building the system. This can take a while.");
    let argv: Vec<String> = job.d.config.rebuild.clone();
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let job_cell = std::cell::RefCell::new(job);
    let ran = run::streamed(&argv, |line| {
        let mut job = job_cell.borrow_mut();
        // Move the bar a little for every path built or fetched, slowing
        // down as it goes, since the total isn't known up front.
        if line.starts_with("building '") || line.starts_with("copying path") {
            let n = job.built.get() + 1;
            job.built.set(n);
            let fraction = 0.2 + 0.75 * (1.0 - 1.0 / (1.0 + f64::from(n) / 20.0));
            job.progress(fraction, "Building the system. This can take a while.");
        }
        if let Some(units) = gm_core::switch::failed_units(line) {
            job.failed_units.extend(units);
        }
        if let Some(path) = gm_core::switch::switching_to(line) {
            job.switched_to = Some(path.to_string());
        }
        if (line.contains("error") || line.contains("/pkgs/")) && job.build_errors.len() < 400 {
            job.build_errors.push(line.to_string());
        }
        job.log(line);
    })
    .await;
    let mut job = job_cell.borrow_mut();
    // A program that didn't even start is a failed rebuild: every caller
    // puts its files back then.
    let ok = ran.unwrap_or_else(|e| {
        job.log(&e);
        false
    });
    if ok || job.failed_units.len() > units_before {
        return Ok(true);
    }
    // A switch that failed after the new system was in place (status 4
    // without failed units, e.g. a user manager going away mid-switch,
    // seen in M28's VM checks): the system profile points at it, so the
    // change is in. Putting the old file back would leave the file and
    // the running system out of step.
    let in_place = match (&job.switched_to, &job.d.config.profile) {
        (Some(to), Some(profile)) => {
            std::fs::canonicalize(profile).ok() == std::fs::canonicalize(to).ok()
        }
        _ => false,
    };
    if in_place {
        job.rough_switch = true;
        job.log(
            "The switch ended with an error after the new system was in place; keeping the change.",
        );
    }
    Ok(in_place)
}

/// Copies the passed `.deb` into gimbald's own folder (capped at MAX_DEB).
pub(crate) async fn receive(fd: OwnedFd, dest: PathBuf) -> Result<u64, String> {
    gio::spawn_blocking(move || -> Result<u64, String> {
        let mut src = File::from(fd).take(MAX_DEB + 1);
        let mut out = File::create(&dest).map_err(|e| e.to_string())?;
        let n = std::io::copy(&mut src, &mut out).map_err(|e| e.to_string())?;
        if n > MAX_DEB {
            let _ = std::fs::remove_file(&dest);
            return Err("That file is too large to be a package.".into());
        }
        Ok(n)
    })
    .await
    .map_err(|_| "reading the file failed".to_string())?
}

/// Points the app's GC root at `target`, or removes it for `None`.
pub(crate) async fn set_root(
    config: &Config,
    id: &str,
    target: Option<&str>,
) -> Result<(), String> {
    let root = config.gcroots.join(id);
    let _ = std::fs::remove_file(&root);
    if let Some(target) = target {
        run::checked(&[
            &config.nix_store,
            "--realise",
            target,
            "--add-root",
            &root.to_string_lossy(),
        ])
        .await?;
    }
    Ok(())
}

/// A `.deb` received, checked and added to the store, not yet in
/// `apps.json` (shared by `InstallDeb` and `InstallMany`).
pub(crate) struct PreparedDeb {
    pub control: deb::Control,
    pub sha256: String,
    pub file: String,
    pub store_path: String,
    pub size: u64,
}

/// The app's name from the `.deb`'s desktop files (`gm_core::deb::
/// desktop_name`): only `usr/share/applications/*.desktop` is read, to
/// standard output, nothing is unpacked to disk. `None` when there's none.
pub(crate) fn deb_desktop_name(config: &crate::Config, deb: &str) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut unpack = Command::new(&config.dpkg_deb)
        .arg("--fsys-tarfile")
        .arg(deb)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let data = unpack.stdout.take()?;
    let out = Command::new("tar")
        .args(["-xOf", "-", "--wildcards"])
        .args([
            "./usr/share/applications/*.desktop",
            "usr/share/applications/*.desktop",
        ])
        .stdin(Stdio::from(data))
        .stderr(Stdio::null())
        .output();
    let _ = unpack.kill();
    let _ = unpack.wait();
    // tar fails when one of the two patterns matches nothing; what it
    // printed is still the files.
    gm_core::deb::desktop_name(&String::from_utf8_lossy(&out.ok()?.stdout))
}

pub(crate) async fn prepare_deb(job: &mut Job, fd: OwnedFd) -> Result<PreparedDeb, String> {
    let config = job.d.config.clone();
    job.progress(0.02, "Reading the package");
    let incoming = config.state_dir.join("incoming");
    std::fs::create_dir_all(&incoming).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&incoming, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&config.gcroots).map_err(|e| e.to_string())?;
    let received = incoming.join(format!("job-{}.deb", job.id));
    let size = receive(fd, received.clone()).await?;
    let received_s = received.to_string_lossy().to_string();

    let result = async {
        let control_text = run::checked(&[&config.dpkg_deb, "--field", &received_s])
            .await
            .map_err(|_| "That file isn't a .deb package Gimbal can read.".to_string())?;
        let control = deb::parse_control(&control_text);
        deb::check(&control)?;
        let sum = run::checked(&["sha256sum", &received_s]).await?;
        let sha256 = sum
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string();
        let file = deb::store_file_name(&control);
        let named = incoming.join(&file);
        std::fs::rename(&received, &named).map_err(|e| e.to_string())?;
        job.log(&format!(
            "{} {} from {} ({} bytes, sha256 {sha256})",
            control.package, control.version, control.maintainer, size
        ));
        job.progress(0.1, "Adding the package to the system");
        let added = run::checked(&[
            &config.nix_store,
            "--add-fixed",
            "sha256",
            &named.to_string_lossy(),
        ])
        .await;
        let _ = std::fs::remove_file(&named);
        let store_path = added?.lines().last().unwrap_or_default().trim().to_string();
        Ok::<_, String>((control, sha256, file, store_path))
    }
    .await;
    let _ = std::fs::remove_file(&received);
    let (control, sha256, file, store_path) = result?;
    Ok(PreparedDeb {
        control,
        sha256,
        file,
        store_path,
        size,
    })
}

async fn install(job: &mut Job, fd: OwnedFd, url: &str) -> Result<String, String> {
    let config = job.d.config.clone();
    let PreparedDeb {
        control,
        sha256,
        file,
        store_path,
        size,
    } = prepare_deb(job, fd).await?;
    let id = control.package.clone();
    let label = if control.summary.is_empty() {
        id.clone()
    } else {
        format!("{} ({})", control.summary, id)
    };

    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    // A mode the user chose for this app is kept (an update, P5f F4).
    let chosen = list.deb(&id).filter(|d| d.mode_chosen).map(|d| d.mode);
    let old_root = std::fs::read_link(config.gcroots.join(&id))
        .ok()
        .map(|p| p.to_string_lossy().to_string());
    set_root(&config, &id, Some(&store_path)).await?;
    let mut app = DebApp {
        id: id.clone(),
        version: control.version.clone(),
        maintainer: control.maintainer.clone(),
        summary: control.summary.clone(),
        file,
        sha256,
        size,
        url: (!url.is_empty()).then(|| url.to_string()),
        depends: control.depends.clone(),
        mode: chosen.unwrap_or(Mode::Patch),
        mode_chosen: chosen.is_some(),
        // Gimbal's own Update of a bridged app (M30's fallback) keeps who
        // normally updates it.
        updated_by: list.deb(&id).and_then(|d| d.updated_by.clone()),
    };
    list.upsert(app.clone());
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        crate::pinned::mark_version(&config, &id, &control.version);
        return Ok(match chosen {
            Some(Mode::Fhs) => format!(
                "Installed {label}, version {}, in compatibility mode, as you chose.",
                control.version
            ),
            _ => format!("Installed {label}, version {}.", control.version),
        });
    }
    // Compatibility mode can't help when the build stopped before anything
    // was built (a package Nix refused, a failed check).
    if chosen.is_some() || job.blocker().is_some() {
        write_apps(&config, old_text.as_deref())?;
        set_root(&config, &id, old_root.as_deref()).await?;
        return Err(format!(
            "Couldn't install {label}. Nothing was changed. The build log is under Details."
        ));
    }
    job.log("The patched build failed. Trying again in compatibility mode (FHS environment).");
    app.mode = Mode::Fhs;
    list.upsert(app);
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        return Ok(format!(
            "Installed {label}, version {}, in compatibility mode.",
            control.version
        ));
    }
    write_apps(&config, old_text.as_deref())?;
    set_root(&config, &id, old_root.as_deref()).await?;
    Err(format!(
        "Couldn't install {label}. Nothing was changed. The build log is under Details."
    ))
}

/// Only `https://` links, and nothing that could break the JSON or a log.
pub(crate) fn clean_url(url: &str) -> Option<String> {
    (url.starts_with("https://")
        && url.len() < 2048
        && !url.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then(|| url.to_string())
}

/// An AppImage received, checked and added to the store, not yet in
/// `apps.json` (shared by `InstallAppImage` and `InstallMany`).
pub(crate) struct PreparedAppImage {
    pub meta: gm_core::appimage::Meta,
    pub sha256: String,
    pub file: String,
    pub store_path: String,
    pub update_info: Option<String>,
    pub size: u64,
}

pub(crate) async fn prepare_appimage(
    job: &mut Job,
    fd: OwnedFd,
    file_name: &str,
) -> Result<PreparedAppImage, String> {
    use gm_core::appimage;
    let config = job.d.config.clone();
    job.progress(0.02, "Reading the AppImage");
    let incoming = config.state_dir.join("incoming");
    std::fs::create_dir_all(&incoming).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&incoming, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&config.gcroots).map_err(|e| e.to_string())?;
    let received = incoming.join(format!("job-{}.AppImage", job.id));
    let scratch = incoming.join(format!("job-{}.d", job.id));
    let size = receive(fd, received.clone()).await?;
    let received_s = received.to_string_lossy().to_string();

    // gimbald reads the file again itself and never trusts the preview.
    let result = async {
        let r = received.clone();
        let (offset, runtime, image) = gio::spawn_blocking(move || appimage::read_runtime(&r))
            .await
            .map_err(|_| "reading the file failed".to_string())??;
        appimage::check_image(&image)?;
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir(&scratch).map_err(|e| e.to_string())?;
        let dest = scratch.join("root");
        let args = appimage::unsquashfs_args(offset, &dest.to_string_lossy(), &received_s);
        let mut argv: Vec<&str> = vec![&config.unsquashfs];
        argv.extend(args.iter().map(String::as_str));
        run::checked(&argv)
            .await
            .map_err(|_| "Gimbal couldn't read this AppImage.".to_string())?;
        // Only a plain file name, and only for the version.
        let file_name: String = file_name
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(255)
            .collect();
        let (_, meta) = appimage::read_extracted(&dest, &file_name)?;
        // Refuse a clash before anything is added to the store.
        if let Some(clash) =
            Apps::parse(read_apps(&config)?.as_deref())?.appimage_id_clash(&meta.id, &meta.name)
        {
            return Err(clash);
        }
        let sum = run::checked(&["sha256sum", &received_s]).await?;
        let sha256 = sum
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string();
        let file = appimage::store_file_name(&meta.id, &meta.version);
        let named = incoming.join(&file);
        std::fs::rename(&received, &named).map_err(|e| e.to_string())?;
        job.log(&format!(
            "{} {} ({}) from {} ({} bytes, sha256 {sha256})",
            meta.name, meta.version, meta.id, meta.publisher, size
        ));
        job.progress(0.1, "Adding the AppImage to the system");
        let added = run::checked(&[
            &config.nix_store,
            "--add-fixed",
            "sha256",
            &named.to_string_lossy(),
        ])
        .await;
        let _ = std::fs::remove_file(&named);
        let store_path = added?.lines().last().unwrap_or_default().trim().to_string();
        Ok::<_, String>((
            meta,
            sha256,
            file,
            store_path,
            appimage::update_info(&runtime),
        ))
    }
    .await;
    let _ = std::fs::remove_file(&received);
    let _ = std::fs::remove_dir_all(&scratch);
    let (meta, sha256, file, store_path, update_info) = result?;
    Ok(PreparedAppImage {
        meta,
        sha256,
        file,
        store_path,
        update_info,
        size,
    })
}

async fn install_appimage(
    job: &mut Job,
    fd: OwnedFd,
    url: &str,
    file_name: &str,
) -> Result<String, String> {
    let config = job.d.config.clone();
    let PreparedAppImage {
        meta,
        sha256,
        file,
        store_path,
        update_info,
        size,
    } = prepare_appimage(job, fd, file_name).await?;
    let id = meta.id.clone();

    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    if let Some(clash) = list.appimage_id_clash(&id, &meta.name) {
        return Err(clash);
    }
    let old_root = std::fs::read_link(config.gcroots.join(&id))
        .ok()
        .map(|p| p.to_string_lossy().to_string());
    set_root(&config, &id, Some(&store_path)).await?;
    list.upsert_appimage(AppImageApp {
        id: id.clone(),
        name: meta.name.clone(),
        version: meta.version.clone(),
        publisher: meta.publisher.clone(),
        summary: meta.summary.clone(),
        file,
        sha256,
        size,
        url: clean_url(url),
        update_info,
    });
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        crate::pinned::mark_version(&config, &id, &meta.version);
        return Ok(format!(
            "Installed {}, version {}.",
            meta.name, meta.version
        ));
    }
    write_apps(&config, old_text.as_deref())?;
    set_root(&config, &id, old_root.as_deref()).await?;
    Err(format!(
        "Couldn't install {}. Nothing was changed. The build log is under Details.",
        meta.name
    ))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TarFields {
    id: String,
    name: String,
    version: String,
    publisher: String,
    #[serde(default)]
    summary: String,
    format: String,
    program: String,
    #[serde(default)]
    menu: Option<gm_core::apps::TarMenu>,
}

fn bad_text(s: &str, max: usize) -> bool {
    s.len() > max || s.chars().any(char::is_control)
}

fn validate_tar_fields(fields: &str) -> Result<TarFields, String> {
    if fields.len() > 16 * 1024 {
        return Err("The tar app description is too large.".into());
    }
    let f: TarFields =
        serde_json::from_str(fields).map_err(|_| "Invalid tar app fields.".to_string())?;
    if !gm_core::rooms::id_ok(&f.id) || f.id.len() > 100 {
        return Err(format!("“{}” isn't a valid app id.", f.id));
    }
    if f.name.trim().is_empty() || bad_text(&f.name, 120) {
        return Err("Invalid app name.".into());
    }
    if f.version.trim().is_empty() || bad_text(&f.version, 80) {
        return Err("Invalid app version.".into());
    }
    if bad_text(&f.publisher, 200) {
        return Err("Invalid publisher name.".into());
    }
    if bad_text(&f.summary, 400) {
        return Err("Invalid summary.".into());
    }
    if !gm_core::tarapp::rel_path_ok(&f.program) {
        return Err("Invalid program path inside the archive.".into());
    }
    if !matches!(
        f.format.as_str(),
        "tar" | "tar.gz" | "tar.xz" | "tar.bz2" | "tar.zst"
    ) {
        return Err("Unsupported archive format.".into());
    }
    if let Some(m) = &f.menu {
        if bad_text(&m.name, 120) {
            return Err("Invalid menu entry name.".into());
        }
        if !m.desktop_name.is_empty()
            && gm_core::tarapp::safe_desktop_name(&m.desktop_name).as_deref()
                != Some(m.desktop_name.as_str())
        {
            return Err("Invalid desktop entry file name.".into());
        }
        if !m.desktop.is_empty() && !gm_core::tarapp::rel_path_ok(&m.desktop) {
            return Err("Invalid desktop file path inside the archive.".into());
        }
        if !m.icon.is_empty() && !gm_core::tarapp::rel_path_ok(&m.icon) {
            return Err("Invalid icon path inside the archive.".into());
        }
        if !m.icon_asar.is_empty()
            && (m.icon.is_empty() || !gm_core::tarapp::rel_path_ok(&m.icon_asar))
        {
            return Err("Invalid ASAR icon path inside the archive.".into());
        }
    }
    Ok(f)
}

/// M52 T4: gimbald never opens the tar archive or runs a decompressor as
/// root. It validates the fields, copies and hashes the file, stores it, and
/// lets the Nix build unpack it inside its sandbox.
async fn install_tar(
    job: &mut Job,
    fd: OwnedFd,
    url: &str,
    fields_json: &str,
) -> Result<String, String> {
    let config = job.d.config.clone();
    let f = validate_tar_fields(fields_json)?;
    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    if let Some(clash) = list.tar_id_clash(&f.id, &f.name) {
        return Err(clash);
    }

    let incoming = config.state_dir.join("incoming");
    std::fs::create_dir_all(&incoming).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&incoming, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    let received = incoming.join(format!("tar-job-{}", job.id()));
    job.progress(0.05, "Reading the archive");
    let size = receive(fd, received.clone()).await?;
    if size > gm_core::tarapp::MAX_ARCHIVE_SIZE {
        let _ = std::fs::remove_file(&received);
        return Err(gm_core::tarapp::ERR_TOO_BIG.into());
    }

    let result = async {
        let received_s = received.to_string_lossy().to_string();
        let sum = run::checked(&["sha256sum", &received_s]).await?;
        let sha256 = sum
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string();
        let fmt = match f.format.as_str() {
            "tar" => gm_core::tarapp::TarFormat::Tar,
            "tar.gz" => gm_core::tarapp::TarFormat::TarGz,
            "tar.xz" => gm_core::tarapp::TarFormat::TarXz,
            "tar.bz2" => gm_core::tarapp::TarFormat::TarBz2,
            _ => gm_core::tarapp::TarFormat::TarZst,
        };
        let file = gm_core::tarapp::store_file_name(&f.id, &f.version, fmt);
        let named = incoming.join(&file);
        std::fs::rename(&received, &named).map_err(|e| e.to_string())?;
        job.log(&format!(
            "{} {} ({}) from {} ({} bytes, sha256 {sha256})",
            f.name, f.version, f.id, f.publisher, size
        ));
        job.progress(0.1, "Adding the archive to the system");
        let added = run::checked(&[
            &config.nix_store,
            "--add-fixed",
            "sha256",
            &named.to_string_lossy(),
        ])
        .await;
        let _ = std::fs::remove_file(&named);
        let store_path = added?.lines().last().unwrap_or_default().trim().to_string();
        Ok::<_, String>((sha256, file, store_path))
    }
    .await;
    let _ = std::fs::remove_file(&received);
    let (sha256, file, store_path) = result?;

    let old_root = std::fs::read_link(config.gcroots.join(&f.id))
        .ok()
        .map(|p| p.to_string_lossy().to_string());
    set_root(&config, &f.id, Some(&store_path)).await?;
    let mut app = gm_core::apps::TarApp {
        id: f.id.clone(),
        name: f.name.clone(),
        version: f.version.clone(),
        publisher: f.publisher.clone(),
        summary: f.summary.clone(),
        file,
        sha256,
        size,
        url: clean_url(url),
        mode: Mode::Patch,
        program: f.program.clone(),
        menu: f.menu.clone(),
    };
    list.upsert_tar(app.clone());
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        crate::pinned::mark_version(&config, &f.id, &f.version);
        return Ok(format!("Installed {}, version {}.", f.name, f.version));
    }
    if job.blocker().is_some() {
        write_apps(&config, old_text.as_deref())?;
        set_root(&config, &f.id, old_root.as_deref()).await?;
        return Err(format!(
            "Couldn't install {}. Nothing was changed. The build log is under Details.",
            f.name
        ));
    }
    job.log("The patched build failed. Trying again in compatibility mode (FHS environment).");
    app.mode = Mode::Fhs;
    list.upsert_tar(app);
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        crate::pinned::mark_version(&config, &f.id, &f.version);
        return Ok(format!(
            "Installed {}, version {}, in compatibility mode.",
            f.name, f.version
        ));
    }
    write_apps(&config, old_text.as_deref())?;
    set_root(&config, &f.id, old_root.as_deref()).await?;
    Err(format!(
        "Couldn't install {}. Nothing was changed. The build log is under Details.",
        f.name
    ))
}

/// The NixOS app for `attr`, if gimbald may install it (shared by
/// `InstallNixpkgs` and `InstallMany`).
pub(crate) fn nix_app(
    config: &Config,
    attr: &str,
    instead_of: &str,
    channel: Channel,
) -> Result<NixApp, String> {
    // Only what gimbal-nix lists: the hand lists' apps (the index), or since
    // P5b's F14 a top-level package from the system's own package list.
    // Never an attribute the caller made up, and never one that needs
    // system setup through its NixOS module.
    let index =
        gm_core::nixindex::Index::parse(std::fs::read_to_string(&config.nix_index).ok().as_deref());
    let list = gm_core::packages::PackageList::parse(
        std::fs::read_to_string(&config.nix_packages)
            .ok()
            .as_deref(),
    );
    // M41: R never takes a track (D18); the version recorded is the one
    // the chosen track installs.
    let versions = gm_core::versions::versions_for(attr, false, &index, &list);
    let channel = versions.as_ref().map(|_| channel);
    let version_for = |stable: &str| match (&versions, channel) {
        (Some(v), Some(c)) => v.of(c).to_string(),
        _ => stable.to_string(),
    };
    let app = match index.by_attr(attr) {
        Some(entry) => NixApp {
            attr: entry.attr.clone(),
            name: entry.name.clone(),
            version: version_for(&entry.version),
            instead_of: instead_of.to_string(),
            channel,
            ..NixApp::default()
        },
        None if index
            .tars
            .values()
            .any(|t| !t.attr.is_empty() && t.attr == attr) =>
        {
            let entry = index
                .tars
                .values()
                .find(|t| !t.attr.is_empty() && t.attr == attr)
                .expect("checked above");
            NixApp {
                attr: entry.attr.clone(),
                name: entry.name.clone(),
                version: version_for(&entry.version),
                instead_of: instead_of.to_string(),
                channel,
                ..NixApp::default()
            }
        }
        None if index.needs_setup.iter().any(|a| a == attr) => {
            return Err(format!(
                "“{attr}” needs more setup than installing a package, so Gimbal can't install it this way yet."
            ));
        }
        None => {
            let Some(p) = gm_core::packages::top_level(attr)
                .then(|| list.get(attr))
                .flatten()
            else {
                return Err(format!(
                    "“{attr}” isn't one of the NixOS apps Gimbal offers."
                ));
            };
            NixApp {
                attr: p.attr.clone(),
                name: p.pname.clone(),
                version: version_for(&p.version),
                instead_of: instead_of.to_string(),
                unfree: p.unfree,
                pname: p.pname.clone(),
                channel,
            }
        }
    };
    Ok(app)
}

async fn install_nix(
    job: &mut Job,
    attr: &str,
    instead_of: &str,
    channel: Channel,
) -> Result<String, String> {
    let config = job.d.config.clone();
    let app = nix_app(&config, attr, instead_of, channel)?;
    job.log(&format!(
        "{} {} from nixpkgs ({}, {}){}{}",
        app.name,
        app.version,
        app.attr,
        gm_core::versions::word(app.track()),
        if app.unfree { ", not open source" } else { "" },
        if instead_of.is_empty() {
            String::new()
        } else {
            format!(", instead of {instead_of}")
        }
    ));
    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    let (name, version) = (app.name.clone(), app.version.clone());
    list.upsert_nix(app);
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        return Ok(format!("Installed {name}, version {version}, from NixOS."));
    }
    write_apps(&config, old_text.as_deref())?;
    Err(format!(
        "Couldn't install {name}. Nothing was changed. The build log is under Details."
    ))
}

async fn install_recipe(
    job: &mut Job,
    id: &str,
    instead_of: &str,
    user: &str,
    channel: Channel,
) -> Result<String, String> {
    let config = job.d.config.clone();
    // Only recipes gimbal-nix ships: never an id the caller made up.
    let index = Index::parse(std::fs::read_to_string(&config.nix_index).ok().as_deref());
    let Some(recipe) = index.recipes.get(id) else {
        return Err(format!("“{id}” isn't one of Gimbal's recipes."));
    };
    job.log(&format!(
        "Setting up {} for {user}: {}",
        recipe.name,
        recipe.changes.join("; ")
    ));
    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    if list
        .recipe(id)
        .is_some_and(|r| r.users.iter().any(|u| u == user))
    {
        return Ok(format!("{} is already set up for you.", recipe.name));
    }
    add_recipe(&mut list, &index, id, user, instead_of, channel);
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        return Ok(format!("Set up {}.", recipe.name));
    }
    write_apps(&config, old_text.as_deref())?;
    Err(format!(
        "Couldn't set up {}. Nothing was changed. The build log is under Details.",
        recipe.name
    ))
}

/// Turns a recipe on for `user` (shared by `InstallRecipe` and
/// `InstallMany`). A recipe whose module takes a package (M41) gets
/// `channel` when it's first set up; one already set up keeps its track,
/// which is the computer's, not each person's.
pub(crate) fn add_recipe(
    list: &mut Apps,
    index: &Index,
    id: &str,
    user: &str,
    instead_of: &str,
    channel: Channel,
) {
    let Some(recipe) = index.recipes.get(id) else {
        return;
    };
    let new = list.recipe(id).is_none();
    list.add_recipe_user(id, &recipe.name, user, instead_of);
    if new && !recipe.package.is_empty() {
        list.set_channel(id, channel);
    }
}

/// A `channel` argument: `latest` or `stable`; empty (an older client) is
/// stable.
fn channel_arg(v: &glib::Variant) -> Option<Channel> {
    match v.str().unwrap_or_default() {
        "" => Some(Channel::Stable),
        s => Channel::parse(s),
    }
}

/// `InstallFlake` (M49 C3): an app from a project's own flake. Every field
/// is checked; a newer commit of an installed one replaces it (its staged
/// update, if any, goes). The rebuild evaluates the flake at that commit
/// and only links in the package the caller already built.
async fn install_flake(job: &mut Job, entry: &str) -> Result<String, String> {
    let app: gm_core::apps::FlakeApp = serde_json::from_str(entry)
        .map_err(|_| "That isn't an app entry Gimbal takes.".to_string())?;
    if let Some(problem) = gm_core::flake::entry_problem(&app) {
        return Err(problem);
    }
    let config = job.d.config.clone();
    job.log(&format!(
        "{} from {} at commit {}, package {}{}",
        app.name,
        app.url,
        app.rev,
        app.attr,
        if app.r#ref.is_empty() {
            String::new()
        } else {
            format!(", branch {}", app.r#ref)
        }
    ));
    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    let (name, id) = (app.name.clone(), app.id.clone());
    let updated = list.upsert_flake(app).is_some();
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        crate::staged::drop_ids(&config, std::slice::from_ref(&id)).await;
        return Ok(if updated {
            format!("Updated {name}.")
        } else {
            format!("Installed {name} from its project's own recipe.")
        });
    }
    write_apps(&config, old_text.as_deref())?;
    Err(format!(
        "Couldn't install {name}. Nothing was changed. The build log is under Details."
    ))
}

async fn install_translated(job: &mut Job, app: TranslatedApp) -> Result<String, String> {
    let config = job.d.config.clone();
    // Only `command-<name>` ids, never one that could be a .deb's or an
    // attribute's; only Debian names gimbal-nix translates.
    let plain = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '+')
            })
    };
    if !app.id.starts_with("command-") || !plain(&app.id) {
        return Err("That isn't a name Gimbal gives install-command packages.".into());
    }
    let index = Index::parse(std::fs::read_to_string(&config.nix_index).ok().as_deref());
    let unknown: Vec<&str> = app
        .debs
        .iter()
        .filter(|d| !index.deb_packages.contains_key(d.as_str()))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "Gimbal doesn't know how to install these on Gimbal OS: {}.",
            unknown.join(", ")
        ));
    }
    // The assistant's picks: each one checked against the system's own
    // nixpkgs, never taken on trust.
    for attr in app.packages.iter().chain(&app.libraries) {
        check_attr(job, &config.nix, attr).await?;
    }
    let wanted: Vec<String> = app
        .debs
        .iter()
        .filter(|d| {
            index
                .deb_packages
                .get(d.as_str())
                .is_some_and(|k| k.kind != "base")
        })
        .cloned()
        .collect();
    if wanted.is_empty() && app.packages.is_empty() && app.libraries.is_empty() {
        return Ok("Gimbal OS already has everything those packages provide.".into());
    }
    for d in &wanted {
        let k = &index.deb_packages[d.as_str()];
        job.log(&format!(
            "{d} -> {}{}",
            k.provides.join(", "),
            if k.kind == "library" {
                " (for prebuilt programs, through nix-ld)"
            } else {
                ""
            }
        ));
    }
    let name = if app.name.trim().is_empty() {
        app.id.clone()
    } else {
        app.name.clone()
    };
    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    list.upsert_translated(TranslatedApp {
        id: app.id.clone(),
        name: name.clone(),
        instead_of: app.instead_of.clone(),
        debs: wanted,
        packages: app.packages.clone(),
        libraries: app.libraries.clone(),
    });
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        return Ok(format!("Installed the packages {name} needs."));
    }
    write_apps(&config, old_text.as_deref())?;
    Err(format!(
        "Couldn't install the packages {name} needs. Nothing was changed. The build log is under Details."
    ))
}

/// An attribute the assistant picked must exist in the system's nixpkgs, be
/// free software and not be marked broken.
async fn check_attr(job: &mut Job, nix: &str, attr: &str) -> Result<(), String> {
    if !gm_core::assistant::plain_attr(attr) {
        return Err(format!("“{attr}” isn't a package name Gimbal accepts."));
    }
    let installable = format!("nixpkgs#{attr}");
    let out = run::output(&[
        nix,
        "--extra-experimental-features",
        "nix-command flakes",
        "eval",
        "--json",
        &installable,
        "--apply",
        gm_core::assistant::CHECK_EXPR,
    ])
    .await?;
    let v: serde_json::Value = serde_json::from_str(&out.stdout).unwrap_or_default();
    if !out.ok || v.is_null() {
        return Err(format!("Gimbal OS's software has no package “{attr}”."));
    }
    if v.get("free").and_then(serde_json::Value::as_bool) != Some(true) {
        return Err(format!(
            "“{attr}” isn't free software, so Gimbal doesn't install it this way."
        ));
    }
    if v.get("broken").and_then(serde_json::Value::as_bool) != Some(false) {
        return Err(format!(
            "“{attr}” is marked broken in Gimbal OS's software."
        ));
    }
    job.log(&format!(
        "{attr} -> {} (checked)",
        v.get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(attr)
    ));
    Ok(())
}

async fn remove(job: &mut Job, id: &str, user: Option<&str>) -> Result<String, String> {
    let config = job.d.config.clone();
    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    let (label, is_deb) = if let Some(app) = list.remove(id) {
        job.log(&format!("Removing {} {}", app.id, app.version));
        (app.summary_or_id(), true)
    } else if let Some(app) = list.remove_appimage(id) {
        job.log(&format!("Removing the AppImage {} {}", app.id, app.version));
        // Its GC root goes after a good rebuild, as a .deb's does.
        (app.name, true)
    } else if let Some(app) = list.remove_tar(id) {
        job.log(&format!("Removing the tar app {} {}", app.id, app.version));
        (app.name, true)
    } else if let Some(app) = list.remove_nix(id) {
        job.log(&format!(
            "Removing {} ({}) from nixpkgs",
            app.name, app.attr
        ));
        (app.name, false)
    } else if let Some(f) = list.remove_flake(id) {
        job.log(&format!("Removing {} ({}#{})", f.name, f.url, f.attr));
        (f.name, false)
    } else if let Some(t) = list.remove_translated(id) {
        job.log(&format!(
            "Removing the packages for {}: {}",
            t.name,
            t.debs.join(", ")
        ));
        (format!("the packages for {}", t.name), false)
    } else if let Some(user) = user
        && let Some(recipe) = list.remove_recipe_user(id, user)
    {
        job.log(&format!("Taking {user} off the {} recipe", recipe.name));
        (recipe.name, false)
    } else if list.recipe(id).is_some() {
        return Err(format!("“{id}” isn't set up for your account."));
    } else {
        return Err(format!("“{id}” isn't installed."));
    };
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        crate::pinned::remove_entry(&config, id);
        if is_deb {
            set_root(&config, id, None).await?;
        }
        return Ok(format!("Removed {label}."));
    }
    write_apps(&config, old_text.as_deref())?;
    Err(format!(
        "Couldn't remove {label}. Nothing was changed. The build log is under Details."
    ))
}

/// "Try compatibility mode" / "Back to normal mode" (P5f, F4): only the
/// mode of an imported `.deb` changes, then the rebuild; it's put back if
/// the rebuild fails. Compatibility mode chosen by hand is kept through
/// updates (`modeChosen`); normal mode is the default again (an update tries
/// patch mode first, then compatibility mode if the build fails).
async fn set_deb_mode(job: &mut Job, id: &str, mode: &str) -> Result<String, String> {
    let (mode, chosen, words) = match mode {
        "fhs" => (Mode::Fhs, true, "compatibility mode"),
        "patch" => (Mode::Patch, false, "normal mode"),
        other => return Err(format!("“{other}” isn't a mode Gimbal knows.")),
    };
    let config = job.d.config.clone();
    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
    let Some(mut app) = list.deb(id).cloned() else {
        return Err(format!("“{id}” isn't an imported .deb."));
    };
    let label = app.summary_or_id();
    let same = app.mode == mode;
    app.mode = mode;
    app.mode_chosen = chosen;
    list.upsert(app);
    write_apps(&config, Some(&list.to_json()))?;
    if same {
        return Ok(format!("{label} already runs in {words}."));
    }
    job.log(&format!("Switching {label} to {words}"));
    if rebuild(job).await? {
        return Ok(format!("{label} now runs in {words}."));
    }
    write_apps(&config, old_text.as_deref())?;
    Err(format!(
        "Couldn't switch {label} to {words}. Nothing was changed. The build log is under Details."
    ))
}

async fn apply(job: &mut Job) -> Result<String, String> {
    if rebuild(job).await? {
        Ok("The system is up to date with its configuration.".into())
    } else {
        Err("The rebuild failed. The running system wasn't changed. The build log is under Details.".into())
    }
}

trait Label {
    fn summary_or_id(&self) -> String;
}

impl Label for DebApp {
    fn summary_or_id(&self) -> String {
        if self.summary.is_empty() {
            self.id.clone()
        } else {
            format!("{} ({})", self.summary, self.id)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn job_numbers_continue_after_the_highest_log() {
        let dir = std::env::temp_dir().join(format!("gimbald-jobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(super::next_job_number(&dir), 1, "no logs yet");
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        for name in [
            "job-1.log",
            "job-12.log",
            "job-3.log",
            "job-x.log",
            "notes.txt",
        ] {
            std::fs::write(dir.join("logs").join(name), "").unwrap();
        }
        assert_eq!(super::next_job_number(&dir), 13);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
