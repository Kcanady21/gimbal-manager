// SPDX-License-Identifier: GPL-3.0-or-later
//! A project someone cloned by hand (`rad clone`, `git clone`), handed to
//! Gimbal Manager as a folder (M50 Part G: `gimbal install FOLDER`, Gimbal
//! Files' "Install with Gimbal Manager…"). What the folder is, as gm-system
//! reads it with git, turns into what Gimbal does with it: the equivalent
//! clone command when its commit is published, else a run of its installer
//! from a copy. No I/O here.

/// The installer scripts Gimbal looks for, in this order.
pub const SCRIPTS: &[&str] = &["install.sh", "install", "setup.sh"];

/// What gm-system found in the folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// The folder's own name (`PengVIn`).
    pub name: String,
    /// Its git remote's address (`origin`, else `rad`, else the first).
    pub remote: Option<String>,
    /// The commit checked out.
    pub head: Option<String>,
    /// No changes to tracked files.
    pub clean: bool,
    /// The commit checked out is on one of its remote's branches.
    pub on_remote: bool,
    pub has_flake: bool,
    /// Which of `SCRIPTS` it has.
    pub scripts: Vec<String>,
    /// Its README's text (up to 64 KB), for the install lines.
    pub readme: String,
}

/// What Gimbal does with the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// The equivalent command, as if pasted (published folders).
    Command(String),
    /// Its installer from a copy of the folder (unpublished changes, no
    /// remote): the script's name.
    Local(String),
    /// More than one installer script: ask which.
    Choose(Vec<String>),
    /// No flake and no installer script.
    Nothing,
}

/// A remote's address as something anyone can clone over HTTPS:
/// `https://…` kept, `git@github.com:o/r.git` -> `https://github.com/o/r.git`,
/// `rad://z…` or `rad:z…` -> the public seed's address (M49's `radicle`).
pub fn clone_url(remote: &str) -> Option<String> {
    let r = remote.trim();
    if r.starts_with("https://") {
        return Some(r.to_string());
    }
    if let Some(rid) = r.strip_prefix("rad://").or_else(|| r.strip_prefix("rad:")) {
        let rid = rid.split('/').next().unwrap_or(rid);
        return crate::flake::radicle(&format!("rad:{rid}")).map(|f| {
            f.url
                .strip_prefix("git+")
                .map(String::from)
                .unwrap_or(f.url)
        });
    }
    if let Some(rest) = r.strip_prefix("git@")
        && let Some((host, path)) = rest.split_once(':')
        && !host.contains('/')
    {
        return Some(format!("https://{host}/{path}"));
    }
    if let Some(rest) = r.strip_prefix("ssh://git@") {
        return Some(format!("https://{rest}"));
    }
    None
}

/// Whether the folder's commit can be fetched again from its remote.
pub fn published(f: &Facts) -> bool {
    f.clean && f.on_remote && f.head.is_some() && f.remote.as_deref().and_then(clone_url).is_some()
}

fn quote(s: &str) -> String {
    crate::sandbox::shell_words(&[s.to_string()])
}

/// The command a published folder is the same as: clone it, check out the
/// folder's commit, run its installer (or, with a flake, just the clone,
/// which M49 recognises and offers to build).
pub fn equivalent_command(f: &Facts, script: Option<&str>) -> Option<String> {
    let url = clone_url(f.remote.as_deref()?)?;
    let head = f.head.as_deref()?;
    let name = if f.name.is_empty() {
        "project"
    } else {
        &f.name
    };
    let mut cmd = format!(
        "git clone {} {} && cd {} && git checkout -q {}",
        quote(&url),
        quote(name),
        quote(name),
        quote(head)
    );
    if let Some(s) = script {
        cmd.push_str(&format!(" && ./{}", quote(s)));
    }
    Some(cmd)
}

/// The clone M49 recognises and offers to build from its flake: `rad
/// clone rad:…` for a Radicle remote, else `git clone` of its address. M49
/// builds the branch's newest commit, which is the folder's when it's
/// published and up to date.
pub fn flake_command(f: &Facts) -> Option<String> {
    let remote = f.remote.as_deref()?.trim();
    if let Some(rid) = remote
        .strip_prefix("rad://")
        .or_else(|| remote.strip_prefix("rad:"))
    {
        let rid = rid.split('/').next().unwrap_or(rid);
        return crate::flake::radicle(&format!("rad:{rid}"))
            .map(|_| format!("rad clone rad:{rid}"));
    }
    let url = clone_url(remote)?;
    Some(format!("git clone {}", quote(&url)))
}

/// What to do with the folder. `chosen`: the script picked from `Choose`.
pub fn plan(f: &Facts, chosen: Option<&str>) -> Plan {
    let script = match (chosen, f.scripts.as_slice()) {
        (Some(c), _) => Some(c.to_string()),
        (None, [one]) => Some(one.clone()),
        (None, []) => None,
        (None, many) if !(f.has_flake && published(f)) => return Plan::Choose(many.to_vec()),
        (None, _) => None,
    };
    if published(f) {
        // A flake goes the M49 way: the clone alone is recognised.
        let cmd = if f.has_flake {
            flake_command(f)
        } else {
            script
                .as_deref()
                .and_then(|s| equivalent_command(f, Some(s)))
        };
        if let Some(cmd) = cmd {
            return Plan::Command(cmd);
        }
    }
    match script {
        Some(s) => Plan::Local(s),
        None => Plan::Nothing,
    }
}

/// The command for a local run: the copy is at `~/rel` in the sandbox's
/// home.
pub fn local_command(rel: &str, script: &str) -> String {
    format!(
        "cd {} && ./{}",
        quote(&format!("~/{rel}")).replacen("'~/", "~/'", 1),
        quote(script)
    )
}

/// A README's install lines: the commands in code blocks under a heading
/// that mentions installing or building (Part G3, shown when asking which
/// script).
pub fn readme_install_lines(readme: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut under = false;
    let mut in_code = false;
    for l in readme.lines() {
        let t = l.trim();
        if t.starts_with('#') && !in_code {
            let low = t.to_ascii_lowercase();
            under = ["install", "build", "setup", "getting started"]
                .iter()
                .any(|w| low.contains(w));
            continue;
        }
        if t.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if under && in_code && !t.is_empty() && !t.starts_with('#') {
            out.push(t.trim_start_matches("$ ").to_string());
            if out.len() >= 8 {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pengvin() -> Facts {
        Facts {
            name: "PengVIn".into(),
            remote: Some("rad://z2K8fticzSEZb5PF9YDFk2GHY3V3b".into()),
            head: Some("786830e0000000000000000000000000000000aa".into()),
            clean: true,
            on_remote: true,
            has_flake: true,
            scripts: vec!["install.sh".into()],
            readme: String::new(),
        }
    }

    #[test]
    fn remotes_become_https_addresses() {
        assert_eq!(
            clone_url("rad://z2K8fticzSEZb5PF9YDFk2GHY3V3b").as_deref(),
            Some("https://iris.radicle.network/z2K8fticzSEZb5PF9YDFk2GHY3V3b.git")
        );
        assert_eq!(
            clone_url("git@github.com:acme/tool.git").as_deref(),
            Some("https://github.com/acme/tool.git")
        );
        assert_eq!(
            clone_url("https://codeberg.org/a/b").as_deref(),
            Some("https://codeberg.org/a/b")
        );
        assert!(clone_url("/home/kyle/src/x").is_none());
    }

    #[test]
    fn a_published_flake_folder_is_its_clone_at_that_commit() {
        let p = plan(&pengvin(), None);
        let Plan::Command(c) = p else { panic!("{p:?}") };
        assert_eq!(c, "rad clone rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b");
        assert!(crate::flake::recognise(&c).is_some(), "M49 recognises it");
        let mut f = pengvin();
        f.remote = Some("git@github.com:acme/tool.git".into());
        let Plan::Command(c) = plan(&f, None) else {
            panic!()
        };
        assert_eq!(c, "git clone https://github.com/acme/tool.git");
        assert!(crate::flake::recognise(&c).is_some(), "M49 recognises it");
        // Without a flake: the clone at the folder's commit, then its script.
        f.has_flake = false;
        let Plan::Command(c) = plan(&f, None) else {
            panic!()
        };
        assert_eq!(
            c,
            "git clone https://github.com/acme/tool.git PengVIn && cd PengVIn && git checkout -q 786830e0000000000000000000000000000000aa && ./install.sh"
        );
    }

    #[test]
    fn local_changes_run_the_installer_from_a_copy() {
        let mut f = pengvin();
        f.clean = false;
        assert_eq!(plan(&f, None), Plan::Local("install.sh".into()));
        f.clean = true;
        f.on_remote = false;
        assert_eq!(plan(&f, None), Plan::Local("install.sh".into()));
        f.remote = None;
        f.on_remote = true;
        assert_eq!(plan(&f, None), Plan::Local("install.sh".into()));
        assert_eq!(
            local_command("src/My App", "install.sh"),
            "cd ~/'src/My App' && ./install.sh"
        );
    }

    #[test]
    fn scripts_without_a_flake() {
        let mut f = pengvin();
        f.has_flake = false;
        let Plan::Command(c) = plan(&f, None) else {
            panic!()
        };
        assert!(c.ends_with("&& ./install.sh"), "{c}");
        f.scripts = vec!["install.sh".into(), "setup.sh".into()];
        assert_eq!(
            plan(&f, None),
            Plan::Choose(vec!["install.sh".into(), "setup.sh".into()])
        );
        let Plan::Command(c) = plan(&f, Some("setup.sh")) else {
            panic!()
        };
        assert!(c.ends_with("&& ./setup.sh"));
        f.scripts.clear();
        assert_eq!(plan(&f, None), Plan::Nothing);
        // An unpublished flake with no script: nothing Gimbal can install.
        f.has_flake = true;
        f.clean = false;
        assert_eq!(plan(&f, None), Plan::Nothing);
    }

    #[test]
    fn readmes_give_their_install_lines() {
        let r = "# X\n\nSome text\n\n## Installation\n\n```sh\n$ ./install.sh --prefix ~/.local\n```\n\n## Usage\n\n```\nx run\n```\n";
        assert_eq!(readme_install_lines(r), ["./install.sh --prefix ~/.local"]);
    }
}
