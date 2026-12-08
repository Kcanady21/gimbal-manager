// SPDX-License-Identifier: GPL-3.0-or-later
//! Restore (gimbal-manager-prompts/M24-export-restore.md, ER2, ER3, ER8,
//! ER9): finding exports and other drives' home folders, staging a home
//! folder, the restart's swap (`gimbal-client finish-restore`), and Put
//! back. All as the person; Gimbal's choices go through gimbald
//! (`Client::restore_choices`).
//!
//! The staged copy is in `~/.local/share/gimbal-restore/staged/`, on the
//! same filesystem as home, so the restart only renames. It runs before Home
//! Manager and the login screen (gimbald's NixOS module), so nothing in the
//! session holds or rewrites the files being replaced.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gm_core::export::{self as ex, Flatpaks, Manifest};
use gm_core::restore::{self as rs, Kind, Pending, Report};

use crate::export::{self as exs, CANCELLED, Progress};

/// An export found on a mounted drive.
#[derive(Debug, Clone)]
pub struct FoundExport {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// Exports at the top of each mount point, or one folder down.
pub fn find_exports(mount_points: &[PathBuf]) -> Vec<FoundExport> {
    let mut out = Vec::new();
    let look = |dir: &Path, out: &mut Vec<FoundExport>| {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut subdirs = Vec::new();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            if !path.is_dir() {
                continue;
            }
            if ex::is_export_folder(&name) {
                if let Ok((manifest, _)) = exs::read_export(&path) {
                    out.push(FoundExport {
                        dir: path,
                        manifest,
                    });
                }
            } else if !name.starts_with('.') {
                subdirs.push(path);
            }
        }
        subdirs
    };
    for mp in mount_points {
        for sub in look(mp, &mut out) {
            look(&sub, &mut out);
        }
    }
    out.sort_by(|a, b| b.manifest.made.cmp(&a.manifest.made));
    out
}

/// A home folder found on another drive.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundHome {
    pub path: PathBuf,
    pub username: String,
    pub kind: Kind,
    /// The old system's root, when it's on the same partition.
    pub root: Option<PathBuf>,
    /// The partition's mount point.
    pub mount_point: PathBuf,
    /// False when it belongs to another account number and can't be read.
    pub readable: bool,
}

impl FoundHome {
    pub fn words(&self, drive: &str) -> String {
        let what = match self.kind {
            Kind::Gimbal => "Gimbal OS",
            _ => "another Linux",
        };
        if drive.is_empty() {
            format!("{}'s home folder ({what})", self.username)
        } else {
            format!("{}'s home folder on {drive} ({what})", self.username)
        }
    }
}

fn names_in(dir: &Path) -> Option<Vec<String>> {
    std::fs::read_dir(dir).ok().map(|rd| {
        rd.flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    })
}

/// Home folders on a partition mounted at `mp` (ER3), leaving out `mine`.
pub fn find_homes(mp: &Path, mine: &Path) -> Vec<FoundHome> {
    let mine = std::fs::canonicalize(mine).unwrap_or_else(|_| mine.to_path_buf());
    let mut out: Vec<FoundHome> = Vec::new();
    for place in rs::HOME_PLACES {
        let base = if place.is_empty() {
            mp.to_path_buf()
        } else {
            mp.join(place)
        };
        if !base.is_dir() {
            continue;
        }
        // The partition itself is someone's home: not this case.
        if place.is_empty() && names_in(&base).is_some_and(|n| rs::looks_like_home(&n)) {
            continue;
        }
        let root = match place {
            "home" => Some(mp.to_path_buf()),
            "@home" | "@/home" => Some(mp.join("@")).filter(|r| r.is_dir()),
            _ => None,
        };
        let Some(users) = names_in(&base) else {
            continue;
        };
        for user in users {
            let path = base.join(&user);
            if !path.is_dir() || user == "lost+found" || user.starts_with('.') {
                continue;
            }
            if std::fs::canonicalize(&path).is_ok_and(|p| p == mine) {
                continue;
            }
            if out.iter().any(|h| h.path == path) {
                continue;
            }
            let names = names_in(&path);
            let readable = names.is_some();
            if names.as_ref().is_some_and(|n| !rs::looks_like_home(n)) {
                continue;
            }
            let gimbal = path.join(".local/state/gimbal").is_dir()
                || root.as_ref().is_some_and(|r| {
                    std::fs::read_to_string(r.join("etc/nixos/flake.nix"))
                        .is_ok_and(|t| t.contains("gimbal"))
                });
            out.push(FoundHome {
                path,
                username: user,
                kind: if gimbal {
                    Kind::Gimbal
                } else {
                    Kind::OtherLinux
                },
                root: root.clone(),
                mount_point: mp.to_path_buf(),
                readable,
            });
        }
    }
    out
}

/// What an old system on another drive had (ER10): its Flatpak apps and
/// remotes, and apps from its package manager (Debian's family).
#[derive(Debug, Clone, Default)]
pub struct OldSystem {
    pub flatpaks: Flatpaks,
    pub apps: Vec<String>,
}

fn flatpak_dir(dir: &Path, installation: &str, out: &mut Flatpaks) {
    let Some(ids) = names_in(&dir.join("app")) else {
        return;
    };
    for id in ids {
        if !gm_core::flatpak::valid_id(&id) || out.apps.iter().any(|a| a.id == id) {
            continue;
        }
        let app = dir.join("app").join(&id);
        let mut branch = String::from("stable");
        let mut origin = String::from(gm_core::flatpak::FLATHUB);
        if let Some(arch) = names_in(&app).and_then(|n| n.into_iter().find(|a| a != "current"))
            && let Some(b) = names_in(&app.join(&arch)).and_then(|n| n.into_iter().next())
        {
            let deploy = app.join(&arch).join(&b).join("active/deploy");
            if let Ok(bytes) = std::fs::read(&deploy) {
                let v = glib::Variant::from_bytes_with_type(
                    &glib::Bytes::from_owned(bytes),
                    glib::VariantTy::new("(ssasta{sv})").expect("type"),
                );
                if let Some(o) = v
                    .try_child_value(0)
                    .and_then(|o| o.str().map(str::to_string))
                    && !o.is_empty()
                {
                    origin = o;
                }
            }
            branch = b;
        }
        out.apps.push(ex::FlatpakApp {
            name: id.clone(),
            id,
            branch,
            origin,
            installation: installation.into(),
        });
    }
    let config = dir.join("repo/config");
    let kf = glib::KeyFile::new();
    if kf.load_from_file(&config, glib::KeyFileFlags::NONE).is_ok() {
        for g in kf.groups() {
            let g = g.to_string();
            if let Some(name) = g
                .strip_prefix("remote \"")
                .and_then(|r| r.strip_suffix('"'))
                && let Ok(url) = kf.string(&g, "url")
                && !out.remotes.iter().any(|r| r.name == name)
            {
                out.remotes.push(ex::Remote {
                    name: name.to_string(),
                    url: url.to_string(),
                });
            }
        }
    }
}

/// Reads what the old system had, from its root (if found) and home.
pub fn old_system(home: &Path, root: Option<&Path>) -> OldSystem {
    let mut s = OldSystem::default();
    if let Some(r) = root {
        flatpak_dir(&r.join("var/lib/flatpak"), "system", &mut s.flatpaks);
    }
    flatpak_dir(&home.join(".local/share/flatpak"), "user", &mut s.flatpaks);
    if let Some(r) = root {
        let status = std::fs::read_to_string(r.join("var/lib/dpkg/status")).unwrap_or_default();
        if !status.is_empty() {
            let auto =
                std::fs::read_to_string(r.join("var/lib/apt/extended_states")).unwrap_or_default();
            let info = r.join("var/lib/dpkg/info");
            let desktop_of = |pkg: &str| -> Option<String> {
                let list = std::fs::read_to_string(info.join(format!("{pkg}.list")))
                    .or_else(|_| std::fs::read_to_string(info.join(format!("{pkg}:amd64.list"))))
                    .ok()?;
                rs::desktop_files(&list).into_iter().find_map(|d| {
                    let text = std::fs::read_to_string(r.join(d.trim_start_matches('/'))).ok()?;
                    if text.lines().any(|l| l.trim() == "NoDisplay=true") {
                        return None;
                    }
                    let n = gm_core::startup::parse(&text).name;
                    (!n.is_empty()).then_some(n)
                })
            };
            s.apps = rs::debian_apps(&status, &auto, &desktop_of);
        }
    }
    s
}

/// Gimbal's choice files an old Gimbal OS on another drive has, and where
/// its imported apps' files are (its store).
pub fn old_gimbal_choices(root: &Path) -> Vec<(String, PathBuf)> {
    ex::CHOICE_FILES
        .iter()
        .map(|f| (f.to_string(), root.join("etc/nixos").join(f)))
        .filter(|(_, p)| p.is_file())
        .collect()
}

/// Where the source is.
#[derive(Debug, Clone)]
pub enum Source {
    Export {
        dir: PathBuf,
        manifest: Box<Manifest>,
        sums: Vec<(String, String)>,
        password: Option<String>,
    },
    Dir {
        path: PathBuf,
    },
}

/// What a staging takes.
pub struct StagePlan {
    pub home: PathBuf,
    pub kind: Kind,
    pub source: Source,
    /// The top-level names to bring.
    pub chosen: Vec<String>,
    /// All top-level names the source has (to know whether `chosen` is all).
    pub all: Vec<String>,
    pub words: String,
    pub old_username: String,
    pub list_file: PathBuf,
}

/// Whether a program exists here: an absolute path (in home: in the staged
/// copy too), or a name on `PATH`.
fn program_found(p: &str, home: &Path, staged: &Path) -> bool {
    if p.starts_with('/') {
        let path = Path::new(p);
        if path.exists() {
            return true;
        }
        if let Ok(rel) = path.strip_prefix(home) {
            return staged.join(rel).exists();
        }
        // A home path under another name (another account's).
        let parts: Vec<&str> = p.trim_start_matches('/').splitn(3, '/').collect();
        return parts.len() == 3 && parts[0] == "home" && staged.join(parts[2]).exists();
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    dirs.push("/run/current-system/sw/bin".into());
    dirs.push(home.join(".nix-profile/bin"));
    dirs.push(staged.join(".local/bin"));
    dirs.iter().any(|d| d.join(p).exists())
}

fn move_into(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut dest = to.to_path_buf();
    let mut n = 2;
    while std::fs::symlink_metadata(&dest).is_ok() {
        dest = PathBuf::from(format!("{}.{n}", to.display()));
        n += 1;
    }
    std::fs::rename(from, &dest)
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Sets aside another Linux's clashing settings inside the staged copy
/// (ER8). Returns what was set aside.
pub fn set_aside(home: &Path, staged: &Path, aside: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let take = |rel: &str, out: &mut Vec<String>| {
        if move_into(&staged.join(rel), &aside.join(rel)).is_ok() {
            out.push(rel.to_string());
        }
    };
    // Named settings, and `prefix*` ones listed from their folder.
    for c in rs::CLASHES {
        match c.strip_suffix('*') {
            None => {
                if exists(&staged.join(c)) {
                    take(c, &mut out);
                }
            }
            Some(start) => {
                let (dir, prefix) = start.rsplit_once('/').unwrap_or(("", start));
                for n in names_in(&staged.join(dir)).unwrap_or_default() {
                    let rel = format!("{dir}/{n}");
                    if n.starts_with(prefix) && rs::clashes(&rel) {
                        take(&rel, &mut out);
                    }
                }
            }
        }
    }
    // Autostart entries and user units whose programs aren't here.
    let mut units_gone: Vec<String> = Vec::new();
    for dir in [".config/autostart", ".config/systemd/user"] {
        for n in names_in(&staged.join(dir)).unwrap_or_default() {
            let rel = format!("{dir}/{n}");
            if !rs::is_entry(&rel) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(staged.join(&rel)) else {
                continue;
            };
            if rs::set_aside_entry(&text, &|p| program_found(p, home, staged)) {
                take(&rel, &mut out);
                units_gone.push(n);
            }
        }
    }
    // Their `.wants` links.
    for n in names_in(&staged.join(".config/systemd/user")).unwrap_or_default() {
        let dir = format!(".config/systemd/user/{n}");
        if !(n.ends_with(".wants") || n.ends_with(".requires")) {
            continue;
        }
        for link in names_in(&staged.join(&dir)).unwrap_or_default() {
            let rel = format!("{dir}/{link}");
            if rs::wants_link_of(&rel).is_some_and(|u| units_gone.iter().any(|g| g == u)) {
                take(&rel, &mut out);
            }
        }
    }
    out.sort();
    out
}

/// Moves bundled apps' Flatpak profiles to where Gimbal's built-in app
/// looks, inside the staged copy (ER8).
pub fn move_profiles(staged: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for (flatpak, native) in rs::PROFILE_MOVES {
        let from = staged.join(flatpak);
        let to = staged.join(native);
        if from.is_dir() && !exists(&to) {
            if let Some(p) = to.parent() {
                let _ = std::fs::create_dir_all(p);
            }
            if std::fs::rename(&from, &to).is_ok() {
                out.push(native.to_string());
            }
        }
    }
    out
}

/// The staged copy's paths in the restart's order.
pub fn staged_entries(staged: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut dirs = vec![String::new()];
    while let Some(dir) = dirs.pop() {
        for n in names_in(&staged.join(&dir)).unwrap_or_default() {
            let rel = if dir.is_empty() {
                n
            } else {
                format!("{dir}/{n}")
            };
            let real_dir = std::fs::symlink_metadata(staged.join(&rel)).is_ok_and(|m| m.is_dir());
            if rs::is_split(&rel) && real_dir {
                dirs.push(rel);
            } else {
                out.push(rel);
            }
        }
    }
    out.sort();
    out
}

/// Checks a password against an export before staging: age reads the
/// header from the first few kilobytes and says "incorrect passphrase" for
/// a wrong one (seen in the build VM, age 1.3.2).
pub fn check_password(dir: &Path, manifest: &Manifest, password: &str) -> Result<(), String> {
    use std::io::Write;
    let first = dir.join(&manifest.home_files()[0]);
    let mut head = vec![0u8; 4096];
    let n = std::fs::File::open(&first)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| e.to_string())?;
    head.truncate(n);
    let (mut c, pipe) = exs::age_command(true, password)?;
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start age: {e}"))?;
    drop(pipe);
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(&head);
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let err = String::from_utf8_lossy(&out.stderr);
    if err.contains("incorrect passphrase") || (err.contains("plugin") && err.contains("not found"))
    {
        return Err(exs::age_words(&err));
    }
    Ok(())
}

/// Stages the home folder (ER8): unpacks or copies it into `staged/`, sets
/// aside another Linux's clashing settings, moves bundled apps' profiles.
/// Returns the pending restart (not written yet: the page adds what
/// Gimbal's choices and the Flatpak apps came to, then [`write_pending`]).
pub fn stage(plan: StagePlan, progress: Arc<Progress>) -> Result<Pending, String> {
    let dir = exs::restore_dir(&plan.home);
    let staged = dir.join(rs::STAGED);
    let aside = dir.join(rs::SET_ASIDE);
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_file(dir.join(rs::PENDING));
    std::fs::create_dir_all(&staged)
        .map_err(|e| format!("Couldn't make room for the copy: {e}"))?;
    let members: Vec<String> = if plan.chosen.len() == plan.all.len() {
        Vec::new()
    } else {
        plan.chosen.clone()
    };
    let result = match &plan.source {
        Source::Export {
            dir: export,
            manifest,
            sums,
            password,
        } => unpack(
            export,
            manifest,
            sums,
            password.as_deref(),
            &staged,
            &members,
            &progress,
        ),
        Source::Dir { path } => copy_dir(path, &plan.chosen, &staged, &plan.list_file, &progress),
    };
    let _ = std::fs::remove_file(&plan.list_file);
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(e);
    }
    progress.set_stage("Sorting out settings");
    let (set_aside_list, moved) = if plan.kind == Kind::OtherLinux {
        (
            set_aside(&plan.home, &staged, &aside),
            move_profiles(&staged),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let (_, made) = exs::today();
    Ok(Pending {
        version: 1,
        kind: plan.kind,
        source: plan.words.clone(),
        made,
        entries: staged_entries(&staged),
        set_aside: set_aside_list,
        moved,
        old_username: plan.old_username.clone(),
        ..Pending::default()
    })
}

fn unpack(
    export: &Path,
    manifest: &Manifest,
    sums: &[(String, String)],
    password: Option<&str>,
    staged: &Path,
    members: &[String],
    progress: &Arc<Progress>,
) -> Result<(), String> {
    let files: Vec<(PathBuf, String)> = manifest
        .home_files()
        .into_iter()
        .map(|f| {
            let sum = sums
                .iter()
                .find(|(_, p)| *p == f)
                .map(|(s, _)| s.clone())
                .unwrap_or_default();
            (export.join(&f), sum)
        })
        .collect();
    let total: u64 = files
        .iter()
        .map(|(p, _)| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .sum();
    progress.total.fetch_add(total, Ordering::Relaxed);
    progress.set_stage("Copying your home folder");
    let reader = exs::Checked::new(files, progress.clone());
    // The chain: the checked files → [age -d] → zstd -d → tar -x.
    let mut age: Option<std::process::Child> = None;
    let mut zstd_cmd = Command::new("zstd");
    zstd_cmd
        .args(["-d", "-q", "-c"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut feed_into: Option<Box<dyn std::io::Write + Send>> = None;
    match password {
        Some(pw) => {
            let (mut c, pipe) = exs::age_command(true, pw)?;
            let mut child = c
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("Couldn't start age: {e}"))?;
            drop(pipe);
            feed_into = Some(Box::new(child.stdin.take().expect("piped")));
            zstd_cmd.stdin(Stdio::from(child.stdout.take().expect("piped")));
            age = Some(child);
        }
        None => {
            zstd_cmd.stdin(Stdio::piped());
        }
    }
    let mut zstd = zstd_cmd.spawn().map_err(|e| {
        if let Some(a) = age.as_mut() {
            let _ = a.kill();
        }
        format!("Couldn't start zstd: {e}")
    })?;
    if let Some(i) = zstd.stdin.take() {
        feed_into = Some(Box::new(i));
    }
    let feed_into = feed_into.expect("a pipe to write into");
    let zstd_out = zstd.stdout.take().expect("piped");
    let mut tar = exs::tar_extract(staged, members)
        .stdin(Stdio::from(zstd_out))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = zstd.kill();
            format!("Couldn't start tar: {e}")
        })?;
    let tar_err = take_err(&mut tar);
    let zstd_err = take_err(&mut zstd);
    let age_err = age.as_mut().map(take_err);
    let p = progress.clone();
    let fed = std::thread::spawn(move || exs::pump(reader, feed_into, &p, false))
        .join()
        .unwrap_or_else(|_| Err(std::io::Error::other("stopped")));
    if fed.is_err() {
        let _ = zstd.kill();
        let _ = tar.kill();
        if let Some(a) = age.as_mut() {
            let _ = a.kill();
        }
    }
    let ages = match age.as_mut() {
        Some(a) => Some(a.wait().map_err(|e| e.to_string())?),
        None => None,
    };
    let age_msg = age_err
        .map(|h| h.join().unwrap_or_default())
        .unwrap_or_default();
    let zs = zstd.wait().map_err(|e| e.to_string())?;
    let ts = tar.wait().map_err(|e| e.to_string())?;
    let tar_msg = tar_err.join().unwrap_or_default();
    let zstd_msg = zstd_err.join().unwrap_or_default();
    if progress.cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED.into());
    }
    if ages.is_some_and(|s| !s.success()) {
        return Err(exs::age_words(&age_msg));
    }
    fed.map_err(|e| e.to_string())?;
    if !zs.success() {
        return Err(format!("The export couldn't be read: {}", last(&zstd_msg)));
    }
    if !ts.success() {
        return Err(format!(
            "Couldn't unpack your home folder: {}",
            last(&tar_msg)
        ));
    }
    Ok(())
}

fn copy_dir(
    src: &Path,
    chosen: &[String],
    staged: &Path,
    list_file: &Path,
    progress: &Arc<Progress>,
) -> Result<(), String> {
    progress.set_stage("Looking through the folders");
    let w = exs::walk(src, Some(chosen), &Progress::default())?;
    exs::write_list(&w.paths, list_file)?;
    progress.total.fetch_add(w.total, Ordering::Relaxed);
    progress.set_stage("Copying your home folder");
    let mut from = exs::tar_create(src, list_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("Couldn't start tar: {e}"))?;
    let mut to = exs::tar_extract(staged, &[])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = from.kill();
            format!("Couldn't start tar: {e}")
        })?;
    let from_err = take_err(&mut from);
    let to_err = take_err(&mut to);
    let out = from.stdout.take().expect("piped");
    let inp = to.stdin.take().expect("piped");
    let p = progress.clone();
    let fed = std::thread::spawn(move || exs::pump(out, inp, &p, true))
        .join()
        .unwrap_or_else(|_| Err(std::io::Error::other("stopped")));
    if fed.is_err() {
        let _ = from.kill();
        let _ = to.kill();
    }
    let fs_ = from.wait().map_err(|e| e.to_string())?;
    let ts = to.wait().map_err(|e| e.to_string())?;
    let fm = from_err.join().unwrap_or_default();
    let tm = to_err.join().unwrap_or_default();
    if progress.cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED.into());
    }
    fed.map_err(|e| e.to_string())?;
    if fs_.code().is_none_or(|c| c > 1) {
        return Err(format!("Couldn't read the home folder: {}", last(&fm)));
    }
    if !ts.success() {
        return Err(format!("Couldn't copy the home folder: {}", last(&tm)));
    }
    Ok(())
}

fn take_err(child: &mut std::process::Child) -> std::thread::JoinHandle<String> {
    let err = child.stderr.take();
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = err {
            let _ = e.read_to_string(&mut s);
        }
        s
    })
}

fn last(s: &str) -> String {
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(3)..].join(" ")
}

/// Writes `pending`: the restart puts the staged copy in place.
pub fn write_pending(home: &Path, p: &Pending) -> Result<(), String> {
    let dir = exs::restore_dir(home);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(".pending.tmp");
    std::fs::write(&tmp, p.to_json()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(rs::PENDING)).map_err(|e| e.to_string())
}

pub fn pending(home: &Path) -> Option<Pending> {
    std::fs::read_to_string(exs::restore_dir(home).join(rs::PENDING))
        .ok()
        .and_then(|t| Pending::parse(&t))
}

pub fn report(home: &Path) -> Option<Report> {
    std::fs::read_to_string(exs::restore_dir(home).join(rs::REPORT))
        .ok()
        .and_then(|t| Report::parse(&t))
}

fn write_report(home: &Path, r: &Report) -> Result<(), String> {
    let dir = exs::restore_dir(home);
    let tmp = dir.join(".report.tmp");
    std::fs::write(&tmp, r.to_json()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(rs::REPORT)).map_err(|e| e.to_string())
}

/// Stops a restore that's waiting for the restart: the staged copy and
/// what was set aside are deleted; nothing in home changed yet.
pub fn cancel_pending(home: &Path) -> Result<(), String> {
    let dir = exs::restore_dir(home);
    std::fs::remove_file(dir.join(rs::PENDING)).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(dir.join(rs::STAGED));
    let _ = std::fs::remove_dir_all(dir.join(rs::SET_ASIDE));
    let _ = std::fs::remove_dir(&dir);
    Ok(())
}

/// The one-time entry that opens the report after the login.
fn report_autostart(home: &Path) -> PathBuf {
    home.join(".config/autostart").join(rs::REPORT_AUTOSTART)
}

const AUTOSTART_TEXT: &str = "[Desktop Entry]\nType=Application\nName=Gimbal Manager\nComment=What your restore brought over\nExec=gimbal-manager --export\nIcon=io.github.kcanady21.GimbalManager\nNoDisplay=true\nX-Gimbal-Restore=true\n";

/// The restart's swap (ER9), as the person, before Home Manager and the
/// login screen: each staged path goes in place, what was there goes to
/// `replaced/`. `Ok(None)` when nothing waits. A path that can't be put in
/// place (what's there can't be moved aside: a folder the person doesn't
/// own, such as a drive's mount point) is listed in the report's
/// `problems`, its copy kept in `staged/`, and the rest goes on.
pub fn finish_restore(home: &Path) -> Result<Option<Report>, String> {
    let dir = exs::restore_dir(home);
    let Some(mut p) = pending(home) else {
        return Ok(None);
    };
    let staged = dir.join(rs::STAGED);
    let replaced = dir.join(rs::REPLACED);
    let mut report = report(home)
        .filter(|r| r.pending.made == p.made)
        .unwrap_or_default();
    for rel in p.entries.clone() {
        let from = staged.join(&rel);
        if !exists(&from) {
            continue;
        }
        let to = home.join(&rel);
        let step = (|| -> std::io::Result<()> {
            if exists(&to) {
                move_into(&to, &replaced.join(&rel))?;
                report.replaced.push(rel.clone());
            }
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(&from, &to)
        })();
        if let Err(e) = step {
            report.problems.push(format!("{rel}: {e}"));
            continue;
        }
        report.restored.push(rel);
    }
    // What couldn't be put in place keeps its copy.
    if report.problems.is_empty() {
        remove_empty(&staged);
    }
    p.error = None;
    report.pending = p;
    report.seen = false;
    write_report(home, &report)?;
    std::fs::remove_file(dir.join(rs::PENDING)).map_err(|e| e.to_string())?;
    let auto = report_autostart(home);
    if let Some(d) = auto.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&auto, AUTOSTART_TEXT);
    Ok(Some(report))
}

/// Removes empty folders, deepest first, then `dir` itself if empty.
fn remove_empty(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty(&e.path());
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// The report was shown: the one-time entry goes.
pub fn mark_seen(home: &Path) {
    let _ = std::fs::remove_file(report_autostart(home));
    if let Some(mut r) = report(home)
        && !r.seen
    {
        r.seen = true;
        let _ = write_report(home, &r);
    }
}

/// Put back (ER10). A set-aside path goes in place (what's there now goes
/// to `replaced/`); a replaced path swaps with what the restore brought.
pub fn put_back(home: &Path, rel: &str, from_set_aside: bool) -> Result<(), String> {
    if rel.split('/').any(|c| c == ".." || c.is_empty()) {
        return Err("That isn't a path in your home folder.".into());
    }
    let dir = exs::restore_dir(home);
    let mut r = report(home).ok_or("There's no restore to put back from.")?;
    let to = home.join(rel);
    if from_set_aside {
        let from = dir.join(rs::SET_ASIDE).join(rel);
        if !exists(&from) {
            return Err("It's no longer there.".into());
        }
        if exists(&to) {
            move_into(&to, &dir.join(rs::REPLACED).join(rel)).map_err(|e| e.to_string())?;
            r.replaced.push(rel.to_string());
        }
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
        r.pending.set_aside.retain(|x| x != rel);
    } else {
        let from = dir.join(rs::REPLACED).join(rel);
        if !exists(&from) {
            return Err("It's no longer there.".into());
        }
        let tmp = dir.join(".swap");
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::remove_file(&tmp);
        if exists(&to) {
            std::fs::rename(&to, &tmp).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
        if exists(&tmp) {
            std::fs::rename(&tmp, &from).map_err(|e| e.to_string())?;
        } else {
            r.replaced.retain(|x| x != rel);
        }
        r.restored.retain(|x| x != rel);
    }
    write_report(home, &r)
}

/// Clear restore files (ER10): `replaced/`, `set-aside/` and the report.
pub fn clear(home: &Path) -> Result<(), String> {
    let dir = exs::restore_dir(home);
    if dir.join(rs::PENDING).exists() {
        return Err("A restore is waiting for the restart.".into());
    }
    for d in [rs::REPLACED, rs::SET_ASIDE, rs::STAGED] {
        let p = dir.join(d);
        if exists(&p) {
            make_writable(&p);
            std::fs::remove_dir_all(&p).map_err(|e| format!("Couldn't delete {d}: {e}"))?;
        }
    }
    let _ = std::fs::remove_file(dir.join(rs::REPORT));
    let _ = std::fs::remove_file(report_autostart(home));
    let _ = std::fs::remove_dir(&dir);
    Ok(())
}

/// Read-only folders (a copied store tree, Go's module cache) can't be
/// emptied until they're writable.
fn make_writable(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&d) else {
            continue;
        };
        if meta.is_dir() {
            let mode = meta.permissions().mode();
            if mode & 0o700 != 0o700 {
                let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(mode | 0o700));
            }
            if let Ok(rd) = std::fs::read_dir(&d) {
                stack.extend(rd.flatten().map(|e| e.path()));
            }
        }
    }
}

/// The size of each top-level name in a staged-to-be source: an export's
/// manifest lists names only (sizes unknown), another drive's home is
/// walked.
pub fn tops_of_dir(path: &Path, progress: &Progress) -> Result<exs::Walk, String> {
    exs::walk(path, None, progress)
}
