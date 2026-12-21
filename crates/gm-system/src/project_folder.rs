// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads a project folder someone cloned by hand (M50 Part G): its git
//! remote and commit, whether that commit is published, its flake and
//! installer scripts, and its README. Only reads; never fetches. The rules
//! are gm-core's `project_folder`.

use gm_core::project_folder::{Facts, SCRIPTS};
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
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
}
