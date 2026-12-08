// SPDX-License-Identifier: GPL-3.0-or-later
//! Export (gimbal-manager-prompts/M24-export-restore.md, ER4–ER7, ER11):
//! the home folder, Gimbal's choices, imported apps and the Flatpak list to
//! a folder on another drive, as the person. Nothing here needs root.
//!
//! The home part is `tar` (a file list this module writes, so the rules in
//! `gm_core::export` decide what goes in) piped through `zstd -T0`, then,
//! with a password, `age -e -j batchpass` (age 1.3's plugin; gimbal-nix
//! installs age), then cut into pieces on FAT drives. The password reaches
//! age on an inherited pipe (`AGE_PASSPHRASE_FD`): never argv, the
//! environment or a file.
//! Every file's SHA-256 goes into `SHA256SUMS` as it's written.
//!
//! These functions block: call them from a thread
//! (`gio::spawn_blocking`). Progress and Cancel go through [`Progress`].

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use gm_core::apps::Apps;
use gm_core::export::{self as ex, Flatpaks, Manifest};
use gm_core::restore;

/// Shared with the page while a long job runs.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
    /// What it's doing, in words.
    pub stage: std::sync::Mutex<String>,
}

impl Progress {
    pub fn new() -> Arc<Progress> {
        Arc::new(Progress::default())
    }

    pub fn fraction(&self) -> f64 {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 {
            return 0.0;
        }
        (self.done.load(Ordering::Relaxed) as f64 / t as f64).clamp(0.0, 1.0)
    }

    pub fn set_stage(&self, s: &str) {
        if let Ok(mut g) = self.stage.lock() {
            *g = s.to_string();
        }
    }

    pub fn stage(&self) -> String {
        self.stage.lock().map(|g| g.clone()).unwrap_or_default()
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

pub const CANCELLED: &str = "Stopped.";

/// One top-level entry of a home folder, with its size.
#[derive(Debug, Clone, PartialEq)]
pub struct Top {
    pub name: String,
    pub bytes: u64,
    pub dir: bool,
}

/// A walk of a home folder: what goes in, by the rules.
#[derive(Debug, Default)]
pub struct Walk {
    /// Paths from home (directories too, so their modes travel), in order.
    pub paths: Vec<String>,
    pub tops: Vec<Top>,
    pub total: u64,
    /// Folders that couldn't be read.
    pub unreadable: Vec<String>,
}

impl Walk {
    pub fn bytes_of(&self, chosen: &[String]) -> u64 {
        self.tops
            .iter()
            .filter(|t| chosen.contains(&t.name))
            .map(|t| t.bytes)
            .sum()
    }
}

/// Mount points strictly inside `home`, from `/proc/self/mountinfo`
/// (field 5, with `\040`-style escapes).
pub fn mounts_inside(home: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| l.split(' ').nth(4))
        .map(unescape)
        .map(PathBuf::from)
        .filter(|p| p.starts_with(home) && p != home)
        .collect()
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 3 < b.len()
            && let Ok(n) = u8::from_str_radix(&s[i + 1..i + 4], 8)
        {
            out.push(n);
            i += 4;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Walks `home` (or another drive's home folder) by ER5's rules: what's
/// always left out, links into the store, sockets, pipes and devices, and
/// other filesystems mounted inside. Nested btrfs subvolumes are walked
/// (they aren't in mountinfo). `chosen`, when given, keeps only those
/// top-level names.
pub fn walk(home: &Path, chosen: Option<&[String]>, progress: &Progress) -> Result<Walk, String> {
    let mounts = mounts_inside(home);
    let mut w = Walk::default();
    let mut top_bytes: Vec<Top> = Vec::new();
    let first =
        std::fs::read_dir(home).map_err(|e| format!("Couldn't read {}: {e}", home.display()))?;
    let mut names: Vec<(String, bool)> = first
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let ft = e.file_type().ok()?;
            Some((n, ft.is_dir()))
        })
        .collect();
    names.sort();
    for (name, dir) in names {
        if ex::always_left_out(&name) || chosen.is_some_and(|c| !c.contains(&name)) {
            if !ex::always_left_out(&name) {
                top_bytes.push(Top {
                    name: name.clone(),
                    bytes: 0,
                    dir,
                });
            }
            continue;
        }
        let before = w.total;
        visit(home, &name, &mounts, &mut w, progress)?;
        top_bytes.push(Top {
            name,
            bytes: w.total - before,
            dir,
        });
    }
    // Only what can go in is listed (a left-out folder keeps its 0).
    w.tops = top_bytes;
    Ok(w)
}

fn visit(
    home: &Path,
    rel: &str,
    mounts: &[PathBuf],
    w: &mut Walk,
    p: &Progress,
) -> Result<(), String> {
    let mut stack = vec![rel.to_string()];
    while let Some(rel) = stack.pop() {
        if p.cancelled() {
            return Err(CANCELLED.into());
        }
        if ex::always_left_out(&rel) {
            continue;
        }
        let full = home.join(&rel);
        if mounts.iter().any(|m| m == &full) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&full) else {
            continue;
        };
        let ft = meta.file_type();
        if ft.is_socket() || ft.is_fifo() || ft.is_block_device() || ft.is_char_device() {
            continue;
        }
        if ft.is_symlink() {
            let target = std::fs::read_link(&full)
                .map(|t| t.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !ex::store_link(&target) {
                w.paths.push(rel);
            }
            continue;
        }
        if ft.is_dir() {
            match std::fs::read_dir(&full) {
                Ok(rd) => {
                    w.paths.push(rel.clone());
                    let mut kids: Vec<String> = rd
                        .flatten()
                        .map(|e| format!("{rel}/{}", e.file_name().to_string_lossy()))
                        .collect();
                    kids.sort();
                    kids.reverse();
                    stack.extend(kids);
                }
                Err(_) => w.unreadable.push(rel),
            }
            continue;
        }
        // A file that can't be opened would stop tar half-way.
        if File::open(&full).is_err() {
            w.unreadable.push(rel);
            continue;
        }
        w.total += meta.len();
        p.done.fetch_add(meta.len(), Ordering::Relaxed);
        w.paths.push(rel);
    }
    Ok(())
}

/// Writes the walk's list for `tar --null --files-from` into a private file.
pub fn write_list(paths: &[String], file: &Path) -> Result<(), String> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let mut out = BufWriter::new(
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(file)
            .map_err(|e| e.to_string())?,
    );
    for p in paths {
        out.write_all(p.as_bytes()).map_err(|e| e.to_string())?;
        out.write_all(b"\0").map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())
}

/// `tar` creating from a NUL-separated list, relative to `dir`.
pub fn tar_create(dir: &Path, list: &Path) -> Command {
    let mut c = Command::new("tar");
    c.arg("--create")
        .arg("--file=-")
        .arg("--directory")
        .arg(dir)
        .args([
            "--no-recursion",
            "--null",
            "--xattrs",
            "--acls",
            "--numeric-owner",
            "--warning=no-file-changed",
            "--warning=no-file-removed",
            "--warning=no-file-shrank",
            "--ignore-failed-read",
        ])
        .arg(format!("--files-from={}", list.display()))
        .env("LC_ALL", "C.UTF-8");
    c
}

/// `tar` unpacking into `dir` as the person (owned by them).
pub fn tar_extract(dir: &Path, members: &[String]) -> Command {
    let mut c = Command::new("tar");
    c.arg("--extract")
        .arg("--file=-")
        .arg("--directory")
        .arg(dir)
        .args([
            "--no-same-owner",
            "--preserve-permissions",
            "--xattrs",
            "--xattrs-include=user.*",
            "--warning=no-unknown-keyword",
        ])
        .env("LC_ALL", "C.UTF-8");
    if !members.is_empty() {
        c.arg("--");
        c.args(members);
    }
    c
}

/// What [`Pieces::finish`] returns: the number of pieces (0: one file),
/// each file's (name, SHA-256), and the bytes written.
pub type Written = (u32, Vec<(String, String)>, u64);

/// Writes a stream into one file, or pieces of [`ex::PIECE`], with each
/// file's SHA-256.
pub struct Pieces {
    dir: PathBuf,
    base: String,
    split: bool,
    piece: u64,
    n: u32,
    file: Option<BufWriter<File>>,
    in_file: u64,
    sum: glib::Checksum,
    pub sums: Vec<(String, String)>,
    pub written: u64,
}

impl Pieces {
    pub fn new(dir: &Path, base: &str, split: bool) -> Pieces {
        Pieces {
            dir: dir.to_path_buf(),
            base: base.to_string(),
            split,
            piece: ex::PIECE,
            n: 0,
            file: None,
            in_file: 0,
            sum: glib::Checksum::new(glib::ChecksumType::Sha256).expect("sha256"),
            sums: Vec::new(),
            written: 0,
        }
    }

    /// Smaller pieces (the tests).
    pub fn with_piece(mut self, size: u64) -> Pieces {
        self.piece = size.max(1);
        self
    }

    fn name(&self) -> String {
        if self.split {
            ex::piece_name(&self.base, self.n)
        } else {
            self.base.clone()
        }
    }

    fn open(&mut self) -> std::io::Result<()> {
        let f = File::create(self.dir.join(self.name()))?;
        self.file = Some(BufWriter::with_capacity(1 << 20, f));
        self.in_file = 0;
        self.sum = glib::Checksum::new(glib::ChecksumType::Sha256).expect("sha256");
        Ok(())
    }

    fn close(&mut self) -> std::io::Result<()> {
        if let Some(mut f) = self.file.take() {
            f.flush()?;
            f.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            let done = std::mem::replace(
                &mut self.sum,
                glib::Checksum::new(glib::ChecksumType::Sha256).expect("sha256"),
            );
            let sum = done.string().unwrap_or_default();
            self.sums.push((self.name(), sum));
            self.n += 1;
        }
        Ok(())
    }

    /// Closes the last file; returns the number of pieces (0: one file).
    pub fn finish(mut self) -> std::io::Result<Written> {
        if self.file.is_none() && self.sums.is_empty() {
            self.open()?;
        }
        self.close()?;
        let pieces = if self.split { self.n } else { 0 };
        Ok((pieces, self.sums, self.written))
    }
}

impl Write for Pieces {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.file.is_none() {
            self.open()?;
        }
        let room = if self.split {
            (self.piece - self.in_file) as usize
        } else {
            usize::MAX
        };
        let n = buf.len().min(room);
        self.file.as_mut().expect("open").write_all(&buf[..n])?;
        self.sum.update(&buf[..n]);
        self.in_file += n as u64;
        self.written += n as u64;
        if self.split && self.in_file >= self.piece {
            self.close()?;
        }
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self.file.as_mut() {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }
}

/// Reads files in order as one stream, checking each one's SHA-256 at its
/// end (a damaged export stops with an error, never a half-wrong restore).
pub struct Checked {
    files: Vec<(PathBuf, String)>,
    i: usize,
    cur: Option<File>,
    sum: glib::Checksum,
    progress: Arc<Progress>,
}

impl Checked {
    pub fn new(files: Vec<(PathBuf, String)>, progress: Arc<Progress>) -> Checked {
        Checked {
            files,
            i: 0,
            cur: None,
            sum: glib::Checksum::new(glib::ChecksumType::Sha256).expect("sha256"),
            progress,
        }
    }
}

impl Read for Checked {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.progress.cancelled() {
                return Err(std::io::Error::other(CANCELLED));
            }
            if self.cur.is_none() {
                let Some((path, _)) = self.files.get(self.i) else {
                    return Ok(0);
                };
                self.cur = Some(File::open(path)?);
                self.sum = glib::Checksum::new(glib::ChecksumType::Sha256).expect("sha256");
            }
            let n = self.cur.as_mut().expect("open").read(buf)?;
            if n > 0 {
                self.sum.update(&buf[..n]);
                self.progress.done.fetch_add(n as u64, Ordering::Relaxed);
                return Ok(n);
            }
            let (path, want) = &self.files[self.i];
            let done = std::mem::replace(
                &mut self.sum,
                glib::Checksum::new(glib::ChecksumType::Sha256).expect("sha256"),
            );
            let got = done.string().unwrap_or_default();
            if !want.is_empty() && !got.eq_ignore_ascii_case(want) {
                return Err(std::io::Error::other(format!(
                    "{} is damaged (its checksum doesn't match).",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )));
            }
            self.cur = None;
            self.i += 1;
        }
    }
}

/// Copies `from` into `to` in 1 MiB steps, counting into `progress` when
/// `count`, and stopping on Cancel.
pub fn pump(
    mut from: impl Read,
    mut to: impl Write,
    progress: &Progress,
    count: bool,
) -> std::io::Result<u64> {
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        if progress.cancelled() {
            return Err(std::io::Error::other(CANCELLED));
        }
        let n = from.read(&mut buf)?;
        if n == 0 {
            break;
        }
        to.write_all(&buf[..n])?;
        total += n as u64;
        if count {
            progress.done.fetch_add(n as u64, Ordering::Relaxed);
        }
    }
    to.flush()?;
    Ok(total)
}

fn stderr_of(child: &mut Child) -> std::thread::JoinHandle<String> {
    let err = child.stderr.take();
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = err {
            let _ = e.read_to_string(&mut s);
        }
        s
    })
}

pub fn last_lines(s: &str) -> String {
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(3)..].join(" ")
}

/// `age` with its batchpass plugin (`-e` or `-d`), the password on a pipe
/// the child inherits. Keep the returned pipe until the child is spawned.
pub fn age_command(
    decrypt: bool,
    password: &str,
) -> Result<(Command, std::io::PipeReader), String> {
    let (reader, mut writer) =
        std::io::pipe().map_err(|e| format!("Couldn't pass the password: {e}"))?;
    writer
        .write_all(password.as_bytes())
        .map_err(|e| format!("Couldn't pass the password: {e}"))?;
    drop(writer);
    rustix::io::fcntl_setfd(&reader, rustix::io::FdFlags::empty())
        .map_err(|e| format!("Couldn't pass the password: {e}"))?;
    let mut c = Command::new("age");
    c.arg(if decrypt { "-d" } else { "-e" })
        .args(["-j", "batchpass"])
        .env("AGE_PASSPHRASE_FD", reader.as_raw_fd().to_string())
        .env_remove("AGE_PASSPHRASE")
        .env("LC_ALL", "C.UTF-8");
    Ok((c, reader))
}

/// age's reason in plain words.
pub fn age_words(stderr: &str) -> String {
    if stderr.contains("incorrect passphrase") {
        "That password doesn't open this export.".into()
    } else if stderr.contains("plugin") && stderr.contains("not found") {
        "The age program's password plugin isn't installed.".into()
    } else {
        format!("The export couldn't be opened: {}", last_lines(stderr))
    }
}

/// What an export takes.
pub struct ExportPlan {
    pub home: PathBuf,
    /// `/etc/nixos` (or the tests' folder).
    pub config_dir: PathBuf,
    /// The drive's folder the export goes in.
    pub dest: PathBuf,
    pub split: bool,
    pub chosen: Vec<String>,
    pub left_out: Vec<String>,
    pub password: Option<String>,
    pub manifest: Manifest,
    pub flatpaks: Flatpaks,
    /// The private list file.
    pub list_file: PathBuf,
    /// `nix-store`, to find imported apps' files.
    pub nix_store: String,
}

/// Where an imported app's file is in the store
/// (`nix-store --print-fixed-path sha256 HASH NAME`).
pub fn store_path_of(nix_store: &str, sha256: &str, file: &str) -> Option<PathBuf> {
    if !ex::plain_name(file) || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let out = Command::new(nix_store)
        .args(["--print-fixed-path", "sha256", sha256, file])
        .output()
        .ok()?;
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && p.starts_with("/nix/store/")).then(|| PathBuf::from(p))
}

fn copy_summed(from: &Path, to: &Path, progress: &Progress) -> Result<String, String> {
    let src = File::open(from).map_err(|e| format!("Couldn't read {}: {e}", from.display()))?;
    let mut sum = glib::Checksum::new(glib::ChecksumType::Sha256).expect("sha256");
    struct Summing<'a, W: Write>(W, &'a mut glib::Checksum);
    impl<W: Write> Write for Summing<'_, W> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let n = self.0.write(b)?;
            self.1.update(&b[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }
    let dst = File::create(to).map_err(|e| format!("Couldn't write {}: {e}", to.display()))?;
    pump(src, Summing(BufWriter::new(dst), &mut sum), progress, true).map_err(|e| e.to_string())?;
    Ok(sum.string().unwrap_or_default())
}

/// Runs an export. Returns the export folder. On a failure or Cancel the
/// half-written folder is removed.
pub fn run_export(plan: ExportPlan, progress: Arc<Progress>) -> Result<PathBuf, String> {
    let name = plan.dest.clone();
    std::fs::create_dir_all(&name).map_err(|e| format!("Couldn't make the export folder: {e}"))?;
    let result = export_into(&plan, &name, &progress);
    let _ = std::fs::remove_file(&plan.list_file);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&name);
    }
    result.map(|()| name)
}

fn export_into(plan: &ExportPlan, out: &Path, progress: &Arc<Progress>) -> Result<(), String> {
    let mut manifest = plan.manifest.clone();
    let mut sums: Vec<(String, String)> = Vec::new();

    // Gimbal's choices.
    progress.set_stage("Copying Gimbal's settings");
    let choices = out.join(ex::CHOICES_DIR);
    std::fs::create_dir_all(&choices).map_err(|e| e.to_string())?;
    manifest.choices.clear();
    for f in ex::CHOICE_FILES {
        let src = plan.config_dir.join(f);
        if src.is_file() {
            let sum = copy_summed(&src, &choices.join(f), progress)?;
            sums.push((format!("{}/{f}", ex::CHOICES_DIR), sum));
            manifest.choices.push(f.to_string());
        }
    }

    // Imported apps' files.
    progress.set_stage("Copying your imported apps");
    let apps_text = std::fs::read_to_string(plan.config_dir.join("apps.json")).ok();
    let apps = Apps::parse(apps_text.as_deref()).unwrap_or_default();
    manifest.apps.clear();
    let wanted = ex::app_files(&apps);
    if !wanted.is_empty() {
        let dir = out.join(ex::APPS_DIR);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for a in wanted {
            let Some(src) = store_path_of(&plan.nix_store, &a.sha256, &a.file) else {
                continue;
            };
            if !src.is_file() {
                continue;
            }
            progress.total.fetch_add(a.size, Ordering::Relaxed);
            let sum = copy_summed(&src, &dir.join(&a.file), progress)?;
            sums.push((format!("{}/{}", ex::APPS_DIR, a.file), sum));
            manifest.apps.push(a);
        }
    }

    // Flatpak apps.
    let fp = plan.flatpaks.to_json();
    std::fs::write(out.join(ex::FLATPAKS), &fp).map_err(|e| e.to_string())?;
    sums.push((ex::FLATPAKS.into(), checksum(fp.as_bytes())));

    // The home folder.
    progress.set_stage("Copying your home folder");
    let walk = walk(&plan.home, Some(&plan.chosen), &Progress::default())?;
    write_list(&walk.paths, &plan.list_file)?;
    progress.total.fetch_add(walk.total, Ordering::Relaxed);
    let base = if plan.password.is_some() {
        ex::HOME_PROTECTED
    } else {
        ex::HOME
    };
    let mut tar = tar_create(&plan.home, &plan.list_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("Couldn't start tar: {e}"))?;
    let tar_err = stderr_of(&mut tar);
    let mut zstd = Command::new("zstd")
        .args(["-T0", "-3", "-q", "-c"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = tar.kill();
            format!("Couldn't start zstd: {e}")
        })?;
    let zstd_err = stderr_of(&mut zstd);
    let tar_out = tar.stdout.take().expect("piped");
    let zstd_in = zstd.stdin.take().expect("piped");
    let p2 = progress.clone();
    // tar's stream is a little over the files' size: count it as progress.
    let feeder = std::thread::spawn(move || pump(tar_out, zstd_in, &p2, true));
    let zstd_out = zstd.stdout.take().expect("piped");
    // With a password, zstd's output goes through age.
    let mut age: Option<std::process::Child> = None;
    let mut age_err = None;
    let last_out: Box<dyn Read> = match &plan.password {
        Some(pw) => {
            let (mut c, pipe) = age_command(false, pw)?;
            let mut child = c
                .stdin(Stdio::from(zstd_out))
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| {
                    let _ = tar.kill();
                    let _ = zstd.kill();
                    format!("Couldn't start age: {e}")
                })?;
            drop(pipe);
            age_err = Some(stderr_of(&mut child));
            let o = child.stdout.take().expect("piped");
            age = Some(child);
            Box::new(o)
        }
        None => Box::new(zstd_out),
    };
    let mut w = Pieces::new(out, base, plan.split);
    let written = pump(last_out, &mut w, progress, false).map(|_| w);
    let fed = feeder
        .join()
        .unwrap_or_else(|_| Err(std::io::Error::other("stopped")));
    if written.is_err() || fed.is_err() {
        let _ = tar.kill();
        let _ = zstd.kill();
        if let Some(a) = age.as_mut() {
            let _ = a.kill();
        }
    }
    let age_status = match age.as_mut() {
        Some(a) => Some(a.wait().map_err(|e| e.to_string())?),
        None => None,
    };
    let age_msg = age_err
        .map(|h| h.join().unwrap_or_default())
        .unwrap_or_default();
    let tar_status = tar.wait().map_err(|e| e.to_string())?;
    let zstd_status = zstd.wait().map_err(|e| e.to_string())?;
    let tar_msg = tar_err.join().unwrap_or_default();
    let zstd_msg = zstd_err.join().unwrap_or_default();
    if progress.cancelled() {
        return Err(CANCELLED.into());
    }
    let pieces = written.map_err(|e| format!("Couldn't write the export: {e}"))?;
    fed.map_err(|e| format!("Couldn't copy your home folder: {e}"))?;
    // tar: 1 = some files changed while read (kept, with a warning).
    if tar_status.code().is_none_or(|c| c > 1) {
        return Err(format!(
            "Couldn't copy your home folder: {}",
            last_lines(&tar_msg)
        ));
    }
    if !zstd_status.success() {
        return Err(format!(
            "Couldn't compress your home folder: {}",
            last_lines(&zstd_msg)
        ));
    }
    if age_status.is_some_and(|s| !s.success()) {
        return Err(format!(
            "Couldn't protect the export with the password: {}",
            last_lines(&age_msg)
        ));
    }
    let (n, piece_sums, _) = pieces
        .finish()
        .map_err(|e| format!("Couldn't write the export: {e}"))?;
    sums.extend(piece_sums);
    manifest.pieces = n;
    manifest.password = plan.password.is_some();
    manifest.home_bytes = walk.total;
    manifest.included = plan.chosen.clone();
    manifest.left_out = plan.left_out.clone();

    std::fs::write(out.join(ex::MANIFEST), manifest.to_json()).map_err(|e| e.to_string())?;
    sums.push((ex::MANIFEST.into(), checksum(manifest.to_json().as_bytes())));
    let text: String = sums.iter().map(|(p, s)| ex::sum_line(s, p)).collect();
    std::fs::write(out.join(ex::SUMS), text).map_err(|e| e.to_string())?;
    sync_dir(out);
    Ok(())
}

fn sync_dir(dir: &Path) {
    if let Ok(f) = File::open(dir) {
        let _ = f.sync_all();
    }
}

pub fn checksum(bytes: &[u8]) -> String {
    glib::compute_checksum_for_data(glib::ChecksumType::Sha256, bytes)
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// The person's Flatpak apps and both installations' remotes (ER4).
pub fn flatpak_list(flatpak: &crate::flatpak::Flatpak) -> Flatpaks {
    let apps = flatpak
        .installed()
        .unwrap_or_default()
        .into_iter()
        .map(|a| ex::FlatpakApp {
            id: a.id.clone(),
            name: a.display_name().to_string(),
            branch: a.branch.clone(),
            origin: a.origin.clone(),
            installation: a.installation.flag().trim_start_matches("--").to_string(),
        })
        .collect();
    let mut remotes = Vec::new();
    for inst in ["--system", "--user"] {
        if let Ok(out) = Command::new(&flatpak.program)
            .args(["remotes", inst, "--columns=name,url"])
            .env("LC_ALL", "C.UTF-8")
            .output()
        {
            for r in ex::parse_remotes(&String::from_utf8_lossy(&out.stdout)) {
                if !remotes.iter().any(|x: &ex::Remote| x.name == r.name) {
                    remotes.push(r);
                }
            }
        }
    }
    Flatpaks { apps, remotes }
}

/// The free space under `path`, in bytes.
pub fn free_space(path: &Path) -> u64 {
    use gio::prelude::*;
    gio::File::for_path(path)
        .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
        .map(|i| i.attribute_uint64("filesystem::free"))
        .unwrap_or(0)
}

/// Today in the export's name and the manifest: (`2026-12-07`,
/// `2026-12-07 19:40`).
pub fn today() -> (String, String) {
    let now = glib::DateTime::now_local().ok();
    let f = |fmt: &str| {
        now.as_ref()
            .and_then(|d| d.format(fmt).ok())
            .map(|s| s.to_string())
            .unwrap_or_default()
    };
    (f("%Y-%m-%d"), f("%Y-%m-%d %H:%M"))
}

/// A folder name that isn't taken yet: `NAME`, `NAME (2)`…
pub fn free_name(parent: &Path, name: &str) -> PathBuf {
    let first = parent.join(name);
    if std::fs::symlink_metadata(&first).is_err() {
        return first;
    }
    (2..1000)
        .map(|n| parent.join(format!("{name} ({n})")))
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .unwrap_or(first)
}

/// gimbal-nix's commit this system was built from (`/etc/nixos/flake.lock`).
pub fn gimbal_os(config_dir: &Path) -> String {
    std::fs::read_to_string(config_dir.join("flake.lock"))
        .ok()
        .and_then(|t| gm_core::sysupdate::parse_lock(&t))
        .map(|l| l.rev)
        .unwrap_or_default()
}

/// Reads an export's manifest and sums (`dir` is the export folder).
pub fn read_export(dir: &Path) -> Result<(Manifest, Vec<(String, String)>), String> {
    let text = std::fs::read_to_string(dir.join(ex::MANIFEST))
        .map_err(|_| "This folder isn't a Gimbal export.".to_string())?;
    let m = Manifest::parse(&text)?;
    let sums = std::fs::read_to_string(dir.join(ex::SUMS))
        .map(|t| ex::parse_sums(&t))
        .unwrap_or_default();
    if let Some((want, _)) = sums.iter().find(|(_, p)| p == ex::MANIFEST)
        && !checksum(text.as_bytes()).eq_ignore_ascii_case(want)
    {
        return Err("This export's description is damaged.".into());
    }
    for f in m.home_files() {
        if !dir.join(&f).is_file() {
            return Err(format!("This export is missing {f}."));
        }
    }
    Ok((m, sums))
}

/// The restore's folder under home.
pub fn restore_dir(home: &Path) -> PathBuf {
    home.join(restore::DIR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mountinfo_escapes() {
        assert_eq!(unescape("/home/kyle/My\\040Drive"), "/home/kyle/My Drive");
        assert_eq!(unescape("/plain"), "/plain");
    }

    #[test]
    fn pieces_and_checked_reader() {
        let dir = std::env::temp_dir().join(format!("gm-pieces-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Pieces::new(&dir, "x", false);
        p.write_all(b"hello ").unwrap();
        p.write_all(b"world").unwrap();
        let (n, sums, written) = p.finish().unwrap();
        assert_eq!((n, written), (0, 11));
        assert_eq!(sums[0].0, "x");
        assert_eq!(sums[0].1, checksum(b"hello world"));
        let prog = Progress::new();
        let mut s = String::new();
        Checked::new(vec![(dir.join("x"), sums[0].1.clone())], prog.clone())
            .read_to_string(&mut s)
            .unwrap();
        assert_eq!(s, "hello world");
        let bad = Checked::new(vec![(dir.join("x"), "0".repeat(64))], prog)
            .read_to_string(&mut String::new());
        assert!(bad.unwrap_err().to_string().contains("damaged"));
        // Pieces: 25 bytes in pieces of 10, read back in order.
        let mut p = Pieces::new(&dir, "y", true).with_piece(10);
        p.write_all(b"abcdefghijklmnopqrstuvwxy").unwrap();
        let (n, sums, _) = p.finish().unwrap();
        assert_eq!(n, 3);
        assert_eq!(
            sums.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            vec!["y.000", "y.001", "y.002"]
        );
        let files = sums.iter().map(|(n, s)| (dir.join(n), s.clone())).collect();
        let mut back = String::new();
        Checked::new(files, Progress::new())
            .read_to_string(&mut back)
            .unwrap();
        assert_eq!(back, "abcdefghijklmnopqrstuvwxy");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
