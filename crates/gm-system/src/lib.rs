// SPDX-License-Identifier: GPL-3.0-or-later
//! The client side of gimbald (gimbal-manager-prompts/SCOPE-APPS.md, P1):
//! install a `.deb`, remove an app, rebuild, and follow the job's progress.
//! Gimbal Manager's Apps tab and the `gm-apps` example use it. No GTK.
#![forbid(unsafe_code)]

pub mod appimage;
pub mod appimage_update;
pub mod assistant;
pub mod desktop;
pub mod flatpak;
pub mod sandbox;
pub mod screenshots;

pub use appimage::{AppImagePreview, inspect_appimage, is_appimage};

use std::path::Path;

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

    /// Whether a job is running now.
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
        let fds = gio::UnixFDList::new();
        let index = fds.append(&file).map_err(|e| e.to_string())?;
        let args = (glib::variant::Handle(index), url).to_variant();
        self.job("InstallDeb", Some(args), Some(fds), on).await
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
        let fds = gio::UnixFDList::new();
        let index = fds.append(&file).map_err(|e| e.to_string())?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let args = (glib::variant::Handle(index), url, name).to_variant();
        self.job("InstallAppImage", Some(args), Some(fds), on).await
    }

    /// Installs the NixOS version of an app (an attribute from the index)
    /// instead of the `.deb` named `instead_of` (A10).
    pub async fn install_nixpkgs(
        &self,
        attr: &str,
        instead_of: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job(
            "InstallNixpkgs",
            Some((attr, instead_of).to_variant()),
            None,
            on,
        )
        .await
    }

    /// Turns a verified recipe (P6c1) on for the calling account.
    pub async fn install_recipe(
        &self,
        id: &str,
        instead_of: &str,
        on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        self.job(
            "InstallRecipe",
            Some((id, instead_of).to_variant()),
            None,
            on,
        )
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
        self.job("InstallTranslated", Some(args), None, on).await
    }

    pub async fn remove(&self, id: &str, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("Remove", Some((id,).to_variant()), None, on).await
    }

    pub async fn apply(&self, on: impl FnMut(Event)) -> Result<Outcome, String> {
        self.job("Apply", None, None, on).await
    }

    /// Calls `method` (which may wait for the password), then follows the
    /// job's signals until it finishes.
    async fn job(
        &self,
        method: &str,
        args: Option<glib::Variant>,
        fds: Option<gio::UnixFDList>,
        mut on: impl FnMut(Event),
    ) -> Result<Outcome, String> {
        // Subscribe first: the job's first signals can follow the reply
        // closely.
        let (send, receive) = async_channel::unbounded::<(u32, Signal)>();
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
                    _ => None,
                };
                if let Some(s) = parsed {
                    let _ = send.try_send((job, s));
                }
            },
        );
        let reply = self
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
            .await
            .map_err(|e| plain(&e))?;
        let id = reply.0.child_value(0).get::<u32>().unwrap_or(0);
        while let Ok((job, signal)) = receive.recv().await {
            if job != id {
                continue;
            }
            match signal {
                Signal::Progress(f, s) => on(Event::Progress(f, s)),
                Signal::Log(l) => on(Event::Log(l)),
                Signal::Finished(ok, message) => return Ok(Outcome { ok, message }),
            }
        }
        Err("Lost contact with gimbald.".into())
    }
}

enum Signal {
    Progress(f64, String),
    Log(String),
    Finished(bool, String),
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
}

/// Reads a `.deb` with `dpkg-deb` (blocking: call it off the main thread).
pub fn inspect_deb(path: &Path, dpkg_deb: &str) -> Result<Preview, String> {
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
    Ok(Preview {
        control,
        size,
        scripts,
        problem,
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

#[cfg(test)]
mod tests {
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
