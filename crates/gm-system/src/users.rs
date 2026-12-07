// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Users' links (gimbal-manager-prompts/M11-users.md), all as
//! the user, no password but their own (UA2):
//! - the accounts on this computer (`/etc/passwd`, `/etc/group`'s wheel,
//!   `loginctl`);
//! - your picture: `~/.face` and AccountsService's `SetIconFile` (the
//!   greeter shows AccountsService's icon, step 0);
//! - your password: `passwd` through a pseudo-terminal (`script`), the
//!   passwords written to it only, never argv or a file; the keyring follows
//!   it (gimbal-nix's PAM, step 0);
//! - fingerprints: fprintd over D-Bus (list, enroll, delete).
//!
//! Other people, your name and automatic login go through gimbald
//! (`Client::set_users`).

use gio::prelude::*;
use gm_core::users::Account;

/// The people with an account: uid 1000–29999, a login shell.
pub fn accounts() -> Vec<Account> {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let group = std::fs::read_to_string("/etc/group").unwrap_or_default();
    let wheel: Vec<String> = group
        .lines()
        .find(|l| l.starts_with("wheel:"))
        .and_then(|l| l.split(':').nth(3))
        .map(|m| m.split(',').map(str::to_string).collect())
        .unwrap_or_default();
    let online: Vec<String> = std::process::Command::new("loginctl")
        .args(["list-users", "--no-legend"])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let uid: u32 = f.get(2)?.parse().ok()?;
            let shell = f.get(6).copied().unwrap_or("");
            if !(1000..30000).contains(&uid) || shell.ends_with("nologin") {
                return None;
            }
            let name = f
                .get(4)
                .copied()
                .unwrap_or("")
                .split(',')
                .next()
                .unwrap_or("");
            Some(Account {
                username: f[0].to_string(),
                name: if name.is_empty() {
                    f[0].to_string()
                } else {
                    name.to_string()
                },
                admin: wheel.iter().any(|w| w == f[0]),
                main: uid == 1000,
                logged_in: online.iter().any(|o| o == f[0]),
            })
        })
        .collect()
}

pub fn me() -> String {
    glib::user_name().to_string_lossy().to_string()
}

async fn system_bus() -> Result<gio::DBusConnection, String> {
    gio::bus_get_future(gio::BusType::System)
        .await
        .map_err(|e| e.to_string())
}

/// Your picture: copied to `~/.face`, then AccountsService's icon.
pub async fn set_picture(file: &std::path::Path) -> Result<(), String> {
    let face = glib::home_dir().join(".face");
    std::fs::copy(file, &face).map_err(|e| format!("Couldn't use that picture ({e})."))?;
    let bus = system_bus().await?;
    let user = bus
        .call_future(
            Some("org.freedesktop.Accounts"),
            "/org/freedesktop/Accounts",
            "org.freedesktop.Accounts",
            "FindUserByName",
            Some(&(me(),).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            5_000,
        )
        .await
        .map_err(|e| format!("Couldn't find your account ({e})."))?;
    let path = user.child_value(0).str().unwrap_or_default().to_string();
    bus.call_future(
        Some("org.freedesktop.Accounts"),
        &path,
        "org.freedesktop.Accounts.User",
        "SetIconFile",
        Some(&(face.to_string_lossy().to_string(),).to_variant()),
        None,
        gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
        30_000,
    )
    .await
    .map(|_| ())
    .map_err(|e| format!("Couldn't save the picture for the login screen ({e})."))
}

/// Your password, with `passwd` in a pseudo-terminal (`script`), answering
/// its three questions as they come.
pub async fn change_password(current: &str, new: &str) -> Result<(), String> {
    let p = gio::Subprocess::newv(
        &[
            "script".as_ref(),
            "-qec".as_ref(),
            "passwd".as_ref(),
            "/dev/null".as_ref(),
        ],
        gio::SubprocessFlags::STDIN_PIPE
            | gio::SubprocessFlags::STDOUT_PIPE
            | gio::SubprocessFlags::STDERR_MERGE,
    )
    .map_err(|e| format!("Couldn't run passwd ({e})."))?;
    let stdin = p.stdin_pipe().ok_or("no input")?;
    let stdout = p.stdout_pipe().ok_or("no output")?;
    let mut seen = String::new();
    let mut step = 0;
    let answers = [current, new, new];
    let prompts = ["urrent", "ew pass", "etype"];
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let read = stdout
            .read_bytes_future(4096, glib::Priority::DEFAULT)
            .await
            .map_err(|e| e.to_string())?;
        if read.is_empty() {
            break;
        }
        seen.push_str(&String::from_utf8_lossy(&read));
        while step < 3
            && seen
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .contains(prompts[step])
        {
            stdin
                .write_all_future(
                    format!("{}\n", answers[step]).into_bytes(),
                    glib::Priority::DEFAULT,
                )
                .await
                .map_err(|(_, e)| e.to_string())?;
            seen.push('\n');
            step += 1;
        }
        if std::time::Instant::now() > deadline {
            p.force_exit();
            break;
        }
    }
    let _ = p.wait_future().await;
    gm_core::users::passwd_words(&seen, p.is_successful())
}

pub mod fprint {
    //! fprintd (net.reactivated.Fprint) as the user.
    use super::*;

    const NAME: &str = "net.reactivated.Fprint";
    const DEVICE: &str = "net.reactivated.Fprint.Device";

    async fn call(
        bus: &gio::DBusConnection,
        path: &str,
        iface: &str,
        method: &str,
        args: Option<glib::Variant>,
    ) -> Result<glib::Variant, String> {
        bus.call_future(
            Some(NAME),
            path,
            iface,
            method,
            args.as_ref(),
            None,
            gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
            30_000,
        )
        .await
        .map_err(|e| e.message().to_string())
    }

    /// The reader, if there is one.
    pub async fn device() -> Option<String> {
        let bus = system_bus().await.ok()?;
        let v = call(
            &bus,
            "/net/reactivated/Fprint/Manager",
            "net.reactivated.Fprint.Manager",
            "GetDefaultDevice",
            None,
        )
        .await
        .ok()?;
        v.child_value(0).str().map(str::to_string)
    }

    /// Your enrolled fingers.
    pub async fn list(dev: &str) -> Vec<String> {
        let Ok(bus) = system_bus().await else {
            return Vec::new();
        };
        call(
            &bus,
            dev,
            DEVICE,
            "ListEnrolledFingers",
            Some((me(),).to_variant()),
        )
        .await
        .ok()
        .and_then(|v| v.child_value(0).get::<Vec<String>>())
        .unwrap_or_default()
    }

    /// Removes all your fingers.
    pub async fn delete_all(dev: &str) -> Result<(), String> {
        let bus = system_bus().await?;
        call(&bus, dev, DEVICE, "Claim", Some((me(),).to_variant())).await?;
        let r = call(&bus, dev, DEVICE, "DeleteEnrolledFingers2", None).await;
        let _ = call(&bus, dev, DEVICE, "Release", None).await;
        r.map(|_| ())
    }

    /// Enrolls `finger`; `on` gets each of fprintd's results. Ends when
    /// fprintd says done.
    pub async fn enroll(
        dev: &str,
        finger: &str,
        on: impl Fn(&str) + 'static,
    ) -> Result<(), String> {
        let bus = system_bus().await?;
        call(&bus, dev, DEVICE, "Claim", Some((me(),).to_variant())).await?;
        let (send, recv) = async_channel::unbounded::<(String, bool)>();
        let _sub = bus.subscribe_to_signal(
            Some(NAME),
            Some(DEVICE),
            Some("EnrollStatus"),
            Some(dev),
            None,
            gio::DBusSignalFlags::NONE,
            move |s| {
                if let Some((r, done)) = s.parameters.get::<(String, bool)>() {
                    let _ = send.try_send((r, done));
                }
            },
        );
        if let Err(e) = call(
            &bus,
            dev,
            DEVICE,
            "EnrollStart",
            Some((finger,).to_variant()),
        )
        .await
        {
            let _ = call(&bus, dev, DEVICE, "Release", None).await;
            return Err(e);
        }
        let mut ok = false;
        while let Ok((r, done)) = recv.recv().await {
            on(&r);
            if done {
                ok = r == "enroll-completed";
                break;
            }
        }
        let _ = call(&bus, dev, DEVICE, "EnrollStop", None).await;
        let _ = call(&bus, dev, DEVICE, "Release", None).await;
        if ok {
            Ok(())
        } else {
            Err("The finger wasn't added.".into())
        }
    }
}
