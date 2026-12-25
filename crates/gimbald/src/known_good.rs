// SPDX-License-Identifier: GPL-3.0-or-later
//! `SetKnownGood`: systems the person marked as known good
//! (gimbal-manager-prompts/M55-known-good-systems.md). The rules are in
//! `gm_core::generations`; this keeps the systems.
//!
//! A mark on system N is three things:
//! - the profile `system-profiles/known-good-N`, which keeps the system and
//!   puts it in the boot menu;
//! - `known-good/N/` in gimbald's state folder: N's record with its copies of
//!   the settings files, so going back restores them however old it is;
//! - `gcroots/known-good/N/`: the files of the imported apps it had.
//!
//! The last two are the mark's own, not N's usual ones: a gimbald from before
//! marks (after going back to an older system) removes those as soon as the
//! cleanup took `system-N-link`.

use std::path::PathBuf;

use gm_core::generations::{self as gen_, Mark, Record};

use crate::Config;
use crate::history;
use crate::run;
use crate::service::Job;

/// Where a mark's own GC roots are.
fn roots_dir(c: &Config, n: u32) -> PathBuf {
    c.gcroots.join(gen_::MARKED_RECORDS).join(n.to_string())
}

fn record_dir(c: &Config, n: u32) -> PathBuf {
    c.state_dir.join(gen_::MARKED_RECORDS).join(n.to_string())
}

/// The folder of the roots that keep system `n`'s imported apps: its own, or
/// its mark's once those are gone.
pub fn import_roots(c: &Config, n: u32) -> PathBuf {
    let own = history::roots_dir(c, n);
    if own.is_dir() { own } else { roots_dir(c, n) }
}

/// Removes what a mark on `n` kept besides the system (its record, roots).
pub fn forget_record(c: &Config, n: u32) {
    let _ = std::fs::remove_dir_all(record_dir(c, n));
    let _ = std::fs::remove_dir_all(roots_dir(c, n));
}

/// Copies system `n`'s record, settings files and import roots to its mark.
/// Also after a job that added to the record of a marked system in use.
pub fn keep_record(c: &Config, n: u32) -> Result<(), String> {
    let from = history::records_dir(c).join(n.to_string());
    let to = record_dir(c, n);
    if !from.join("record.json").exists() {
        return Ok(());
    }
    let oops = |e: std::io::Error| format!("couldn't keep its settings: {e}");
    history::make_dir(&c.state_dir.join(gen_::MARKED_RECORDS))?;
    history::make_dir(&to)?;
    let mut names = Vec::new();
    for e in std::fs::read_dir(&from).map_err(oops)?.flatten() {
        // Plain files only: that's all a record folder has.
        if e.file_type().is_ok_and(|t| t.is_file()) {
            let text = std::fs::read_to_string(e.path()).map_err(oops)?;
            history::write_file(&to.join(e.file_name()), &text)?;
            names.push(e.file_name());
        }
    }
    // A file the system no longer has.
    for e in std::fs::read_dir(&to).map_err(oops)?.flatten() {
        if !names.contains(&e.file_name()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let roots = roots_dir(c, n);
    let _ = std::fs::remove_dir_all(&roots);
    if let Ok(entries) = std::fs::read_dir(history::roots_dir(c, n)) {
        std::fs::create_dir_all(&roots).map_err(oops)?;
        for e in entries.flatten() {
            // Any link under /nix/var/nix/gcroots keeps what it points at.
            if let Ok(file) = std::fs::read_link(e.path()) {
                std::os::unix::fs::symlink(file, roots.join(e.file_name())).map_err(oops)?;
            }
        }
    }
    Ok(())
}

/// The profile that keeps `system`, and its record. `time` is when the system
/// was made, for one with no record: History and the boot menu still have
/// its date once its own link is gone.
async fn keep(c: &Config, n: u32, system: &str, time: i64) -> Result<(), String> {
    let profile = c
        .profile
        .as_ref()
        .ok_or("This computer's systems can't be found.")?;
    let own = gen_::mark_profile(profile, n);
    if let Some(dir) = own.parent() {
        history::make_dir(dir)?;
    }
    run::checked(&[&c.nix_env, "-p", &own.to_string_lossy(), "--set", system]).await?;
    if gen_::records(&history::records_dir(c)).contains_key(&n) {
        return keep_record(c, n);
    }
    let dir = record_dir(c, n);
    history::make_dir(&c.state_dir.join(gen_::MARKED_RECORDS))?;
    history::make_dir(&dir)?;
    let record = Record {
        version: Record::VERSION,
        generation: n,
        time,
        system: system.to_string(),
        ..Record::default()
    };
    history::write_file(&dir.join("record.json"), &record.to_json())
}

/// Removes the profile of the mark on `n`. nix-env won't remove a profile's
/// only generation.
fn let_go(c: &Config, n: u32) -> Result<(), String> {
    let Some(profile) = c.profile.as_ref() else {
        return Ok(());
    };
    let own = gen_::mark_profile(profile, n);
    let name = format!("{}{n}-", gen_::MARK_PREFIX);
    let links = own
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let file = e.file_name();
            let file = file.to_string_lossy();
            file.starts_with(&name) && file.ends_with("-link")
        })
        .map(|e| e.path());
    for path in links.chain([own.clone()]) {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("couldn't remove {}: {e}", path.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// `SetKnownGood(n, on, instead)`. `instead` is the mark that gives way when
/// there are MAX_MARKS already (KG5), 0 for none. Nothing is rebuilt: the
/// marks change, and the boot menu is written again. When it can't be, the
/// marks are put back as they were.
pub async fn set(job: &mut Job, n: u32, on: bool, instead: u32) -> Result<String, String> {
    let c = job.config().clone();
    let profile = c
        .profile
        .clone()
        .ok_or("This computer's systems can't be found.")?;
    let gens = gen_::kept(&profile);
    let marks = gen_::marks(&profile);
    let records = gen_::records(&history::records_dir(&c));
    let date = |n: u32| {
        let told = gen_::told_by(n, &gens, &records);
        let link = gens.iter().find(|g| g.number == told).map(|g| g.time);
        history::when(records.get(&told).map(|r| r.time).or(link).unwrap_or(0))
    };
    let target = gens.iter().find(|g| g.number == n);

    let (added, removed): (Option<u32>, Option<Mark>) = if on {
        let target = target.ok_or("That system is no longer kept, so it can't be marked.")?;
        if gen_::marked(&marks, &target.system).is_some() {
            return Ok(format!(
                "The system from {} is already marked as known good.",
                date(n)
            ));
        }
        let gives_way = marks.iter().find(|m| m.number == instead).cloned();
        if let Some(oldest) = gen_::gives_up(&marks)
            && gives_way.is_none()
        {
            return Err(gen_::marks_full(&date(oldest.number)));
        }
        (Some(n), gives_way)
    } else {
        // By its system, as History shows it: a go-back has the same one.
        let mark = target
            .and_then(|t| gen_::marked(&marks, &t.system))
            .or_else(|| marks.iter().find(|m| m.number == n));
        match mark {
            Some(m) => (None, Some(m.clone())),
            None => return Ok("That system isn't marked as known good.".into()),
        }
    };

    job.progress(0.1, "Changing the marks");
    if let (Some(n), Some(t)) = (added, target) {
        let system = t.system.to_string_lossy();
        if let Err(e) = keep(&c, n, &system, t.time).await {
            let _ = let_go(&c, n);
            forget_record(&c, n);
            return Err(format!("The system couldn't be marked: {e}"));
        }
        job.log(&format!("Marked {n} ({system})"));
    }
    if let Some(m) = &removed {
        let_go(&c, m.number)?;
        job.log(&format!("Removed the mark from {}", m.number));
    }

    job.progress(0.4, "Updating the boot menu");
    if !history::write_menu(job, &c).await {
        job.log("The boot menu couldn't be written; putting the marks back");
        if let Some(n) = added {
            let _ = let_go(&c, n);
            forget_record(&c, n);
        }
        if let Some(m) = &removed {
            let _ = keep(&c, m.number, &m.system.to_string_lossy(), 0).await;
        }
        // Without the kernel it had no room for, or whatever it was.
        history::write_menu(job, &c).await;
        return Err(format!(
            "The boot menu couldn't be updated, so {}. The log is under Details.",
            if on {
                "the system wasn't marked"
            } else {
                "the mark stays"
            }
        ));
    }
    let mut message = match added {
        Some(n) => format!("Marked the system from {} as known good.", date(n)),
        None => String::new(),
    };
    if let Some(m) = &removed {
        // Before the record goes: its date is in it.
        let from = date(m.number);
        let stays = !gen_::only_marked(&gen_::list(&profile), m);
        message = match (on, stays) {
            (true, true) => format!("{message} The one from {from} no longer has its mark."),
            (true, false) => {
                format!("{message} The one from {from} lost its mark and is no longer kept.")
            }
            (false, true) => format!(
                "Removed the mark. The system from {from} is cleaned up like any other now."
            ),
            (false, false) => format!(
                "Removed the mark. Only the mark kept the system from {from}, so it's gone from History and the boot menu."
            ),
        };
        forget_record(&c, m.number);
    }
    history::prune(&c);
    Ok(message)
}
