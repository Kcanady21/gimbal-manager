// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Storage (M16), as the user: sizes with `du` under nice and
//! ionice, the drive's free space, the unused store paths' size (`nix-store
//! --gc --print-dead`, `nix path-info --json`), caches and build folders
//! (`~/.cache` and `CACHEDIR.TAG`), the Trash, big downloads and Flatpak's
//! unused runtimes. Everything here blocks: run it off the main thread.
//! What needs root goes through gimbald (`Gimbald::remove_systems` and the
//! like).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gio::prelude::*;
use gm_core::storage::{self as st, Cache, Unused};

fn quiet(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Mount points under `dir` (other drives mounted inside home are left
/// out of its sizes).
fn mounts_under(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string("/proc/self/mountinfo")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_whitespace().nth(4))
        .map(|m| PathBuf::from(m.replace("\\040", " ")))
        .filter(|m| m.starts_with(dir) && m != dir)
        .collect()
}

/// `du -sb` of `path`, gently (nice 19, idle I/O), not crossing into other
/// drives mounted below it. Btrfs subvolumes are counted (the snapshot tool
/// makes folders into subvolumes).
pub fn du(path: &Path) -> Option<u64> {
    if !path.exists() {
        return Some(0);
    }
    let mut args: Vec<String> = vec![
        "-n".into(),
        "19".into(),
        "ionice".into(),
        "-c".into(),
        "3".into(),
        "du".into(),
        "-sb".into(),
    ];
    for m in mounts_under(path) {
        args.push(format!("--exclude={}", m.display()));
    }
    args.push(path.display().to_string());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    quiet("nice", &refs)
        .and_then(|o| st::du_bytes(&o))
        .or_else(|| {
            quiet("du", &["-sb", &path.display().to_string()]).and_then(|o| st::du_bytes(&o))
        })
}

/// The filesystem's (size, free) under `path`.
pub fn drive(path: &Path) -> Option<(u64, u64)> {
    let info = gio::File::for_path(path)
        .query_filesystem_info("filesystem::size,filesystem::free", gio::Cancellable::NONE)
        .ok()?;
    Some((
        info.attribute_uint64("filesystem::size"),
        info.attribute_uint64("filesystem::free"),
    ))
}

/// The journal's size (`journalctl --disk-usage`: "… take up 59.4M …").
pub fn logs() -> Option<u64> {
    let out = quiet("journalctl", &["--disk-usage"])?;
    let w = out.split("take up ").nth(1)?.split_whitespace().next()?;
    let (n, unit) = w.split_at(w.find(|c: char| c.is_ascii_alphabetic())?);
    let n: f64 = n.parse().ok()?;
    let mult = match unit.chars().next()? {
        'B' => 1.0,
        'K' => 1024.0,
        'M' => 1024.0 * 1024.0,
        'G' => 1024.0f64.powi(3),
        'T' => 1024.0f64.powi(4),
        _ => return None,
    };
    Some((n * mult) as u64)
}

/// The space only `these` systems take: store paths they need and `others`
/// don't (M55: what the marks hold). Half a second for 90 systems.
pub fn only_theirs(these: &[PathBuf], others: &[PathBuf]) -> Option<u64> {
    let needs = |systems: &[PathBuf]| -> Option<std::collections::BTreeSet<String>> {
        if systems.is_empty() {
            return Some(Default::default());
        }
        let paths: Vec<String> = systems.iter().map(|p| p.display().to_string()).collect();
        let mut args = vec!["--query", "--requisites"];
        args.extend(paths.iter().map(String::as_str));
        let out = quiet("nix-store", &args)?;
        Some(out.lines().map(str::to_string).collect())
    };
    let shared = needs(others)?;
    let own: Vec<String> = needs(these)?.difference(&shared).cloned().collect();
    let mut bytes = 0;
    for some in own.chunks(1000) {
        let mut args = vec!["--query", "--size"];
        args.extend(some.iter().map(String::as_str));
        bytes += quiet("nix-store", &args)?
            .lines()
            .filter_map(|l| l.trim().parse::<u64>().ok())
            .sum::<u64>();
    }
    Some(bytes)
}

/// About how much `nix-store --gc` would free: the dead paths' NAR sizes.
/// Hard links (auto-optimise) make the real figure smaller.
pub fn unused_store() -> Option<u64> {
    let dead = quiet("nix-store", &["--gc", "--print-dead"])?;
    let paths: Vec<&str> = dead
        .lines()
        .filter(|l| l.starts_with("/nix/store/"))
        .collect();
    let mut total = 0u64;
    for chunk in paths.chunks(400) {
        let mut args = vec![
            "--extra-experimental-features",
            "nix-command",
            "path-info",
            "--json",
        ];
        args.extend(chunk);
        let out = quiet("nix", &args)?;
        let v: serde_json::Value = serde_json::from_str(&out).ok()?;
        let sizes: Vec<u64> = match &v {
            serde_json::Value::Object(m) => m
                .values()
                .filter_map(|x| x.get("narSize")?.as_u64())
                .collect(),
            serde_json::Value::Array(a) => a
                .iter()
                .filter_map(|x| x.get("narSize")?.as_u64())
                .collect(),
            _ => Vec::new(),
        };
        total += sizes.iter().sum::<u64>();
    }
    Some(total)
}

/// Caches and build folders (ST5): each folder in `~/.cache`, and each
/// folder under home holding a `CACHEDIR.TAG` (8 deep), with sizes. The
/// Trash, other drives and snapshot folders are never searched.
pub fn caches(home: &Path) -> Vec<Cache> {
    let mut found: Vec<PathBuf> = Vec::new();
    let cache = home.join(".cache");
    if let Ok(entries) = std::fs::read_dir(&cache) {
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                found.push(e.path());
            }
        }
    }
    let skip: Vec<PathBuf> = mounts_under(home)
        .into_iter()
        .chain([cache.clone(), home.join(".local/share/Trash")])
        .collect();
    search(home, 0, &skip, &mut found);
    let mut out: Vec<Cache> = found
        .into_iter()
        .map(|p| Cache {
            bytes: du(&p).unwrap_or(0),
            path: p,
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.bytes));
    out
}

fn search(dir: &Path, depth: usize, skip: &[PathBuf], found: &mut Vec<PathBuf>) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let Ok(t) = e.file_type() else { continue };
        if !t.is_dir() || t.is_symlink() {
            continue;
        }
        let p = e.path();
        if skip.contains(&p) || e.file_name() == ".snapshots" {
            continue;
        }
        if p.join("CACHEDIR.TAG").is_file() {
            found.push(p);
        } else {
            search(&p, depth + 1, skip, found);
        }
    }
}

/// Clear (ST5): deletes everything inside `dir` except its `CACHEDIR.TAG`.
/// Only a folder inside `home`, never a link, never home itself.
pub fn clear(dir: &Path, home: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("That isn't a folder Gimbal can clear.".into());
    }
    let real = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
    let home = std::fs::canonicalize(home).map_err(|e| e.to_string())?;
    if !real.starts_with(&home) || real == home {
        return Err("Only folders inside your home folder can be cleared.".into());
    }
    let mut failed = 0;
    for e in std::fs::read_dir(&real)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        if e.file_name() == "CACHEDIR.TAG" {
            continue;
        }
        let p = e.path();
        let r = match e.file_type() {
            Ok(t) if t.is_dir() => std::fs::remove_dir_all(&p),
            _ => std::fs::remove_file(&p),
        };
        if r.is_err() {
            failed += 1;
        }
    }
    if failed > 0 {
        Err(format!(
            "{failed} item{} couldn't be deleted (in use, or not yours). The rest is cleared.",
            if failed == 1 { "" } else { "s" }
        ))
    } else {
        Ok(())
    }
}

/// The Trash folder on the home drive.
pub fn trash_dir() -> PathBuf {
    glib::user_data_dir().join("Trash")
}

/// Empty Trash (ST6): `gio trash --empty` (every drive's Trash), or the
/// home Trash's folders when `gio` isn't there.
pub fn empty_trash() -> Result<(), String> {
    let gio_ok = Command::new("gio")
        .args(["trash", "--empty"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if gio_ok {
        return Ok(());
    }
    let t = trash_dir();
    for sub in ["files", "info", "expunged"] {
        let d = t.join(sub);
        if d.is_dir() {
            std::fs::remove_dir_all(&d).map_err(|e| format!("Couldn't empty the Trash: {e}"))?;
            std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Files over `st::BIG_DOWNLOAD` in Downloads (two folders deep), biggest
/// first.
pub fn big_downloads() -> Vec<(PathBuf, u64)> {
    let Some(dir) = glib::user_special_dir(glib::UserDirectory::Downloads) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    walk_big(&dir, 0, &mut out);
    out.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    out
}

fn walk_big(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let Ok(m) = e.metadata() else { continue };
        if m.is_file() && m.len() >= st::BIG_DOWNLOAD {
            out.push((e.path(), m.len()));
        } else if m.is_dir() && depth < 2 {
            walk_big(&e.path(), depth + 1, out);
        }
    }
}

/// Flatpak's unused runtimes in one installation (`--system` or
/// `--user`), with sizes: `flatpak uninstall --unused` answered "n".
pub fn flatpak_unused(flag: &str) -> Vec<(Unused, Option<u64>)> {
    let Ok(mut child) = Command::new("flatpak")
        .args(["uninstall", flag, "--unused"])
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(b"n\n");
    }
    let Ok(out) = child.wait_with_output() else {
        return Vec::new();
    };
    let unused = st::flatpak_unused(&String::from_utf8_lossy(&out.stdout));
    if unused.is_empty() {
        return Vec::new();
    }
    let list = quiet("flatpak", &["list", flag, "--columns=ref,size"]).unwrap_or_default();
    unused
        .into_iter()
        .map(|u| {
            let size = st::unused_size(&list, &u);
            (u, size)
        })
        .collect()
}

/// Remove unused (ST8): Flatpak's own rule lets the person at the computer
/// do this without a password.
pub fn flatpak_remove_unused(flag: &str) -> Result<(), String> {
    let out = Command::new("flatpak")
        .args(["uninstall", flag, "--unused", "--noninteractive", "-y"])
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run Flatpak: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(gm_core::flatpak::plain_error(&err))
    }
}
