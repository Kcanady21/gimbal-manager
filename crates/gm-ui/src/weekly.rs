// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-manager --check-updates`: the weekly update check, with no
//! window (gimbal-manager-prompts/P5d-deb-updates.md, U6). A systemd user
//! timer starts it every hour; it goes ahead only when a week has passed
//! and the moment is right (`gm_core::deb_update::weekly_go`): on AC power,
//! not metered, 2 GB free, and either the night window or a computer idle
//! for 15 minutes. `--now` skips those conditions (for testing).
//!
//! It checks every imported `.deb` and AppImage, and downloads the apps
//! whose link never names their version, keeping a download only when it's
//! newer. The Apps tab shows the results. Everything else it downloads is
//! deleted at once, never trashed.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gm_core::deb_update::{Moment, Source, weekly_go};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache_dir() -> PathBuf {
    glib::user_cache_dir().join("gimbal-manager")
}

fn last_run_file() -> PathBuf {
    cache_dir().join("weekly-check")
}

/// On AC power: a mains supply online, or no battery at all (a desktop).
fn on_ac() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return true;
    };
    let mut battery = false;
    for e in entries.flatten() {
        let read = |f: &str| {
            std::fs::read_to_string(e.path().join(f))
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        match read("type").as_str() {
            "Mains" if read("online") == "1" => return true,
            "Battery" => battery = true,
            _ => {}
        }
    }
    !battery
}

/// NetworkManager's `Metered`: 1 (yes) or 3 (guessed yes).
fn metered() -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) else {
        return false;
    };
    use gio::prelude::*;
    bus.call_sync(
        Some("org.freedesktop.NetworkManager"),
        "/org/freedesktop/NetworkManager",
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(&("org.freedesktop.NetworkManager", "Metered").to_variant()),
        Some(glib::VariantTy::new("(v)").expect("type")),
        gio::DBusCallFlags::NONE,
        5_000,
        gio::Cancellable::NONE,
    )
    .ok()
    .and_then(|r| r.child_value(0).as_variant())
    .and_then(|v| v.get::<u32>())
    .is_some_and(|m| m == 1 || m == 3)
}

/// Bytes free where the downloads go.
fn free_bytes(dir: &Path) -> u64 {
    let _ = std::fs::create_dir_all(dir);
    std::process::Command::new("df")
        .args(["-B1", "--output=avail"])
        .arg(dir)
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .nth(1)
                .and_then(|l| l.trim().parse().ok())
        })
        .unwrap_or(0)
}

/// How long this user has been idle, from logind (`IdleHint`), if the
/// session reports it.
fn idle_seconds() -> Option<u64> {
    let user = glib::user_name().to_string_lossy().to_string();
    let out = std::process::Command::new("loginctl")
        .args(["show-user", &user, "-p", "IdleHint", "-p", "IdleSinceHint"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let field = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .map(str::to_string)
    };
    if field("IdleHint")? != "yes" {
        return Some(0);
    }
    let since_us: u64 = field("IdleSinceHint")?.parse().ok()?;
    Some(now().saturating_sub(since_us / 1_000_000))
}

fn moment() -> Moment {
    Moment {
        now: now(),
        last_run: std::fs::read_to_string(last_run_file())
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0),
        hour: glib::DateTime::now_local()
            .map(|d| d.hour() as u8)
            .unwrap_or(12),
        on_ac: on_ac(),
        metered: metered(),
        free_bytes: free_bytes(&cache_dir()),
        idle_seconds: idle_seconds(),
    }
}

/// The run. Returns the process's exit status: 0 also when it isn't time.
pub fn run(args: &[String]) -> glib::ExitCode {
    let now_flag = args.iter().any(|a| a == "--now");
    if !now_flag && let Err(why) = weekly_go(&moment()) {
        println!("gimbal-manager: weekly check {why}");
        return glib::ExitCode::SUCCESS;
    }
    let apps = match gm_system::installed(Path::new("/etc/nixos")) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("gimbal-manager: {e}");
            return glib::ExitCode::FAILURE;
        }
    };
    let index = crate::apps_page::Source::System.index();
    let ctx = glib::MainContext::new();
    let _ = ctx.with_thread_default(|| {
        ctx.block_on(async {
            // Every .deb: the cheap checks, then the weekly downloads.
            let mut checks = crate::apps_page::check_debs(
                &crate::apps_page::Source::System,
                &apps.debs,
                &index.deb_updates,
                true,
            );
            let saved = gm_system::deb_update::read_sources(&gm_system::deb_update::sources_path());
            for d in &apps.debs {
                let Some(q) = gm_core::deb_update::query(d, &index.deb_updates, &saved) else {
                    continue;
                };
                let Source::Fixed(url) = q.source else {
                    continue;
                };
                let Some(check) = checks.get_mut(&d.id) else {
                    continue;
                };
                // A newer file already waiting is kept as it is.
                if check.downloaded.as_ref().is_some_and(|p| p.is_file()) {
                    continue;
                }
                match gm_system::deb_update::download_check(
                    d,
                    &url,
                    &cache_dir().join("downloads"),
                    "dpkg-deb",
                    |_| {},
                )
                .await
                {
                    Ok((found, Some(file))) => {
                        println!("{}: {} is newer; downloaded and kept", d.id, found.version);
                        check.available = Some(found);
                        check.downloaded = Some(file);
                    }
                    Ok((found, None)) => {
                        println!(
                            "{}: up to date ({}); the download was deleted",
                            d.id, found.version
                        );
                        check.available = None;
                        check.downloaded = None;
                    }
                    Err(e) => {
                        println!("{}: {e}", d.id);
                        check.error = Some(e);
                    }
                }
            }
            gm_system::deb_update::write_cache(&gm_system::deb_update::cache_path(), &checks);
            for (id, c) in &checks {
                if let Some(a) = &c.available {
                    println!("{id}: update available, version {}", a.version);
                }
            }
            // AppImages too, so the week's results are all ready.
            use gm_system::appimage_update as u;
            if !apps.appimages.is_empty() {
                let path = u::cache_path();
                let found = u::check_all(
                    &apps.appimages,
                    &u::read_cache(&path),
                    true,
                    Path::new("/nix/var/nix/gcroots/gimbal"),
                );
                u::write_cache(&path, &found);
            }
        })
    });
    let _ = std::fs::create_dir_all(cache_dir());
    let _ = std::fs::write(last_run_file(), now().to_string());
    glib::ExitCode::SUCCESS
}
