// SPDX-License-Identifier: GPL-3.0-or-later
//! Restore (gimbal-manager-prompts/M24-export-restore.md, ER8, ER12):
//! `RestoreChoices` puts an export's (or an old Gimbal OS's) choice files in
//! place with one rebuild.
//!
//! - The choice files and the imported apps' files come in as file
//!   descriptors, never paths. Only the names in
//!   `gm_core::export::CHOICE_FILES` are taken.
//! - Each file is checked as its own setter checks it (the keyboard layout
//!   against xkeyboard-config's list, locales against glibc's), then:
//!   - `apps.json` is merged with this system's (both kept); recipes are set
//!     up for the caller; `.deb` files and AppImages are added to the store
//!     as `InstallDeb` adds them, matched to their entries by SHA-256, with
//!     GC roots; an entry whose file didn't come is left out, and so is an
//!     app from a project's own flake that can't be built here;
//!   - `drives.json`: drives that are connected, for the caller, on free
//!     mount points (gm-core's `merge_drives`);
//!   - the others replace this system's.
//! - One rebuild. A failure puts every file and GC root back.

use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;

use gm_core::apps::Apps;
use gm_core::computer::ComputerFile;
use gm_core::drives::DrivesFile;
use gm_core::export::{self as ex};
use gm_core::firewall::FirewallFile;
use gm_core::graphics::GamingFile;
use gm_core::keyboard::{self as kb, KeyboardFile};
use gm_core::locales::{self, Reader};
use gm_core::power::PowerFile;
use gm_core::restore as rs;
use gm_core::sharing::SharingFile;

use crate::drives::Caller;
use crate::service::{Job, rebuild};
use crate::{Config, run};

/// The largest choice file taken.
const MAX_CHOICE: u64 = 1 << 20;

fn read_fd(fd: OwnedFd, max: u64) -> Result<String, String> {
    let mut text = String::new();
    std::fs::File::from(fd)
        .take(max + 1)
        .read_to_string(&mut text)
        .map_err(|_| "A settings file couldn't be read.".to_string())?;
    if text.len() as u64 > max {
        return Err("A settings file is too large.".into());
    }
    Ok(text)
}

fn read(c: &Config, name: &str) -> Result<Option<String>, String> {
    match std::fs::read_to_string(c.config_dir.join(name)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read {name}: {e}")),
    }
}

/// Through a temporary file, readable by everyone (the pages read them).
fn write(c: &Config, name: &str, text: Option<&str>) -> Result<(), String> {
    let p = c.config_dir.join(name);
    let Some(text) = text else {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove {name}: {e}")),
        };
    };
    let tmp = c.config_dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write {name}: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("couldn't write {name}: {e}"))
}

/// An imported app's file, received and added to the store.
struct Added {
    id: String,
    store_path: String,
}

/// `RestoreChoices` (ER8).
pub async fn restore_choices(
    job: &mut Job,
    choices: Vec<(String, OwnedFd)>,
    mut app_fds: Vec<OwnedFd>,
    caller: Caller,
) -> Result<String, String> {
    let c = job.config().clone();
    if caller.name.is_empty() {
        return Err("Couldn't tell which account is asking.".into());
    }
    job.progress(0.02, "Reading your settings");
    // Each file once, by a name Gimbal knows.
    let mut texts: Vec<(String, String)> = Vec::new();
    for (name, fd) in choices {
        if !ex::CHOICE_FILES.contains(&name.as_str()) {
            return Err(format!("“{name}” isn't one of Gimbal's settings files."));
        }
        if texts.iter().any(|(n, _)| *n == name) {
            continue;
        }
        texts.push((name, read_fd(fd, MAX_CHOICE)?));
    }
    // In Gimbal's order, whatever order the call's dictionary had.
    texts.sort_by_key(|(n, _)| ex::CHOICE_FILES.iter().position(|f| f == n));
    let mut new_files: Vec<(String, String)> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut added: Vec<Added> = Vec::new();

    for (name, text) in &texts {
        match name.as_str() {
            "keyboard.json" => {
                let f = KeyboardFile::parse(text)
                    .map_err(|e| format!("The keyboard setting can't be used ({e})."))?;
                let list = std::fs::read_to_string(&c.evdev_lst)
                    .map(|t| kb::parse_evdev(&t))
                    .map_err(|e| format!("couldn't read the list of keyboard layouts: {e}"))?;
                if !kb::valid_name(&f.layout)
                    || !kb::valid_name(&f.variant)
                    || !kb::known(&list, &f.layout, &f.variant)
                {
                    notes.push(
                        "The keyboard layout isn't one this computer knows; it was left out."
                            .into(),
                    );
                    continue;
                }
                new_files.push((name.clone(), f.to_json()));
            }
            "computer.json" => {
                let f = ComputerFile::parse(text)
                    .map_err(|e| format!("The language and time setting can't be used ({e})."))?;
                if let Some(mut r) = c.i18n.as_deref().map(Reader::new) {
                    for l in [&f.language, &f.formats].into_iter().flatten() {
                        if r.locale(locales::base(l)).is_none() {
                            return Err(format!(
                                "“{l}” isn't a language or format this computer has."
                            ));
                        }
                    }
                }
                new_files.push((name.clone(), f.to_json()));
            }
            "power.json" => {
                let f = PowerFile::parse(text)
                    .map_err(|e| format!("The power setting can't be used ({e})."))?;
                new_files.push((name.clone(), f.to_json()));
            }
            "sharing.json" => {
                let f = SharingFile::parse(text)
                    .map_err(|e| format!("The sharing setting can't be used ({e})."))?;
                new_files.push((name.clone(), f.to_json()));
            }
            "firewall.json" => {
                let f = FirewallFile::parse(text)
                    .map_err(|e| format!("The firewall setting can't be used ({e})."))?;
                new_files.push((name.clone(), f.to_json()));
            }
            "gaming.json" => {
                let f = GamingFile::parse(text)
                    .map_err(|e| format!("The gaming setting can't be used ({e})."))?;
                new_files.push((name.clone(), f.to_json()));
            }
            "drives.json" => {
                let incoming = DrivesFile::parse(Some(text))?;
                let current = DrivesFile::parse(read(&c, name)?.as_deref())?;
                let by_uuid = c.by_uuid.clone();
                let present =
                    |u: &str| !u.is_empty() && !u.contains('/') && by_uuid.join(u).exists();
                let (merged, left) =
                    rs::merge_drives(&current, &incoming, &present, caller.uid, caller.gid);
                for l in left {
                    notes.push(format!(
                        "{l} isn't connected, so it isn't mounted at start."
                    ));
                }
                if merged != current {
                    new_files.push((name.clone(), merged.to_json()));
                }
            }
            "apps-pinned.json" => {
                let (pinned, log) = gm_core::pinned::parse_checked(Some(text));
                if let Some(line) = log {
                    notes.push(format!("The pinned apps list couldn't be used: {line}"));
                } else if !pinned.is_empty() {
                    new_files.push((name.clone(), gm_core::pinned::to_json(&pinned)));
                }
            }
            "apps.json" => {
                let mut incoming = Apps::parse(Some(text))?;
                added = receive_apps(job, &c, &incoming, std::mem::take(&mut app_fds)).await?;
                let current = Apps::parse(read(&c, name)?.as_deref())?;
                notes.extend(try_flakes(job, &c, &current, &mut incoming).await);
                let ids: Vec<String> = added.iter().map(|a| a.id.clone()).collect();
                let have = |sha: &str| {
                    incoming
                        .debs
                        .iter()
                        .map(|d| (&d.id, &d.sha256))
                        .chain(incoming.appimages.iter().map(|a| (&a.id, &a.sha256)))
                        .chain(incoming.tars.iter().map(|t| (&t.id, &t.sha256)))
                        .any(|(id, s)| s == sha && ids.contains(id))
                };
                let merged = rs::merge_apps(&current, &incoming, &caller.name, &have);
                let missing = incoming
                    .debs
                    .iter()
                    .map(|d| d.id.as_str())
                    .filter(|id| current.deb(id).is_none())
                    .chain(
                        incoming
                            .appimages
                            .iter()
                            .map(|a| a.id.as_str())
                            .filter(|id| current.appimage(id).is_none()),
                    )
                    .chain(
                        incoming
                            .tars
                            .iter()
                            .map(|t| t.id.as_str())
                            .filter(|id| current.tar(id).is_none()),
                    )
                    .filter(|id| !ids.iter().any(|i| i == id))
                    .count();
                if missing > 0 {
                    notes.push(format!(
                        "{missing} imported app{} couldn't come over without {} file.",
                        if missing == 1 { "" } else { "s" },
                        if missing == 1 { "its" } else { "their" }
                    ));
                }
                if merged != current {
                    new_files.push((name.clone(), merged.to_json()));
                }
            }
            _ => {}
        }
        if name == "apps-pinned.json" && !new_files.iter().any(|(n, _)| n == name) {
            continue;
        }
        let mut w = rs::choice_words(name).to_string();
        if let Some(first) = w.get_mut(0..1) {
            first.make_ascii_lowercase();
        }
        words.push(w);
    }
    if new_files.is_empty() && added.is_empty() {
        return Ok(join_message("Nothing to change.", &notes));
    }

    // Write everything, keeping what was there.
    let mut old: Vec<(String, Option<String>)> = Vec::new();
    for (name, _) in &new_files {
        old.push((name.clone(), read(&c, name)?));
    }
    let mut old_roots: Vec<(String, Option<String>)> = Vec::new();
    std::fs::create_dir_all(&c.gcroots).map_err(|e| e.to_string())?;
    let undo = |c: &Config, old: &[(String, Option<String>)]| {
        for (name, text) in old {
            let _ = write(c, name, text.as_deref());
        }
    };
    job.progress(0.15, "Saving your settings");
    for a in &added {
        old_roots.push((
            a.id.clone(),
            std::fs::read_link(c.gcroots.join(&a.id))
                .ok()
                .map(|p| p.to_string_lossy().to_string()),
        ));
        if let Err(e) = crate::service::set_root(&c, &a.id, Some(&a.store_path)).await {
            undo_roots(&c, &old_roots).await;
            return Err(e);
        }
    }
    for (name, text) in &new_files {
        if let Err(e) = write(&c, name, Some(text)) {
            undo(&c, &old);
            undo_roots(&c, &old_roots).await;
            return Err(e);
        }
        job.log(&format!("{name}: restored"));
    }
    if !rebuild(job).await? {
        undo(&c, &old);
        undo_roots(&c, &old_roots).await;
        return Err(
            "Couldn't bring your settings over. Nothing was changed. The build log is under Details."
                .into(),
        );
    }
    let message = format!("Brought over: {}.", words.join(", "));
    Ok(join_message(&message, &notes))
}

fn join_message(m: &str, notes: &[String]) -> String {
    if notes.is_empty() {
        m.to_string()
    } else {
        format!("{m} {}", notes.join(" "))
    }
}

async fn undo_roots(c: &Config, old: &[(String, Option<String>)]) {
    for (id, target) in old {
        let _ = crate::service::set_root(c, id, target.as_deref()).await;
    }
}

/// Tries each app from a project's own flake that this system doesn't have,
/// before the one rebuild everything depends on: a project can be gone, or
/// no longer build. Those are taken out of `incoming` and named in words.
async fn try_flakes(job: &mut Job, c: &Config, current: &Apps, incoming: &mut Apps) -> Vec<String> {
    let mut left_out = Vec::new();
    for f in std::mem::take(&mut incoming.flakes) {
        if current.flake(&f.id).is_some() {
            continue;
        }
        if let Some(problem) = gm_core::flake::entry_problem(&f) {
            left_out.push(format!("{} was left out: {problem}", f.name));
            continue;
        }
        job.progress(
            0.14,
            &format!("Building {}. This can take a while.", f.name),
        );
        let package = gm_core::flake::installable(&f);
        let mut argv: Vec<&str> = vec![c.nix.as_str()];
        argv.extend(crate::update::FEATURES);
        argv.extend(["build", "--no-link", "--print-build-logs", &package]);
        argv.extend(["--option", "accept-flake-config", "false"]);
        match run::streamed(&argv, |line| job.log(line)).await {
            Ok(true) => incoming.flakes.push(f),
            Ok(false) => left_out.push(format!(
                "{} was left out: it couldn't be built from its project's own recipe. The build log is under Details.",
                f.name
            )),
            Err(e) => left_out.push(format!("{} was left out: {e}", f.name)),
        }
    }
    left_out
}

/// Receives the imported apps' files, matches each to its `apps.json`
/// entry by SHA-256, and adds it to the store under the entry's file name.
async fn receive_apps(
    job: &mut Job,
    c: &Config,
    incoming: &Apps,
    fds: Vec<OwnedFd>,
) -> Result<Vec<Added>, String> {
    let wanted: Vec<(String, String, String)> = incoming
        .debs
        .iter()
        .map(|d| (d.id.clone(), d.file.clone(), d.sha256.to_ascii_lowercase()))
        .chain(
            incoming
                .appimages
                .iter()
                .map(|a| (a.id.clone(), a.file.clone(), a.sha256.to_ascii_lowercase())),
        )
        .chain(
            incoming
                .tars
                .iter()
                .map(|t| (t.id.clone(), t.file.clone(), t.sha256.to_ascii_lowercase())),
        )
        .collect();
    let incoming_dir = c.state_dir.join("incoming");
    std::fs::create_dir_all(&incoming_dir).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&incoming_dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    let mut out: Vec<Added> = Vec::new();
    let n = fds.len().max(1);
    for (i, fd) in fds.into_iter().enumerate() {
        job.progress(
            0.03 + 0.1 * (i as f64 / n as f64),
            "Adding your imported apps",
        );
        let received = incoming_dir.join(format!("job-{}-{i}", job.id()));
        let r = crate::service::receive(fd, received.clone()).await;
        let result = async {
            r?;
            let s = received.to_string_lossy().to_string();
            let sum = run::checked(&["sha256sum", &s]).await?;
            let sha = sum
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let Some((id, file, _)) = wanted.iter().find(|(_, _, w)| *w == sha) else {
                job.log("a file that isn't in apps.json was left out");
                return Ok::<_, String>(None);
            };
            if !ex::plain_name(file) || out.iter().any(|a| a.id == *id) {
                return Ok(None);
            }
            let named = incoming_dir.join(file);
            std::fs::rename(&received, &named).map_err(|e| e.to_string())?;
            let added = run::checked(&[
                &c.nix_store,
                "--add-fixed",
                "sha256",
                &named.to_string_lossy(),
            ])
            .await;
            let _ = std::fs::remove_file(&named);
            let store_path = added?.lines().last().unwrap_or_default().trim().to_string();
            job.log(&format!("{id}: {file} added ({store_path})"));
            Ok(Some(Added {
                id: id.clone(),
                store_path,
            }))
        }
        .await;
        let _ = std::fs::remove_file(&received);
        if let Some(a) = result? {
            out.push(a);
        }
    }
    Ok(out)
}
