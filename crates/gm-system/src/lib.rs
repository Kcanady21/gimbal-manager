// SPDX-License-Identifier: GPL-3.0-or-later
//! The client side of gimbald (gimbal-manager-prompts/SCOPE-APPS.md, P1):
//! install a `.deb`, remove an app, rebuild, and follow the job's progress.
//! Gimbal Manager's Apps tab and the `gm-apps` example use it. No GTK.
#![forbid(unsafe_code)]

pub mod about;
pub mod accessibility;
pub mod appearance;
pub mod appimage;
pub mod appimage_update;
pub mod aptbridge;
pub mod assistant;
pub mod auto_update;
pub mod bluetooth;
pub mod deb_update;
pub mod defaults;
pub mod desktop;
pub mod displays;
pub mod exit_nodes;
pub mod export;
pub mod firmware;
pub mod flake;
pub mod flatpak;
pub mod graphics;
pub mod keyboard;
pub mod local_ai;
pub mod maya;
pub mod netrec;
pub mod opened;
pub mod other_apps;
pub mod ownupdate;
pub mod pointer;
pub mod power;
pub mod printers;
pub mod privacy;
pub mod project_folder;
pub mod restore;
pub mod room;
pub mod room_wayland;
pub mod sandbox;
pub mod screened;
pub mod screenshots;
pub mod sharing;
pub mod sound;
pub mod startup;
pub mod storage;
pub mod tailscale;
pub mod tarapp;
pub mod terminal;
pub mod theming;
pub mod timedate;
pub mod trial;
pub mod udisks;
pub mod users;
pub mod versions;

pub use appimage::{AppImagePreview, inspect_appimage, is_appimage};
pub use tarapp::{TarPreview, inspect_tar, inspect_tar_cancel, inspect_tar_from, is_tar};

use std::path::{Path, PathBuf};

use gio::prelude::*;

pub const NAME: &str = "io.github.kcanady21.Gimbal1";
pub const PATH: &str = "/io/github/kcanady21/Gimbal1";

/// What a running job reports.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Progress(f64, String),
    Log(String),
}

/// How a job ended. `message` is plain words for the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub ok: bool,
    pub message: String,
}

/// `SetPinned`'s reply (M45 F3): how the job ended and the apps it couldn't
/// pin or unpin, with why in plain words.
#[derive(Debug, Clone, PartialEq)]
pub struct PinnedReply {
    pub outcome: Outcome,
    pub failed: Vec<(String, String)>,
}

/// What any gimbald job says, for a window that didn't start it (M46).
#[derive(Debug, Clone, PartialEq)]
pub enum JobSignal {
    /// The job is running: its `Progress` or `Log`.
    Running(u32),
    /// The job ended.
    Finished(u32),
    /// gimbald went away (it never exits mid-job on its own), so no job runs.
    Gone,
}

/// A connection to gimbald.
pub struct Client {
    bus: gio::DBusConnection,
}

/// "GDBus.Error:io.github...Error.Busy: Gimbal is already…" -> the message.
fn plain(e: &glib::Error) -> String {
    let text = e.message();
    match text.strip_prefix("GDBus.Error:") {
        Some(rest) => rest
            .split_once(": ")
            .map_or(rest, |(_, msg)| msg)
            .to_string(),
        None => text.to_string(),
    }
}

impl Client {
    /// gimbald on the system bus.
    pub async fn system() -> Result<Client, String> {
        let bus = gio::bus_get_future(gio::BusType::System)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Client { bus })
    }

    /// A gimbald on another bus (the tests' private one).
    pub fn on(bus: gio::DBusConnection) -> Client {
        Client { bus }
    }

    /// Follows every job's signals, whoever started it: the terminal's
    /// `gimbal install`, the weekly run, another window (M46). gimbald sends
    /// them to no one in particular, so every client sees them. Nothing is
    /// called on gimbald, so it isn't started. The watch lasts as long as
    /// the subscriptions returned.
    pub fn watch_jobs(&self, on: impl Fn(JobSignal) + 'static) -> Vec<gio::SignalSubscription> {
        let on = std::rc::Rc::new(on);
        let jobs = on.clone();
        let signals = self.bus.subscribe_to_signal(
            Some(NAME),
            Some(NAME),
            None,
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let job = signal.parameters.child_value(0).get::<u32>();
                match (signal.signal_name, job) {
                    ("Progress" | "Log", Some(id)) => jobs(JobSignal::Running(id)),
                    ("Finished", Some(id)) => jobs(JobSignal::Finished(id)),
                    _ => {}
                }
            },
        );
        let owner = self.bus.subscribe_to_signal(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(NAME),
            gio::DBusSignalFlags::NONE,
            move |signal| {
                if let Some((_, _, new)) = signal.parameters.get::<(String, String, String)>()
                    && new.is_empty()
                {
                    on(JobSignal::Gone);
                }
            },
        );
        vec![signals, owner]
    }

    /// Whether a job is running now. Asking starts gimbald when it isn't
    /// running (D-Bus activation), so don't poll this from a UI.
    pub async fn busy(&self) -> Result<bool, String> {
        let reply = self
            .bus
            .call_future(
                Some(NAME),
                PATH,
                "org.freedesktop.DBus.Properties",
                "Get",
                Some(&(NAME, "Busy").to_variant()),
                Some(glib::VariantTy::new("(v)").expect("type")),
                gio::DBusCallFlags::NONE,
                10_000,
            )
            .await
            .map_err(|e| plain(&e))?;
        Ok(reply
            .child_value(0)
            .as_variant()
            .and_then(|v| v.get::<bool>())
            .unwrap_or(false))
    }

    /// Installs (or updates) the `.deb` at `path`. `url` is where it was
    /// downloaded from, or empty.
    pub async fn install_deb(
        &self,
        path: &Path,
        url: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("Couldn't open the file: {e}"))?;
        let args = (glib::variant::Handle(0), url).to_variant();
        self.job("InstallDeb", Some(args), &[&file], on).await
    }

    /// Installs (or updates) the AppImage at `path` (P5a). `url` is where it
    /// was downloaded from, or empty.
    pub async fn install_appimage(
        &self,
        path: &Path,
        url: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("Couldn't open the file: {e}"))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let args = (glib::variant::Handle(0), url, name).to_variant();
        self.job("InstallAppImage", Some(args), &[&file], on).await
    }

    /// Installs (or replaces) the tar archive at `path` (M52). `fields_json`
    /// holds the checked preview metadata; gimbald never opens the archive.
    pub async fn install_tar(
        &self,
        path: &Path,
        url: &str,
        fields_json: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("Couldn't open the file: {e}"))?;
        let args = (glib::variant::Handle(0), url, fields_json).to_variant();
        self.job("InstallTar", Some(args), &[&file], on).await
    }

    /// The welcome's starter apps in one rebuild (M29): `packages` as
    /// (`nix` | `recipe`, id, `latest` | `stable`, M41), `files` as (path, `deb` | `appimage`, the
    /// https link it came from). gimbald checks each one as it would on its
    /// own and names any that couldn't go in. `updated_by` is the apt
    /// bridge's app (M30) or empty.
    pub async fn install_many(
        &self,
        packages: &[(String, String, String)],
        files: &[(PathBuf, String, String)],
        updated_by: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let mut opened = Vec::new();
        let mut entries = Vec::new();
        for (i, (path, kind, url)) in files.iter().enumerate() {
            opened.push(
                std::fs::File::open(path).map_err(|e| format!("Couldn't open the file: {e}"))?,
            );
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            entries.push((
                glib::variant::Handle(i as i32),
                kind.clone(),
                url.clone(),
                name,
            ));
        }
        let refs: Vec<&std::fs::File> = opened.iter().collect();
        let args = (packages.to_vec(), entries, updated_by).to_variant();
        self.job("InstallMany", Some(args), &refs, on).await
    }

    /// Hands `.deb` and AppImage updates to gimbald for the next Gimbal OS
    /// update (M40 Part C): each file as (path, `deb` | `appimage`, url),
    /// passed as a file descriptor. gimbald checks each one again, adds it
    /// to the store and keeps it for the nightly prepare; nothing installs.
    pub async fn stage_updates(
        &self,
        files: &[(PathBuf, String, String)],
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let mut opened = Vec::new();
        let mut entries = Vec::new();
        for (i, (path, kind, url)) in files.iter().enumerate() {
            opened.push(
                std::fs::File::open(path).map_err(|e| format!("Couldn't open the file: {e}"))?,
            );
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            entries.push((
                glib::variant::Handle(i as i32),
                kind.clone(),
                url.clone(),
                name,
            ));
        }
        let refs: Vec<&std::fs::File> = opened.iter().collect();
        let args = (entries,).to_variant();
        self.job("StageUpdates", Some(args), &refs, on).await
    }

    /// Installs the NixOS version of an app (an attribute from the index)
    /// instead of the `.deb` named `instead_of` (A10), most up to date or
    /// stable (M41).
    pub async fn install_nixpkgs(
        &self,
        attr: &str,
        instead_of: &str,
        channel: gm_core::apps::Channel,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job(
            "InstallNixpkgs",
            Some((attr, instead_of, channel.as_str()).to_variant()),
            &[],
            on,
        )
        .await
    }

    /// Turns a verified recipe (P6c1) on for the calling account; a recipe
    /// with a package takes `channel` when it's first set up (M41).
    pub async fn install_recipe(
        &self,
        id: &str,
        instead_of: &str,
        channel: gm_core::apps::Channel,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job(
            "InstallRecipe",
            Some((id, instead_of, channel.as_str()).to_variant()),
            &[],
            on,
        )
        .await
    }

    /// M45: pins or unpins Library apps in `apps-pinned.json`; nothing is
    /// rebuilt and no password is asked for (the wheel rule).
    pub async fn set_pinned(
        &self,
        apps: &[(String, bool)],
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let list = pin_actions(apps);
        self.job("SetPinned", Some((list,).to_variant()), &[], on)
            .await
    }

    /// M45 F3: the same, with the full reply: each app that couldn't be
    /// pinned or unpinned and why.
    pub async fn set_pinned_report(
        &self,
        apps: &[(String, bool)],
        on: impl FnMut(Event),
    ) -> Result<PinnedReply, String> {
        let list = pin_actions(apps);
        self.set_pinned_actions(&list, on).await
    }

    /// M45 F2/F3: `SetPinned` with explicit actions: `pin`, `unpin`,
    /// `mask-flatpak` or `unmask-flatpak` (system Flatpaks).
    pub async fn set_pinned_actions(
        &self,
        actions: &[(String, String)],
        on: impl FnMut(Event),
    ) -> Result<PinnedReply, String> {
        let (outcome, failed) = self
            .job_full("SetPinned", Some((actions.to_vec(),).to_variant()), &[], on)
            .await?;
        Ok(PinnedReply { outcome, failed })
    }

    /// M51 A4: changes who has which room, and what an app may reach.
    pub async fn set_rooms(
        &self,
        changes: &[gm_core::rooms::Change],
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let json = serde_json::to_string(changes).map_err(|e| e.to_string())?;
        self.job("SetRooms", Some((json,).to_variant()), &[], on)
            .await
    }

    /// M45 (R4/B5): updates one pinned NixOS app, recipe or install
    /// command to a newer package set, rebuilds and switches, and keeps it
    /// pinned there.
    pub async fn update_pinned(
        &self,
        id: &str,
        rev: &str,
        nar_hash: &str,
        version: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job(
            "UpdatePinned",
            Some((id, rev, nar_hash, version).to_variant()),
            &[],
            on,
        )
        .await
    }

    /// M41: installed apps' version tracks, by id; `apply` rebuilds now,
    /// otherwise the next Gimbal OS update installs them.
    pub async fn set_channels(
        &self,
        apps: &[(String, gm_core::apps::Channel)],
        apply: bool,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let list: Vec<(String, String)> = apps
            .iter()
            .map(|(id, c)| (id.clone(), c.as_str().to_string()))
            .collect();
        self.job("SetChannels", Some((list, apply).to_variant()), &[], on)
            .await
    }

    /// Installs an install command's translated packages: Debian names
    /// (P6c2) and nixpkgs attributes the assistant picked (P6c3), which
    /// gimbald checks.
    pub async fn install_translated(
        &self,
        app: &gm_core::apps::TranslatedApp,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let args = (
            app.id.as_str(),
            app.name.as_str(),
            app.instead_of.as_str(),
            app.debs.clone(),
            app.packages.clone(),
            app.libraries.clone(),
        )
            .to_variant();
        self.job("InstallTranslated", Some(args), &[], on).await
    }

    /// M49: an app from a project's own flake (its `apps.json` entry).
    pub async fn install_flake(
        &self,
        app: &gm_core::apps::FlakeApp,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let entry = serde_json::to_string(app).map_err(|e| e.to_string())?;
        self.job(
            "InstallFlake",
            Some((entry.as_str(),).to_variant()),
            &[],
            on,
        )
        .await
    }

    /// M49 D2: flake apps' newer commits for the next Gimbal OS update.
    pub async fn stage_flakes(
        &self,
        apps: &[gm_core::apps::FlakeApp],
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let entries = serde_json::to_string(apps).map_err(|e| e.to_string())?;
        self.job(
            "StageFlakes",
            Some((entries.as_str(),).to_variant()),
            &[],
            on,
        )
        .await
    }

    pub async fn remove(&self, id: &str, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("Remove", Some((id,).to_variant()), &[], on).await
    }

    /// An imported `.deb`'s mode: `"fhs"` (compatibility) or `"patch"`
    /// (P5f, F4).
    pub async fn set_deb_mode(
        &self,
        id: &str,
        mode: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job("SetDebMode", Some((id, mode).to_variant()), &[], on)
            .await
    }

    pub async fn apply(&self, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("Apply", None, &[], on).await
    }

    /// Updates Gimbal OS (P5e). `keep_kernel` keeps the running kernel when
    /// the update would otherwise have to compile a new one.
    pub async fn update(
        &self,
        keep_kernel: bool,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job("Update", Some((keep_kernel,).to_variant()), &[], on)
            .await
    }

    /// Builds the next Gimbal OS ahead of time, without switching (P5e).
    pub async fn prepare(&self, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("Prepare", None, &[], on).await
    }

    /// Goes back to an earlier system generation (H1, H3): a new generation
    /// with its system, and its recorded files put back.
    pub async fn go_back(&self, generation: u32, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("GoBack", Some((generation,).to_variant()), &[], on)
            .await
    }

    /// Marks a system as known good, or takes the mark off (M55). `instead`
    /// is the mark that gives way when there are three already.
    pub async fn set_known_good(
        &self,
        generation: u32,
        good: bool,
        instead: Option<u32>,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let args = (generation, good, instead.unwrap_or(0)).to_variant();
        self.job("SetKnownGood", Some(args), &[], on).await
    }

    /// Turns D2's history on or off (H8); off keeps what was saved.
    pub async fn set_history(
        &self,
        on: bool,
        events: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job("SetHistory", Some((on,).to_variant()), &[], events)
            .await
    }

    /// Mounts a drive at start (M3): tried first, then `drives.json` and a
    /// rebuild. `password` is for an encrypted drive (empty otherwise); it
    /// travels only inside this call.
    pub async fn add_drive(
        &self,
        uuid: &str,
        mount_point: &str,
        read_only: bool,
        password: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job(
            "AddDrive",
            Some((uuid, mount_point, read_only, password).to_variant()),
            &[],
            on,
        )
        .await
    }

    /// Stops mounting a drive at start (M3).
    pub async fn remove_drive(&self, uuid: &str, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("RemoveDrive", Some((uuid,).to_variant()), &[], on)
            .await
    }

    /// The main keyboard layout (M6): checked by gimbald against the
    /// layout list, then `keyboard.json` and a rebuild.
    pub async fn set_keyboard(
        &self,
        layout: &str,
        variant: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job("SetKeyboard", Some((layout, variant).to_variant()), &[], on)
            .await
    }

    /// What the lid, the power button and a long sleep do (M9 PW2): the
    /// JSON is checked by gimbald, then `power.json` and a rebuild.
    pub async fn set_power(&self, json: &str, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("SetPower", Some((json,).to_variant()), &[], on)
            .await
    }

    /// The automatic time zone, the language and formats, the computer's
    /// name (M12 LT2): `computer.json`, a rebuild.
    pub async fn set_computer(&self, json: &str, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("SetComputer", Some((json,).to_variant()), &[], on)
            .await
    }

    /// Remote login, shared folders and remote desktop (M21 SR3):
    /// GameMode, the Steam overlay, GE-Proton, Gamescope (M28 GG4).
    pub async fn set_gaming(&self, json: &str, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("SetGaming", Some((json,).to_variant()), &[], on)
            .await
    }

    /// The person's firewall openings, `firewall.json` (M26 FW3).
    pub async fn set_firewall(&self, json: &str, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("SetFirewall", Some((json,).to_variant()), &[], on)
            .await
    }

    /// AI8's local-pages switch (decision 6). gimbald asks polkit's
    /// `auth_admin` every time, then writes the root-owned
    /// `/etc/gimbal/ai-tools.json`; no rebuild.
    pub async fn set_ai_local_pages(
        &self,
        on: bool,
        events: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job("SetAiLocalPages", Some((on,).to_variant()), &[], events)
            .await
    }

    /// AI8b: run one exact added-tool pin without the sandbox. gimbald asks
    /// polkit's `auth_admin` every time and writes the root-owned list.
    pub async fn set_ai_unsandboxed(
        &self,
        id: &str,
        pin: &str,
        on: bool,
        events: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job(
            "SetAiUnsandboxed",
            Some((id, pin, on).to_variant()),
            &[],
            events,
        )
        .await
    }

    /// `sharing.json`, a rebuild.
    pub async fn set_sharing(&self, json: &str, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("SetSharing", Some((json,).to_variant()), &[], on)
            .await
    }

    /// Your sharing password (M21 SR5), sent through a pipe: never a file,
    /// argv or a log.
    pub async fn set_sharing_password(
        &self,
        password: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        use std::io::Write;
        let (reader, mut writer) =
            std::io::pipe().map_err(|e| format!("couldn't pass the password: {e}"))?;
        writer
            .write_all(password.as_bytes())
            .map_err(|e| format!("couldn't pass the password: {e}"))?;
        drop(writer);
        let file = std::fs::File::from(std::os::fd::OwnedFd::from(reader));
        let args = (glib::variant::Handle(0),).to_variant();
        self.job("SetSharingPassword", Some(args), &[&file], on)
            .await
    }

    /// People, your name and automatic login (M11 UA2). `passwords` are
    /// `username:password` lines, sent through a pipe: never a file, argv
    /// or the JSON.
    pub async fn set_users(
        &self,
        json: &str,
        passwords: &str,
        delete_homes: &[String],
        expire: &[String],
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        use std::io::Write;
        let (reader, mut writer) =
            std::io::pipe().map_err(|e| format!("couldn't pass the passwords: {e}"))?;
        writer
            .write_all(passwords.as_bytes())
            .map_err(|e| format!("couldn't pass the passwords: {e}"))?;
        drop(writer);
        let file = std::fs::File::from(std::os::fd::OwnedFd::from(reader));
        let args = (
            json,
            glib::variant::Handle(0),
            delete_homes.to_vec(),
            expire.to_vec(),
        )
            .to_variant();
        self.job("SetUsers", Some(args), &[&file], on).await
    }

    /// Brings an export's choice files and imported apps' files over (M24
    /// ER8): `choices` are (file name, open file), `apps` the `.deb` files
    /// and AppImages. One password prompt and one rebuild.
    pub async fn restore_choices(
        &self,
        choices: &[(String, std::fs::File)],
        apps: &[std::fs::File],
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        let mut files: Vec<&std::fs::File> = Vec::new();
        let mut dict: Vec<(String, glib::variant::Handle)> = Vec::new();
        for (name, f) in choices {
            dict.push((name.clone(), glib::variant::Handle(files.len() as i32)));
            files.push(f);
        }
        let mut handles: Vec<glib::variant::Handle> = Vec::new();
        for f in apps {
            handles.push(glib::variant::Handle(files.len() as i32));
            files.push(f);
        }
        let map: std::collections::HashMap<String, glib::variant::Handle> =
            dict.into_iter().collect();
        let args = (map, handles).to_variant();
        self.job("RestoreChoices", Some(args), &files, on).await
    }

    /// Deletes the history (H8); only while it's off.
    pub async fn delete_history(&self, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("DeleteHistory", None, &[], on).await
    }

    /// Removes earlier systems, keeping the newest `keep` (and the ones in
    /// use and booted), then frees their space (M16 ST2).
    pub async fn remove_systems(
        &self,
        keep: u32,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job("RemoveSystems", Some((keep,).to_variant()), &[], on)
            .await
    }

    /// Deletes store paths nothing uses any more (M16 ST4).
    pub async fn collect_garbage(&self, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("CollectGarbage", None, &[], on).await
    }

    /// Deletes the home snapshots that keep `folder`'s old files (M16 ST7).
    pub async fn free_snapshots(
        &self,
        folder: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job("FreeSnapshots", Some((folder,).to_variant()), &[], on)
            .await
    }

    /// Calls `method` (which may wait for the password), then follows the
    /// job's signals until it finishes. `files` go as the call's file
    /// descriptors, handles 0, 1….
    ///
    /// gimbald may be exiting just as the call arrives (P1b): a call that
    /// got no job id changed nothing, so it's sent once more, which starts
    /// the new gimbald. A gimbald that goes away mid-job is reported
    /// instead of waited for.
    async fn job(
        &self,
        method: &str,
        args: Option<glib::Variant>,
        files: &[&std::fs::File],
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job_full(method, args, files, on)
            .await
            .map(|(outcome, _)| outcome)
    }

    async fn job_full(
        &self,
        method: &str,
        args: Option<glib::Variant>,
        files: &[&std::fs::File],
        mut on: impl FnMut(Event),
    ) -> Result<(Outcome, Vec<(String, String)>), String> {
        // Subscribe first: the job's first signals can follow the reply
        // closely.
        let (send, receive) = async_channel::unbounded::<(u32, Signal)>();
        let jobs = send.clone();
        let _subscription = self.bus.subscribe_to_signal(
            Some(NAME),
            Some(NAME),
            None,
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let p = signal.parameters;
                let job = p.child_value(0).get::<u32>().unwrap_or(0);
                let parsed = match signal.signal_name {
                    "Progress" => p
                        .get::<(u32, f64, String)>()
                        .map(|(_, f, s)| Signal::Progress(f, s)),
                    "Log" => p.get::<(u32, String)>().map(|(_, l)| Signal::Log(l)),
                    "Finished" => p
                        .get::<(u32, bool, String)>()
                        .map(|(_, ok, m)| Signal::Finished(ok, m)),
                    "PinnedFailed" => p
                        .get::<(u32, Vec<(String, String)>)>()
                        .map(|(_, f)| Signal::PinnedFailed(f)),
                    _ => None,
                };
                if let Some(s) = parsed {
                    let _ = jobs.try_send((job, s));
                }
            },
        );
        // Who owns the name while the job runs; its going away means gimbald
        // is gone (it never exits mid-job on its own).
        let owner: std::sync::Arc<std::sync::Mutex<Option<String>>> = Default::default();
        let watched = owner.clone();
        let lost = send.clone();
        let _owner_watch = self.bus.subscribe_to_signal(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(NAME),
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let Some((_, old, _)) = signal.parameters.get::<(String, String, String)>() else {
                    return;
                };
                let ours = watched.lock().map(|o| o.as_deref() == Some(old.as_str()));
                if ours.unwrap_or(false) {
                    let _ = lost.try_send((0, Signal::Lost));
                }
            },
        );
        let mut attempt = 0;
        let reply = loop {
            attempt += 1;
            let fds = if files.is_empty() {
                None
            } else {
                let list = gio::UnixFDList::new();
                for f in files {
                    list.append(*f).map_err(|e| e.to_string())?;
                }
                Some(list)
            };
            let result = self
                .bus
                .call_with_unix_fd_list_future(
                    Some(NAME),
                    PATH,
                    NAME,
                    method,
                    args.as_ref(),
                    Some(glib::VariantTy::new("(u)").expect("type")),
                    gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
                    // The password prompt is inside this call.
                    600_000,
                    fds.as_ref(),
                )
                .await;
            match result {
                Ok(reply) => break reply,
                Err(e) if attempt == 1 && retryable(&e) => {
                    glib::timeout_future(std::time::Duration::from_millis(200)).await;
                }
                Err(e) => return Err(plain(&e)),
            }
        };
        let id = reply.0.child_value(0).get::<u32>().unwrap_or(0);
        let lost_contact = format!(
            "Lost contact with gimbald before job {id} finished. Its log is /var/lib/gimbal/logs/job-{id}.log."
        );
        match self.owner().await {
            Some(name) => {
                if let Ok(mut o) = owner.lock() {
                    *o = Some(name);
                }
            }
            // Gone already: a quick job's Finished may still be on its way.
            None => {
                let _ = send.try_send((0, Signal::Lost));
            }
        }
        let mut failed: Vec<(String, String)> = Vec::new();
        while let Ok((job, signal)) = receive.recv().await {
            match signal {
                Signal::Lost => {
                    // Signals sent before gimbald went arrive first; give
                    // any that are still being delivered a moment.
                    let grace = glib::timeout_future(std::time::Duration::from_millis(500));
                    return match drain(&receive, id, &mut on, grace).await {
                        Some(outcome) => Ok((outcome, failed)),
                        None => Err(lost_contact),
                    };
                }
                _ if job != id => continue,
                Signal::Progress(f, s) => on(Event::Progress(f, s)),
                Signal::Log(l) => on(Event::Log(l)),
                Signal::PinnedFailed(f) => failed = f,
                Signal::Finished(ok, message) => {
                    return Ok((Outcome { ok, message }, failed));
                }
            }
        }
        Err(lost_contact)
    }

    /// The unique name owning gimbald's name now, without starting it.
    async fn owner(&self) -> Option<String> {
        self.bus
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "GetNameOwner",
                Some(&(NAME,).to_variant()),
                Some(glib::VariantTy::new("(s)").expect("type")),
                gio::DBusCallFlags::NO_AUTO_START,
                10_000,
            )
            .await
            .ok()
            .and_then(|r| r.child_value(0).get::<String>())
    }
}

/// Whether a call that failed this way reached no gimbald that could have
/// started anything, so sending it again is safe (P1b, R5): gimbald was
/// exiting, wasn't there, or went away before answering. A timeout is never
/// retried (gimbald may have started a job).
pub fn retryable(e: &glib::Error) -> bool {
    match gio::DBusError::remote_error(e) {
        Some(name) => retryable_name(&name, e.message()),
        None => false,
    }
}

/// `retryable`, by the error's D-Bus name and message.
pub fn retryable_name(name: &str, message: &str) -> bool {
    match name {
        "io.github.kcanady21.Gimbal1.Error.Restarting"
        | "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner" => true,
        // The bus says this both when gimbald went away before answering
        // ("…disconnected from message bus without replying") and when it
        // gave up waiting; only the first is safe.
        "org.freedesktop.DBus.Error.NoReply" => message.contains("disconnected"),
        _ => false,
    }
}

/// After gimbald went away: the job's signals still arriving, for up to
/// `grace`. Its `Finished`, if it came.
async fn drain(
    receive: &async_channel::Receiver<(u32, Signal)>,
    id: u32,
    on: &mut impl FnMut(Event),
    grace: impl std::future::Future<Output = ()>,
) -> Option<Outcome> {
    let mut grace = std::pin::pin!(grace);
    loop {
        let next = std::pin::pin!(receive.recv());
        match first(next, grace.as_mut()).await? {
            Ok((job, Signal::Progress(f, s))) if job == id => on(Event::Progress(f, s)),
            Ok((job, Signal::Log(l))) if job == id => on(Event::Log(l)),
            Ok((job, Signal::Finished(ok, message))) if job == id => {
                return Some(Outcome { ok, message });
            }
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

/// The first of two futures: `Some` from `a`, `None` when `b` ends first.
async fn first<A: std::future::Future + Unpin, B: std::future::Future + Unpin>(
    mut a: A,
    mut b: B,
) -> Option<A::Output> {
    std::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(v) = std::pin::Pin::new(&mut a).poll(cx) {
            return std::task::Poll::Ready(Some(v));
        }
        if std::pin::Pin::new(&mut b).poll(cx).is_ready() {
            return std::task::Poll::Ready(None);
        }
        std::task::Poll::Pending
    })
    .await
}

enum Signal {
    Progress(f64, String),
    Log(String),
    Finished(bool, String),
    PinnedFailed(Vec<(String, String)>),
    /// gimbald's name lost its owner mid-job.
    Lost,
}

fn pin_actions(apps: &[(String, bool)]) -> Vec<(String, String)> {
    apps.iter()
        .map(|(id, pinned)| {
            (
                id.clone(),
                if *pinned { "pin" } else { "unpin" }.to_string(),
            )
        })
        .collect()
}

/// What the preview shows about a `.deb` before anything is installed
/// (A8, A9). Read here, unprivileged; gimbald reads the file again itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub control: gm_core::deb::Control,
    pub size: u64,
    /// Maintainer scripts the `.deb` carries (never run, A7).
    pub scripts: Vec<String>,
    /// Why it can't be installed, if it can't.
    pub problem: Option<String>,
    /// The files it holds (`dpkg-deb --contents`), without the leading
    /// `./`; directories left out. Used to spot a `.deb` that only adds an
    /// apt source (P5f, F1).
    pub files: Vec<String>,
    /// M50 C2: the maintainer scripts' text, (name, text), read and never
    /// run.
    pub script_text: Vec<(String, String)>,
    /// M50 C2: files that run with their group's rights only (setgid).
    pub setgid: Vec<String>,
    /// The files it makes setuid, each judged (gm-core's setuid.rs).
    pub setuid: Vec<gm_core::setuid::Finding>,
}

/// The most of a maintainer script that's read, in characters.
const LONGEST_SCRIPT: usize = 256 * 1024;

/// The data archive's entries, read as `dpkg-deb` unpacks it to a pipe:
/// nothing is written to disk. Takes seconds for a large app.
fn deb_entries(path: &Path, dpkg_deb: &str) -> Result<Vec<gm_core::setuid::Entry>, String> {
    use std::process::{Command, Stdio};
    let mut unpack = Command::new(dpkg_deb)
        .arg("--fsys-tarfile")
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let read = match unpack.stdout.take() {
        Some(data) => gm_core::setuid::read_tar(std::io::BufReader::with_capacity(1 << 20, data)),
        None => Err("no output".into()),
    };
    if read.is_err() {
        let _ = unpack.kill();
    }
    let status = unpack.wait().map_err(|e| e.to_string())?;
    let entries = read?;
    status
        .success()
        .then_some(entries)
        .ok_or_else(|| "dpkg-deb stopped early".into())
}

/// Reads a `.deb` with `dpkg-deb` (blocking: call it off the main thread).
pub fn inspect_deb(path: &Path, dpkg_deb: &str) -> Result<Preview, String> {
    inspect_deb_with(path, dpkg_deb, gm_core::setuid::Table::built_in())
}

/// The same with a table of its own, for tests.
pub fn inspect_deb_with(
    path: &Path,
    dpkg_deb: &str,
    table: &gm_core::setuid::Table,
) -> Result<Preview, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("Couldn't read the file: {e}"))?
        .len();
    let run = |args: &[&str]| -> Result<String, String> {
        let out = std::process::Command::new(dpkg_deb)
            .args(args)
            .arg(path)
            .output()
            .map_err(|e| format!("Couldn't run dpkg-deb: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err("That file isn't a .deb package Gimbal can read.".to_string())
        }
    };
    let control = gm_core::deb::parse_control(&run(&["--field"])?);
    let scripts = gm_core::deb::maintainer_scripts(&run(&["--info"])?);
    let problem = gm_core::deb::check(&control).err();
    // `dpkg-deb --info FILE NAME` prints one control member.
    let texts: Vec<gm_core::maint::Script> = scripts
        .iter()
        .map(|name| {
            let out = std::process::Command::new(dpkg_deb)
                .arg("--info")
                .arg(path)
                .arg(name)
                .output()
                .ok()
                .filter(|o| o.status.success());
            let all = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
            let text: String = all
                .iter()
                .flat_map(|t| t.chars())
                .take(LONGEST_SCRIPT)
                .collect();
            gm_core::maint::Script {
                name: name.clone(),
                whole: all.is_some_and(|a| a.len() == text.len()),
                text,
            }
        })
        .collect();
    // Each of these unpacks the whole data archive (seconds for a large
    // app), so they run side by side. The second is needed only when a
    // script or, seen in the first, a file's mode may make one setuid.
    let (listing, entries) = std::thread::scope(|s| {
        let early = texts
            .iter()
            .any(|t| t.text.contains("chmod"))
            .then(|| s.spawn(|| deb_entries(path, dpkg_deb)));
        let listing = run(&["--contents"]);
        let entries = early.map(|e| e.join().unwrap_or_else(|_| Err("it failed".into())));
        (listing, entries)
    });
    let listing = listing?;
    let files = gm_core::deb::content_paths(&listing);
    let setgid = gm_core::deb::setgid_paths(&listing);
    let listed = gm_core::deb::setuid_paths(&listing);
    let entries = match entries {
        None if !listed.is_empty() => Some(deb_entries(path, dpkg_deb)),
        e => e,
    };
    let setuid = entries.map_or_else(Vec::new, |entries| {
        gm_core::setuid::find(
            &gm_core::setuid::Package {
                archive: entries.as_deref().map_err(String::as_str),
                listed: &listed,
                scripts: &texts,
                arch: &control.architecture,
            },
            table,
        )
    });
    let script_text = texts
        .into_iter()
        .filter(|s| s.whole || !s.text.is_empty())
        .map(|s| (s.name, s.text))
        .collect();
    Ok(Preview {
        control,
        size,
        scripts,
        problem,
        files,
        script_text,
        setgid,
        setuid,
    })
}

/// The app's name from the `.deb`'s desktop files (`gm_core::deb::
/// desktop_name`), for saying it's installed. Unpacks the data archive
/// (seconds for a large browser), so it runs beside the install job rather
/// than in the preview. `None` when there's no desktop file or no `tar`.
pub fn deb_app_name(path: &Path, dpkg_deb: &str) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut unpack = Command::new(dpkg_deb)
        .arg("--fsys-tarfile")
        .arg(path)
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

/// The installed apps, read straight from `apps.json` (world-readable).
pub fn installed(config_dir: &Path) -> Result<gm_core::apps::Apps, String> {
    let text = match std::fs::read_to_string(config_dir.join(gm_core::apps::FILE_NAME)) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    gm_core::apps::Apps::parse(text.as_deref())
}

/// Writes an executable script for a test stand-in through `sh`, so this
/// process never holds the file open for writing. With `std::fs::write`, a
/// thread of the same test binary that forks at that moment hands the open
/// handle to its child until the child's exec, and running the script then
/// fails with "Text file busy" (seen as a flaky Flatpak test, M28).
pub fn write_script(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut child = std::process::Command::new("sh")
        .args(["-c", "umask 022 && cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::other("no stdin"))?
        .write_all(text.as_bytes())?;
    let status = child.wait()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "writing {}: {status}",
            path.display()
        )))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_calls_that_reached_no_gimbald_are_sent_again() {
        use super::retryable_name as r;
        assert!(r(
            "io.github.kcanady21.Gimbal1.Error.Restarting",
            "gimbald is restarting; try again."
        ));
        assert!(r(
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "The name is not activatable"
        ));
        assert!(r("org.freedesktop.DBus.Error.NameHasNoOwner", "no owner"));
        assert!(r(
            "org.freedesktop.DBus.Error.NoReply",
            "Message recipient disconnected from message bus without replying"
        ));
        assert!(!r(
            "org.freedesktop.DBus.Error.NoReply",
            "Did not receive a reply"
        ));
        assert!(!r(
            "io.github.kcanady21.Gimbal1.Error.NotAuthorized",
            "Not allowed"
        ));
        assert!(!r(
            "io.github.kcanady21.Gimbal1.Error.Busy",
            "already making a change"
        ));
        assert!(!r("org.freedesktop.DBus.Error.Timeout", "timed out"));
    }

    #[test]
    fn dbus_errors_lose_their_prefix() {
        let e = glib::Error::new(
            gio::DBusError::Failed,
            "GDBus.Error:io.github.kcanady21.Gimbal1.Error.Busy: Gimbal is already making a change.",
        );
        assert_eq!(super::plain(&e), "Gimbal is already making a change.");
        let e = glib::Error::new(gio::DBusError::Failed, "plain");
        assert_eq!(super::plain(&e), "plain");
    }
}
