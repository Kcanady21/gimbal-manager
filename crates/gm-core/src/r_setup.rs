// SPDX-License-Identifier: GPL-3.0-or-later
//! R's setup (gimbal-nix-prompts/HANDOFF-16, Phase 4): the R recipe ("r")
//! installs R; then, as the person, `gimbal-r setup --projects DIR` makes
//! their projects folder, points RStudio at it and builds their R profile.
//! This is the folder question's rules. No I/O.

use std::path::{Path, PathBuf};

/// The R recipe's id (gimbal-nix `recipes/index.nix`).
pub const RECIPE: &str = "r";

/// The folder offered first (Kyle, Dec 10).
pub const DEFAULT_PROJECTS: &str = "~/R-projects";

/// The command that sets R up for the person, from the installed system
/// (a fresh rebuild puts it there before Gimbal Manager's PATH knows it).
pub const GIMBAL_R: &str = "/run/current-system/sw/bin/gimbal-r";

pub const QUESTION: &str = "Where will your R projects be?";

pub const EXPLAIN: &str = "RStudio opens in this folder. Installed R packages stay in their own folder (~/R), apart from your projects.";

/// The folder a typed answer means: `~` and `~/…` are the home folder, a
/// relative name is in the home folder, an absolute path is itself. The
/// home folder's `R` (R's own package library) and anything in it is
/// refused, so projects never mix with installed packages.
pub fn resolve(text: &str, home: &Path) -> Result<PathBuf, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("Choose a folder for your R projects.".into());
    }
    let path = if t == "~" {
        home.to_path_buf()
    } else if let Some(rest) = t.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(t).is_absolute() {
        PathBuf::from(t)
    } else {
        home.join(t)
    };
    let path = normalize(&path);
    let library = home.join("R");
    if path == library || path.starts_with(&library) {
        return Err(
            "~/R is where R keeps the packages you install. Choose another folder for your projects."
                .into(),
        );
    }
    Ok(path)
}

/// Drops `.` and empty parts and resolves `..`, without touching the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// How the folder is shown: `~/R-projects` for one in the home folder.
pub fn shown(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// `gimbal-r`'s arguments for this folder.
pub fn setup_args(path: &Path) -> Vec<String> {
    vec![
        "setup".into(),
        "--projects".into(),
        path.display().to_string(),
    ]
}

/// The last line `gimbal-r` printed, as the reason it stopped.
pub fn failure_line(output: &str) -> String {
    output
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(|l| l.trim_start_matches("gimbal-r: ").to_string())
        .unwrap_or_else(|| "R's setup stopped.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_become_folders() {
        let home = Path::new("/home/kyle");
        assert_eq!(
            resolve(DEFAULT_PROJECTS, home).unwrap(),
            Path::new("/home/kyle/R-projects")
        );
        assert_eq!(resolve("~", home).unwrap(), home);
        assert_eq!(
            resolve(" Research/R stuff ", home).unwrap(),
            Path::new("/home/kyle/Research/R stuff")
        );
        assert_eq!(
            resolve("/run/media/kyle/Data/R", home).unwrap(),
            Path::new("/run/media/kyle/Data/R")
        );
        assert_eq!(
            resolve("~/work/../R-projects/", home).unwrap(),
            Path::new("/home/kyle/R-projects")
        );
    }

    #[test]
    fn r_s_own_library_and_nothing_are_refused() {
        let home = Path::new("/home/kyle");
        assert!(resolve("", home).is_err());
        assert!(resolve("  ", home).is_err());
        for bad in ["~/R", "R", "~/R/projects", "/home/kyle/R/", "~/x/../R"] {
            let e = resolve(bad, home).unwrap_err();
            assert!(e.starts_with("~/R is where R keeps"), "{bad}: {e}");
        }
        // Only R itself: a folder that just starts with R is fine.
        assert!(resolve("~/R-projects", home).is_ok());
        assert!(resolve("~/Research", home).is_ok());
    }

    #[test]
    fn folders_are_shown_from_home() {
        let home = Path::new("/home/kyle");
        assert_eq!(
            shown(Path::new("/home/kyle/R-projects"), home),
            "~/R-projects"
        );
        assert_eq!(shown(home, home), "~");
        assert_eq!(shown(Path::new("/srv/r"), home), "/srv/r");
        assert_eq!(
            setup_args(Path::new("/home/kyle/R projects")),
            ["setup", "--projects", "/home/kyle/R projects"]
        );
    }

    #[test]
    fn the_reason_is_gimbal_rs_last_line() {
        assert_eq!(
            failure_line(
                "Setting up R's libraries…\ngimbal-r: the R profile couldn't be built; nothing changed.\n"
            ),
            "the R profile couldn't be built; nothing changed."
        );
        assert_eq!(failure_line(""), "R's setup stopped.");
    }
}
