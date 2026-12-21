// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbald watch` (gimbal-manager-prompts/M51-rooms.md, B1): says which of
//! a room's hidden places the app in it opened, while the room only
//! records. A service of its own (`gimbal-watcher.service`), since gimbald
//! itself exits when it's idle.
//!
//! `gimbal-room` makes each of those folders a mount of its own in the
//! app's view, opens them through it and hands them over on a socket. A
//! fanotify mark on a mount sees only what goes through that mount, so
//! nothing the person's other programs open is ever seen here, and a caller
//! learns only about folders that are its own. Nothing is written to disk:
//! the lines go back to the caller, which keeps the log.

use nix::sys::fanotify::{EventFFlags, Fanotify, InitFlags, MarkFlags, MaskFlags};
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags};
use std::collections::HashSet;
use std::io::Write;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

/// More folders than any room has.
const MAX_FOLDERS: usize = 64;
/// Lines one room may cause; the rest is more of the same.
const MAX_LINES: usize = 5000;
/// Rooms watched at once, for one person's mistakes not to cost the rest.
const MAX_ROOMS: usize = 128;

pub fn run(socket: &Path) -> Result<(), String> {
    let _ = std::fs::remove_file(socket);
    if let Some(d) = socket.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let l = UnixListener::bind(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    // Anyone may ask about their own folders (`check`).
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o666))
        .map_err(|e| e.to_string())?;
    let rooms = std::sync::Arc::new(());
    for s in l.incoming().flatten() {
        if std::sync::Arc::strong_count(&rooms) > MAX_ROOMS {
            continue;
        }
        let one = rooms.clone();
        std::thread::spawn(move || {
            if let Err(e) = watch(s) {
                eprintln!("gimbald watch: {e}");
            }
            drop(one);
        });
    }
    Ok(())
}

/// The folders a caller sent.
fn receive(s: &UnixStream) -> Result<Vec<OwnedFd>, String> {
    s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut space = [MaybeUninit::uninit(); 64 + 8 * MAX_FOLDERS];
    let mut anc = RecvAncillaryBuffer::new(&mut space);
    let mut data = [0u8; 16];
    rustix::net::recvmsg(
        s,
        &mut [std::io::IoSliceMut::new(&mut data)],
        &mut anc,
        RecvFlags::CMSG_CLOEXEC,
    )
    .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for m in anc.drain() {
        if let RecvAncillaryMessage::ScmRights(fds) = m {
            out.extend(fds);
        }
    }
    out.truncate(MAX_FOLDERS);
    Ok(out)
}

/// Only the top of a mount, and only the caller's own: never `/`, another
/// person's folder, or a folder everything goes through.
fn check(fd: &OwnedFd, uid: u32) -> Result<(), String> {
    use rustix::fs::{AtFlags, StatxFlags, statx};
    let x = statx(
        fd,
        "",
        AtFlags::EMPTY_PATH,
        StatxFlags::UID | StatxFlags::TYPE,
    )
    .map_err(|e| e.to_string())?;
    if x.stx_uid != uid {
        return Err("a folder isn't the caller's".into());
    }
    if !x
        .stx_attributes
        .contains(rustix::fs::StatxAttributes::MOUNT_ROOT)
    {
        return Err("a folder isn't a mount of its own".into());
    }
    Ok(())
}

/// The mount an open file belongs to.
fn mount_of(fd: i32) -> Option<u64> {
    std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}"))
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("mnt_id:")?.trim().parse().ok())
}

/// A program's name, if it's the caller's and still there.
fn program(pid: i32, uid: u32) -> String {
    use std::os::unix::fs::MetadataExt;
    let p = format!("/proc/{pid}");
    if std::fs::metadata(&p).is_ok_and(|m| m.uid() == uid) {
        std::fs::read_to_string(format!("{p}/comm"))
            .map(|c| c.trim().to_string())
            .unwrap_or_default()
    } else {
        String::new()
    }
}

fn watch(mut s: UnixStream) -> Result<(), String> {
    let uid = rustix::net::sockopt::socket_peercred(&s)
        .map_err(|e| e.to_string())?
        .uid
        .as_raw();
    let folders = receive(&s)?;
    if folders.is_empty() {
        return Err("nothing to watch".into());
    }
    for f in &folders {
        check(f, uid)?;
    }
    let group = Fanotify::init(
        InitFlags::FAN_CLASS_NOTIF | InitFlags::FAN_CLOEXEC | InitFlags::FAN_NONBLOCK,
        EventFFlags::O_RDONLY | EventFFlags::O_CLOEXEC | EventFFlags::O_LARGEFILE,
    )
    .map_err(|e| format!("fanotify: {e}"))?;
    let mut mounts = Vec::new();
    for f in &folders {
        // A folder handed over by path only can't be marked directly.
        let path = format!("/proc/self/fd/{}", f.as_raw_fd());
        group
            .mark(
                MarkFlags::FAN_MARK_ADD | MarkFlags::FAN_MARK_MOUNT,
                MaskFlags::FAN_OPEN | MaskFlags::FAN_CLOSE_WRITE | MaskFlags::FAN_ONDIR,
                rustix::fs::CWD,
                Some(path.as_str()),
            )
            .map_err(|e| format!("fanotify mark: {e}"))?;
        mounts.push(mount_of(f.as_raw_fd()));
    }
    // The marks hold on their own; the mounts must be free to go.
    drop(folders);
    s.write_all(b"ok\n").map_err(|e| e.to_string())?;
    let mut said: HashSet<(usize, String, bool)> = HashSet::new();
    loop {
        use rustix::event::{PollFd, PollFlags, poll};
        let mut fds = [
            PollFd::from_borrowed_fd(group.as_fd(), PollFlags::IN),
            PollFd::from_borrowed_fd(s.as_fd(), PollFlags::HUP | PollFlags::IN),
        ];
        match poll(&mut fds, None) {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(e.to_string()),
        }
        let events = fds[0].revents().contains(PollFlags::IN);
        let over = !fds[1].revents().is_empty();
        if events {
            for e in group.read_events().unwrap_or_default() {
                let Some(fd) = e.fd() else { continue };
                let n = fd.as_raw_fd();
                let mount = mount_of(n);
                let Some(folder) = mounts.iter().position(|m| m.is_some() && *m == mount) else {
                    continue;
                };
                let path = std::fs::read_link(format!("/proc/self/fd/{n}"))
                    .map(|p| p.to_string_lossy().trim_start_matches('/').to_string())
                    .unwrap_or_default();
                let wrote = e.mask().contains(MaskFlags::FAN_CLOSE_WRITE);
                if said.len() >= MAX_LINES || !said.insert((folder, path.clone(), wrote)) {
                    continue;
                }
                let line = serde_json::json!({
                    "folder": folder,
                    "path": path,
                    "program": program(e.pid(), uid),
                    "wrote": wrote,
                });
                if writeln!(s, "{line}").is_err() {
                    return Ok(());
                }
            }
        }
        if over {
            return Ok(());
        }
    }
}
