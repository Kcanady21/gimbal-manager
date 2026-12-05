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
//! - `InstallNixpkgs(s attr) -> u job`: the NixOS version of an app instead
//!   of its `.deb` (A10); only attributes in gimbal-nix's index;
//! - `InstallRecipe(s id, s instead_of) -> u job`: turns a verified recipe
//!   (gimbal-nix `recipes/`, P6c1) on for the calling user; only ids in the
//!   index;
//! - `InstallTranslated(s id, s name, s instead_of, as debs, as packages,
//!   as libraries) -> u job`: an install command's translated packages: by
//!   Debian name (P6c2, only names in the index's `debPackages`), and
//!   nixpkgs attributes the assistant picked (P6c3), each checked with `nix
//!   eval` against the system's nixpkgs: it must exist, be free software
//!   and not be marked broken;
//! - `Remove(s id) -> u job`: an imported `.deb` (by package name) or
//!   AppImage (by its desktop id), a
//!   nixpkgs app (by attribute), or a recipe (by id; the caller is taken
//!   off it, and it goes with its last user);
//! - `Apply() -> u job`: rebuild with no data change;
//! - signals `Progress(u job, d fraction, s stage)`, `Log(u job, s line)`,
//!   `Finished(u job, b ok, s message)`;
//! - property `Busy` (b).
//!
//! A method returns once polkit agreed and the job took the lock; the job
//! then runs and reports through the signals. Clients subscribe before
//! calling.

use std::cell::Cell;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gio::prelude::*;
use gm_core::apps::{self, AppImageApp, Apps, DebApp, Mode, NixApp, TranslatedApp};
use gm_core::deb;
use gm_core::nixindex::Index;

use crate::{Config, polkit, run};

pub const NAME: &str = "io.github.kcanady21.Gimbal1";
pub const PATH: &str = "/io/github/kcanady21/Gimbal1";
const ERROR_BUSY: &str = "io.github.kcanady21.Gimbal1.Error.Busy";
const ERROR_NOT_AUTHORIZED: &str = "io.github.kcanady21.Gimbal1.Error.NotAuthorized";
const ERROR_FAILED: &str = "io.github.kcanady21.Gimbal1.Error.Failed";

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
    <method name="InstallNixpkgs">
      <arg type="s" name="attr" direction="in"/>
      <arg type="s" name="instead_of" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="InstallRecipe">
      <arg type="s" name="id" direction="in"/>
      <arg type="s" name="instead_of" direction="in"/>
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
    <method name="Remove">
      <arg type="s" name="id" direction="in"/>
      <arg type="u" name="job" direction="out"/>
    </method>
    <method name="Apply">
      <arg type="u" name="job" direction="out"/>
    </method>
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
    <property name="Busy" type="b" access="read"/>
  </interface>
</node>
"#;

struct Daemon {
    config: Config,
    bus: gio::DBusConnection,
    busy: Cell<bool>,
    next_job: Cell<u32>,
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
    let daemon = Rc::new(Daemon {
        config,
        bus: bus.clone(),
        busy: Cell::new(false),
        next_job: Cell::new(1),
    });
    let d = daemon.clone();
    let d2 = daemon.clone();
    let _registration = bus
        .register_object(PATH, &interface)
        .method_call(move |_, sender, _, _, method, params, invocation| {
            let d = d.clone();
            let sender = sender.unwrap_or_default().to_string();
            let method = method.to_string();
            glib::spawn_future_local(async move {
                d.dispatch(&method, &params, invocation, &sender).await;
            });
        })
        .property(move |_, _, _, _, property| match property {
            "Busy" => d2.busy.get().to_variant(),
            _ => false.to_variant(),
        })
        .build()
        .map_err(|e| e.to_string())?;
    let main_loop = glib::MainLoop::new(None, false);
    let quit = main_loop.clone();
    let _owner = gio::bus_own_name_on_connection(
        &bus,
        NAME,
        gio::BusNameOwnerFlags::NONE,
        |_, _| {},
        move |_, name| {
            eprintln!("gimbald: lost the bus name {name}");
            quit.quit();
        },
    );
    main_loop.run();
    Ok(())
}

/// One running job: its id, its log file, and the signals it sends.
struct Job {
    d: Rc<Daemon>,
    id: u32,
    log: Option<File>,
    built: Cell<u32>,
}

impl Job {
    fn signal(&self, name: &str, args: glib::Variant) {
        let _ = self.d.bus.emit_signal(None, PATH, NAME, name, Some(&args));
    }

    fn progress(&self, fraction: f64, stage: &str) {
        self.signal("Progress", (self.id, fraction, stage).to_variant());
    }

    fn log(&mut self, line: &str) {
        if let Some(f) = self.log.as_mut() {
            let _ = writeln!(f, "{line}");
        }
        self.signal("Log", (self.id, line).to_variant());
    }
}

impl Daemon {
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
        if self.busy.get() {
            invocation.return_dbus_error(ERROR_BUSY, busy());
            return;
        }
        let action = if method == "Apply" {
            polkit::APPLY
        } else {
            polkit::MANAGE_APPS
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
        // started meanwhile.
        if self.busy.get() {
            invocation.return_dbus_error(ERROR_BUSY, busy());
            return;
        }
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
            "InstallNixpkgs" => Work::InstallNix(
                params.child_value(0).str().unwrap_or_default().to_string(),
                params.child_value(1).str().unwrap_or_default().to_string(),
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
                Work::InstallRecipe(
                    params.child_value(0).str().unwrap_or_default().to_string(),
                    params.child_value(1).str().unwrap_or_default().to_string(),
                    user,
                )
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
            "Apply" => Work::Apply,
            other => {
                invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.UnknownMethod",
                    &format!("no method {other}"),
                );
                return;
            }
        };
        let id = self.next_job.get();
        self.next_job.set(id + 1);
        self.set_busy(true);
        invocation.return_value(Some(&(id,).to_variant()));

        let log = open_log(&self.config.state_dir, id);
        let mut job = Job {
            d: self.clone(),
            id,
            log,
            built: Cell::new(0),
        };
        let result = match work {
            Work::Install(fd, url) => install(&mut job, fd, &url).await,
            Work::InstallAppImage(fd, url, name) => {
                install_appimage(&mut job, fd, &url, &name).await
            }
            Work::InstallNix(attr, instead_of) => install_nix(&mut job, &attr, &instead_of).await,
            Work::InstallRecipe(id, instead_of, user) => {
                install_recipe(&mut job, &id, &instead_of, &user).await
            }
            Work::InstallTranslated(app) => install_translated(&mut job, app).await,
            Work::Remove(app, user) => remove(&mut job, &app, user.as_deref()).await,
            Work::Apply => apply(&mut job).await,
        };
        let (ok, message) = match result {
            Ok(m) => (true, m),
            Err(m) => (false, m),
        };
        job.log(&message);
        job.progress(1.0, if ok { "Done" } else { "Failed" });
        job.signal("Finished", (id, ok, message.as_str()).to_variant());
        self.set_busy(false);
    }
}

enum Work {
    Install(OwnedFd, String),
    InstallAppImage(OwnedFd, String, String),
    InstallNix(String, String),
    InstallRecipe(String, String, String),
    InstallTranslated(TranslatedApp),
    Remove(String, Option<String>),
    Apply,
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
fn read_apps(config: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(apps_path(config)) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read apps.json: {e}")),
    }
}

/// Writes `apps.json` (or removes it for `None`) through a temporary file,
/// so a crash never leaves half a file.
fn write_apps(config: &Config, text: Option<&str>) -> Result<(), String> {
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

/// Runs the rebuild, streaming its output to the job's log.
async fn rebuild(job: &mut Job) -> Result<bool, String> {
    job.progress(0.2, "Building the system. This can take a while.");
    let argv: Vec<String> = job.d.config.rebuild.clone();
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let job_cell = std::cell::RefCell::new(job);
    run::streamed(&argv, |line| {
        let mut job = job_cell.borrow_mut();
        // Move the bar a little for every path built or fetched, slowing
        // down as it goes, since the total isn't known up front.
        if line.starts_with("building '") || line.starts_with("copying path") {
            let n = job.built.get() + 1;
            job.built.set(n);
            let fraction = 0.2 + 0.75 * (1.0 - 1.0 / (1.0 + f64::from(n) / 20.0));
            job.progress(fraction, "Building the system. This can take a while.");
        }
        job.log(line);
    })
    .await
}

/// Copies the passed `.deb` into gimbald's own folder (capped at MAX_DEB).
async fn receive(fd: OwnedFd, dest: PathBuf) -> Result<u64, String> {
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
async fn set_root(config: &Config, id: &str, target: Option<&str>) -> Result<(), String> {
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

async fn install(job: &mut Job, fd: OwnedFd, url: &str) -> Result<String, String> {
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
    let id = control.package.clone();
    let label = if control.summary.is_empty() {
        id.clone()
    } else {
        format!("{} ({})", control.summary, id)
    };

    let old_text = read_apps(&config)?;
    let mut list = Apps::parse(old_text.as_deref())?;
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
        mode: Mode::Patch,
    };
    list.upsert(app.clone());
    write_apps(&config, Some(&list.to_json()))?;
    if rebuild(job).await? {
        return Ok(format!("Installed {label}, version {}.", control.version));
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
fn clean_url(url: &str) -> Option<String> {
    (url.starts_with("https://")
        && url.len() < 2048
        && !url.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then(|| url.to_string())
}

async fn install_appimage(
    job: &mut Job,
    fd: OwnedFd,
    url: &str,
    file_name: &str,
) -> Result<String, String> {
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

async fn install_nix(job: &mut Job, attr: &str, instead_of: &str) -> Result<String, String> {
    let config = job.d.config.clone();
    // Only what gimbal-nix lists: the hand lists' apps (the index), or since
    // P5b's F14 a top-level package from the system's own package list.
    // Never an attribute the caller made up, and never one that needs
    // system setup through its NixOS module.
    let index =
        gm_core::nixindex::Index::parse(std::fs::read_to_string(&config.nix_index).ok().as_deref());
    let app = match index.by_attr(attr) {
        Some(entry) => NixApp {
            attr: entry.attr.clone(),
            name: entry.name.clone(),
            version: entry.version.clone(),
            instead_of: instead_of.to_string(),
            ..NixApp::default()
        },
        None if index.needs_setup.iter().any(|a| a == attr) => {
            return Err(format!(
                "“{attr}” needs more setup than installing a package, so Gimbal can't install it this way yet."
            ));
        }
        None => {
            let list = gm_core::packages::PackageList::parse(
                std::fs::read_to_string(&config.nix_packages)
                    .ok()
                    .as_deref(),
            );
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
                version: p.version.clone(),
                instead_of: instead_of.to_string(),
                unfree: p.unfree,
                pname: p.pname.clone(),
            }
        }
    };
    job.log(&format!(
        "{} {} from nixpkgs ({}){}{}",
        app.name,
        app.version,
        app.attr,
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
    list.add_recipe_user(id, &recipe.name, user, instead_of);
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
    } else if let Some(app) = list.remove_nix(id) {
        job.log(&format!(
            "Removing {} ({}) from nixpkgs",
            app.name, app.attr
        ));
        (app.name, false)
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
