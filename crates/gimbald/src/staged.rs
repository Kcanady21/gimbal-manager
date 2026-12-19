// SPDX-License-Identifier: GPL-3.0-or-later
//! `StageUpdates` (gimbal-manager-prompts/M40-auto-update-switch.md, Part
//! C, D3 (a)): `.deb` and AppImage updates the person's weekly run
//! downloaded, handed over as file descriptors. Each one gets the checks
//! its install has (the same functions), is added to the store with a GC
//! root `staged-ID`, and is kept in `prepared/staged.json` as the entry
//! `apps.json` gets when it installs. Nothing installs here: the nightly
//! prepare builds them into the next system (update.rs) and the next
//! "Update now" installs them, with the password.
//!
//! Only updates of apps already installed are taken, and only newer ones:
//! the weekly run can't bring a new app in.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gm_core::apps::{AppImageApp, Apps, DebApp, Mode};
use gm_core::auto_update::{self as au, Staged};

use crate::Config;
use crate::many::ManyFile;
use crate::service::{
    Job, PreparedAppImage, PreparedDeb, clean_url, prepare_appimage, prepare_deb, read_apps,
    set_root,
};

pub fn staged_path(c: &Config) -> PathBuf {
    crate::update::prepared_dir(c).join(au::STAGED_FILE)
}

/// The GC root that keeps a staged file in the store.
pub fn root_name(id: &str) -> String {
    format!("staged-{id}")
}

pub fn read(c: &Config) -> Staged {
    std::fs::read_to_string(staged_path(c))
        .map(|t| Staged::parse(&t))
        .unwrap_or_default()
}

/// Writes the file whole, readable by everyone (the Library and the
/// weekly run read it), or removes it when nothing is staged.
pub fn write(c: &Config, staged: &Staged) -> Result<(), String> {
    let path = staged_path(c);
    if staged.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let dir = crate::update::prepared_dir(c);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("staged.json.tmp");
    std::fs::write(&tmp, staged.to_json()).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Drops staged updates that aren't updates any more (the app was removed,
/// or updated by its own Update), with their roots. Returns what's left.
pub async fn tidy(c: &Config, apps: &Apps) -> Staged {
    let staged = read(c);
    let keep = staged.still_newer(apps);
    if keep != staged {
        for id in staged.ids() {
            if !keep.ids().contains(&id) {
                let _ = set_root(c, &root_name(&id), None).await;
            }
        }
        let _ = write(c, &keep);
    }
    keep
}

/// Takes `ids` out of the staged updates, with their roots (installed, or
/// left out of the prepare).
pub async fn drop_ids(c: &Config, ids: &[String]) {
    let mut staged = read(c);
    for id in ids {
        staged.remove(id);
        let _ = set_root(c, &root_name(id), None).await;
    }
    let _ = write(c, &staged);
}

/// The store path a staged update's root points at.
pub fn store_path(c: &Config, id: &str) -> Option<String> {
    std::fs::read_link(c.gcroots.join(root_name(id)))
        .ok()
        .map(|p| p.to_string_lossy().to_string())
}

fn deb_entry(p: PreparedDeb, url: &str) -> DebApp {
    DebApp {
        id: p.control.package.clone(),
        version: p.control.version.clone(),
        maintainer: p.control.maintainer.clone(),
        summary: p.control.summary.clone(),
        file: p.file,
        sha256: p.sha256,
        size: p.size,
        url: clean_url(url),
        depends: p.control.depends.clone(),
        mode: Mode::Patch,
        mode_chosen: false,
        updated_by: None,
    }
}

fn appimage_entry(p: PreparedAppImage, url: &str) -> AppImageApp {
    AppImageApp {
        id: p.meta.id.clone(),
        name: p.meta.name.clone(),
        version: p.meta.version.clone(),
        publisher: p.meta.publisher.clone(),
        summary: p.meta.summary.clone(),
        file: p.file,
        sha256: p.sha256,
        size: p.size,
        url: clean_url(url),
        update_info: p.update_info,
    }
}

/// `StageUpdates`: checks and keeps each file; one that isn't a newer
/// version of an installed app is refused, and the rest still go.
pub async fn stage(job: &mut Job, files: Vec<ManyFile>) -> Result<String, String> {
    let config = job.config().clone();
    let apps = Apps::parse(read_apps(&config)?.as_deref())?;
    let mut staged = tidy(&config, &apps).await;
    let mut taken: Vec<String> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    let total = files.len().max(1) as f64;
    for (i, f) in files.into_iter().enumerate() {
        job.progress(i as f64 / total, "Getting app updates ready");
        let one: Result<(String, String, String, Staged), String> = match f.kind.as_str() {
            "deb" => prepare_deb(job, f.fd).await.and_then(|p| {
                let path = p.store_path.clone();
                let entry = deb_entry(p, &f.url);
                let (id, version) = (entry.id.clone(), entry.version.clone());
                let mut only = Staged::default();
                only.put_deb(entry);
                newer_or_refuse(only, &apps, &id, &version).map(|s| (id, version, path, s))
            }),
            "appimage" => prepare_appimage(job, f.fd, &f.file_name)
                .await
                .and_then(|p| {
                    let path = p.store_path.clone();
                    let entry = appimage_entry(p, &f.url);
                    let (id, version) = (entry.id.clone(), entry.version.clone());
                    let mut only = Staged::default();
                    only.put_appimage(entry);
                    newer_or_refuse(only, &apps, &id, &version).map(|s| (id, version, path, s))
                }),
            other => Err(format!("Unknown kind of file: {other}")),
        };
        match one {
            Ok((id, version, path, only)) => {
                set_root(&config, &root_name(&id), Some(&path)).await?;
                for d in only.debs {
                    staged.put_deb(d);
                }
                for a in only.appimages {
                    staged.put_appimage(a);
                }
                job.log(&format!(
                    "Ready for the next Gimbal OS update: {id} {version}"
                ));
                taken.push(format!("{id} {version}"));
            }
            Err(e) => {
                job.log(&format!("Not taken: {e}"));
                refused.push(e);
            }
        }
    }
    write(&config, &staged)?;
    match (taken.is_empty(), refused.is_empty()) {
        (true, true) => Ok("Nothing to get ready.".into()),
        (false, true) => Ok(format!(
            "Ready for the next Gimbal OS update: {}.",
            taken.join(", ")
        )),
        (false, false) => Ok(format!(
            "Ready for the next Gimbal OS update: {}. Not taken: {}.",
            taken.join(", "),
            refused.join("; ")
        )),
        (true, false) => Err(format!("Not taken: {}.", refused.join("; "))),
    }
}

/// `only` (one update) when it's a newer version of an installed app.
fn newer_or_refuse(only: Staged, apps: &Apps, id: &str, version: &str) -> Result<Staged, String> {
    let kept = only.still_newer(apps);
    if kept.is_empty() {
        Err(format!(
            "{id} {version} isn't a newer version of an installed app"
        ))
    } else {
        Ok(kept)
    }
}

/// `StageFlakes` (M49 D2): flake apps at a newer commit the weekly run
/// built as the user. Each entry must pass the install's checks and be a
/// later commit of an installed app's same flake and package
/// (`auto_update::flake_newer`); the rest are refused and the others
/// still go. Nothing installs here: the nightly prepare builds them in and
/// "Update now" installs them.
pub async fn stage_flakes(job: &mut Job, entries: &str) -> Result<String, String> {
    let list: Vec<gm_core::apps::FlakeApp> = serde_json::from_str(entries)
        .map_err(|_| "That isn't a list of app entries Gimbal takes.".to_string())?;
    let config = job.config().clone();
    let apps = Apps::parse(read_apps(&config)?.as_deref())?;
    let mut staged = tidy(&config, &apps).await;
    let (mut taken, mut refused) = (Vec::new(), Vec::new());
    for f in list {
        let ok = gm_core::flake::entry_problem(&f).is_none()
            && apps
                .flake(&f.id)
                .is_some_and(|old| au::flake_newer(&f, old));
        if ok {
            job.log(&format!(
                "{}: commit {} is ready for the next update",
                f.name, f.rev
            ));
            taken.push(f.name.clone());
            staged.put_flake(f);
        } else {
            job.log(&format!(
                "{}: not a newer commit of an installed app, so not kept",
                f.id
            ));
            refused.push(f.id);
        }
    }
    write(&config, &staged)?;
    match (taken.is_empty(), refused.is_empty()) {
        (true, true) => Ok("No app updates to keep.".into()),
        (false, true) => Ok(format!(
            "Ready for the next update: {}.",
            au::and_list(&taken)
        )),
        (false, false) => Ok(format!(
            "Ready for the next update: {}. Not kept: {}.",
            au::and_list(&taken),
            refused.join(", ")
        )),
        (true, false) => Err(format!("No update kept: {}.", refused.join(", "))),
    }
}
