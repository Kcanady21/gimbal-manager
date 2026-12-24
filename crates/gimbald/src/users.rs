// SPDX-License-Identifier: GPL-3.0-or-later
//! People (gimbal-manager-prompts/M11-users.md, UA2, UA3): `SetUsers`
//! checks `users.json` (your name, other people, automatic login), writes it
//! beside `configuration.nix` and rebuilds; then sets passwords with
//! `chpasswd` on standard input, marks passwords to change at the next login
//! (`chage -d 0`), and deletes the homes of people removed when asked. A
//! failed rebuild puts the old file back. H1 records it, never a password.
//!
//! Passwords come on a file descriptor, one `username:password` per line:
//! never in the JSON, argv, a log or a file.

use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gm_core::users::{self as us, UsersFile};

use crate::service::{Job, rebuild};
use crate::{Config, run};

fn path(c: &Config) -> PathBuf {
    c.config_dir.join(us::FILE_NAME)
}

fn read(c: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path(c)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read users.json: {e}")),
    }
}

fn write(c: &Config, text: Option<&str>) -> Result<(), String> {
    let p = path(c);
    let Some(text) = text else {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove users.json: {e}")),
        };
    };
    let tmp = c.config_dir.join(".users.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write users.json: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("couldn't write users.json: {e}"))
}

/// The installer's account: uid 1000 in the passwd file.
fn main_user(c: &Config) -> Result<String, String> {
    let passwd = std::fs::read_to_string(&c.passwd_file)
        .map_err(|e| format!("couldn't read the accounts: {e}"))?;
    passwd
        .lines()
        .find(|l| l.split(':').nth(2) == Some("1000"))
        .and_then(|l| l.split(':').next())
        .map(str::to_string)
        .ok_or_else(|| "This computer has no main account (uid 1000).".to_string())
}

/// Accounts that exist now (normal users), by name.
fn existing(c: &Config) -> Vec<String> {
    std::fs::read_to_string(&c.passwd_file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let uid: u32 = f.get(2)?.parse().ok()?;
            (1000..30000).contains(&uid).then(|| f[0].to_string())
        })
        .collect()
}

async fn logged_in(c: &Config) -> Vec<String> {
    run::output(&[&c.loginctl, "list-users", "--no-legend"])
        .await
        .map(|o| {
            o.stdout
                .lines()
                .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The passwords from the file descriptor: (username, password).
fn passwords(fd: OwnedFd) -> Result<Vec<(String, String)>, String> {
    let mut text = String::new();
    std::fs::File::from(fd)
        .take(64 * 1024)
        .read_to_string(&mut text)
        .map_err(|_| "The passwords couldn't be read.".to_string())?;
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
        let Some((u, p)) = line.split_once(':') else {
            return Err("A password line wasn't username:password.".into());
        };
        if p.is_empty() || p.contains('\n') {
            return Err(format!("The password for {u} is empty."));
        }
        out.push((u.to_string(), p.to_string()));
    }
    Ok(out)
}

/// Refuses when anything is mounted at or under `user`'s home: deleting the
/// home would go through the mount and delete what's on it.
fn check_no_mounts(c: &Config, user: &str) -> Result<(), String> {
    let home = c.home_root.join(user);
    // The mount table has real paths.
    let home = std::fs::canonicalize(&home).unwrap_or(home);
    let table = std::fs::read_to_string(&c.mountinfo)
        .map_err(|e| format!("Gimbal can't tell which drives are mounted there ({e})."))?;
    match gm_core::drives::mounted_at_or_under(&table, &home).first() {
        Some(at) => Err(format!(
            "a drive is mounted at {at}. Take the drive off in Settings → Drives first."
        )),
        None => Ok(()),
    }
}

/// `SetUsers` (UA2). `caller` is who asked (they can't remove themselves).
pub async fn set(
    job: &mut Job,
    json: &str,
    fd: Option<OwnedFd>,
    delete_homes: &[String],
    expire: &[String],
    caller: &str,
) -> Result<String, String> {
    let c = job.config().clone();
    let new = UsersFile::parse(json)
        .map_err(|e| format!("That isn't a list of people Gimbal knows ({e})."))?;
    let me = main_user(&c)?;
    new.check(&me)?;
    let old_text = read(&c)?;
    let old = old_text
        .as_deref()
        .and_then(|t| UsersFile::parse(t).ok())
        .unwrap_or_default();
    let pw = match fd {
        Some(fd) => passwords(fd)?,
        None => Vec::new(),
    };
    // Who's removed, and the safety rules (UA3).
    let removed: Vec<String> = old
        .people
        .iter()
        .filter(|o| !new.people.iter().any(|p| p.username == o.username))
        .map(|o| o.username.clone())
        .collect();
    let online = logged_in(&c).await;
    for r in &removed {
        if r == caller {
            return Err("You can't remove yourself.".into());
        }
        if online.contains(r) {
            return Err(format!("{r} is logged in now. They need to log out first."));
        }
    }
    for d in delete_homes {
        if !removed.contains(d) {
            return Err(format!(
                "{d}'s files can only be deleted when they're removed."
            ));
        }
        check_no_mounts(&c, d)
            .map_err(|e| format!("{d}'s files can't be deleted: {e} Nothing was changed."))?;
    }
    // A new person must not be an account that exists outside users.json.
    let before = existing(&c);
    for p in &new.people {
        if !old.people.iter().any(|o| o.username == p.username) && before.contains(&p.username) {
            return Err(format!(
                "“{}” is already an account on this computer.",
                p.username
            ));
        }
    }
    let allowed: Vec<&str> = new
        .people
        .iter()
        .map(|p| p.username.as_str())
        .chain(std::iter::once(me.as_str()))
        .collect();
    for (u, _) in &pw {
        if !allowed.contains(&u.as_str()) {
            return Err(format!("{u} isn't someone whose password Gimbal sets."));
        }
    }
    for u in expire {
        if !allowed.contains(&u.as_str()) {
            return Err(format!("{u} isn't someone on this computer."));
        }
    }
    let mut words = UsersFile::changes(&old, &new);
    if new != old {
        job.progress(0.05, "Saving the people on this computer");
        write(&c, Some(&new.to_json()))?;
        job.log(&format!("users.json: {}", words.join("; ")));
        if !rebuild(job).await? {
            write(&c, old_text.as_deref())?;
            return Err(
                "Couldn't change the people on this computer. Nothing was changed. The build log is under Details."
                    .into(),
            );
        }
    }
    // Passwords, on standard input only.
    if !pw.is_empty() {
        job.progress(0.95, "Setting passwords");
        let input: String = pw.iter().map(|(u, p)| format!("{u}:{p}\n")).collect();
        let ok = match run::with_input(&[&c.chpasswd], &input).await {
            Ok(out) => out.ok,
            Err(e) => {
                job.log(&e);
                false
            }
        };
        if !ok {
            return Err("The people were saved, but a password couldn't be set.".into());
        }
        for (u, _) in &pw {
            words.push(format!("Set a password for {u}"));
        }
    }
    for u in expire {
        if let Err(e) = run::checked(&[&c.chage, "-d", "0", u]).await {
            job.log(&e);
            return Err(format!(
                "The people were saved, but {u} couldn't be set to choose a new password at the next login."
            ));
        }
        words.push(format!("{u} chooses a new password at the next login"));
    }
    for d in delete_homes {
        let home = c.home_root.join(d);
        // Only a real folder named after them, never a link out of /home.
        match std::fs::symlink_metadata(&home) {
            Ok(m) if m.is_dir() => {
                // Again: the rebuild took a while.
                check_no_mounts(&c, d).map_err(|e| {
                    format!("{d} was removed, but their files weren't deleted: {e}")
                })?;
                std::fs::remove_dir_all(&home)
                    .map_err(|e| format!("{d} was removed, but their files couldn't be: {e}"))?;
                words.push(format!("Deleted {d}'s files"));
            }
            _ => {}
        }
    }
    if words.is_empty() {
        return Ok("Nothing to change.".into());
    }
    Ok(format!("{}.", words.join(". ")))
}
