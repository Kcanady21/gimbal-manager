// SPDX-License-Identifier: GPL-3.0-or-later
//! Drives mounted at start (gimbal-manager-prompts/M3-drives.md). The rules
//! are in `gm_core::drives`; this runs the commands.
//!
//! `AddDrive` tries the drive first (DR4): for an encrypted one, unlock it
//! with the password the call carries (on `cryptsetup`'s standard input,
//! never logged, DR9); for NTFS, ask `ntfs-3g.probe` whether Windows left it
//! hibernated; then mount it once in gimbald's own place, give a new Linux
//! filesystem's top folder to the user (DR6), and unmount. Only then is
//! `drives.json` written and the system rebuilt; if the rebuild or the
//! mount at its folder fails, the file is put back and rebuilt again.
//! gimbald runs with a private /tmp, so its trial mount is its own.

use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use gm_core::drives::{self as dr, Drive, DrivesFile, Top};

use crate::Config;
use crate::run;
use crate::service::{Job, rebuild};

/// The account asking: from the bus, never from the call's arguments.
#[derive(Debug, Clone)]
pub struct Caller {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
}

/// `getent passwd UID`.
pub async fn caller(uid: u32) -> Result<Caller, String> {
    let line = run::checked(&["getent", "passwd", &uid.to_string()])
        .await
        .map_err(|_| "Couldn't tell which account is asking.".to_string())?;
    let f: Vec<&str> = line.trim().split(':').collect();
    if f.len() < 7 {
        return Err("Couldn't tell which account is asking.".into());
    }
    Ok(Caller {
        name: f[0].to_string(),
        uid,
        gid: f[3].parse().unwrap_or(uid),
        home: f[5].to_string(),
    })
}

/// What `AddDrive` was asked.
pub struct Wanted {
    pub uuid: String,
    pub mount_point: String,
    pub read_only: bool,
    pub password: String,
}

fn path(c: &Config) -> PathBuf {
    c.config_dir.join(dr::FILE_NAME)
}

fn read(c: &Config) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path(c)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read drives.json: {e}")),
    }
}

/// Through a temporary file, readable by everyone (as `apps.json`).
fn write(c: &Config, text: Option<&str>) -> Result<(), String> {
    let p = path(c);
    let Some(text) = text else {
        return match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't remove drives.json: {e}")),
        };
    };
    let tmp = c.config_dir.join(".drives.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("couldn't write drives.json: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("couldn't write drives.json: {e}"))
}

/// `blkid`'s value of `tag` for a device.
async fn blkid(c: &Config, dev: &str, tag: &str) -> String {
    run::output(&[&c.blkid, "-o", "value", "-s", tag, dev])
        .await
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default()
}

/// What the trial found.
struct Tried {
    fs: String,
    /// The filesystem's label (for an encrypted drive, the one inside).
    label: String,
    warning: Option<String>,
}

/// The trial: unlock (encrypted), check, mount once, the top folder,
/// unmount, lock.
async fn trial(job: &mut Job, w: &Wanted, who: &Caller, dev: &str) -> Result<Tried, String> {
    let c = job.config().clone();
    let kind = blkid(&c, dev, "TYPE").await;
    let encrypted = kind == "crypto_LUKS";
    job.log(&format!("{dev}: {kind}"));
    let mut inner = dev.to_string();
    const TRIAL_NAME: &str = "gimbal-trial";
    if encrypted {
        if w.password.is_empty() {
            return Err("This drive is encrypted: type its password.".into());
        }
        let out = run::with_input(
            &[
                &c.cryptsetup,
                "open",
                "--type",
                "luks",
                "--key-file=-",
                dev,
                TRIAL_NAME,
            ],
            &w.password,
        )
        .await?;
        if !out.ok {
            job.log("cryptsetup open failed");
            return Err("That password didn't unlock the drive, so nothing was changed.".into());
        }
        inner = format!("{}/{TRIAL_NAME}", c.mapper_dir.display());
    }
    let label = blkid(&c, &inner, "LABEL").await;
    let result = trial_mount(job, w, who, &inner)
        .await
        .map(|(fs, warning)| Tried { fs, label, warning });
    if encrypted {
        let _ = run::output(&[&c.cryptsetup, "close", TRIAL_NAME]).await;
    }
    result
}

async fn trial_mount(
    job: &mut Job,
    w: &Wanted,
    who: &Caller,
    dev: &str,
) -> Result<(String, Option<String>), String> {
    let c = job.config().clone();
    let fs = blkid(&c, dev, "TYPE").await;
    if !dr::SUPPORTED.contains(&fs.as_str()) {
        return Err(if fs.is_empty() {
            "This drive has no filesystem Gimbal can read. Format it in Disks first.".into()
        } else {
            format!(
                "Gimbal doesn't mount {} drives at start.",
                dr::fs_words(&fs)
            )
        });
    }
    if fs == "ntfs" {
        let probe = run::output(&[&c.ntfs_probe, "--readwrite", dev]).await?;
        if let Some(m) = probe.code.and_then(dr::ntfs_probe_message) {
            job.log(&format!("ntfs-3g.probe: status {:?}", probe.code));
            return Err(m.to_string());
        }
    }
    let place = c.state_dir.join("trial-mount");
    std::fs::create_dir_all(&place).map_err(|e| e.to_string())?;
    let place_s = place.display().to_string();
    let rw = dr::linux_fs(&fs) && !w.read_only;
    let opts = if rw { "rw" } else { "ro" };
    let out = run::output(&[
        &c.mount,
        "-t",
        dr::kernel_type(&fs),
        "-o",
        opts,
        dev,
        &place_s,
    ])
    .await?;
    if !out.ok {
        let text = format!("{}{}", out.stderr, out.stdout);
        for line in text.lines() {
            job.log(line);
        }
        return Err(dr::mount_message(&text));
    }
    job.log(&format!("Mounted {dev} ({fs}) for a try"));
    let mut warning = None;
    if dr::linux_fs(&fs) {
        let top_uid = std::fs::metadata(&place).map(|m| m.uid()).unwrap_or(0);
        let entries: Vec<(String, u32)> = std::fs::read_dir(&place)
            .map(|rd| {
                rd.flatten()
                    .map(|e| {
                        let uid = e.metadata().map(|m| m.uid()).unwrap_or(0);
                        (e.file_name().to_string_lossy().into_owned(), uid)
                    })
                    .collect()
            })
            .unwrap_or_default();
        match dr::top_folder(top_uid, &entries, who.uid) {
            Top::GiveToUser if rw => {
                match std::os::unix::fs::chown(&place, Some(who.uid), Some(who.gid)) {
                    Ok(()) => job.log(&format!("The top folder is now {}'s", who.name)),
                    Err(e) => job.log(&format!(
                        "Couldn't give the top folder to {}: {e}",
                        who.name
                    )),
                }
            }
            Top::OtherOwners => warning = Some(dr::OTHER_OWNERS.to_string()),
            _ => {}
        }
    }
    let _ = run::output(&[&c.umount, &place_s]).await;
    Ok((fs, warning))
}

/// Whether a folder has anything in it.
fn has_files(p: &Path) -> bool {
    std::fs::read_dir(p).is_ok_and(|mut rd| rd.next().is_some())
}

/// `AddDrive` (DR4).
pub async fn add(job: &mut Job, w: Wanted, who: Caller) -> Result<String, String> {
    let c = job.config().clone();
    if !dr::valid_uuid(&w.uuid) {
        return Err("That isn't a drive Gimbal knows.".into());
    }
    dr::check_mount_point(&w.mount_point, &who.home)?;
    let old_text = read(&c)?;
    let mut list = DrivesFile::parse(old_text.as_deref())?;
    if list
        .drives
        .iter()
        .any(|d| d.mount_point == w.mount_point && d.uuid != w.uuid)
    {
        return Err("Another drive already uses that folder.".into());
    }
    let dev = c.by_uuid.join(&w.uuid);
    if !dev.exists() {
        return Err("That drive isn't connected.".into());
    }
    let dev = dev.display().to_string();
    let target = Path::new(&w.mount_point);
    let already = list
        .get(&w.uuid)
        .is_some_and(|d| d.mount_point == w.mount_point);
    if !already && has_files(target) {
        return Err("That folder isn't empty. Choose an empty folder or a new name.".into());
    }
    job.progress(0.05, "Trying the drive");
    let Tried { fs, label, warning } = trial(job, &w, &who, &dev).await?;
    let encrypted = blkid(&c, &dev, "TYPE").await == "crypto_LUKS";
    let label = if label.is_empty() {
        dr::folder_name("", &w.uuid)
    } else {
        label
    };
    let drive = Drive {
        uuid: w.uuid.clone(),
        fs_type: fs,
        mount_point: w.mount_point.clone(),
        label: label.clone(),
        read_only: w.read_only,
        uid: who.uid,
        gid: who.gid,
        encrypted,
    };
    // An encrypted drive is unlocked under its own name before the
    // rebuild: the switch starts its password step at once, and with nobody
    // to answer it that step failed after its 30 s and took the switch with
    // it (found in the build VM). Already unlocked, the step succeeds.
    if drive.encrypted {
        unlock(job, &drive, &w.password).await?;
    }
    list.upsert(drive.clone());
    write(&c, Some(&list.to_json()))?;
    job.log(&format!(
        "drives.json: {} at {}",
        drive.uuid, drive.mount_point
    ));
    if !rebuild(job).await? {
        write(&c, old_text.as_deref())?;
        if drive.encrypted {
            let _ = run::output(&[&c.cryptsetup, "close", &dr::mapper_name(&drive)]).await;
        }
        return Err(format!(
            "Couldn't set up {label}. Nothing was changed. The build log is under Details."
        ));
    }
    job.progress(0.95, "Opening the drive at its folder");
    if let Err(e) = open_now(job, &drive).await {
        job.log(&e);
        write(&c, old_text.as_deref())?;
        let _ = rebuild(job).await;
        if drive.encrypted {
            let _ = run::output(&[&c.cryptsetup, "close", &dr::mapper_name(&drive)]).await;
        }
        return Err(format!(
            "{label} couldn't be opened at {}, so it was set back. The details are under Details.",
            drive.mount_point
        ));
    }
    let mut message = format!(
        "{label} is at {}, now and every time the computer starts.",
        drive.mount_point
    );
    if drive.encrypted {
        message.push_str(" Its password is asked for at start.");
    }
    if let Some(w) = warning {
        message.push(' ');
        message.push_str(&w);
    }
    Ok(message)
}

/// After the rebuild: an encrypted drive is unlocked now under its own
/// name (the start's prompt comes at the next start), and the folder is
/// opened once, which mounts it.
/// An encrypted drive unlocked under its own name (DR9), with the password
/// on `cryptsetup`'s standard input. Nothing to do if it already is.
async fn unlock(job: &mut Job, d: &Drive, password: &str) -> Result<(), String> {
    let c = job.config().clone();
    let name = dr::mapper_name(d);
    if c.mapper_dir.join(&name).exists() {
        return Ok(());
    }
    let dev = c.by_uuid.join(&d.uuid).display().to_string();
    let out = run::with_input(
        &[
            &c.cryptsetup,
            "open",
            "--type",
            "luks",
            "--key-file=-",
            &dev,
            &name,
        ],
        password,
    )
    .await?;
    if out.ok {
        job.log(&format!("Unlocked as {name}"));
        Ok(())
    } else {
        Err("That password didn't unlock the drive, so nothing was changed.".into())
    }
}

/// After the rebuild: the folder is opened once, which mounts the drive.
async fn open_now(job: &mut Job, d: &Drive) -> Result<(), String> {
    let c = job.config().clone();
    let _ = std::fs::read_dir(&d.mount_point);
    let out = run::output(&[
        &c.findmnt,
        "-n",
        "-o",
        "SOURCE,FSTYPE",
        "--mountpoint",
        &d.mount_point,
    ])
    .await?;
    let mounted = out
        .stdout
        .lines()
        .any(|l| !l.contains("autofs") && !l.trim().is_empty());
    if mounted {
        job.log(&format!(
            "Mounted at {}: {}",
            d.mount_point,
            out.stdout.trim()
        ));
        Ok(())
    } else {
        Err(format!("Nothing is mounted at {}", d.mount_point))
    }
}

/// `RemoveDrive` (DR4): off the list and rebuilt; nothing on the drive
/// changes. The folder stays.
pub async fn remove(job: &mut Job, uuid: &str) -> Result<String, String> {
    let c = job.config().clone();
    let old_text = read(&c)?;
    let mut list = DrivesFile::parse(old_text.as_deref())?;
    let Some(d) = list.remove(uuid) else {
        return Err("That drive isn't mounted at start.".into());
    };
    write(&c, Some(&list.to_json()))?;
    if !rebuild(job).await? {
        write(&c, old_text.as_deref())?;
        return Err(format!(
            "Couldn't change {}. Nothing was changed. The build log is under Details.",
            d.label
        ));
    }
    if d.encrypted {
        // Its unlock step is stopped (which locks the drive), so a later
        // system that lists it again really runs it; then closed, in case it
        // was unlocked some other way.
        let unit = format!(
            "systemd-cryptsetup@{}.service",
            dr::mapper_name(&d).replace('-', "\\x2d")
        );
        let _ = run::output(&[&c.systemctl, "stop", &unit]).await;
        let _ = run::output(&[&c.cryptsetup, "close", &dr::mapper_name(&d)]).await;
    }
    Ok(format!(
        "{} is no longer mounted at start. Nothing on it was changed; it opens in Files when you click it.",
        d.label
    ))
}
