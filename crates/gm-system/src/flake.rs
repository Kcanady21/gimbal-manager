// SPDX-License-Identifier: GPL-3.0-or-later
//! A project's own flake, as the user (M49 A3, B;
//! gimbal-manager-prompts/M49-apps-from-a-flake.md): locking it with `nix
//! flake metadata`, listing its packages with `nix flake show`, building
//! one with `nix build --no-link` (progress, Stop), and measuring the
//! result. Every call passes `accept-flake-config false`: a flake's own
//! settings (its download servers) are never taken. Nothing here needs
//! root or changes the system; the build only adds to the Nix store.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use gio::prelude::*;
use gm_core::flake::{self as fl, Metadata};

const FLAGS: [&str; 4] = [
    "--extra-experimental-features",
    "nix-command flakes",
    "--option",
    "accept-flake-config",
];

fn argv<'a>(nix: &'a str, verb: &[&'a str], rest: &[&'a str]) -> Vec<&'a str> {
    let mut a = vec![nix];
    a.extend(verb);
    a.extend(FLAGS);
    a.push("false");
    a.extend(rest);
    a
}

async fn run(argv: &[&str]) -> Result<(bool, String, String), String> {
    let args: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    let child = gio::Subprocess::newv(
        &args,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    )
    .map_err(|e| format!("Couldn't start Nix: {e}"))?;
    let (out, err) = child
        .communicate_utf8_future(None)
        .await
        .map_err(|e| format!("Nix: {e}"))?;
    Ok((
        child.is_successful(),
        out.map(|s| s.to_string()).unwrap_or_default(),
        err.map(|s| s.to_string()).unwrap_or_default(),
    ))
}

/// Why a flake couldn't be locked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    /// The repo is there but has no `flake.nix`.
    NoFlake,
    /// Anything else, in Nix's last line.
    Failed(String),
}

/// The last line of what Nix printed that says something.
fn last_line(err: &str) -> String {
    err.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("…") && !l.starts_with("at "))
        .unwrap_or("Nix gave no reason.")
        .trim_start_matches("error: ")
        .to_string()
}

/// The newest commit of `reference` (a flake address, with its branch:
/// `flake::with_ref`), locked (M49 B2).
pub async fn lock(nix: &str, reference: &str) -> Result<Metadata, LockError> {
    let a = argv(nix, &["flake", "metadata"], &["--json", reference]);
    let (ok, out, err) = run(&a).await.map_err(LockError::Failed)?;
    if !ok {
        let lower = err.to_lowercase();
        if lower.contains("does not contain a 'flake.nix'")
            || lower.contains("does not contain 'flake.nix'")
            || lower.contains("flake.nix' does not exist")
        {
            return Err(LockError::NoFlake);
        }
        return Err(LockError::Failed(last_line(&err)));
    }
    fl::parse_metadata(&out).ok_or_else(|| LockError::Failed("Nix's answer had no commit.".into()))
}

/// The source folder `nix flake metadata` fetched (its `path`), to read
/// `flake.nix` for a `nixConfig` (B3).
pub fn source_path(metadata_json: &str) -> Option<PathBuf> {
    let v: serde_json::Value = serde_json::from_str(metadata_json).ok()?;
    let p = PathBuf::from(v.get("path")?.as_str()?);
    p.starts_with("/nix/store/").then_some(p)
}

/// Whether a flake names settings of its own (`nixConfig`, B3): only read
/// to say so; Gimbal never uses them.
pub async fn has_nix_config(nix: &str, locked: &str) -> bool {
    let a = argv(nix, &["flake", "metadata"], &["--json", locked]);
    let Ok((true, out, _)) = run(&a).await else {
        return false;
    };
    source_path(&out)
        .and_then(|p| std::fs::read_to_string(p.join("flake.nix")).ok())
        .is_some_and(|t| t.contains("nixConfig"))
}

/// `nix flake show --json` of the locked flake (B1).
pub async fn show(nix: &str, locked: &str) -> Result<String, String> {
    let a = argv(nix, &["flake", "show"], &["--json", locked]);
    match run(&a).await? {
        (true, out, _) => Ok(out),
        (false, _, err) => Err(last_line(&err)),
    }
}

/// Builds `locked#attr` as the user (B4), passing each line Nix prints to
/// `on_line`; `cancel` stops it. Returns the result's store path.
pub async fn build(
    nix: &str,
    locked: &str,
    attr: &str,
    cancel: &gio::Cancellable,
    on_line: impl FnMut(&str),
) -> Result<PathBuf, String> {
    let installable = format!("{locked}#{attr}");
    let a = argv(
        nix,
        &["build"],
        &[
            "--no-link",
            "--print-out-paths",
            "--print-build-logs",
            &installable,
        ],
    );
    build_with(a, cancel, on_line).await
}

/// `build` for a Nix expression (`nix build --impure --expr`): M50 B3's
/// trial build of an imported .deb or AppImage.
pub async fn build_expr(
    nix: &str,
    expr: &str,
    cancel: &gio::Cancellable,
    on_line: impl FnMut(&str),
) -> Result<PathBuf, String> {
    let a = argv(
        nix,
        &["build"],
        &[
            "--no-link",
            "--print-out-paths",
            "--print-build-logs",
            "--impure",
            "--expr",
            expr,
        ],
    );
    build_with(a, cancel, on_line).await
}

async fn build_with(
    a: Vec<&str>,
    cancel: &gio::Cancellable,
    mut on_line: impl FnMut(&str),
) -> Result<PathBuf, String> {
    let args: Vec<&OsStr> = a.iter().map(OsStr::new).collect();
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
    );
    launcher.setenv("LC_ALL", "C.UTF-8", true);
    let child = launcher
        .spawn(&args)
        .map_err(|e| format!("Couldn't start Nix: {e}"))?;
    let c = child.clone();
    let id = cancel.connect_cancelled_local(move |_| c.force_exit());
    let mut tail: Vec<String> = Vec::new();
    let mut result = None;
    if let Some(stdout) = child.stdout_pipe() {
        let lines = gio::DataInputStream::new(&stdout);
        while let Ok(Some(bytes)) = lines.read_line_future(glib::Priority::DEFAULT).await {
            let text = String::from_utf8_lossy(&bytes).trim_end().to_string();
            if text.starts_with("/nix/store/") && !text.contains(' ') {
                result = Some(PathBuf::from(&text));
            }
            on_line(&text);
            tail.push(text);
            if tail.len() > 40 {
                tail.remove(0);
            }
        }
    }
    let _ = child.wait_future().await;
    if let Some(id) = id {
        cancel.disconnect_cancelled(id);
    }
    if cancel.is_cancelled() {
        return Err("Stopped.".into());
    }
    match result {
        Some(p) if child.is_successful() => Ok(p),
        _ => Err(last_line(&tail.join("\n"))),
    }
}

/// Every store path in `path`'s closure with its size.
async fn closure(nix: &str, path: &Path) -> Result<Vec<(String, u64)>, String> {
    let p = path.to_string_lossy();
    let a = vec![
        nix,
        "--extra-experimental-features",
        "nix-command",
        "path-info",
        "--recursive",
        "--json",
        &p,
    ];
    let (ok, out, err) = run(&a).await?;
    if !ok {
        return Err(last_line(&err));
    }
    Ok(closure_sizes(&out))
}

/// `nix path-info --json`'s answer as (path, size) pairs: an object keyed
/// by path (Nix 2.19 and later) or a list of entries with `path`.
pub fn closure_sizes(json: &str) -> Vec<(String, u64)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let size = |e: &serde_json::Value| e.get("narSize").and_then(|n| n.as_u64()).unwrap_or(0);
    match v {
        serde_json::Value::Object(m) => m.iter().map(|(k, e)| (k.clone(), size(e))).collect(),
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|e| Some((e.get("path")?.as_str()?.to_string(), size(e))))
            .collect(),
        _ => Vec::new(),
    }
}

/// What a built package adds (B5): its whole size, and the part this
/// computer's system doesn't already have.
pub async fn sizes(nix: &str, out: &Path) -> (u64, u64) {
    let Ok(all) = closure(nix, out).await else {
        return (0, 0);
    };
    let system: std::collections::HashSet<String> = closure(nix, Path::new("/run/current-system"))
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    let total = all.iter().map(|(_, s)| s).sum();
    let extra = all
        .iter()
        .filter(|(p, _)| !system.contains(p))
        .map(|(_, s)| s)
        .sum();
    (total, extra)
}

/// The programs a package has in `bin/`, sorted.
pub fn programs(out: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(out.join("bin"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    v.sort();
    v
}

/// The menu entries a package installs (`share/applications/*.desktop`).
pub fn menu_entries(out: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(out.join("share/applications"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".desktop"))
        .collect();
    v.sort();
    v
}

/// Icon names a package installs (`share/icons/**/apps/NAME.png|svg`,
/// `share/pixmaps`), for its menu entry.
pub fn icons(out: &Path) -> Vec<String> {
    fn walk(dir: &Path, depth: usize, found: &mut Vec<String>) {
        if depth > 5 {
            return;
        }
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, depth + 1, found);
            } else if let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().into_owned())
                && matches!(p.extension().and_then(|x| x.to_str()), Some("png" | "svg"))
                && !found.contains(&stem)
            {
                found.push(stem);
            }
        }
    }
    let mut found = Vec::new();
    walk(&out.join("share/icons"), 0, &mut found);
    walk(&out.join("share/pixmaps"), 4, &mut found);
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_info_answers_both_ways() {
        let obj = r#"{"/nix/store/a-x":{"narSize":10},"/nix/store/b-y":{"narSize":5}}"#;
        let mut v = closure_sizes(obj);
        v.sort();
        assert_eq!(
            v,
            [("/nix/store/a-x".into(), 10), ("/nix/store/b-y".into(), 5)]
        );
        let list = r#"[{"path":"/nix/store/a-x","narSize":7}]"#;
        assert_eq!(closure_sizes(list), [("/nix/store/a-x".into(), 7)]);
        assert!(closure_sizes("nope").is_empty());
    }

    #[test]
    fn nix_reasons_in_one_line() {
        assert_eq!(
            last_line(
                "warning: x\nerror: path '/nix/store/x-source' does not contain a 'flake.nix', searching up\n"
            ),
            "path '/nix/store/x-source' does not contain a 'flake.nix', searching up"
        );
        assert_eq!(last_line(""), "Nix gave no reason.");
    }

    #[test]
    fn a_package_s_programs_entries_and_icons() {
        let d = std::env::temp_dir().join(format!("gm-flake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("bin")).unwrap();
        std::fs::create_dir_all(d.join("share/icons/hicolor/48x48/apps")).unwrap();
        std::fs::write(d.join("bin/pengvin"), "").unwrap();
        std::fs::write(d.join("bin/.pengvin-wrapped"), "").unwrap();
        std::fs::write(d.join("share/icons/hicolor/48x48/apps/pengvin.png"), "").unwrap();
        assert_eq!(programs(&d), ["pengvin"]);
        assert!(menu_entries(&d).is_empty());
        assert_eq!(icons(&d), ["pengvin"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
