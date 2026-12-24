// SPDX-License-Identifier: GPL-3.0-or-later
//! Updating Gimbal OS and preparing its next update (gimbal-manager-
//! prompts/P5e-system-updates.md, S1, S3, S5). The rules (reading the lock,
//! the kernel guard, the prepared record) are in `gm_core::sysupdate`; this
//! runs the commands.

use std::path::{Path, PathBuf};

use gm_core::apps::Apps;
use gm_core::auto_update::{self as au, LeftOut, ReadyApp};
use gm_core::sysupdate::{self as su, Prepared};
use gm_core::versions as v;

use crate::Config;
use crate::run;
use crate::service::{Job, read_apps, rebuild, set_root, write_apps};

pub(crate) const FEATURES: [&str; 2] = ["--extra-experimental-features", "nix-command flakes"];

fn lock_path(c: &Config) -> PathBuf {
    c.config_dir.join("flake.lock")
}

fn kernel_skip_path(c: &Config) -> PathBuf {
    c.config_dir.join("kernel-skip.json")
}

pub fn prepared_dir(c: &Config) -> PathBuf {
    c.state_dir.join("prepared")
}

fn toplevel(dir: &Path) -> String {
    format!(
        "{}#nixosConfigurations.gimbal.config.system.build.toplevel",
        dir.display()
    )
}

fn read_optional(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Puts a file back as it was (or removes it, when it wasn't there).
fn restore(path: &Path, text: &Option<String>) {
    match text {
        Some(t) => {
            let _ = std::fs::write(path, t);
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn date(seconds: Option<i64>) -> String {
    seconds
        .and_then(|s| glib::DateTime::from_unix_local(s).ok())
        .and_then(|d| d.format("%b %d %Y").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "date unknown".into())
}

fn running_kernel(c: &Config) -> String {
    let release = c.kernel_release.clone().unwrap_or_else(|| {
        std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default()
    });
    su::running_version(&release)
}

/// The dry run of the system at `target` (S3, M37): the kernel it would
/// compile, if any, and how much it fetches.
async fn dry_run(job: &mut Job, dir: &Path, extra: &[&str]) -> Result<su::DryRun, String> {
    let c = job.config().clone();
    let target = toplevel(dir);
    let mut argv: Vec<&str> = vec![c.nix.as_str()];
    argv.extend(FEATURES);
    argv.extend(["build", "--dry-run", target.as_str()]);
    argv.extend(extra);
    let out = run::output(&argv).await?;
    let text = format!("{}\n{}", out.stdout, out.stderr);
    if !out.ok {
        // The whole error goes to the job's log; the message gets its gist.
        for line in out.stderr.lines() {
            job.log(line);
        }
        return Err(format!(
            "Checking the update failed: {}",
            su::nix_error(&text)
        ));
    }
    Ok(su::read_dry_run(&text))
}

/// Free bytes on the store's drive (`df`). The tests' file `free-bytes`
/// says how many; without it there's plenty. `None` when `df` didn't
/// answer: then nothing is stopped for space.
async fn free_bytes(c: &Config) -> Option<u64> {
    if c.test_session {
        return match std::fs::read_to_string(c.state_dir.join("free-bytes")) {
            Ok(t) => t.trim().parse().ok(),
            Err(_) => Some(u64::MAX),
        };
    }
    run::output(&["df", "-B1", "--output=avail", "/nix"])
        .await
        .ok()
        .filter(|o| o.ok)
        .and_then(|o| {
            o.stdout
                .lines()
                .nth(1)
                .and_then(|l| l.trim().parse::<u64>().ok())
        })
}

/// M37: whether the new system fits beside the old one. Its size is what
/// the dry run fetches, unpacked, plus a margin (`su::space_needed`); 10 GB
/// when Nix didn't say.
async fn space_check(job: &mut Job, dry: &su::DryRun) -> Result<(), su::Space> {
    let c = job.config().clone();
    let need = su::space_needed(dry.unpacked);
    match dry.unpacked {
        Some(u) => job.log(&format!(
            "The update fetches {} ({} unpacked); it needs {} free",
            gm_core::drives::size_label(dry.download.unwrap_or(0)),
            gm_core::drives::size_label(u),
            gm_core::drives::size_label(need)
        )),
        None => job.log(&format!(
            "Couldn't read the update's size from Nix; using {}",
            gm_core::drives::size_label(need)
        )),
    }
    let Some(free) = free_bytes(&c).await else {
        job.log("Couldn't tell how much space is free; going ahead");
        return Ok(());
    };
    job.log(&format!(
        "{} free on the store's drive",
        gm_core::drives::size_label(free)
    ));
    if free < need {
        Err(su::Space { need, free })
    } else {
        Ok(())
    }
}

use su::kernel_message;

/// What "Update now" changed, to put back when it fails: the lock, the
/// kernel guard's file, and (M40) `apps.json` and the roots of the app
/// updates it took from the prepare.
struct Undo {
    lock: PathBuf,
    lock_text: String,
    skip: PathBuf,
    skip_text: Option<String>,
    apps_text: Option<String>,
    apps_changed: bool,
    roots: Vec<(String, Option<String>)>,
    /// M41: `apps-held.json` as it was.
    held: PathBuf,
    held_text: Option<String>,
}

impl Undo {
    async fn put_back(&self, c: &Config, msg: String) -> Result<String, String> {
        restore(&self.lock, &Some(self.lock_text.clone()));
        restore(&self.skip, &self.skip_text);
        restore(&self.held, &self.held_text);
        if self.apps_changed {
            let _ = write_apps(c, self.apps_text.as_deref());
            for (id, old) in &self.roots {
                let _ = set_root(c, id, old.as_deref()).await;
            }
        }
        Err(msg)
    }
}

fn read_prepared(c: &Config) -> Prepared {
    read_optional(&prepared_dir(c).join("state.json"))
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// "Zoom 6.1 and Obsidian 1.9.0".
fn ready_words(ready: &[ReadyApp]) -> String {
    let names: Vec<String> = ready
        .iter()
        .map(|r| format!("{} {}", r.name, r.version))
        .collect();
    au::and_list(&names)
}

/// The staged updates put into a copy of `installed` (`au::merge`). One
/// whose file is gone from the store is left out and dropped from the staged
/// ones, so the weekly run gets it again: it never stops the rest. Returns
/// the apps, what went in, and what's missing.
async fn merge_staged(
    job: &mut Job,
    installed: &Apps,
    mut staged: au::Staged,
    pinned: &[String],
) -> (Apps, Vec<ReadyApp>, Vec<ReadyApp>) {
    let c = job.config().clone();
    let mut merged = installed.clone();
    let ready = au::merge(&mut merged, &staged, pinned);
    let (ready, gone): (Vec<ReadyApp>, Vec<ReadyApp>) = ready.into_iter().partition(|r| {
        !staged.is_file(&r.id)
            || crate::staged::store_path(&c, &r.id).is_some_and(|p| Path::new(&p).exists())
    });
    if gone.is_empty() {
        return (merged, ready, gone);
    }
    job.log(&format!(
        "Couldn't find the files of: {}",
        ready_words(&gone)
    ));
    let ids: Vec<String> = gone.iter().map(|r| r.id.clone()).collect();
    crate::staged::drop_ids(&c, &ids).await;
    for id in &ids {
        staged.remove(id);
    }
    let mut merged = installed.clone();
    let ready = au::merge(&mut merged, &staged, pinned);
    (merged, ready, gone)
}

/// What the message says about app updates whose files are gone.
fn gone_words(gone: &[ReadyApp]) -> String {
    let (s, they, them) = match gone.len() {
        0 => return String::new(),
        1 => ("", "it was", "it"),
        _ => ("s", "they were", "them"),
    };
    format!(
        " The update{s} for {} couldn't be found, so {they} left out. Gimbal downloads {them} again with the next weekly check.",
        ready_words(gone)
    )
}

/// The name a flake app's package builds under (`pengvin-0.3.1`), asked of
/// the project's flake at the commit being built.
async fn flake_package(c: &Config, app: &gm_core::apps::FlakeApp) -> Option<String> {
    let name = format!("{}.name", gm_core::flake::installable(app));
    let mut argv: Vec<&str> = vec![c.nix.as_str()];
    argv.extend(FEATURES);
    argv.extend(["eval", "--raw", name.as_str()]);
    argv.extend(["--option", "accept-flake-config", "false"]);
    let out = run::output(&argv).await.ok().filter(|o| o.ok)?;
    Some(out.stdout.trim().to_string()).filter(|n| !n.is_empty())
}

/// S1: update to the followed branch's newest commit and switch. With M40,
/// the `.deb` and AppImage updates the nightly prepare built in go in too
/// (D3 (a)), also when Gimbal OS itself has nothing newer. However it fails,
/// the lock is what it was: the next rebuild of any kind would build a moved
/// one, with no kernel or space check.
pub async fn update(job: &mut Job, keep_kernel: bool) -> Result<String, String> {
    let lock = lock_path(job.config());
    let before = read_optional(&lock).ok_or("This computer has no Gimbal OS lock file.")?;
    let result = move_and_switch(job, keep_kernel, before.clone()).await;
    if result.is_err() {
        restore(&lock, &Some(before));
    }
    result
}

async fn move_and_switch(
    job: &mut Job,
    keep_kernel: bool,
    before_text: String,
) -> Result<String, String> {
    let c = job.config().clone();
    let lock = lock_path(&c);
    let skip = kernel_skip_path(&c);
    let skip_before = read_optional(&skip);
    let before = su::parse_lock(&before_text).ok_or("The lock file can't be read.")?;
    job.progress(0.05, "Checking for a newer Gimbal OS");
    let dir = c.config_dir.display().to_string();
    let mut argv: Vec<&str> = vec![c.nix.as_str()];
    argv.extend(FEATURES);
    argv.extend(["flake", "update", "gimbal", "--flake", dir.as_str()]);
    let out = run::output(&argv).await?;
    for l in out.stderr.lines().chain(out.stdout.lines()) {
        job.log(l);
    }
    if !out.ok {
        return Err("Couldn't reach the Gimbal OS update source. Nothing was changed.".into());
    }
    let after = read_optional(&lock)
        .and_then(|t| su::parse_lock(&t))
        .ok_or("The new lock file can't be read.")?;
    // M40: the app updates the prepared system was built and tried with.
    let apps_text = read_apps(&c)?;
    let installed = Apps::parse(apps_text.as_deref())?;
    let prepared = read_prepared(&c);
    let staged = crate::staged::tidy(&c, &installed).await;
    let take = if prepared.ok && prepared.rev == after.rev {
        staged.only(&prepared.apps)
    } else {
        au::Staged::default()
    };
    let pinned_ids = crate::pinned::ids(&c);
    let (merged, ready, gone) = merge_staged(job, &installed, take, &pinned_ids).await;
    let gone_note = gone_words(&gone);
    if after.rev == before.rev && ready.is_empty() {
        if !gone.is_empty() {
            clear_prepared(&c, &after.rev);
        }
        return Ok(format!(
            "Gimbal OS is already up to date ({}, {}).{gone_note}",
            after.short(),
            date(after.last_modified)
        ));
    }
    let held_path = crate::held::path(&c);
    let mut undo = Undo {
        lock: lock.clone(),
        lock_text: before_text.clone(),
        skip: skip.clone(),
        skip_text: skip_before.clone(),
        apps_text: apps_text.clone(),
        apps_changed: false,
        roots: Vec::new(),
        held: held_path.clone(),
        held_text: read_optional(&held_path),
    };
    // M41 (decision 5): which most-up-to-date apps start held. The
    // prepare already tried this revision; otherwise each held app is tried
    // once without its hold when the rolling revision moved.
    let after_text = read_optional(&lock).unwrap_or_default();
    let installed_rolling = v::rolling_rev(&before_text);
    let rolling_moved = installed_rolling != v::rolling_rev(&after_text);
    let held_before = crate::held::read(&c);
    let pinned_set: std::collections::BTreeSet<String> = pinned_ids.iter().cloned().collect();
    let mut holds = if prepared.ok && prepared.rev == after.rev {
        crate::held::still_held(&c, &prepared.held, &merged)
    } else {
        crate::held::starting_holds(&held_before, &merged, rolling_moved, &pinned_set)
    };
    if let Err(e) = crate::held::write(&c, &holds) {
        return undo.put_back(&c, e).await;
    }
    if after.rev != before.rev {
        job.log(&format!(
            "Updating Gimbal OS from {} to {}",
            before.short(),
            after.short()
        ));
    }
    if !ready.is_empty() {
        job.log(&format!("Updating apps too: {}", ready_words(&ready)));
        undo.apps_changed = true;
        for r in &ready {
            // A flake's update is a commit: it has no file, so no root.
            if merged.flake(&r.id).is_some() {
                continue;
            }
            let Some(path) = crate::staged::store_path(&c, &r.id) else {
                return undo
                    .put_back(
                        &c,
                        format!("The update for {} is missing. Nothing was changed.", r.name),
                    )
                    .await;
            };
            let old = std::fs::read_link(c.gcroots.join(&r.id))
                .ok()
                .map(|p| p.to_string_lossy().to_string());
            undo.roots.push((r.id.clone(), old));
            if let Err(e) = set_root(&c, &r.id, Some(&path)).await {
                return undo.put_back(&c, e).await;
            }
        }
        if let Err(e) = write_apps(&c, Some(&merged.to_json())) {
            return undo.put_back(&c, e).await;
        }
    }
    job.progress(0.1, "Checking what the update needs");
    let dry = match dry_run(job, &c.config_dir, &[]).await {
        Err(e) => return undo.put_back(&c, format!("{e} Nothing was changed.")).await,
        Ok(d) => d,
    };
    let dry = match dry.kernel.clone() {
        None => dry,
        Some(new) => {
            let running = running_kernel(&c);
            if !keep_kernel {
                return undo.put_back(&c, kernel_message(&new, &running)).await;
            }
            let Some((rev, nar)) = before.nixpkgs.clone() else {
                return undo.put_back(&c,
                    "Gimbal couldn't tell which nixpkgs this computer runs, so it can't keep the current kernel. Nothing was changed.".into(),
                ).await;
            };
            job.log(&format!("Keeping Linux {running} and skipping {new}"));
            if let Err(e) = std::fs::write(&skip, su::keep_kernel_json(&new, &running, &rev, &nar))
            {
                return undo
                    .put_back(&c, format!("Couldn't write kernel-skip.json: {e}"))
                    .await;
            }
            match dry_run(job, &c.config_dir, &[]).await {
                Ok(d) if d.kernel.is_none() => d,
                Ok(d) => {
                    let still = d.kernel.unwrap_or_default();
                    return undo.put_back(&c, format!(
                        "Even keeping Linux {running}, this update needs Linux {still}, which isn't built yet. Nothing was changed. Try again tomorrow."
                    )).await;
                }
                Err(e) => return undo.put_back(&c, format!("{e} Nothing was changed.")).await,
            }
        }
    };
    if let Err(space) = space_check(job, &dry).await {
        return undo.put_back(&c, su::space_update_message(space)).await;
    }
    loop {
        if rebuild(job).await? {
            break;
        }
        // M41: a most-up-to-date app that didn't build stays at the
        // version it had, and the rest of the update goes on.
        let log = job.build_errors.join("\n");
        match crate::held::hold_culprits(
            &c,
            &log,
            &merged,
            &holds,
            &held_before,
            installed_rolling.as_ref(),
        ) {
            Some(more) => {
                for (id, h) in more.iter().filter(|(id, _)| !holds.contains_key(*id)) {
                    job.log(&format!(
                        "Holding back {id}: its newer version didn't build ({})",
                        h.why
                    ));
                }
                holds = more;
                if let Err(e) = crate::held::write(&c, &holds) {
                    return undo.put_back(&c, e).await;
                }
            }
            None => {
                return undo
                    .put_back(
                        &c,
                        "The update failed. The running system wasn't changed. The build log is under Details."
                            .into(),
                    )
                    .await;
            }
        }
    }
    {
        clear_prepared(&c, &after.rev);
        let ids: Vec<String> = ready.iter().map(|r| r.id.clone()).collect();
        crate::staged::drop_ids(&c, &ids).await;
        let held_words = crate::held::notices(&holds, &merged);
        if after.rev == before.rev {
            if ready.is_empty() {
                return Ok(format!("Your apps are up to date. {held_words}")
                    .trim()
                    .to_string());
            }
            return Ok(format!(
                "Your apps are updated: {}.{gone_note} {held_words}",
                ready_words(&ready)
            )
            .trim()
            .to_string());
        }
        let mut msg = format!(
            "Gimbal OS is updated from {} to {} ({}).",
            before.short(),
            after.short(),
            date(after.last_modified)
        );
        if !ready.is_empty() {
            msg.push_str(&format!(" Also updated: {}.", ready_words(&ready)));
        }
        msg.push_str(&gone_note);
        if !held_words.is_empty() {
            msg.push(' ');
            msg.push_str(&held_words);
        }
        Ok(msg)
    }
}

/// After switching to `rev`, its prepared build isn't needed.
fn clear_prepared(c: &Config, rev: &str) {
    let dir = prepared_dir(c);
    let state: Prepared = read_optional(&dir.join("state.json"))
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if state.rev == rev || state.rev.is_empty() {
        let _ = std::fs::remove_file(dir.join("system"));
        let _ = std::fs::remove_file(dir.join("state.json"));
    }
}

fn write_state(c: &Config, state: &Prepared) {
    let dir = prepared_dir(c);
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(state) {
        let tmp = dir.join("state.json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
            let _ = std::fs::rename(&tmp, dir.join("state.json"));
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Whether it costs nothing noticeable to build now: on AC, not metered.
/// Free space is checked after the dry run, against the update's own size
/// (M37). The tests' file `not-now` says no.
async fn moment_ok(job: &Job) -> Result<(), su::Skipped> {
    let c = job.config();
    if c.test_session {
        // The tests' file says which reason, if it names one.
        return match std::fs::read_to_string(c.state_dir.join("not-now")) {
            Ok(t) if t.trim() == "battery" => Err(su::Skipped::Battery),
            Ok(t) if t.trim() == "metered" => Err(su::Skipped::Metered),
            Ok(_) => Err(su::Skipped::Other),
            Err(_) => Ok(()),
        };
    }
    // AC power: a mains supply online, or no battery of the computer's own
    // (a controller's or a mouse's doesn't count).
    if !gm_core::power::on_ac_power(std::path::Path::new("/sys/class/power_supply")) {
        return Err(su::Skipped::Battery);
    }
    use gio::prelude::*;
    let metered = job
        .bus()
        .call_future(
            Some("org.freedesktop.NetworkManager"),
            "/org/freedesktop/NetworkManager",
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&("org.freedesktop.NetworkManager", "Metered").to_variant()),
            Some(glib::VariantTy::new("(v)").expect("type")),
            gio::DBusCallFlags::NONE,
            5_000,
        )
        .await
        .ok()
        .and_then(|r| r.child_value(0).as_variant())
        .and_then(|v| v.get::<u32>())
        .is_some_and(|m| m == 1 || m == 3);
    if metered {
        return Err(su::Skipped::Metered);
    }
    Ok(())
}

/// S5: build the next system ahead of time, without switching.
pub async fn prepare(job: &mut Job, cancel: &gio::Cancellable) -> Result<String, String> {
    let c = job.config().clone();
    let locked = read_optional(&lock_path(&c))
        .and_then(|t| su::parse_lock(&t))
        .ok_or("This computer has no Gimbal OS lock file.")?;
    let Some(origin) = locked.origin.clone() else {
        return Ok(
            "This computer follows a local copy of Gimbal OS, so there is nothing to prepare."
                .into(),
        );
    };
    let (url, r#ref) = origin.remote();
    job.progress(0.05, "Checking for a newer Gimbal OS");
    let remote = run::output(&[c.git.as_str(), "ls-remote", url.as_str(), r#ref.as_str()]).await?;
    let rev = remote
        .stdout
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();
    if !remote.ok || rev.len() < 7 {
        return Err("Couldn't reach the Gimbal OS update source.".into());
    }
    // M40 Part C: the `.deb` and AppImage updates the weekly run handed
    // over go into the prepared system too, and alone when Gimbal OS has
    // nothing newer.
    let newer = rev != locked.rev;
    let installed = Apps::parse(read_apps(&c)?.as_deref())?;
    let pinned_ids = crate::pinned::ids(&c);
    let pinned_set: std::collections::BTreeSet<String> = pinned_ids.iter().cloned().collect();
    let mut staged = crate::staged::tidy(&c, &installed).await;
    // M45: a pinned app's staged update is never built in (R2).
    staged.debs.retain(|d| !pinned_set.contains(&d.id));
    staged.appimages.retain(|a| !pinned_set.contains(&a.id));
    staged.flakes.retain(|f| !pinned_set.contains(&f.id));
    let (mut merged, mut ready, _) = merge_staged(job, &installed, staged, &pinned_ids).await;
    if !newer && ready.is_empty() {
        clear_prepared(&c, &rev);
        return Ok("Gimbal OS is up to date; there is nothing to prepare.".into());
    }
    // M41: held apps are tried without their hold when Gimbal OS moved
    // (its rolling revision may have moved with it), in a copy.
    let installed_rolling = read_optional(&lock_path(&c)).and_then(|t| v::rolling_rev(&t));
    let held_before = crate::held::read(&c);
    let live_holds = crate::held::still_held(&c, &held_before, &installed);
    let mut holds = crate::held::starting_holds(&held_before, &installed, newer, &pinned_set);
    let state = read_prepared(&c);
    if state.rev == rev && state.apps == ready && (state.ok || state.kernel.is_some()) {
        return Ok(if newer {
            format!("Gimbal OS {} is already prepared.", &rev[..7])
        } else {
            "Your app updates are already prepared.".into()
        });
    }
    if let Err(why) = moment_ok(job).await {
        // M38 U3: recorded, so Library and the update icon can say why. A
        // system already prepared for this version stays as it is.
        if !(state.rev == rev && state.ok) {
            write_state(
                &c,
                &Prepared {
                    rev: rev.clone(),
                    time: now(),
                    apps: ready.clone(),
                    message: su::skipped_message(why),
                    skipped: Some(why),
                    ..Prepared::default()
                },
            );
        }
        return Ok(format!(
            "Not now: {}. Gimbal tries again tomorrow night.",
            why.reason()
        ));
    }
    let at = origin.at(&rev);
    let mut over: Vec<&str> = Vec::new();
    if newer {
        over.extend(["--override-input", "gimbal", at.as_str()]);
    }
    over.push("--no-write-lock-file");
    // A copy of the configuration with the app updates in; never the
    // installed one.
    let mut dir = if ready.is_empty() {
        c.config_dir.clone()
    } else {
        copy_config(&c, &merged).await?
    };
    job.progress(0.1, "Checking what the update needs");
    let dry = dry_run(job, &dir, &over).await?;
    let record = |ok: bool,
                  kernel: Option<String>,
                  failed: Vec<String>,
                  space: Option<su::Space>,
                  apps: Vec<ReadyApp>,
                  left_out: Vec<LeftOut>,
                  message: String| Prepared {
        rev: rev.clone(),
        time: now(),
        ok,
        kernel,
        failed,
        space,
        message,
        apps,
        left_out,
        held: Default::default(),
        skipped: None,
    };
    if let Some(kernel) = dry.kernel.clone() {
        let msg = kernel_message(&kernel, &running_kernel(&c));
        write_state(
            &c,
            &record(
                false,
                Some(kernel),
                Vec::new(),
                None,
                ready.clone(),
                Vec::new(),
                msg.clone(),
            ),
        );
        return Ok(format!("Not prepared: {msg}"));
    }
    // M37: recorded, so Library can say so; tried again the next night.
    if let Err(space) = space_check(job, &dry).await {
        let msg = su::space_prepare_message(space);
        write_state(
            &c,
            &record(
                false,
                None,
                Vec::new(),
                Some(space),
                ready.clone(),
                Vec::new(),
                msg.clone(),
            ),
        );
        return Ok(format!("Not prepared: {msg}"));
    }
    let out_link = prepared_dir(&c).join("system");
    let _ = std::fs::create_dir_all(prepared_dir(&c));
    let out_link_s = out_link.display().to_string();
    let mut left_out: Vec<LeftOut> = Vec::new();
    job.progress(0.2, "Preparing the next Gimbal OS in the background");
    loop {
        // The holds go into a copy of the configuration, never the
        // installed one.
        if dir == c.config_dir && holds != live_holds {
            dir = copy_config(&c, &merged).await?;
        }
        if dir != c.config_dir {
            crate::held::write_in(&dir, &holds)?;
        }
        let target = toplevel(&dir);
        let mut argv: Vec<&str> = vec!["nice", "-n", "19", "ionice", "-c", "3", c.nix.as_str()];
        argv.extend(FEATURES);
        argv.extend(["build", target.as_str()]);
        argv.extend(over.iter().copied());
        argv.extend([
            "--out-link",
            out_link_s.as_str(),
            "--max-jobs",
            "1",
            "--cores",
            "2",
        ]);
        let mut log = String::new();
        let job_cell = std::cell::RefCell::new(&mut *job);
        let result = run::streamed_cancellable(
            &argv,
            |line| {
                log.push_str(line);
                log.push('\n');
                job_cell.borrow_mut().log(line);
            },
            cancel,
        )
        .await;
        match result {
            Err(e) if e == "stopped" => {
                return Err(
                    "Stopped: someone needed Gimbal. It prepares again tomorrow night.".into(),
                );
            }
            Err(e) => return Err(e),
            Ok(true) => {
                let mut msg = prepared_message(newer, &rev, &ready, &left_out);
                let held_words = crate::held::notices(&holds, &merged);
                if !held_words.is_empty() {
                    msg.push(' ');
                    msg.push_str(&held_words);
                }
                let mut state = record(
                    true,
                    None,
                    Vec::new(),
                    None,
                    ready,
                    left_out,
                    "Ready to install".into(),
                );
                state.held = holds;
                write_state(&c, &state);
                return Ok(msg);
            }
            Ok(false) => {
                let failed = su::failed_builds(&log);
                // An app update that doesn't build is left out, and the
                // prepare goes on with the rest (S7's wording).
                let mut culprits: Vec<ReadyApp> = Vec::new();
                for f in &failed {
                    if let Some(r) = au::staged_for(f, &ready)
                        && !culprits.contains(r)
                    {
                        culprits.push(r.clone());
                    }
                }
                let names = v::failed_names(&log);
                for r in &ready {
                    let Some(app) = merged.flake(&r.id) else {
                        continue;
                    };
                    let package = flake_package(&c, app).await;
                    if au::flake_failed(&names, &r.id, package.as_deref()) && !culprits.contains(r)
                    {
                        culprits.push(r.clone());
                    }
                }
                if !culprits.is_empty() {
                    let short = &rev[..7];
                    for r in &culprits {
                        job.log(&format!(
                            "Leaving out {} {}: it didn't build",
                            r.name, r.version
                        ));
                        left_out.push(LeftOut {
                            id: r.id.clone(),
                            name: r.name.clone(),
                            version: r.version.clone(),
                            reason: format!(
                                "Version {} didn't build with Gimbal OS {short}",
                                r.version
                            ),
                        });
                        if let Some(d) = installed.deb(&r.id) {
                            merged.upsert(d.clone());
                        }
                        if let Some(a) = installed.appimage(&r.id) {
                            merged.upsert_appimage(a.clone());
                        }
                        if let Some(t) = installed.tar(&r.id) {
                            merged.upsert_tar(t.clone());
                        }
                        if let Some(f) = installed.flake(&r.id) {
                            merged.upsert_flake(f.clone());
                        }
                    }
                    ready.retain(|r| !culprits.contains(r));
                    let ids: Vec<String> = culprits.iter().map(|r| r.id.clone()).collect();
                    crate::staged::drop_ids(&c, &ids).await;
                    if ready.is_empty() {
                        if !newer {
                            write_state(
                                &c,
                                &record(
                                    false,
                                    None,
                                    Vec::new(),
                                    None,
                                    Vec::new(),
                                    left_out.clone(),
                                    "Nothing to install".into(),
                                ),
                            );
                            return Ok(format!("Not prepared: {}.", left_words(&left_out)));
                        }
                        dir = c.config_dir.clone();
                    } else {
                        dir = copy_config(&c, &merged).await?;
                    }
                    continue;
                }
                // M41: a most-up-to-date app that didn't build is held at
                // the version it has, and the prepare goes on.
                if let Some(more) = crate::held::hold_culprits(
                    &c,
                    &log,
                    &merged,
                    &holds,
                    &held_before,
                    installed_rolling.as_ref(),
                ) {
                    for (id, h) in more.iter().filter(|(id, _)| !holds.contains_key(*id)) {
                        job.log(&format!(
                            "Holding back {id}: its newer version didn't build ({})",
                            h.why
                        ));
                    }
                    holds = more;
                    continue;
                }
                let msg = if failed.is_empty() {
                    "The next Gimbal OS didn't build. The log is under Details.".to_string()
                } else {
                    format!(
                        "These didn't build with the next Gimbal OS: {}.",
                        failed.join(", ")
                    )
                };
                write_state(
                    &c,
                    &record(false, None, failed, None, Vec::new(), left_out, msg.clone()),
                );
                return Err(msg);
            }
        }
    }
}

/// "Zoom 6.2 didn't build, so it was left out".
fn left_words(left_out: &[LeftOut]) -> String {
    let names: Vec<String> = left_out
        .iter()
        .map(|l| format!("{} {}", l.name, l.version))
        .collect();
    let it = if left_out.len() == 1 {
        "it was"
    } else {
        "they were"
    };
    format!("{} didn't build, so {it} left out", au::and_list(&names))
}

fn prepared_message(newer: bool, rev: &str, ready: &[ReadyApp], left_out: &[LeftOut]) -> String {
    let mut msg = match (newer, ready.is_empty()) {
        (true, true) => format!("Gimbal OS {} is prepared.", &rev[..7]),
        (true, false) => format!(
            "Gimbal OS {} is prepared, with updates for {}.",
            &rev[..7],
            ready_words(ready)
        ),
        (false, _) => format!("Updates for {} are prepared.", ready_words(ready)),
    };
    if !left_out.is_empty() {
        msg.push_str(&format!(" {}.", left_words(left_out)));
    }
    msg
}

/// A copy of the configuration folder with `apps` as its `apps.json`, for
/// the prepare to build (root's, under gimbald's state folder). The same
/// files, so "Update now" builds the same system from `/etc/nixos`.
async fn copy_config(c: &Config, apps: &Apps) -> Result<PathBuf, String> {
    let dir = prepared_dir(c).join("config");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(prepared_dir(c)).map_err(|e| e.to_string())?;
    let from = format!("{}/.", c.config_dir.display());
    let to = dir.display().to_string();
    run::checked(&["cp", "-a", from.as_str(), to.as_str()])
        .await
        .map_err(|e| format!("Couldn't copy the configuration to prepare it: {e}"))?;
    let path = dir.join(gm_core::apps::FILE_NAME);
    std::fs::write(&path, apps.to_json()).map_err(|e| e.to_string())?;
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
    Ok(dir)
}
