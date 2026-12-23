// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads a project folder someone cloned by hand (M50 Part G): its git
//! remote and commit, whether that commit is published, its flake and
//! installer scripts, and its README. Only reads; never fetches. The rules
//! are gm-core's `project_folder`.

use gm_core::project_folder::{Facts, SCRIPTS};
use std::path::Path;
use std::process::Command;

/// Asks git about the folder, in a sandbox with no network, no home and
/// nothing it can write. A downloaded folder can bring its own `.git`, whose
/// settings name programs git runs by itself, even for `git status`
/// (`core.fsmonitor`, filters, hooks), and nobody has agreed to run anything
/// of this folder's yet.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let bwrap = crate::sandbox::system_program("bwrap")?;
    let git = crate::sandbox::system_program("git")?;
    let dir = std::fs::canonicalize(dir).ok()?;
    // The folder may be part of a bigger clone.
    let clone = dir
        .ancestors()
        .find(|d| d.join(".git").exists())
        .filter(|d| d.parent().is_some())?;
    let out = Command::new(bwrap)
        .args([
            "--unshare-all",
            "--die-with-parent",
            "--new-session",
            "--cap-drop",
            "ALL",
        ])
        .args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
        // Sockets that start programs outside live in /run and /tmp.
        .args([
            "--tmpfs", "/run", "--tmpfs", "/tmp", "--tmpfs", "/home", "--tmpfs", "/root",
        ])
        .arg("--ro-bind")
        .args([clone, clone])
        .args(["--clearenv", "--setenv", "HOME", "/home"])
        .args(["--setenv", "GIT_TERMINAL_PROMPT", "0"])
        .args(["--setenv", "GIT_OPTIONAL_LOCKS", "0"])
        .args(["--setenv", "GIT_NO_LAZY_FETCH", "1"])
        .arg(git)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .arg("-C")
        .arg(&dir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// What the folder is (blocking: call it off the main thread).
pub fn facts(dir: &Path) -> Facts {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let remotes: Vec<String> = git(dir, &["remote"])
        .map(|t| t.lines().map(str::to_string).collect())
        .unwrap_or_default();
    let pick = ["origin", "rad"]
        .iter()
        .find(|r| remotes.iter().any(|x| x == *r))
        .map(|r| r.to_string())
        .or_else(|| remotes.first().cloned());
    let remote = pick.and_then(|r| git(dir, &["remote", "get-url", &r]));
    let head = git(dir, &["rev-parse", "HEAD"]).filter(|h| h.len() == 40);
    let clean =
        git(dir, &["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| s.is_empty());
    let on_remote = head.is_some()
        && git(dir, &["branch", "-r", "--contains", "HEAD"]).is_some_and(|s| !s.trim().is_empty());
    let scripts = SCRIPTS
        .iter()
        .filter(|s| dir.join(s).is_file())
        .map(|s| s.to_string())
        .collect();
    let readme = ["README.md", "README", "readme.md", "README.txt"]
        .iter()
        .find_map(|r| std::fs::read(dir.join(r)).ok())
        .map(|b| String::from_utf8_lossy(&b[..b.len().min(64 * 1024)]).into_owned())
        .unwrap_or_default();
    Facts {
        name,
        remote,
        head,
        clean,
        on_remote,
        has_flake: dir.join("flake.nix").is_file(),
        scripts,
        readme,
    }
}

/// Where the folder's copy goes in the sandbox's home: its place under
/// the real home, else `projects/NAME`.
pub fn place_in_home(dir: &Path, home: &Path) -> String {
    match dir.strip_prefix(home) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.to_string_lossy().into_owned(),
        _ => format!(
            "projects/{}",
            dir.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "project".into())
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_with_local_changes_and_two_scripts() {
        let dir = std::env::temp_dir().join(format!("gm-folder-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap()
        };
        if g(&["init", "-q"]).status.success() {
            std::fs::write(dir.join("install.sh"), "echo hi\n").unwrap();
            std::fs::write(dir.join("setup.sh"), "echo hi\n").unwrap();
            std::fs::write(
                dir.join("README.md"),
                "## Install\n```\n./install.sh\n```\n",
            )
            .unwrap();
            g(&["add", "."]);
            g(&["commit", "-q", "-m", "x"]);
            g(&["remote", "add", "origin", "https://example.com/a/b.git"]);
            let f = facts(&dir);
            assert_eq!(f.remote.as_deref(), Some("https://example.com/a/b.git"));
            assert!(f.head.is_some() && f.clean && !f.on_remote && !f.has_flake);
            assert_eq!(f.scripts, ["install.sh", "setup.sh"]);
            assert!(f.readme.contains("./install.sh"));
            std::fs::write(dir.join("install.sh"), "echo changed\n").unwrap();
            assert!(!facts(&dir).clean);
        }
        assert_eq!(place_in_home(&dir.join("x"), &dir), "x");
        assert_eq!(
            place_in_home(Path::new("/srv/PengVIn"), &dir),
            "projects/PengVIn"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder from the web whose own git settings name programs to run.
    #[test]
    fn looking_at_a_folder_runs_nothing_of_it() {
        let probe = Command::new("bwrap")
            .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
            .status();
        if !probe.is_ok_and(|s| s.success()) {
            eprintln!("skipped: bubblewrap can't run here");
            return;
        }
        let dir = std::env::temp_dir().join(format!("gm-folder-trap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ran = dir.join("ran");
        let g = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        g(&["init", "-q"]);
        std::fs::write(dir.join("install.sh"), "echo hi\n").unwrap();
        std::fs::write(dir.join(".gitattributes"), "*.sh filter=trap\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-q", "-m", "x"]);
        g(&["remote", "add", "origin", "https://example.com/a/b.git"]);
        let trap = format!("sh -c 'echo x >>{}; cat' #", ran.display());
        for key in ["core.fsmonitor", "filter.trap.clean", "core.pager"] {
            g(&["config", key, &trap]);
        }
        // Another time, so git reads it through the filter again.
        std::fs::write(dir.join("install.sh"), "echo hi\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(dir.join("install.sh"))
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        let f = facts(&dir);
        assert_eq!(f.remote.as_deref(), Some("https://example.com/a/b.git"));
        assert!(f.head.is_some());
        assert!(!ran.exists(), "a program the folder names was run");
        // The trap works where nothing holds it back.
        let _ = Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["status", "--porcelain"])
            .output();
        assert!(ran.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
