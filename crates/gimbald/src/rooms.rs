// SPDX-License-Identifier: GPL-3.0-or-later
//! `SetRooms` (gimbal-manager-prompts/M51-rooms.md, A4): who has which
//! room. The file is root's and every change asks for a password: a room
//! app can reach gimbald, and must not be able to let itself out. No
//! rebuild: it counts from the app's next start.

use crate::service::Job;
use gm_core::rooms::{Change, FILE_NAME, Mode, Rooms};

fn write(path: &std::path::Path, r: &Rooms) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = path.with_extension("json.new");
    std::fs::write(&tmp, r.to_json())
        .and_then(|()| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)))
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| format!("Couldn't save the rooms: {e}"))
}

pub fn set(job: &mut Job, changes: &str) -> Result<String, String> {
    let list: Vec<Change> =
        serde_json::from_str(changes).map_err(|_| "That isn't a list of changes.".to_string())?;
    if list.is_empty() || list.len() > 500 {
        return Err("That isn't a list of changes.".into());
    }
    let path = job.config().state_dir.join(FILE_NAME);
    let mut r = Rooms::parse(std::fs::read_to_string(&path).ok().as_deref())?;
    for c in &list {
        r.apply(c)?;
        job.log(&match c {
            Change::Default { mode } => format!("Rooms: new apps start {}", mode.title()),
            Change::Mode { app, mode } => format!("Rooms: {app} is {}", mode.title()),
            Change::Allow { app, what } => format!("Rooms: {app} may reach {what}"),
            Change::Forbid { app, what } => format!("Rooms: {app} may not reach {what}"),
            Change::Forget { app } => format!("Rooms: {app} forgotten"),
        });
    }
    write(&path, &r)?;
    Ok(match list.as_slice() {
        [Change::Mode { mode: Mode::On, .. }] => "Its room is on from its next start.",
        [
            Change::Mode {
                mode: Mode::Off, ..
            },
        ] => "It's out of its room from its next start.",
        _ => "Saved. It counts from the app's next start.",
    }
    .into())
}

/// A removed app's room is forgotten with it. Never an error: the app is
/// already gone.
pub fn forget(job: &mut Job, app: &str) {
    let path = job.config().state_dir.join(FILE_NAME);
    if let Ok(mut r) = Rooms::parse(std::fs::read_to_string(&path).ok().as_deref())
        && r.apps.contains_key(app)
        && r.apply(&Change::Forget { app: app.into() }).is_ok()
        && let Err(e) = write(&path, &r)
    {
        job.log(&e);
    }
}
