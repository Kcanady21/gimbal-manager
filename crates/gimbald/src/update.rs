// SPDX-License-Identifier: GPL-3.0-or-later
//! Updating Gimbal OS and preparing its next update (gimbal-manager-
//! prompts/P5e-system-updates.md, S1, S3, S5). The rules (reading the lock,
//! the kernel guard, the prepared record) are in `gm_core::sysupdate`; this
//! runs the commands.

use std::path::{Path, PathBuf};

use gm_core::sysupdate::{self as su, Prepared};

use crate::Config;
use crate::run;
use crate::service::{Job, rebuild};

const FEATURES: [&str; 2] = ["--extra-experimental-features", "nix-command flakes"];

fn lock_path(c: &Config) -> PathBuf {
    c.config_dir.join("flake.lock")
}

fn kernel_skip_path(c: &Config) -> PathBuf {
    c.config_dir.join("kernel-skip.json")
}

pub fn prepared_dir(c: &Config) -> PathBuf {
    c.state_dir.join("prepared")
}

fn toplevel(c: &Config) -> String {
    format!(
        "{}#nixosConfigurations.gimbal.config.system.build.toplevel",
        c.config_dir.display()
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
async fn dry_run(job: &mut Job, extra: &[&str]) -> Result<su::DryRun, String> {
    let c = job.config().clone();
    let target = toplevel(&c);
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

/// S1: update to the followed branch's newest commit and switch.
pub async fn update(job: &mut Job, keep_kernel: bool) -> Result<String, String> {
    let c = job.config().clone();
    let lock = lock_path(&c);
    let skip = kernel_skip_path(&c);
    let before_text = read_optional(&lock).ok_or("This computer has no Gimbal OS lock file.")?;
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
        restore(&lock, &Some(before_text));
        return Err("Couldn't reach the Gimbal OS update source. Nothing was changed.".into());
    }
    let after = read_optional(&lock)
        .and_then(|t| su::parse_lock(&t))
        .ok_or("The new lock file can't be read.")?;
    if after.rev == before.rev {
        return Ok(format!(
            "Gimbal OS is already up to date ({}, {}).",
            after.short(),
            date(after.last_modified)
        ));
    }
    job.log(&format!(
        "Updating Gimbal OS from {} to {}",
        before.short(),
        after.short()
    ));
    let put_back = |msg: String| -> Result<String, String> {
        restore(&lock, &Some(before_text.clone()));
        restore(&skip, &skip_before);
        Err(msg)
    };
    job.progress(0.1, "Checking what the update needs");
    let dry = match dry_run(job, &[]).await {
        Err(e) => return put_back(format!("{e} Nothing was changed.")),
        Ok(d) => d,
    };
    let dry = match dry.kernel.clone() {
        None => dry,
        Some(new) => {
            let running = running_kernel(&c);
            if !keep_kernel {
                return put_back(kernel_message(&new, &running));
            }
            let Some((rev, nar)) = before.nixpkgs.clone() else {
                return put_back(
                    "Gimbal couldn't tell which nixpkgs this computer runs, so it can't keep the current kernel. Nothing was changed.".into(),
                );
            };
            job.log(&format!("Keeping Linux {running} and skipping {new}"));
            if let Err(e) = std::fs::write(&skip, su::keep_kernel_json(&new, &running, &rev, &nar))
            {
                return put_back(format!("Couldn't write kernel-skip.json: {e}"));
            }
            match dry_run(job, &[]).await {
                Ok(d) if d.kernel.is_none() => d,
                Ok(d) => {
                    let still = d.kernel.unwrap_or_default();
                    return put_back(format!(
                        "Even keeping Linux {running}, this update needs Linux {still}, which isn't built yet. Nothing was changed. Try again tomorrow."
                    ));
                }
                Err(e) => return put_back(format!("{e} Nothing was changed.")),
            }
        }
    };
    if let Err(space) = space_check(job, &dry).await {
        return put_back(su::space_update_message(space));
    }
    if rebuild(job).await? {
        clear_prepared(&c, &after.rev);
        Ok(format!(
            "Gimbal OS is updated from {} to {} ({}).",
            before.short(),
            after.short(),
            date(after.last_modified)
        ))
    } else {
        put_back(
            "The update failed. The running system wasn't changed. The build log is under Details."
                .into(),
        )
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
async fn moment_ok(job: &Job) -> Result<(), String> {
    let c = job.config();
    if c.test_session {
        return if c.state_dir.join("not-now").exists() {
            Err("not now (test)".into())
        } else {
            Ok(())
        };
    }
    // AC power: a mains supply online, or no battery (a desktop).
    let mut battery = false;
    let mut mains = false;
    if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
        for e in entries.flatten() {
            let read = |f: &str| {
                std::fs::read_to_string(e.path().join(f))
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            };
            match read("type").as_str() {
                "Mains" if read("online") == "1" => mains = true,
                "Battery" => battery = true,
                _ => {}
            }
        }
    }
    if battery && !mains {
        return Err("on battery".into());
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
        return Err("the connection is metered".into());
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
    if rev == locked.rev {
        clear_prepared(&c, &rev);
        return Ok("Gimbal OS is up to date; there is nothing to prepare.".into());
    }
    let state: Prepared = read_optional(&prepared_dir(&c).join("state.json"))
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if state.rev == rev && (state.ok || state.kernel.is_some()) {
        return Ok(format!("Gimbal OS {} is already prepared.", &rev[..7]));
    }
    if let Err(why) = moment_ok(job).await {
        return Ok(format!(
            "Not now: {why}. Gimbal tries again tomorrow night."
        ));
    }
    let at = origin.at(&rev);
    let over = [
        "--override-input",
        "gimbal",
        at.as_str(),
        "--no-write-lock-file",
    ];
    job.progress(0.1, "Checking what the update needs");
    let dry = dry_run(job, &over).await?;
    if let Some(kernel) = dry.kernel.clone() {
        let msg = kernel_message(&kernel, &running_kernel(&c));
        write_state(
            &c,
            &Prepared {
                rev: rev.clone(),
                time: now(),
                ok: false,
                kernel: Some(kernel),
                failed: Vec::new(),
                space: None,
                message: msg.clone(),
            },
        );
        return Ok(format!("Not prepared: {msg}"));
    }
    // M37: recorded, so Library can say so; tried again the next night.
    if let Err(space) = space_check(job, &dry).await {
        let msg = su::space_prepare_message(space);
        write_state(
            &c,
            &Prepared {
                rev: rev.clone(),
                time: now(),
                ok: false,
                kernel: None,
                failed: Vec::new(),
                space: Some(space),
                message: msg.clone(),
            },
        );
        return Ok(format!("Not prepared: {msg}"));
    }
    let out_link = prepared_dir(&c).join("system");
    let _ = std::fs::create_dir_all(prepared_dir(&c));
    let target = toplevel(&c);
    let out_link_s = out_link.display().to_string();
    let mut argv: Vec<&str> = vec!["nice", "-n", "19", "ionice", "-c", "3", c.nix.as_str()];
    argv.extend(FEATURES);
    argv.extend(["build", target.as_str()]);
    argv.extend(over);
    argv.extend([
        "--out-link",
        out_link_s.as_str(),
        "--max-jobs",
        "1",
        "--cores",
        "2",
    ]);
    job.progress(0.2, "Preparing the next Gimbal OS in the background");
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
            Err("Stopped: someone needed Gimbal. It prepares again tomorrow night.".into())
        }
        Err(e) => Err(e),
        Ok(true) => {
            write_state(
                &c,
                &Prepared {
                    rev: rev.clone(),
                    time: now(),
                    ok: true,
                    kernel: None,
                    failed: Vec::new(),
                    space: None,
                    message: "Ready to install".into(),
                },
            );
            Ok(format!("Gimbal OS {} is prepared.", &rev[..7]))
        }
        Ok(false) => {
            let failed = su::failed_builds(&log);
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
                &Prepared {
                    rev,
                    time: now(),
                    ok: false,
                    kernel: None,
                    failed,
                    space: None,
                    message: msg.clone(),
                },
            );
            Err(msg)
        }
    }
}
