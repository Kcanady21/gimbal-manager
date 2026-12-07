// SPDX-License-Identifier: GPL-3.0-or-later
//! Freeing space (gimbal-manager-prompts/M16-storage.md): earlier systems
//! removed (ST2), unused store paths collected (ST4) and home snapshots
//! that keep a folder's old files deleted (ST7). The rules are in
//! `gm_core::storage`; this runs the commands.

use gm_core::generations as gen_;
use gm_core::storage;

use crate::run;
use crate::service::Job;

/// `RemoveSystems(keep)`: the newest `keep` systems stay, and so do the one
/// in use and the booted one. History's records of the others go with
/// them, the boot menu is written again, and the store is collected.
pub async fn remove_systems(job: &mut Job, keep: u32) -> Result<String, String> {
    let c = job.config().clone();
    let profile = c
        .profile
        .clone()
        .ok_or("This computer's systems can't be found.")?;
    let gens = gen_::list(&profile);
    let current = gen_::current(&profile).ok_or("The system in use can't be found.")?;
    let booted = c.booted.as_ref().and_then(|b| gen_::system_of(b));
    let going = storage::to_remove(&gens, current, booted.as_deref(), keep as usize);
    if going.is_empty() {
        return Ok("There were no earlier systems to remove.".into());
    }
    job.progress(0.1, "Removing earlier systems");
    job.log(&format!(
        "Removing {} earlier systems, keeping the newest {keep}, the one in use ({current}){}",
        going.len(),
        if booted.is_some() {
            " and the one the computer started"
        } else {
            ""
        }
    ));
    let numbers: Vec<String> = going.iter().map(u32::to_string).collect();
    let p = profile.display().to_string();
    let mut argv: Vec<&str> = vec![&c.nix_env, "-p", &p, "--delete-generations"];
    argv.extend(numbers.iter().map(String::as_str));
    run::checked(&argv).await?;
    crate::history::prune(&c);

    // The boot menu lists the systems that are left.
    job.progress(0.4, "Updating the boot menu");
    if let Some(g) = gens.iter().find(|g| g.number == current) {
        let switch = format!("{}/bin/switch-to-configuration", g.system.display());
        let mut argv: Vec<&str> = c.switch_prefix.iter().map(String::as_str).collect();
        argv.extend([switch.as_str(), "boot"]);
        let ok = run::streamed(&argv, |line| job.log(line)).await?;
        if !ok {
            job.log("The boot menu couldn't be updated; it is at the next system change");
        }
    }
    job.progress(0.6, "Freeing space");
    let freed = collect(job).await?;
    let n = going.len();
    Ok(format!(
        "Removed {n} earlier system{}. {}",
        if n == 1 { "" } else { "s" },
        storage::freed_words(freed)
    ))
}

/// `CollectGarbage`: store paths nothing uses any more.
pub async fn collect_garbage(job: &mut Job) -> Result<String, String> {
    job.progress(0.1, "Freeing space");
    let freed = collect(job).await?;
    Ok(storage::freed_words(freed))
}

/// `nix-store --gc`; the bytes it says it freed. Each deleted path isn't
/// logged one by one (thousands of lines); the count is.
async fn collect(job: &mut Job) -> Result<u64, String> {
    let c = job.config().clone();
    let before = free_on_store();
    let mut out = String::new();
    let mut deleted = 0u64;
    let ok = run::streamed(&[&c.nix_store, "--gc"], |line| {
        if line.starts_with("deleting '") {
            deleted += 1;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    })
    .await?;
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        job.log(line);
    }
    if !ok {
        return Err("Freeing space failed. The log is under Details.".into());
    }
    job.log(&format!("{deleted} store paths deleted"));
    // What the drive gained: Nix counts its files before btrfs's
    // compression (the build VM: Nix said 13.6 GiB, the drive gained
    // 10.3 GB). Nix's own figure when the drive's can't be told.
    let nix = storage::gc_freed(&out).unwrap_or(0);
    // Tests use Nix's figure: this machine's own free space moves.
    let gained = match (before, free_on_store()) {
        (Some(b), Some(a)) if !c.test_session && a > b + 1_000_000 => a - b,
        _ => nix,
    };
    Ok(gained)
}

/// Free bytes on the drive holding the store.
fn free_on_store() -> Option<u64> {
    use gio::prelude::*;
    let info = gio::File::for_path("/nix/store")
        .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
        .ok()?;
    Some(info.attribute_uint64("filesystem::free"))
}

/// `FreeSnapshots(folder)`: the snapshot tool's `free FOLDER --yes`, after
/// the page asked.
pub async fn free_snapshots(job: &mut Job, folder: &str) -> Result<String, String> {
    let c = job.config().clone();
    let tool = c
        .snapshots_tool
        .clone()
        .ok_or("Snapshots are off on this computer.")?;
    if folder.is_empty() || folder.contains('\n') || folder.split('/').any(|p| p == "..") {
        return Err("That folder can't be freed.".into());
    }
    job.progress(0.2, "Deleting snapshots");
    let mut last = String::new();
    let ok = run::streamed(&[&tool, "free", folder, "--yes"], |line| {
        job.log(line);
        if !line.trim().is_empty() {
            last = line.trim().to_string();
        }
    })
    .await?;
    if ok {
        Ok(if last.is_empty() {
            "The snapshots were deleted.".into()
        } else {
            last
        })
    } else {
        Err(last
            .strip_prefix("gimbal: ")
            .map(str::to_string)
            .unwrap_or_else(|| {
                "The snapshots couldn't be deleted. The log is under Details.".into()
            }))
    }
}
