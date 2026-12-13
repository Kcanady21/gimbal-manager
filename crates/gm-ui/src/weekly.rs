// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-manager --check-updates`: the weekly update check, with no
//! window (gimbal-manager-prompts/P5d-deb-updates.md, U6). A systemd user
//! timer starts it every hour; it goes ahead once a week, from Saturday
//! 01:00 (P5e, S6), when the moment is right
//! (`gm_core::deb_update::weekly_go`): on AC power, not metered, 2 GB free,
//! and either the night window or a computer idle for 15 minutes. `--now`
//! skips those conditions (for testing).
//!
//! `gimbal-manager --notify-updates` (P5e, S6), started hourly by its own
//! user timer: from Saturday 06:00, once a week, when anything is waiting,
//! one notification that stays until it's dismissed ("Updates are ready:
//! Gimbal OS and 2 apps.", with "Open Library"). It uses only the standard
//! notification hints (critical urgency, no expiry), nothing of Noctalia's
//! own. The program waits for the answer, then exits.
//!
//! It checks every imported `.deb` and AppImage, and downloads the apps
//! whose link never names their version, keeping a download only when it's
//! newer. The Apps tab shows the results. Everything else it downloads is
//! deleted at once, never trashed.
//!
//! Project Maya (HANDOFF-20) is the one app this window installs by itself:
//! `gimbal-maya status --json`, then `gimbal-maya update --if-idle`. A Maya
//! that's answering is left alone (exit 4) and marked; the hourly runs then
//! retry Maya alone while the window's conditions hold, until it's done or
//! the week is over. Gimbal never stops Maya for it.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gm_core::deb_update::{Moment, Source, WEEK, weekly_go};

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

/// On AC power (a peripheral's battery doesn't count).
fn on_ac() -> bool {
    gm_core::power::on_ac_power(std::path::Path::new("/sys/class/power_supply"))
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

/// The latest Saturday `hour`:00 (local) at or before `now`, as Unix
/// seconds.
pub(crate) fn latest_saturday(now: &glib::DateTime, hour: i32) -> i64 {
    // Monday is 1, Saturday 6.
    let back = (now.day_of_week() - 6).rem_euclid(7);
    let at = now.add_days(-back).and_then(|day| {
        glib::DateTime::from_local(day.year(), day.month(), day.day_of_month(), hour, 0, 0.0)
    });
    let Ok(at) = at else {
        return now.to_unix() - WEEK as i64;
    };
    if at.to_unix() > now.to_unix() {
        at.add_days(-7).map(|d| d.to_unix()).unwrap_or(0)
    } else {
        at.to_unix()
    }
}

fn now_local() -> glib::DateTime {
    glib::DateTime::now_local().expect("the local time")
}

fn moment() -> Moment {
    Moment {
        week_start: latest_saturday(&now_local(), 1).max(0) as u64,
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
    let m = moment();
    if !now_flag && let Err(why) = weekly_go(&m) {
        println!("gimbal-manager: weekly check {why}");
        // Maya was answering during this week's run: try it again alone.
        let record = gm_system::maya::read_record(&gm_system::maya::record_path());
        if gm_core::maya_update::retry_go(&record, &m)
            && let Ok(apps) = gm_system::installed(Path::new("/etc/nixos"))
        {
            maya_auto(&apps, m.week_start);
        }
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
    maya_auto(&apps, m.week_start);
    let _ = std::fs::create_dir_all(cache_dir());
    let _ = std::fs::write(last_run_file(), now().to_string());
    glib::ExitCode::SUCCESS
}

/// Project Maya in the weekly window (HANDOFF-20): asks for its latest
/// release and, when it's newer, installs it while Maya isn't answering
/// (`gimbal-maya update --if-idle`). The record keeps the status for the
/// notification's count, the week Maya was busy (retried hourly), and the
/// release installed (the notification says so).
fn maya_auto(apps: &gm_core::apps::Apps, week_start: u64) {
    use gm_core::maya_update::{self as mu, Ran};
    use gm_system::maya;
    let program = PathBuf::from(gm_core::maya_setup::GIMBAL_MAYA);
    if apps.recipe(gm_core::maya_setup::RECIPE).is_none()
        || !maya::set_up(&program, &maya::data_home())
    {
        return;
    }
    let path = maya::record_path();
    let mut record = maya::read_record(&path);
    let status = match maya::status(&program) {
        Ok(s) => s,
        Err(e) => {
            println!("maya: {e}");
            return;
        }
    };
    record.status = Some(status.clone());
    let Some((from, to)) = status
        .waiting()
        .map(|(f, t)| (f.to_string(), t.to_string()))
    else {
        match &status.error {
            Some(e) => println!("maya: couldn't check for a newer release: {e}"),
            None => println!(
                "maya: up to date ({})",
                status.installed.as_deref().unwrap_or("?")
            ),
        }
        record.waiting_week = None;
        maya::write_record(&path, &record);
        return;
    };
    println!("maya: {from} -> {to} is available; installing it while Maya isn't answering");
    // M40's per-app "Update automatically" switch is read here once it's
    // built: off means Maya is checked and listed, never installed here.
    let (code, text) = maya::update_blocking(&program, true);
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        println!("maya: {line}");
    }
    match mu::ran(code) {
        Ran::Done => {
            record.waiting_week = None;
            record.updated_to = Some(to.clone());
            record.status = Some(mu::Status {
                installed: Some(to),
                newer: false,
                summary: None,
                ..status
            });
        }
        Ran::Skipped => record.waiting_week = Some(week_start),
        // Not retried hourly: next week's run, or Update in the Library.
        Ran::Failed => record.waiting_week = None,
    }
    maya::write_record(&path, &record);
}

fn notified_file() -> PathBuf {
    cache_dir().join("weekly-notified")
}

/// How many installed apps have an update waiting, from the checks'
/// caches (the weekly run and Gimbal Manager keep them), and Flatpak's.
fn apps_waiting() -> usize {
    let Ok(apps) = gm_system::installed(Path::new("/etc/nixos")) else {
        return 0;
    };
    let debs = gm_system::deb_update::read_cache(&gm_system::deb_update::cache_path());
    let mut n = apps
        .debs
        .iter()
        // Apps the apt bridge's launcher updates (M30) tell you themselves.
        .filter(|d| d.updated_by.is_none())
        .filter(|d| {
            debs.get(&d.id)
                .and_then(|c| c.available.as_ref())
                .is_some_and(|a| gm_core::debver::is_newer(&a.version, &d.version))
        })
        .count();
    // Project Maya's update, from the weekly run's and the Library's record.
    if apps.recipe(gm_core::maya_setup::RECIPE).is_some()
        && gm_system::maya::read_record(&gm_system::maya::record_path()).newer()
    {
        n += 1;
    }
    let images = gm_system::appimage_update::read_cache(&gm_system::appimage_update::cache_path());
    n += apps
        .appimages
        .iter()
        .filter(|a| images.get(&a.id).is_some_and(|c| c.available.is_some()))
        .count();
    let flatpak = gm_system::flatpak::Flatpak::system();
    if let Ok(installed) = flatpak.installed()
        && !installed.is_empty()
    {
        n += flatpak
            .updates_cached(false)
            .unwrap_or_default()
            .iter()
            .filter(|u| {
                installed
                    .iter()
                    .any(|a| a.id == u.id && a.version != u.version)
            })
            .count();
    }
    n
}

/// A newer Gimbal OS than the installed one (`git ls-remote`, as the
/// Library tab asks): its commit.
async fn system_waiting() -> Option<String> {
    let current = std::fs::read_to_string("/etc/nixos/flake.lock")
        .ok()
        .and_then(|t| gm_core::sysupdate::parse_lock(&t))?;
    match crate::library_page::latest(&crate::apps_page::Source::System, Some(&current)).await {
        crate::library_page::Latest::Known(rev) if rev != current.rev => Some(rev),
        _ => None,
    }
}

/// The session is in use (logind's idle hint isn't set, or isn't known).
fn active() -> bool {
    idle_seconds().is_none_or(|s| s < gm_core::deb_update::IDLE_ENOUGH)
}

/// A notification that stays until it's answered, with one action.
fn send_with(
    bus: &gio::DBusConnection,
    summary: &str,
    body: &str,
    action: &str,
) -> Result<u32, String> {
    use gio::prelude::*;
    let hints = glib::VariantDict::new(None);
    // Critical: it stays until it's dismissed (the spec says critical
    // notifications shouldn't expire on their own).
    hints.insert_value("urgency", &2u8.to_variant());
    hints.insert_value("desktop-entry", &crate::APP_ID.to_variant());
    let actions: Vec<&str> = vec!["default", action, "open", action];
    let params = glib::Variant::tuple_from_iter([
        "Gimbal Manager".to_variant(),
        0u32.to_variant(),
        crate::APP_ID.to_variant(),
        summary.to_variant(),
        body.to_variant(),
        actions.to_variant(),
        hints.end(),
        // Never expires.
        0i32.to_variant(),
    ]);
    let reply = bus
        .call_sync(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "Notify",
            Some(&params),
            Some(glib::VariantTy::new("(u)").expect("type")),
            gio::DBusCallFlags::NONE,
            10_000,
            gio::Cancellable::NONE,
        )
        .map_err(|e| e.to_string())?;
    Ok(reply.child_value(0).get::<u32>().unwrap_or(0))
}

/// Waits for the notification's answer: "Open Library" opens Gimbal
/// Manager there. Gives up after six days (a server that never says).
fn wait_for_answer(bus: &gio::DBusConnection, id: u32) {
    wait_then_open(bus, id, "--library");
}

/// Waits for the notification's answer; its action opens Gimbal Manager
/// with `flag`.
fn wait_then_open(bus: &gio::DBusConnection, id: u32, flag: &'static str) {
    let main = glib::MainLoop::new(None, false);
    let (m1, m2) = (main.clone(), main.clone());
    let _subscription = bus.subscribe_to_signal(
        None,
        Some("org.freedesktop.Notifications"),
        None,
        Some("/org/freedesktop/Notifications"),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let p = signal.parameters;
            if p.child_value(0).get::<u32>() != Some(id) {
                return;
            }
            match signal.signal_name {
                "ActionInvoked" => {
                    let action = p.child_value(1).get::<String>().unwrap_or_default();
                    println!("gimbal-manager: notification answered: {action}");
                    if action == "default" || action == "open" {
                        open_with(flag);
                    }
                    m1.quit();
                }
                "NotificationClosed" => {
                    println!("gimbal-manager: notification closed");
                    m1.quit();
                }
                _ => {}
            }
        },
    );
    glib::timeout_add_seconds_once(6 * 24 * 3600, move || m2.quit());
    main.run();
}

/// Starts Gimbal Manager on the Library tab, as its own transient user
/// service: a child of this run would be stopped with the timer's unit when
/// the run ends (seen in the build VM). Falls back to a plain start.
fn open_with(flag: &str) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("gimbal-manager"));
    let detached = std::process::Command::new("systemd-run")
        .args(["--user", "--collect", "--quiet", "--"])
        .arg(&exe)
        .arg(flag)
        .status()
        .is_ok_and(|s| s.success());
    if detached {
        return;
    }
    if let Err(e) = std::process::Command::new(exe).arg(flag).spawn() {
        eprintln!("gimbal-manager: couldn't open Gimbal Manager: {e}");
    }
}

/// One notification that stays until it's answered (H4's): `sent` runs once
/// it's shown, then this waits for the answer, whose action opens Gimbal
/// Manager with `flag`.
pub fn notify_once(
    summary: &str,
    body: &str,
    action: &str,
    flag: &'static str,
    sent: impl FnOnce(),
) -> Result<(), String> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| format!("no session bus: {e}"))?;
    let id = send_with(&bus, summary, body, action)?;
    println!("gimbal-manager: sent \"{summary}\" (notification {id})");
    sent();
    wait_then_open(&bus, id, flag);
    Ok(())
}

/// `--notify-updates`. `--now` sends it whatever the day (for testing).
pub fn notify(args: &[String]) -> glib::ExitCode {
    let now_flag = args.iter().any(|a| a == "--now");
    let now = now_local();
    let saturday_6am = latest_saturday(&now, 6);
    let last: i64 = std::fs::read_to_string(notified_file())
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0);
    let active = active();
    // The timing first (no network asked when it isn't time).
    if !now_flag && !gm_core::sysupdate::notify_due(now.to_unix(), saturday_6am, last, true, active)
    {
        println!("gimbal-manager: no notification due");
        return glib::ExitCode::SUCCESS;
    }
    let ctx = glib::MainContext::new();
    let newer = ctx
        .with_thread_default(|| ctx.block_on(system_waiting()))
        .ok()
        .flatten();
    let system = newer.is_some();
    // The nightly prepare stopped for space, and it's still short (M37).
    let needs_space = newer.as_deref().is_some_and(|rev| {
        crate::library_page::needs_space(&crate::apps_page::Source::System, rev)
    });
    let apps = apps_waiting();
    // Firmware waiting, from fwupd's hourly check (M15 AF4).
    let firmware = ctx
        .with_thread_default(|| ctx.block_on(gm_system::firmware::waiting()))
        .map(|w| w.len())
        .unwrap_or(0);
    // An automatic Maya update the window made says so in the same
    // notification (HANDOFF-20).
    let maya_path = gm_system::maya::record_path();
    let mut maya_record = gm_system::maya::read_record(&maya_path);
    let ready = gm_core::sysupdate::ready_text(system, apps, firmware);
    let anything_ready = ready.is_some();
    let Some((text, maya_line)) =
        gm_core::maya_update::notification(ready, maya_record.updated_to.as_deref())
    else {
        println!("gimbal-manager: nothing is waiting; no notification");
        return glib::ExitCode::SUCCESS;
    };
    let bus = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("gimbal-manager: no session bus: {e}");
            return glib::ExitCode::FAILURE;
        }
    };
    let body = if anything_ready {
        let base = gm_core::sysupdate::ready_body(needs_space);
        if maya_line.is_empty() {
            base.to_string()
        } else {
            format!("{maya_line}\n{base}")
        }
    } else {
        "Open Library to see your apps.".to_string()
    };
    let id = match send_with(&bus, &text, &body, "Open Library") {
        Ok(id) => id,
        Err(e) => {
            eprintln!("gimbal-manager: the notification failed: {e}");
            return glib::ExitCode::FAILURE;
        }
    };
    println!("gimbal-manager: sent \"{text}\" (notification {id})");
    if maya_record.updated_to.take().is_some() {
        gm_system::maya::write_record(&maya_path, &maya_record);
    }
    let _ = std::fs::create_dir_all(cache_dir());
    let _ = std::fs::write(notified_file(), now.to_unix().to_string());
    wait_for_answer(&bus, id);
    glib::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::latest_saturday;

    fn at(y: i32, m: i32, d: i32, h: i32, min: i32) -> glib::DateTime {
        glib::DateTime::from_local(y, m, d, h, min, 0.0).unwrap()
    }

    #[test]
    fn the_week_starts_on_saturday() {
        // Dec 5, 2026 is a Saturday.
        let sat_6 = at(2026, 12, 5, 6, 0).to_unix();
        assert_eq!(latest_saturday(&at(2026, 12, 5, 6, 0), 6), sat_6);
        assert_eq!(latest_saturday(&at(2026, 12, 5, 9, 30), 6), sat_6);
        assert_eq!(
            latest_saturday(&at(2026, 12, 8, 12, 0), 6),
            sat_6,
            "Tuesday"
        );
        assert_eq!(
            latest_saturday(&at(2026, 12, 11, 23, 59), 6),
            sat_6,
            "Friday"
        );
        // Saturday before 06:00 is still last week's.
        assert_eq!(
            latest_saturday(&at(2026, 12, 5, 5, 59), 6),
            at(2026, 11, 28, 6, 0).to_unix()
        );
        assert_eq!(
            latest_saturday(&at(2026, 12, 5, 3, 0), 1),
            at(2026, 12, 5, 1, 0).to_unix()
        );
    }
}
