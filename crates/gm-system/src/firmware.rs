// SPDX-License-Identifier: GPL-3.0-or-later
//! Firmware through fwupd over D-Bus, as the user (M15 AF2–AF5). fwupd is
//! its own root service with its own polkit rules (AF3: signed firmware
//! from LVFS needs no password for the person at the computer), so no
//! gimbald method is involved.
//!
//! - **Devices:** `GetDevices`, then `GetUpgrades` for each updatable one.
//! - **Check now:** each enabled download remote's metadata and its
//!   `.jcat` signature are downloaded over https and handed to
//!   `UpdateMetadata` as two file descriptors (what `fwupdmgr refresh`
//!   does); fwupd checks the signature.
//! - **Update:** the release's file is downloaded over https and checked
//!   against the release's checksum (a local remote's file is used as it
//!   is), then handed to `Install` as a file descriptor. Progress comes
//!   from fwupd's `Status` and `Percentage` properties.

use std::path::{Path, PathBuf};

use gio::prelude::*;

use gm_core::appimage_update::Available;
use gm_core::firmware::{self as fw, Device, Fetch, Release, Remote};

pub const NAME: &str = "org.freedesktop.fwupd";
const PATH: &str = "/";

/// fwupd's error as words, from a D-Bus error.
fn words(e: &glib::Error) -> String {
    let name = gio::DBusError::remote_error(e)
        .map(|n| n.to_string())
        .unwrap_or_default();
    let text = e.message();
    let message = match text.strip_prefix("GDBus.Error:") {
        Some(rest) => rest.split_once(": ").map_or(rest, |(_, m)| m),
        None => text,
    };
    fw::error_words(&name, message)
}

/// fwupd's "nothing to report" answers to `GetUpgrades`.
fn nothing(e: &glib::Error) -> bool {
    gio::DBusError::remote_error(e).is_some_and(|n| {
        n.ends_with(".NothingToDo") || n.ends_with(".NotFound") || n.ends_with(".NotSupported")
    })
}

fn s(d: &glib::VariantDict, k: &str) -> String {
    d.lookup::<String>(k).ok().flatten().unwrap_or_default()
}

fn t(d: &glib::VariantDict, k: &str) -> u64 {
    d.lookup::<u64>(k).ok().flatten().unwrap_or_default()
}

fn strv(d: &glib::VariantDict, k: &str) -> Vec<String> {
    d.lookup::<Vec<String>>(k)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn device_of(v: &glib::Variant) -> Device {
    let d = glib::VariantDict::new(Some(v));
    Device {
        id: s(&d, "DeviceId"),
        name: s(&d, "Name"),
        vendor: s(&d, "Vendor"),
        version: s(&d, "Version"),
        summary: s(&d, "Summary"),
        plugin: s(&d, "Plugin"),
        icon: strv(&d, "Icon").into_iter().next().unwrap_or_default(),
        flags: t(&d, "Flags"),
        problems: t(&d, "Problems"),
        update_state: d
            .lookup::<u32>("UpdateState")
            .ok()
            .flatten()
            .unwrap_or_default(),
        releases: Vec::new(),
    }
}

fn release_of(v: &glib::Variant) -> Release {
    let d = glib::VariantDict::new(Some(v));
    Release {
        remote: s(&d, "RemoteId"),
        name: s(&d, "Name"),
        summary: s(&d, "Summary"),
        description: s(&d, "Description"),
        version: s(&d, "Version"),
        filename: s(&d, "Filename"),
        checksums: fw::split_checksums(&s(&d, "Checksum")),
        locations: strv(&d, "Locations"),
        size: t(&d, "Size"),
        flags: t(&d, "TrustFlags"),
    }
}

fn remote_of(v: &glib::Variant) -> Remote {
    let d = glib::VariantDict::new(Some(v));
    let kind = d.lookup::<u32>("Type").ok().flatten().unwrap_or_default();
    let base = if kind == fw::remote_kind::DOWNLOAD {
        s(&d, "FirmwareBaseUri")
    } else {
        // A local remote's files sit next to its metadata.
        let cache = s(&d, "FilenameCache");
        Path::new(&cache)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    Remote {
        id: s(&d, "RemoteId"),
        kind,
        enabled: d.lookup::<bool>("Enabled").ok().flatten().unwrap_or(false),
        mtime: t(&d, "ModificationTime"),
        uri: s(&d, "Uri"),
        base,
    }
}

/// A connection to fwupd (started by D-Bus when asked).
pub struct Fwupd {
    bus: gio::DBusConnection,
}

/// Progress while installing: fwupd's status in words and a fraction.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub words: String,
    pub fraction: Option<f64>,
}

impl Fwupd {
    pub async fn connect() -> Result<Fwupd, String> {
        let bus = gio::bus_get_future(gio::BusType::System)
            .await
            .map_err(|_| "Couldn't reach the system.".to_string())?;
        Ok(Fwupd { bus })
    }

    async fn call(
        &self,
        method: &str,
        args: Option<glib::Variant>,
        reply: &str,
        timeout: i32,
    ) -> Result<glib::Variant, glib::Error> {
        self.bus
            .call_future(
                Some(NAME),
                PATH,
                NAME,
                method,
                args.as_ref(),
                Some(glib::VariantTy::new(reply).expect("type")),
                gio::DBusCallFlags::NONE,
                timeout,
            )
            .await
    }

    /// Every device, with the upgrades of each updatable one.
    pub async fn devices(&self) -> Result<Vec<Device>, String> {
        let reply = self
            .call("GetDevices", None, "(aa{sv})", 60_000)
            .await
            .map_err(|e| words(&e))?;
        let mut out: Vec<Device> = reply.child_value(0).iter().map(|v| device_of(&v)).collect();
        for d in &mut out {
            if !d.updatable() {
                continue;
            }
            match self
                .call(
                    "GetUpgrades",
                    Some((d.id.as_str(),).into()),
                    "(aa{sv})",
                    60_000,
                )
                .await
            {
                Ok(r) => d.releases = r.child_value(0).iter().map(|v| release_of(&v)).collect(),
                Err(e) if nothing(&e) => {}
                Err(e) => return Err(words(&e)),
            }
        }
        Ok(out)
    }

    pub async fn remotes(&self) -> Result<Vec<Remote>, String> {
        let reply = self
            .call("GetRemotes", None, "(aa{sv})", 60_000)
            .await
            .map_err(|e| words(&e))?;
        Ok(reply.child_value(0).iter().map(|v| remote_of(&v)).collect())
    }

    /// Check now: fetches every enabled download remote's metadata.
    pub async fn refresh(&self, cache: &Path) -> Result<(), String> {
        let remotes = self.remotes().await?;
        for r in remotes
            .iter()
            .filter(|r| r.enabled && r.kind == fw::remote_kind::DOWNLOAD && !r.uri.is_empty())
        {
            let name = |end: &str| Available {
                version: String::new(),
                url: format!("{}{end}", r.uri),
                file_name: format!(
                    "{}-{}{end}",
                    r.id,
                    r.uri.rsplit('/').next().unwrap_or("metadata")
                ),
                sha256: None,
                sha1: None,
                sha512: None,
                size: None,
            };
            let dir = cache.join("metadata");
            let data = crate::appimage_update::download(&name(""), &dir, |_| {})
                .await
                .map_err(|_| "Couldn't download the list of firmware. Check your connection.")?;
            let sig = crate::appimage_update::download(&name(".jcat"), &dir, |_| {})
                .await
                .map_err(|_| "Couldn't download the list of firmware. Check your connection.")?;
            let result = self.update_metadata(&r.id, &data, &sig).await;
            let _ = std::fs::remove_file(&data);
            let _ = std::fs::remove_file(&sig);
            result?;
        }
        Ok(())
    }

    async fn update_metadata(&self, remote: &str, data: &Path, sig: &Path) -> Result<(), String> {
        let open = |p: &Path| std::fs::File::open(p).map_err(|e| e.to_string());
        let (data, sig) = (open(data)?, open(sig)?);
        let fds = gio::UnixFDList::new();
        fds.append(&data).map_err(|e| e.to_string())?;
        fds.append(&sig).map_err(|e| e.to_string())?;
        let args = (remote, glib::variant::Handle(0), glib::variant::Handle(1)).to_variant();
        self.bus
            .call_with_unix_fd_list_future(
                Some(NAME),
                PATH,
                NAME,
                "UpdateMetadata",
                Some(&args),
                None,
                gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
                120_000,
                Some(&fds),
            )
            .await
            .map(|_| ())
            .or_else(|e| {
                // The list hasn't changed since the last fetch: fwupd keeps
                // it and says so, which `fwupdmgr refresh` counts as done.
                if gio::DBusError::remote_error(&e).is_some_and(|n| n.ends_with(".NothingToDo")) {
                    Ok(())
                } else {
                    Err(words(&e))
                }
            })
    }

    /// Installs the release on the device (AF2). `progress` hears fwupd's
    /// status; downloads report "Downloading…" with their fraction.
    pub async fn install(
        &self,
        device: &Device,
        release: &Release,
        remotes: &[Remote],
        cache: &Path,
        progress: impl Fn(Progress) + 'static,
    ) -> Result<(), String> {
        let remote = remotes.iter().find(|r| r.id == release.remote);
        let file: PathBuf = match fw::fetch(release, remote)? {
            Fetch::Local(p) => PathBuf::from(p),
            Fetch::Download {
                url,
                file_name,
                sha256,
                sha1,
                size,
            } => {
                let wanted = Available {
                    version: release.version.clone(),
                    url,
                    file_name,
                    sha256,
                    sha1,
                    sha512: None,
                    size,
                };
                progress(Progress {
                    words: "Downloading…".into(),
                    fraction: None,
                });
                crate::appimage_update::download(&wanted, &cache.join("downloads"), |f| {
                    progress(Progress {
                        words: "Downloading…".into(),
                        fraction: Some(f),
                    })
                })
                .await?
            }
        };
        let downloaded = file.starts_with(cache);
        let result = self.install_file(device, &file, progress).await;
        if downloaded {
            let _ = std::fs::remove_file(&file);
        }
        result
    }

    async fn install_file(
        &self,
        device: &Device,
        file: &Path,
        progress: impl Fn(Progress) + 'static,
    ) -> Result<(), String> {
        let handle =
            std::fs::File::open(file).map_err(|e| format!("Couldn't open the update: {e}"))?;
        let (send, receive) = async_channel::unbounded::<(Option<u32>, Option<u32>)>();
        let _watch = self.bus.subscribe_to_signal(
            Some(NAME),
            Some("org.freedesktop.DBus.Properties"),
            Some("PropertiesChanged"),
            Some(PATH),
            Some(NAME),
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let changed = signal.parameters.child_value(1);
                let d = glib::VariantDict::new(Some(&changed));
                let status = d.lookup::<u32>("Status").ok().flatten();
                let percent = d.lookup::<u32>("Percentage").ok().flatten();
                if status.is_some() || percent.is_some() {
                    let _ = send.try_send((status, percent));
                }
            },
        );
        let listen = glib::MainContext::default().spawn_local(async move {
            let (mut status, mut percent) = (0u32, 0u32);
            while let Ok((s, p)) = receive.recv().await {
                status = s.unwrap_or(status);
                percent = p.unwrap_or(percent);
                if let Some(w) = fw::status_words(status) {
                    progress(Progress {
                        words: w.to_string(),
                        fraction: (percent > 0 && percent <= 100)
                            .then(|| f64::from(percent) / 100.0),
                    });
                }
            }
        });
        let fds = gio::UnixFDList::new();
        fds.append(&handle).map_err(|e| e.to_string())?;
        let options = glib::VariantDict::new(None);
        options.insert("reason", "user-action");
        options.insert(
            "filename",
            file.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        let args = glib::Variant::tuple_from_iter([
            device.id.to_variant(),
            glib::variant::Handle(0).to_variant(),
            options.end(),
        ]);
        let result = self
            .bus
            .call_with_unix_fd_list_future(
                Some(NAME),
                PATH,
                NAME,
                "Install",
                Some(&args),
                None,
                gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
                // A firmware write can take many minutes; fwupd ends it.
                i32::MAX,
                Some(&fds),
            )
            .await;
        drop(_watch);
        listen.abort();
        result.map(|_| ()).map_err(|e| words(&e))
    }
}

/// Devices with an update waiting, for the Library and the Saturday
/// notification (AF4). Nothing when fwupd isn't there or fails.
pub async fn waiting() -> Vec<Device> {
    let Ok(f) = Fwupd::connect().await else {
        return Vec::new();
    };
    match f.devices().await {
        Ok(all) => fw::waiting(&all).into_iter().cloned().collect(),
        Err(_) => Vec::new(),
    }
}

/// Where downloads and fetched metadata go.
pub fn cache_dir() -> PathBuf {
    glib::user_cache_dir()
        .join("gimbal-manager")
        .join("firmware")
}
