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
//! M40 (gimbal-manager-prompts/M40-auto-update-switch.md): apps switched on
//! under **Update automatically** (`~/.config/gimbal-manager/
//! auto-update.json`) update in the same run:
//! - Flatpaks: every waiting update in one `flatpak update --system
//!   --noninteractive -y REF…` (and `--user`), with no password (Flatpak's
//!   own app-update rule); after a failure, one at a time, so each failure
//!   is named;
//! - Project Maya (HANDOFF-20): `gimbal-maya status --json`, then
//!   `gimbal-maya update --if-idle`. A Maya that's answering is left alone
//!   (exit 4) and marked; the hourly runs then retry Maya alone while the
//!   window's conditions hold, until it's done or the week is over. Gimbal
//!   never stops Maya for it. Off by default (D1);
//! - `.deb`s and AppImages (Part C): downloaded and checked here, then
//!   handed to gimbald by file descriptor (`StageUpdates`) for the nightly
//!   prepare; the next "Update now" installs them with Gimbal OS.
//!
//! What updated and what failed goes in the week's record
//! (`~/.cache/gimbal-manager/auto-updates.json`) for the notification and
//! the Library. A failure is tried again next week, never in a loop.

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
            let choices = choices();
            let path = gm_system::auto_update::week_path();
            let mut week = gm_system::auto_update::read_week(&path).for_week(m.week_start);
            maya_auto(&apps, m.week_start, &choices, &mut week);
            gm_system::auto_update::write_week(&path, &week);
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
    let choices = choices();
    let week_path = gm_system::auto_update::week_path();
    let mut week = gm_system::auto_update::read_week(&week_path).for_week(m.week_start);
    let ctx = glib::MainContext::new();
    let _ = ctx.with_thread_default(|| {
        ctx.block_on(async {
            use gm_core::auto_update::Switch;
            // M45 R6: M40's saved off choices become pinned entries before
            // the weekly run (and before any Gimbal OS update).
            sync_pins(&apps, &choices).await;
            for n in &apps.nixpkgs {
                if !choices.is_on(Switch::Nix, &n.attr) {
                    println!("{}: pinned; skipped", n.attr);
                }
            }
            for r in &apps.recipes {
                let kind = if r.id == gm_core::maya_setup::RECIPE {
                    Switch::Maya
                } else {
                    Switch::Recipe
                };
                if kind != Switch::Maya && !choices.is_on(kind, &r.id) {
                    println!("{}: pinned; skipped", r.id);
                }
            }
            for t in &apps.translated {
                if !choices.is_on(Switch::Translated, &t.id) {
                    println!("{}: pinned; skipped", t.id);
                }
            }
            // Every .deb: the cheap checks, then the weekly downloads. Pinned
            // apps are skipped entirely (M45, R2/B3).
            let debs: Vec<gm_core::apps::DebApp> = apps
                .debs
                .iter()
                .filter(|d| {
                    let on = choices.is_on(Switch::Deb, &d.id);
                    if !on {
                        println!("{}: pinned; skipped", d.id);
                    }
                    on
                })
                .cloned()
                .collect();
            let mut checks = crate::apps_page::check_debs(
                &crate::apps_page::Source::System,
                &debs,
                &index.deb_updates,
                true,
            );
            let saved = gm_system::deb_update::read_sources(&gm_system::deb_update::sources_path());
            for d in &debs {
                // Only the links that never name a version, which an app's
                // own updater never gives.
                let known = gm_core::deb_update::Known {
                    hand_list: &index.deb_updates,
                    saved: &saved,
                    own: &Default::default(),
                };
                let Some(q) = gm_core::deb_update::query(d, known) else {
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
            for (id, c) in &checks {
                if let Some(a) = &c.available {
                    println!("{id}: update available, version {}", a.version);
                }
            }
            // AppImages too, so the week's results are all ready. Pinned ones
            // aren't checked.
            use gm_system::appimage_update as u;
            let mut images = u::read_cache(&u::cache_path());
            let active_images: Vec<gm_core::apps::AppImageApp> = apps
                .appimages
                .iter()
                .filter(|a| {
                    let on = choices.is_on(Switch::AppImage, &a.id);
                    if !on {
                        println!("{}: pinned; skipped", a.id);
                    }
                    on
                })
                .cloned()
                .collect();
            if !active_images.is_empty() {
                let path = u::cache_path();
                images = u::check_all(
                    &active_images,
                    &images,
                    true,
                    Path::new("/nix/var/nix/gcroots/gimbal"),
                );
                u::write_cache(&path, &images);
            }
            // M40: the Flatpaks switched on update now; the .debs and
            // AppImages switched on go to gimbald for the next Gimbal OS
            // update.
            flatpak_auto(&gm_system::flatpak::Flatpak::system(), &choices, &mut week).await;
            stage_auto(&apps, &choices, &mut checks, &images, &mut week).await;
            // M49 D2: flake apps switched on, built here, then staged.
            stage_flakes(&apps, &choices, &mut week).await;
            gm_system::deb_update::write_cache(&gm_system::deb_update::cache_path(), &checks);
        })
    });
    maya_auto(&apps, m.week_start, &choices, &mut week);
    gm_system::auto_update::write_week(&week_path, &week);
    let _ = std::fs::create_dir_all(cache_dir());
    let _ = std::fs::write(last_run_file(), now().to_string());
    glib::ExitCode::SUCCESS
}

/// M49 D2: each flake app switched on whose branch has a later commit is
/// built as the user (nothing installs), then handed to gimbald for the
/// next Gimbal OS update. A build that fails is recorded for the week and
/// the installed commit stays.
/// M50 F2: why an update is held, when Gimbal's own checks of the new
/// version come out worse than the installed version's kept result. The
/// weekly run doesn't ask the assistant: nobody is there to see it, and it
/// may be a paid service.
fn held_by_screener(
    kind: gm_core::screen::Kind,
    id: &str,
    input: &gm_core::screen::Input,
) -> Option<String> {
    let places = gm_system::sandbox::Places::user();
    let kept = gm_system::screened::load(&gm_system::screened::path(&places.data))
        .remove(&gm_core::screen::key(kind, id))?;
    let known = gm_core::screen::known_publishers(&crate::apps_page::Source::System.index());
    let new = gm_core::screen::check(input, &known);
    gm_core::screen::worse(Some(&kept.screened), &[], &new, &[])
}

async fn stage_flakes(
    apps: &gm_core::apps::Apps,
    choices: &gm_core::auto_update::Choices,
    week: &mut gm_core::auto_update::Week,
) {
    use gm_core::auto_update::Switch;
    let staged = gm_system::auto_update::read_staged(Path::new(gm_system::auto_update::STAGED));
    let mut ready: Vec<gm_core::apps::FlakeApp> = Vec::new();
    for f in &apps.flakes {
        if !choices.is_on(Switch::Flake, &f.id) {
            continue;
        }
        let r = (!f.r#ref.is_empty()).then_some(f.r#ref.as_str());
        let m = match gm_system::flake::lock("nix", &gm_core::flake::with_ref(&f.url, r)).await {
            Ok(m) => m,
            Err(e) => {
                let why = match e {
                    gm_system::flake::LockError::NoFlake => {
                        "The project has no recipe any more.".into()
                    }
                    gm_system::flake::LockError::Failed(w) => w,
                };
                week.failed(&f.id, &f.name, &why);
                continue;
            }
        };
        let new = gm_core::apps::FlakeApp {
            rev: m.locked.rev.clone(),
            nar_hash: m.locked.nar_hash.clone(),
            last_modified: m.last_modified,
            ..f.clone()
        };
        if !gm_core::auto_update::flake_newer(&new, f)
            || staged
                .flakes
                .iter()
                .any(|s| s.id == f.id && s.rev == new.rev)
        {
            continue;
        }
        let locked = gm_core::flake::locked(&new.url, &new.rev);
        let cancel = gio::Cancellable::new();
        match gm_system::flake::build("nix", &locked, &new.attr, &cancel, |_| {}).await {
            Ok(_) => ready.push(new),
            Err(why) => week.failed(
                &f.id,
                &f.name,
                &format!("Its new commit didn't build: {why}"),
            ),
        }
    }
    if ready.is_empty() {
        return;
    }
    let result = match gm_system::Client::system().await {
        Ok(client) => client
            .stage_flakes(&ready, |e| {
                if let gm_system::Event::Log(l) = e {
                    println!("gimbald: {l}");
                }
            })
            .await
            .and_then(|o| if o.ok { Ok(o.message) } else { Err(o.message) }),
        Err(e) => Err(e),
    };
    match result {
        Ok(message) => println!("gimbal-manager: {message}"),
        Err(e) => {
            for f in &ready {
                week.failed(
                    &f.id,
                    &f.name,
                    &format!("Gimbal couldn't get it ready: {e}"),
                );
            }
        }
    }
}

/// Brings `apps-pinned.json` in step with the person's switches (M45 R6):
/// an app switched off before M45 (or out of step) is pinned through
/// gimbald, and old "off" Flatpaks are masked. Errors are logged; the
/// checks themselves still skip pinned apps by their choices.
async fn sync_pins(apps: &gm_core::apps::Apps, choices: &gm_core::auto_update::Choices) {
    use gm_core::auto_update::Switch;
    let path = Path::new(gm_core::pinned::PATH);
    let pinned = gm_core::pinned::parse(std::fs::read_to_string(path).ok().as_deref());
    let mut wanted: Vec<(String, bool)> = Vec::new();
    let mut consider = |id: &str, kind: Switch| {
        let want = !choices.is_on(kind, id);
        if want != pinned.contains_key(id) {
            wanted.push((id.to_string(), want));
        }
    };
    for n in &apps.nixpkgs {
        consider(&n.attr, Switch::Nix);
    }
    for r in &apps.recipes {
        consider(
            &r.id,
            if r.id == gm_core::maya_setup::RECIPE {
                Switch::Maya
            } else {
                Switch::Recipe
            },
        );
    }
    for t in &apps.translated {
        consider(&t.id, Switch::Translated);
    }
    for d in &apps.debs {
        consider(&d.id, Switch::Deb);
    }
    for a in &apps.appimages {
        consider(&a.id, Switch::AppImage);
    }
    if !wanted.is_empty() {
        match gm_system::Client::system().await {
            Ok(client) => match client.set_pinned(&wanted, |_| {}).await {
                Ok(o) if o.ok => println!("gimbal-manager: {}", o.message),
                Ok(o) => eprintln!("gimbal-manager: couldn't pin apps: {}", o.message),
                Err(e) => eprintln!("gimbal-manager: couldn't pin apps: {e}"),
            },
            Err(e) => eprintln!("gimbal-manager: couldn't pin apps: {e}"),
        }
    }
    let flatpak = gm_system::flatpak::Flatpak::system();
    if let Ok(installed) = flatpak.installed() {
        for a in installed {
            if !choices.is_on(Switch::Flatpak, &a.id)
                && let Err(e) = flatpak.mask(&a).await
            {
                eprintln!("gimbal-manager: couldn't mask {}: {e}", a.id);
            }
        }
    }
}

/// The person's automatic-update choices, after D2's Maya carry-over.
fn choices() -> gm_core::auto_update::Choices {
    gm_system::auto_update::load(
        &gm_system::auto_update::path(),
        gm_system::auto_update::maya_cloned(&gm_system::maya::data_home()),
    )
}

/// Project Maya in the weekly window (HANDOFF-20), when it's set up.
fn maya_auto(
    apps: &gm_core::apps::Apps,
    week_start: u64,
    choices: &gm_core::auto_update::Choices,
    week: &mut gm_core::auto_update::Week,
) {
    use gm_system::maya;
    let program = PathBuf::from(gm_core::maya_setup::GIMBAL_MAYA);
    if apps.recipe(gm_core::maya_setup::RECIPE).is_none()
        || !maya::set_up(&program, &maya::data_home())
    {
        return;
    }
    let on = choices.is_on(
        gm_core::auto_update::Switch::Maya,
        gm_core::auto_update::MAYA,
    );
    maya_auto_with(&program, &maya::record_path(), week_start, on, week);
}

/// Asks for Maya's latest release and, when it's newer and Maya's switch is
/// on (M40), installs it while Maya isn't answering (`gimbal-maya update
/// --if-idle`). Off, Maya is checked and listed, never installed here. The
/// record keeps the status for the notification's count and the week Maya
/// was busy (retried hourly); the week's record, what was updated or
/// failed.
pub(crate) fn maya_auto_with(
    program: &Path,
    path: &Path,
    week_start: u64,
    on: bool,
    week: &mut gm_core::auto_update::Week,
) {
    use gm_core::maya_update::{self as mu, Ran};
    use gm_system::maya;
    if !on {
        println!("maya: pinned; skipped");
        return;
    }
    let mut record = maya::read_record(path);
    let status = match maya::status(program) {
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
        maya::write_record(path, &record);
        return;
    };
    println!("maya: {from} -> {to} is available; installing it while Maya isn't answering");
    let (code, text) = maya::update_blocking(program, true);
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        println!("maya: {line}");
    }
    match mu::ran(code) {
        Ran::Done => {
            record.waiting_week = None;
            record.status = Some(mu::Status {
                installed: Some(to),
                newer: false,
                summary: None,
                ..status
            });
            week.updated(mu::NAME);
        }
        Ran::Skipped => record.waiting_week = Some(week_start),
        // Not retried hourly: next week's run, or Update in the Library.
        Ran::Failed => {
            record.waiting_week = None;
            let why = text
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim_start_matches("gimbal-maya: ").to_string())
                .unwrap_or_else(|| "gimbal-maya update failed".into());
            week.failed(gm_core::auto_update::MAYA, mu::NAME, &why);
        }
    }
    maya::write_record(path, &record);
}

/// The Flatpaks with an update waiting and their switch on, updated in one
/// command per installation (M40 Part B). Runtimes come with their apps.
/// After a failure, each one alone, so each failure has its own reason.
pub(crate) async fn flatpak_auto(
    flatpak: &gm_system::flatpak::Flatpak,
    choices: &gm_core::auto_update::Choices,
    week: &mut gm_core::auto_update::Week,
) {
    use gm_core::auto_update::Switch;
    use gm_core::flatpak::Installation;
    let installed = match flatpak.installed() {
        Ok(i) => i,
        Err(e) => {
            println!("flatpak: {e}");
            return;
        }
    };
    if installed.is_empty() {
        return;
    }
    let Some(updates) = flatpak.updates_cached(true) else {
        println!("flatpak: Flathub couldn't be asked for updates");
        return;
    };
    let waiting: Vec<&gm_core::flatpak::Installed> = installed
        .iter()
        .filter(|a| {
            updates
                .iter()
                .any(|u| u.id == a.id && u.version != a.version)
        })
        .collect();
    let mut changed = false;
    for inst in [Installation::System, Installation::User] {
        let mut group = Vec::new();
        for a in waiting.iter().filter(|a| a.installation == inst) {
            if choices.is_on(Switch::Flatpak, &a.id) {
                group.push(*a);
            } else {
                println!("{}: pinned; skipped", a.id);
            }
        }
        if group.is_empty() {
            continue;
        }
        changed = true;
        let refs: Vec<String> = group.iter().map(|a| a.app_ref()).collect();
        let mut args: Vec<&str> = vec!["update", inst.flag(), "--noninteractive", "-y"];
        args.extend(refs.iter().map(String::as_str));
        println!("flatpak: updating {}", refs.join(" "));
        match flatpak.run(&args, |l| println!("flatpak: {l}")).await {
            Ok(()) => group.iter().for_each(|a| week.updated(a.display_name())),
            Err(e) if group.len() == 1 => {
                println!("{}: {e}", group[0].id);
                week.failed(&group[0].id, group[0].display_name(), &e);
            }
            Err(e) => {
                println!("flatpak: {e}; trying each app alone");
                for a in group {
                    match flatpak.update(Some(a), |l| println!("flatpak: {l}")).await {
                        Ok(()) => week.updated(a.display_name()),
                        Err(e) => {
                            println!("{}: {e}", a.id);
                            week.failed(&a.id, a.display_name(), &e);
                        }
                    }
                }
            }
        }
    }
    // The Library's list of updates, fresh after the change.
    if changed {
        let _ = flatpak.updates_cached(true);
    }
}

/// Part C: the `.deb` and AppImage updates switched on, downloaded as the
/// person and checked as Update checks them, then handed to gimbald for the
/// nightly prepare. One already handed over at the same version is left.
async fn stage_auto(
    apps: &gm_core::apps::Apps,
    choices: &gm_core::auto_update::Choices,
    checks: &mut std::collections::BTreeMap<String, gm_system::deb_update::DebCheck>,
    images: &std::collections::BTreeMap<String, gm_system::appimage_update::UpdateCheck>,
    week: &mut gm_core::auto_update::Week,
) {
    use gm_core::auto_update::Switch;
    let staged = gm_system::auto_update::read_staged(Path::new(gm_system::auto_update::STAGED));
    let already = |id: &str, version: &str| {
        staged
            .debs
            .iter()
            .any(|d| d.id == id && d.version == version)
            || staged
                .appimages
                .iter()
                .any(|a| a.id == id && a.version == version)
    };
    let downloads = cache_dir().join("downloads");
    // (file, kind, url), and (id, name) for the record.
    let mut files: Vec<(PathBuf, String, String)> = Vec::new();
    let mut who: Vec<(String, String)> = Vec::new();
    let mut throwaway: Vec<PathBuf> = Vec::new();
    for d in &apps.debs {
        // The apt bridge's apps update through their own app (M30).
        if d.updated_by.is_some() {
            continue;
        }
        if !choices.is_on(Switch::Deb, &d.id) {
            println!("{}: pinned; skipped", d.id);
            continue;
        }
        let name = if d.summary.is_empty() {
            d.id.clone()
        } else {
            d.summary.clone()
        };
        let Some(check) = checks.get_mut(&d.id) else {
            continue;
        };
        let Some(available) = check
            .available
            .clone()
            .filter(|a| gm_core::debver::is_newer(&a.version, &d.version))
        else {
            continue;
        };
        if already(&d.id, &available.version) {
            println!(
                "{}: {} is ready for the next Gimbal OS update",
                d.id, available.version
            );
            continue;
        }
        let file = match check.downloaded.clone().filter(|p| p.is_file()) {
            Some(f) => f,
            None => {
                match gm_system::appimage_update::download(&available, &downloads, |_| {}).await {
                    Ok(f) => f,
                    Err(e) => {
                        println!("{}: {e}", d.id);
                        week.failed(&d.id, &name, &e);
                        continue;
                    }
                }
            }
        };
        let checked = {
            let (f, id, installed) = (file.clone(), d.id.clone(), d.version.clone());
            gio::spawn_blocking(move || crate::apps_page::check_download(&f, &id, &installed))
                .await
                .unwrap_or_else(|_| Err("Reading the download failed.".into()))
        };
        // M50 F2: an update that checks worse than the installed version
        // is held, with the reason on its Library row; the app's page can
        // still update it.
        if checked.is_ok() {
            let (f, url) = (file.clone(), available.url.clone());
            let input = gio::spawn_blocking(move || {
                gm_system::inspect_deb(&f, "dpkg-deb").ok().map(|p| {
                    gm_core::screen::Input::from_deb(
                        &p.control.package,
                        Some(&url),
                        &p.files,
                        &p.setgid,
                        &p.setuid,
                        &p.script_text,
                    )
                })
            })
            .await
            .ok()
            .flatten();
            if let Some(why) =
                input.and_then(|i| held_by_screener(gm_core::screen::Kind::Deb, &d.id, &i))
            {
                println!("{}: held: {why}", d.id);
                week.failed(&d.id, &name, &why);
                continue;
            }
        }
        match checked {
            Ok(version) => {
                println!("{}: downloaded {version} (checked)", d.id);
                // Kept for the Library's own Update too.
                check.downloaded = Some(file.clone());
                files.push((file, "deb".into(), available.url.clone()));
                who.push((d.id.clone(), name));
            }
            Err(e) => {
                println!("{}: {e}", d.id);
                let _ = std::fs::remove_file(&file);
                check.downloaded = None;
                week.failed(&d.id, &name, &e);
            }
        }
    }
    for a in &apps.appimages {
        if !choices.is_on(Switch::AppImage, &a.id) {
            println!("{}: pinned; skipped", a.id);
            continue;
        }
        let Some(available) = images.get(&a.id).and_then(|c| c.available.clone()) else {
            continue;
        };
        if already(&a.id, &available.version) {
            println!(
                "{}: {} is ready for the next Gimbal OS update",
                a.id, available.version
            );
            continue;
        }
        let file = match gm_system::appimage_update::download(&available, &downloads, |_| {}).await
        {
            Ok(f) => f,
            Err(e) => {
                println!("{}: {e}", a.id);
                week.failed(&a.id, &a.name, &e);
                continue;
            }
        };
        let checked = {
            let path = file.clone();
            gio::spawn_blocking(move || gm_system::inspect_appimage(&path, "unsquashfs"))
                .await
                .unwrap_or_else(|_| Err("Reading the download failed.".into()))
        };
        if let Ok(p) = &checked
            && p.meta.id == a.id
            && let Some(why) = held_by_screener(
                gm_core::screen::Kind::AppImage,
                &a.id,
                &gm_core::screen::Input::from_link(
                    gm_core::screen::Kind::AppImage,
                    &a.name,
                    Some(&available.url),
                ),
            )
        {
            println!("{}: held: {why}", a.id);
            let _ = std::fs::remove_file(&file);
            week.failed(&a.id, &a.name, &why);
            continue;
        }
        match checked {
            Ok(p) if p.meta.id == a.id => {
                println!("{}: downloaded {} (checked)", a.id, p.meta.version);
                files.push((file.clone(), "appimage".into(), available.url.clone()));
                who.push((a.id.clone(), a.name.clone()));
                throwaway.push(file);
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&file);
                week.failed(
                    &a.id,
                    &a.name,
                    "The download is a different app, so it wasn't used.",
                );
            }
            Err(e) => {
                let _ = std::fs::remove_file(&file);
                week.failed(&a.id, &a.name, &e);
            }
        }
    }
    if files.is_empty() {
        return;
    }
    let result = match gm_system::Client::system().await {
        Ok(client) => client
            .stage_updates(&files, |e| {
                if let gm_system::Event::Log(l) = e {
                    println!("gimbald: {l}");
                }
            })
            .await
            .and_then(|o| if o.ok { Ok(o.message) } else { Err(o.message) }),
        Err(e) => Err(e),
    };
    match result {
        Ok(message) => println!("gimbal-manager: {message}"),
        Err(e) => {
            println!("gimbal-manager: couldn't hand the app updates to Gimbal: {e}");
            for (id, name) in &who {
                week.failed(id, name, &format!("Gimbal couldn't get it ready: {e}"));
            }
        }
    }
    // Gimbal's own cache files: deleted, not trashed. (A .deb stays for
    // the Library's Update until it installs.)
    for f in throwaway {
        let _ = std::fs::remove_file(f);
    }
}

fn notified_file() -> PathBuf {
    cache_dir().join("weekly-notified")
}

/// How many installed apps have an update waiting, from the checks'
/// caches (the weekly run and Gimbal Manager keep them), and Flatpak's.
fn apps_waiting(choices: &gm_core::auto_update::Choices) -> usize {
    use gm_core::auto_update::Switch;
    let Ok(apps) = gm_system::installed(Path::new("/etc/nixos")) else {
        return 0;
    };
    let debs = gm_system::deb_update::read_cache(&gm_system::deb_update::cache_path());
    let mut n = apps
        .debs
        .iter()
        // Apps the apt bridge's launcher updates (M30) tell you themselves;
        // pinned apps aren't waiting either (M45, B6).
        .filter(|d| d.updated_by.is_none())
        .filter(|d| choices.is_on(Switch::Deb, &d.id))
        .filter(|d| {
            debs.get(&d.id)
                .and_then(|c| c.available.as_ref())
                .is_some_and(|a| gm_core::debver::is_newer(&a.version, &d.version))
        })
        .count();
    // Project Maya's update, from the weekly run's and the Library's record.
    if apps.recipe(gm_core::maya_setup::RECIPE).is_some()
        && choices.is_on(Switch::Maya, gm_core::maya_setup::RECIPE)
        && gm_system::maya::read_record(&gm_system::maya::record_path()).newer()
    {
        n += 1;
    }
    let images = gm_system::appimage_update::read_cache(&gm_system::appimage_update::cache_path());
    n += apps
        .appimages
        .iter()
        .filter(|a| choices.is_on(Switch::AppImage, &a.id))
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
            .filter(|u| choices.is_on(Switch::Flatpak, &u.id))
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
    let source = crate::apps_page::Source::System;
    let current = crate::library_page::installed(&source)?;
    match crate::library_page::latest(&source, Some(&current)).await {
        crate::library_page::Latest::Known(rev) if rev != current.rev => Some(rev),
        _ => None,
    }
}

/// Everything waiting, given the newer Gimbal OS (if any): the Saturday
/// notice and the update icon both count with this (M38), so they never
/// disagree. The tests' stand-in folder says how many apps and devices in
/// `apps-waiting` and `firmware-waiting`.
pub(crate) async fn waiting_from(
    source: &crate::apps_page::Source,
    newer: Option<String>,
) -> gm_core::update_icon::Waiting {
    let (apps, firmware) = match source {
        crate::apps_page::Source::Fake(dir) => {
            let n = |f: &str| {
                std::fs::read_to_string(dir.join(f))
                    .ok()
                    .and_then(|t| t.trim().parse().ok())
                    .unwrap_or(0)
            };
            (n("apps-waiting"), n("firmware-waiting"))
        }
        crate::apps_page::Source::System => (
            apps_waiting(&choices()),
            // Firmware waiting, from fwupd's hourly check (M15 AF4).
            gm_system::firmware::waiting().await.len(),
        ),
    };
    // The nightly prepare stopped for space, and it's still short (M37).
    let needs_space = newer
        .as_deref()
        .is_some_and(|rev| crate::library_page::needs_space(source, rev));
    let os = newer
        .as_deref()
        .map(|rev| crate::library_page::os_line(source, rev));
    gm_core::update_icon::Waiting {
        newer,
        apps,
        firmware,
        needs_space,
        os,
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
pub(crate) fn open_with(flag: &str) {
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
    let waiting = ctx
        .with_thread_default(|| {
            ctx.block_on(async {
                let newer = system_waiting().await;
                waiting_from(&crate::apps_page::Source::System, newer).await
            })
        })
        .unwrap_or_default();
    let system = waiting.newer.is_some();
    let needs_space = waiting.needs_space;
    let choices = choices();
    // What the window updated, what failed and what's ready with the next
    // Gimbal OS update: one line, in the same notification (M40, D5).
    // A Maya update recorded by 0.48's weekly run counts too.
    let maya_path = gm_system::maya::record_path();
    let mut maya_record = gm_system::maya::read_record(&maya_path);
    let week_path = gm_system::auto_update::week_path();
    let mut week = gm_system::auto_update::read_week(&week_path);
    if maya_record.updated_to.is_some() {
        week.updated(gm_core::maya_update::NAME);
    }
    let prepared_apps: Vec<String> =
        crate::library_page::prepared_apps(&crate::apps_page::Source::System)
            .into_iter()
            .filter(|a| !choices.off.iter().any(|o| o == &a.id))
            .map(|a| a.name)
            .collect();
    let ready = waiting.title();
    let anything_ready = ready.is_some();
    let failed: Vec<String> = week.failed.iter().map(|f| f.name.clone()).collect();
    let line = if week.updated.is_empty() && failed.is_empty() {
        None
    } else {
        let mut ready_names: Vec<String> = Vec::new();
        if system {
            ready_names.push("Gimbal OS".into());
        }
        ready_names.extend(prepared_apps);
        gm_core::auto_update::week_line(&week.updated, &failed, &ready_names)
    };
    let Some((text, week_line)) = gm_core::auto_update::notification(ready, line) else {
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
        if week_line.is_empty() {
            base.to_string()
        } else {
            format!("{week_line}\n{base}")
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
    // Told: the updates aren't news any more (failures stay for the
    // Library until next week's run).
    if !week.updated.is_empty() {
        week.updated.clear();
        gm_system::auto_update::write_week(&week_path, &week);
    }
    let _ = std::fs::create_dir_all(cache_dir());
    let _ = std::fs::write(notified_file(), now.to_unix().to_string());
    wait_for_answer(&bus, id);
    glib::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::latest_saturday;
    use gm_core::auto_update::{Choices, MAYA, Week};
    use gm_system::flatpak::{Flatpak, testing};
    use std::path::{Path, PathBuf};

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "gimbal-weekly-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn block<T>(f: impl std::future::Future<Output = T>) -> T {
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| ctx.block_on(f)).unwrap()
    }

    fn update_line(id: &str, version: &str) -> String {
        format!("{id}\t{version}\tstable\tx86_64\tflathub\tapp/{id}/x86_64/stable\n")
    }

    fn calls(d: &Path) -> Vec<String> {
        std::fs::read_to_string(d.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("update"))
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn flatpaks_switched_on_update_together_and_the_rest_wait() {
        let d = scratch("flatpak");
        testing::install(&d);
        let f = Flatpak::fake(&d);
        std::fs::write(
            d.join("apps.tsv"),
            testing::row("org.mozilla.firefox", "Firefox", "140", "system")
                + &testing::row("org.gimp.GIMP", "GIMP", "3.0", "system")
                + &testing::row("org.example.Off", "Off App", "1.0", "system")
                + &testing::row("org.example.Mine", "Mine", "2.0", "user")
                + &testing::row("org.example.Same", "Same", "5.0", "system"),
        )
        .unwrap();
        std::fs::write(
            d.join("updates.tsv"),
            update_line("org.mozilla.firefox", "141")
                + &update_line("org.gimp.GIMP", "3.1")
                + &update_line("org.example.Off", "1.1")
                + &update_line("org.example.Mine", "2.1"),
        )
        .unwrap();
        let mut choices = Choices::default();
        choices.set("org.example.Off", false);
        let mut week = Week::default();
        block(super::flatpak_auto(&f, &choices, &mut week));
        assert_eq!(
            calls(&d),
            [
                "update --system --noninteractive -y app/org.mozilla.firefox/x86_64/stable app/org.gimp.GIMP/x86_64/stable",
                "update --user --noninteractive -y app/org.example.Mine/x86_64/stable",
            ]
        );
        assert_eq!(week.updated, ["Firefox", "GIMP", "Mine"]);
        assert!(week.failed.is_empty());
        let after = f.installed().unwrap();
        let v = |id: &str| after.iter().find(|a| a.id == id).unwrap().version.clone();
        assert_eq!(v("org.mozilla.firefox"), "141");
        assert_eq!(v("org.example.Off"), "1.0", "switched off: still waiting");
        assert_eq!(f.updates().unwrap().len(), 1, "it stays listed");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_flatpak_is_recorded_and_the_others_still_update() {
        let d = scratch("flatpak-fail");
        testing::install(&d);
        let f = Flatpak::fake(&d);
        std::fs::write(
            d.join("apps.tsv"),
            testing::row("org.mozilla.firefox", "Firefox", "140", "system")
                + &testing::row("us.zoom.Zoom", "Zoom", "6.0", "system"),
        )
        .unwrap();
        std::fs::write(
            d.join("updates.tsv"),
            update_line("org.mozilla.firefox", "141") + &update_line("us.zoom.Zoom", "6.1"),
        )
        .unwrap();
        std::fs::write(d.join("fail-us.zoom.Zoom"), "").unwrap();
        let mut week = Week::default();
        block(super::flatpak_auto(&f, &Choices::default(), &mut week));
        // Together first, then each alone: one try each, no loop.
        assert_eq!(calls(&d).len(), 3, "{:?}", calls(&d));
        assert_eq!(week.updated, ["Firefox"]);
        assert_eq!(week.failed.len(), 1);
        assert_eq!(week.failed[0].id, "us.zoom.Zoom");
        assert_eq!(
            week.failure("us.zoom.Zoom"),
            Some("Failed to update us.zoom.Zoom: Could not connect to flathub")
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A stand-in `gimbal-maya`: status says 1.2.11 → 1.2.14; update logs
    /// its arguments and exits with the code in `update-exit` (0 if none).
    fn fake_maya(d: &Path) -> PathBuf {
        let program = d.join("gimbal-maya");
        gm_system::write_script(
            &program,
            &format!(
                "#!/bin/sh\nd='{}'\ncase \"$1\" in\n  status) echo '{{\"installed\": \"v1.2.11\", \"latest\": \"v1.2.14\", \"newer\": true, \"running\": false, \"error\": null, \"summary\": null}}' ;;\n  update) echo \"$*\" >> \"$d/maya-calls\"; code=$(cat \"$d/update-exit\" 2>/dev/null || echo 0); [ \"$code\" = 1 ] && echo 'gimbal-maya: the build failed'; exit $code ;;\nesac\n",
                d.display()
            ),
        )
        .unwrap();
        program
    }

    fn maya_calls(d: &Path) -> Vec<String> {
        std::fs::read_to_string(d.join("maya-calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn maya_updates_only_when_switched_on_and_waits_while_answering() {
        let d = scratch("maya");
        let program = fake_maya(&d);
        let record = d.join("maya-update.json");
        // Off (the default for a new setup) now means pinned (M45): not
        // even checked, never installed.
        let mut week = Week::default();
        let off = Choices::default().is_on(gm_core::auto_update::Switch::Maya, MAYA);
        assert!(!off);
        super::maya_auto_with(&program, &record, 100, off, &mut week);
        assert!(maya_calls(&d).is_empty());
        assert!(week.updated.is_empty());
        assert!(
            !gm_system::maya::read_record(&record).newer(),
            "pinned: skipped entirely"
        );
        // On, Maya answering: exit 4, kept for the hourly retry.
        std::fs::write(d.join("update-exit"), "4").unwrap();
        super::maya_auto_with(&program, &record, 100, true, &mut week);
        assert_eq!(maya_calls(&d), ["update --if-idle"]);
        let r = gm_system::maya::read_record(&record);
        assert!(r.retry_due(100));
        assert!(week.updated.is_empty() && week.failed.is_empty());
        // The retry, Maya idle now: done.
        std::fs::write(d.join("update-exit"), "0").unwrap();
        super::maya_auto_with(&program, &record, 100, true, &mut week);
        assert_eq!(week.updated, ["Project Maya"]);
        assert!(!gm_system::maya::read_record(&record).retry_due(100));
        // A failure is recorded with its reason, and not retried hourly.
        std::fs::write(d.join("update-exit"), "1").unwrap();
        let mut week = Week::default();
        super::maya_auto_with(&program, &record, 200, true, &mut week);
        assert_eq!(week.failure(MAYA), Some("the build failed"));
        assert!(!gm_system::maya::read_record(&record).retry_due(200));
        let _ = std::fs::remove_dir_all(&d);
    }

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
