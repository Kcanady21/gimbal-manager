// SPDX-License-Identifier: GPL-3.0-or-later
//! Records of each system generation, going back to one, and D2's history
//! (gimbal-manager-prompts/H1-go-back-and-history.md). The rules are in
//! `gm_core::generations`; this runs the commands and writes the files.
//!
//! - After every job that switched, `generations/N/` gets `record.json`
//!   and copies of the config folder's `flake.lock`, `apps.json` and
//!   `kernel-skip.json` (H1), and GC roots for the imports that `apps.json`
//!   builds from (H2), under `gcroots/generations/N/`. A system marked as
//!   known good (M55) has copies of its own, which stay as long as the mark
//!   (known_good.rs).
//! - `GoBack(N)` makes a new generation with N's system, switches to it and
//!   puts N's files back (H3).
//! - With history on, the config folder is committed to `history.git` (a
//!   bare repo; the folder itself never gets a `.git`, H5): hand edits before
//!   a job, the job's result after it (H6).

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use gm_core::generations::{self as gen_, FILES, Generation, Record};

use crate::Config;
use crate::run;
use crate::service::Job;

/// A go-back, for the record written after it.
#[derive(Debug, Clone)]
pub struct WentBack {
    pub target: u32,
    pub files_known: bool,
    pub what: String,
}

pub fn records_dir(c: &Config) -> PathBuf {
    c.state_dir.join(gen_::RECORDS)
}

pub fn history_dir(c: &Config) -> PathBuf {
    c.state_dir.join(gen_::HISTORY)
}

fn history_on(c: &Config) -> bool {
    c.state_dir.join(gen_::HISTORY_ON).exists()
}

pub fn roots_dir(c: &Config, n: u32) -> PathBuf {
    c.gcroots.join("generations").join(n.to_string())
}

/// "Dec 5, 14:02".
pub fn when(seconds: i64) -> String {
    glib::DateTime::from_unix_local(seconds)
        .ok()
        .and_then(|d| d.format("%b %-d, %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "an unknown date".into())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Writes through a temporary file, readable by everyone (the folder it
/// copies is too).
pub fn write_file(path: &Path, text: &str) -> Result<(), String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!(".{}.tmp", name.unwrap_or_default()));
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| format!("couldn't write {}: {e}", path.display()))
}

pub fn make_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| format!("couldn't make {}: {e}", path.display()))?;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
    Ok(())
}

/// The generations (marked ones too, M55), the one in use and the records,
/// if this gimbald has a profile to look at (tests without `GIMBALD_PROFILE`
/// have none).
fn state(c: &Config) -> Option<(Vec<Generation>, u32, BTreeMap<u32, Record>)> {
    let profile = c.profile.as_ref()?;
    let gens = gen_::kept(profile);
    let current = gen_::current(profile)?;
    Some((gens, current, gen_::records(&records_dir(c))))
}

/// Records whose generation is gone are removed with their roots (H1;
/// also after RemoveSystems, M16).
pub fn prune(c: &Config) {
    if let Some((gens, _, records)) = state(c) {
        for n in gen_::stale(&records, &gens) {
            let _ = std::fs::remove_dir_all(records_dir(c).join(n.to_string()));
            let _ = std::fs::remove_dir_all(roots_dir(c, n));
            crate::known_good::forget_record(c, n);
        }
    }
}

pub fn current(c: &Config) -> Option<u32> {
    gen_::current(c.profile.as_ref()?)
}

/// Before a job: records whose generation is gone are removed with their
/// roots (H1), and hand edits are committed when history is on (H6).
pub async fn before_job(job: &mut Job) {
    let c = job.config().clone();
    prune(&c);
    if history_on(&c) {
        match commit(&c, "Changes made outside Gimbal Manager").await {
            Ok(Some(id)) => job.log(&format!(
                "History: saved changes made outside Gimbal Manager ({})",
                short(&id)
            )),
            Ok(None) => {}
            Err(e) => job.log(&format!(
                "History: couldn't save the changes made outside Gimbal Manager: {e}"
            )),
        }
    }
}

fn short(id: &str) -> &str {
    id.get(..7).unwrap_or(id)
}

/// After a job that succeeded: the record of the generation in use, and the
/// history commit. `append` adds `what` to a record of an unchanged system
/// (installs and removals; an Apply or Update that changed nothing adds
/// nothing). Errors here are logged, never a failed job: the change itself
/// worked.
pub async fn after_job(
    job: &mut Job,
    what: &str,
    user: &str,
    before: Option<u32>,
    append: bool,
    back: Option<WentBack>,
) {
    let c = job.config().clone();
    let commit_id = if history_on(&c) {
        let message = format!(
            "{}\n\nAsked by {user}.",
            back.as_ref().map_or(what, |b| &b.what)
        );
        match commit(&c, &message).await {
            Ok(id) => id,
            Err(e) => {
                job.log(&format!("History: couldn't save this change: {e}"));
                None
            }
        }
    } else {
        None
    };
    let Some((gens, now, records)) = state(&c) else {
        return;
    };
    let Some(generation) = gens.iter().find(|g| g.number == now) else {
        return;
    };
    let dir = records_dir(&c).join(now.to_string());
    let existing = records.get(&now).cloned();
    let mut record = match (existing, before == Some(now)) {
        (Some(mut r), true) => {
            if append && !r.what.iter().any(|w| w == what) {
                r.what.push(what.to_string());
            }
            r
        }
        _ => Record {
            version: Record::VERSION,
            generation: now,
            time: now_or(generation.time),
            system: generation.system.display().to_string(),
            what: vec![back.as_ref().map_or(what, |b| &b.what).to_string()],
            user: user.to_string(),
            files_known: back.as_ref().is_none_or(|b| b.files_known),
            back_to: back.as_ref().map(|b| b.target),
            ..Record::default()
        },
    };
    if commit_id.is_some() {
        record.history = commit_id;
    }
    if let Err(e) = write_record(job, &c, &dir, &mut record).await {
        job.log(&format!("Couldn't record this system: {e}"));
    }
    // The mark on the system in use has a copy of its record (M55).
    let marks = c.profile.as_ref().map(|p| gen_::marks(p));
    if marks.is_some_and(|m| m.iter().any(|m| m.number == now))
        && let Err(e) = crate::known_good::keep_record(&c, now)
    {
        job.log(&format!("Its mark as known good: {e}"));
    }
    rename_menu(job, &c);
}

/// The boot menu written again from the system in use, as `nixos-rebuild
/// boot` does, and its names. Whether it worked.
pub async fn write_menu(job: &mut Job, c: &Config) -> bool {
    let Some((gens, now, _)) = state(c) else {
        return false;
    };
    let Some(g) = gens.iter().find(|g| g.number == now) else {
        return false;
    };
    let switch = format!("{}/bin/switch-to-configuration", g.system.display());
    let mut argv: Vec<&str> = c.switch_prefix.iter().map(String::as_str).collect();
    argv.extend([switch.as_str(), "boot"]);
    let ok = match run::streamed(&argv, |line| job.log(line)).await {
        Ok(ok) => ok,
        Err(e) => {
            job.log(&e);
            false
        }
    };
    if ok {
        rename_menu(job, c);
    }
    ok
}

/// "Dec 8 08:25" for the boot menu (M27 BM4), in the system's time zone.
fn menu_date(seconds: i64) -> String {
    glib::DateTime::from_unix_local(seconds)
        .ok()
        .and_then(|d| d.format("%b %-d %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Date unknown".into())
}

/// The boot menu was installed before this record existed (M27 BM6): its
/// names again, now with this system's words. Never fails the job.
fn rename_menu(job: &mut Job, c: &Config) {
    let (Some(conf), Some(profile)) = (&c.limine_conf, &c.profile) else {
        return;
    };
    match gm_core::bootmenu::apply(conf, profile, &records_dir(c), &menu_date) {
        Ok(true) => job.log("The boot menu shows this system's name."),
        Ok(false) => {}
        Err(e) => job.log(&format!("The boot menu keeps its numbers: {e}")),
    }
}

fn now_or(link_time: i64) -> i64 {
    if link_time > 0 { link_time } else { now() }
}

/// The store file an import `id` builds from: its own GC root, else any
/// generation's root of that id whose file is the one `apps.json` names
/// (`file` is the store file name, after the hash).
fn import_file(c: &Config, id: &str, apps: &str) -> Option<String> {
    if let Ok(t) = std::fs::read_link(c.gcroots.join(id)) {
        return Some(t.to_string_lossy().into_owned());
    }
    let name = gen_::import_file_name(apps, id)?;
    let dirs = std::fs::read_dir(c.gcroots.join("generations")).ok()?;
    dirs.flatten()
        .filter_map(|d| std::fs::read_link(d.path().join(id)).ok())
        .map(|t| t.to_string_lossy().into_owned())
        .find(|t| t.ends_with(&format!("-{name}")))
}

/// Copies the folder's files beside the record (when they're known), adds
/// the imports' GC roots, and writes `record.json`.
async fn write_record(
    job: &mut Job,
    c: &Config,
    dir: &Path,
    record: &mut Record,
) -> Result<(), String> {
    make_dir(&records_dir(c))?;
    make_dir(dir)?;
    if record.files_known {
        record.files.clear();
        record.looked_for = FILES.iter().map(|f| f.to_string()).collect();
        for name in FILES {
            let copy = dir.join(name);
            match std::fs::read_to_string(c.config_dir.join(name)) {
                Ok(text) => {
                    write_file(&copy, &text)?;
                    record.files.push(name.to_string());
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&copy);
                }
            }
        }
        record.rev = std::fs::read_to_string(dir.join("flake.lock"))
            .ok()
            .and_then(|l| gen_::gimbal_rev(&l));
        if let Ok(apps) = std::fs::read_to_string(dir.join("apps.json")) {
            let roots = roots_dir(c, record.generation);
            for id in gen_::import_ids(&apps) {
                let root = roots.join(&id);
                if std::fs::symlink_metadata(&root).is_ok() {
                    continue;
                }
                let Some(file) = import_file(c, &id, &apps) else {
                    job.log(&format!("Couldn't find {id}'s file to keep for going back"));
                    continue;
                };
                std::fs::create_dir_all(&roots).map_err(|e| e.to_string())?;
                if let Err(e) = run::checked(&[
                    &c.nix_store,
                    "--realise",
                    &file,
                    "--add-root",
                    &root.to_string_lossy(),
                ])
                .await
                {
                    job.log(&format!("Couldn't keep {id}'s file for going back: {e}"));
                }
            }
        }
    }
    write_file(&dir.join("record.json"), &record.to_json())
}

/// `GoBack(N)` (H3): a new generation with N's system, switched to, then
/// N's files put back. The message, and what the record says.
pub async fn go_back(job: &mut Job, target: u32) -> Result<(String, WentBack), String> {
    let c = job.config().clone();
    let Some(profile) = c.profile.clone() else {
        return Err("Going back isn't available on this computer.".into());
    };
    let Some((gens, current, records)) = state(&c) else {
        return Err("Couldn't read this computer's earlier systems.".into());
    };
    if target == current {
        return Err("That system is already the one in use.".into());
    }
    let Some(target_gen) = gens.iter().find(|g| g.number == target).cloned() else {
        return Err("That system is no longer kept, so it can't be used again.".into());
    };
    let Some(was) = gens.iter().find(|g| g.number == current).cloned() else {
        return Err("Couldn't tell which system is in use.".into());
    };
    let record = records.get(&target).filter(|r| r.files_known).cloned();
    // A go-back's system is its origin's: named and dated by that.
    let named = records.get(&gen_::told_by(target, &gens, &records));
    let date = when(named.map_or(target_gen.time, |r| r.time));
    let system = target_gen.system.to_string_lossy().into_owned();
    job.log(&format!(
        "Going back to generation {target} ({system}), from {current}"
    ));
    job.progress(0.1, "Going back to the earlier system");
    let p = profile.to_string_lossy().into_owned();
    run::checked(&[&c.nix_env, "-p", &p, "--set", &system]).await?;
    let made = gen_::current(&profile);
    job.log(&format!(
        "The profile is now generation {}",
        made.map_or("?".into(), |n| n.to_string())
    ));
    job.progress(0.3, "Switching to the earlier system");
    let switch = format!("{system}/bin/switch-to-configuration");
    let mut argv: Vec<&str> = c.switch_prefix.iter().map(String::as_str).collect();
    argv.extend([switch.as_str(), "switch"]);
    let mut failed = Vec::new();
    let ok = run::streamed(&argv, |line| {
        if let Some(units) = gm_core::switch::failed_units(line) {
            failed.extend(units);
        }
        job.log(line);
    })
    .await?;
    // Switched, with some units not started: the earlier system is in use,
    // so it isn't undone (an encrypted drive it lists may be locked now).
    let ok = ok || !failed.is_empty();
    job.failed_units.extend(failed);
    if !ok {
        // Back to the system in use as the profile's default and the boot
        // menu's, and the new generation goes.
        job.log("The switch failed; putting the profile back");
        let cur = current.to_string();
        let _ = run::checked(&[&c.nix_env, "-p", &p, "--switch-generation", &cur]).await;
        if let Some(made) = made.filter(|m| *m != current) {
            let _ = run::checked(&[
                &c.nix_env,
                "-p",
                &p,
                "--delete-generations",
                &made.to_string(),
            ])
            .await;
        }
        let old = format!("{}/bin/switch-to-configuration", was.system.display());
        let mut argv: Vec<&str> = c.switch_prefix.iter().map(String::as_str).collect();
        argv.extend([old.as_str(), "boot"]);
        let _ = run::streamed(&argv, |line| job.log(line)).await;
        return Err("Going back didn't finish: the earlier system couldn't be started. The computer will start the system you had before at the next restart. The log is under Details.".into());
    }
    job.progress(0.9, "Putting back that system's settings");
    let apps_before = std::fs::read_to_string(c.config_dir.join("apps.json")).ok();
    if let Some(r) = &record {
        let dir = gen_::record_folder(&records_dir(&c), target);
        for name in FILES {
            let dest = c.config_dir.join(name);
            if r.files.iter().any(|f| f == name) {
                let text = std::fs::read_to_string(dir.join(name))
                    .map_err(|e| format!("couldn't read the saved {name}: {e}"))?;
                write_file(&dest, &text)?;
                job.log(&format!("Put back {name}"));
            } else if r.had_none(name) && dest.exists() {
                std::fs::remove_file(&dest).map_err(|e| format!("couldn't remove {name}: {e}"))?;
                job.log(&format!("Removed {name} (that system had none)"));
            }
        }
        sync_app_roots(job, &c, target).await;
    } else {
        job.log("No record of that system's files: the config folder is left as it was");
    }
    let mut what = gen_::go_back_what(&date, named);
    // Apps the apt bridge's launchers manage (M30 AB4): they'll see the
    // versions this system had, and may offer their updates again.
    if record.is_some() {
        let apps_after = std::fs::read_to_string(c.config_dir.join("apps.json")).ok();
        let parse =
            |t: &Option<String>| gm_core::apps::Apps::parse(t.as_deref()).unwrap_or_default();
        let index =
            gm_core::nixindex::Index::parse(std::fs::read_to_string(&c.nix_index).ok().as_deref());
        if let Some(note) = gm_core::aptbridge::went_back_note(
            &parse(&apps_before),
            &parse(&apps_after),
            &index.apt_bridge,
        ) {
            what.push(' ');
            what.push_str(&note);
        }
    }
    let mut message = what.clone();
    if restart_needed(&c, &target_gen.system) {
        message.push_str(
            " Restart to finish going back: the older system uses a different Linux version.",
        );
    }
    if record.is_none() {
        message.push_str(" Gimbal Manager didn't know this system's apps and version files, so they were left as they were: your next install or update will bring back the newer setup.");
    }
    Ok((
        message,
        WentBack {
            target,
            files_known: record.is_some(),
            what,
        },
    ))
}

/// After the files are put back: each import the restored `apps.json`
/// builds from gets its own GC root again (from the target generation's,
/// H2), and the own roots of imports it doesn't have go (the newer
/// generation's roots still hold them for as long as it's kept). Found in
/// the build VM: without this, an import was held only by the old
/// generation's root, and the weekly cleanup would have taken it.
async fn sync_app_roots(job: &mut Job, c: &Config, target: u32) {
    let apps = std::fs::read_to_string(c.config_dir.join("apps.json")).unwrap_or_default();
    let wanted = gen_::import_ids(&apps);
    for id in &wanted {
        let own = c.gcroots.join(id);
        let file = match std::fs::read_link(crate::known_good::import_roots(c, target).join(id)) {
            Ok(f) => f.to_string_lossy().into_owned(),
            Err(_) => match import_file(c, id, &apps) {
                Some(f) => f,
                None => {
                    job.log(&format!(
                        "Couldn't find {id}'s file to keep for this system"
                    ));
                    continue;
                }
            },
        };
        if std::fs::read_link(&own).is_ok_and(|t| t.to_string_lossy() == file) {
            continue;
        }
        let _ = std::fs::remove_file(&own);
        match run::checked(&[
            &c.nix_store,
            "--realise",
            &file,
            "--add-root",
            &own.to_string_lossy(),
        ])
        .await
        {
            Ok(_) => job.log(&format!("Kept {id}'s file for this system")),
            Err(e) => job.log(&format!("Couldn't keep {id}'s file: {e}")),
        }
    }
    // Updates waiting for the next "Update now" that still are updates of
    // this system's apps keep their files; the others go with their roots.
    let waiting =
        match crate::service::read_apps(c).and_then(|t| gm_core::apps::Apps::parse(t.as_deref())) {
            Ok(apps) => crate::staged::tidy(c, &apps).await,
            Err(_) => crate::staged::read(c),
        };
    let waiting: Vec<String> = waiting
        .ids()
        .iter()
        .map(|id| crate::staged::root_name(id))
        .collect();
    let Ok(entries) = std::fs::read_dir(&c.gcroots) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_link = e.file_type().is_ok_and(|t| t.is_symlink());
        if is_link && !wanted.contains(&name) && !waiting.contains(&name) {
            let _ = std::fs::remove_file(e.path());
            job.log(&format!(
                "{name} isn't in this system; its file is kept only while a newer system is"
            ));
        }
    }
}

/// Whether the running kernel or initrd differs from `system`'s (H10).
fn restart_needed(c: &Config, system: &Path) -> bool {
    let Some(booted) = c.booted.as_ref() else {
        return false;
    };
    gen_::other_linux(booted, system)
}

fn git_base(c: &Config) -> Vec<String> {
    vec![
        c.git.clone(),
        "--git-dir".into(),
        history_dir(c).display().to_string(),
        "--work-tree".into(),
        c.config_dir.display().to_string(),
        "-c".into(),
        "user.name=Gimbal".into(),
        "-c".into(),
        "user.email=gimbal@localhost".into(),
        "-c".into(),
        "commit.gpgsign=false".into(),
    ]
}

async fn git(c: &Config, args: &[&str]) -> Result<run::Output, String> {
    let base = git_base(c);
    let mut argv: Vec<&str> = base.iter().map(String::as_str).collect();
    argv.extend(args);
    run::output(&argv).await
}

/// Commits the folder as it is, if anything changed. The commit's id.
async fn commit(c: &Config, message: &str) -> Result<Option<String>, String> {
    let add = git(c, &["add", "-A"]).await?;
    if !add.ok {
        return Err(add.stderr.trim().to_string());
    }
    let diff = git(c, &["diff", "--cached", "--quiet"]).await?;
    if diff.ok {
        return Ok(None);
    }
    let done = git(c, &["commit", "-q", "-m", message]).await?;
    if !done.ok {
        return Err(done.stderr.trim().to_string());
    }
    let head = git(c, &["rev-parse", "HEAD"]).await?;
    Ok(Some(head.stdout.trim().to_string()))
}

/// `SetHistory(on)` (H8): on makes the repo if needed and saves the folder
/// as it is; off stops saving and keeps what was saved.
pub async fn set_history(job: &mut Job, on: bool) -> Result<String, String> {
    let c = job.config().clone();
    let flag = c.state_dir.join(gen_::HISTORY_ON);
    if !on {
        match std::fs::remove_file(&flag) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Couldn't turn history off: {e}")),
        }
        return Ok("History is off. What was saved is kept.".into());
    }
    let dir = history_dir(&c);
    if !dir.join("HEAD").exists() {
        let d = dir.display().to_string();
        let out = run::output(&[&c.git, "init", "-q", "--bare", "--shared=0644", &d]).await?;
        if !out.ok {
            return Err(format!("Couldn't start the history: {}", out.stderr.trim()));
        }
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
        job.log(&format!("Made {d}"));
    }
    make_dir(&dir.join("info"))?;
    write_file(&dir.join("info/exclude"), "result\nresult-*\n.*.tmp\n")?;
    std::fs::write(&flag, "").map_err(|e| format!("Couldn't turn history on: {e}"))?;
    let _ = std::fs::set_permissions(&flag, std::fs::Permissions::from_mode(0o644));
    match commit(&c, "History turned on").await {
        Ok(Some(id)) => job.log(&format!(
            "Saved the system's settings as they are ({})",
            short(&id)
        )),
        Ok(None) => {}
        Err(e) => return Err(format!("History is on, but saving failed: {e}")),
    }
    Ok("History is on. Every change to your system's settings is saved from now on.".into())
}

/// `DeleteHistory()` (H8): only while history is off.
pub async fn delete_history(job: &mut Job) -> Result<String, String> {
    let c = job.config().clone();
    if history_on(&c) {
        return Err("Turn history off before deleting it.".into());
    }
    let dir = history_dir(&c);
    if !dir.exists() {
        return Ok("There was no history to delete.".into());
    }
    std::fs::remove_dir_all(&dir).map_err(|e| format!("Couldn't delete the history: {e}"))?;
    job.log(&format!("Removed {}", dir.display()));
    Ok("The history was deleted.".into())
}
