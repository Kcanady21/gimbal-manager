// SPDX-License-Identifier: GPL-3.0-or-later
//! The apt bridge (gimbal-manager-prompts/M30-apt-bridge.md): an app that
//! installs and updates `.deb`s with apt (ArtCraft Launcher) runs in a view
//! where it sees Ubuntu and Gimbal's stand-ins for `apt-get`, `dpkg`,
//! `dpkg-query` and `pkexec`. This module is their logic, with no I/O: the
//! calls they accept (exactly the forms the launcher uses, M30 step 0;
//! anything else is refused, never guessed), the answers `dpkg-query` gives
//! from `apps.json`, the exit codes, and gimbal-nix's bridge list.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::apps::{Apps, DebApp};

/// One bridged app in gimbal-nix's list (`lib/apt-bridge.nix`, in the index
/// as `aptBridge`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bridged {
    /// "ArtCraft Launcher", for "Updated by ArtCraft Launcher".
    pub name: String,
    /// Where a `.deb` it downloads came from, from its file name: `{file}`
    /// is the file name, `{stem}` the part before the first `-<digit>`,
    /// `{version}` the version in the name, `{repo}` the stem's repository
    /// (`repos`, else the stem). Empty when unknown.
    #[serde(default)]
    pub asset_url: String,
    /// Repositories not named after their package: stem -> name.
    #[serde(default)]
    pub repos: BTreeMap<String, String>,
    /// The `.deb`'s programs that start through the bridge. Empty means
    /// the one named after the app.
    #[serde(default)]
    pub programs: Vec<String>,
}

impl Bridged {
    /// The programs that start through the bridge (`programs`, else `id`).
    pub fn programs_or(&self, id: &str) -> Vec<String> {
        if self.programs.is_empty() {
            vec![id.to_string()]
        } else {
            self.programs.clone()
        }
    }
}

pub type List = BTreeMap<String, Bridged>;

/// apt-get's own error code, and pkexec's for "cancelled" and "refused".
pub const EXIT_ERROR: i32 = 100;
pub const EXIT_CANCELLED: i32 = 126;
pub const EXIT_REFUSED: i32 = 127;

/// The view's `/etc/os-release`: enough Ubuntu for a launcher to choose its
/// `.deb`s, and a line that says it isn't one.
pub const OS_RELEASE: &str = "PRETTY_NAME=\"Ubuntu 24.04 LTS (Gimbal OS apt bridge)\"
NAME=\"Ubuntu\"
VERSION_ID=\"24.04\"
VERSION_CODENAME=noble
ID=ubuntu
ID_LIKE=debian
GIMBAL_APT_BRIDGE=1
";

/// The stand-ins, by the name they're called as.
pub const STAND_INS: [&str; 4] = ["apt-get", "dpkg", "dpkg-query", "pkexec"];

/// What a stand-in was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    /// `apt-get install …` with these files (paths to `.deb`s).
    Install(Vec<String>),
    /// `apt-get remove` / `purge`, or `dpkg -r` / `-P`: these packages.
    Remove(Vec<String>),
    /// `dpkg-query -W [-f FORMAT] [packages…]`.
    Show {
        format: String,
        packages: Vec<String>,
    },
    /// `dpkg-query -S PATH`.
    Search(Vec<String>),
    /// `pkexec PROGRAM ARGS…`.
    Pkexec(Vec<String>),
    /// Anything else, in words for stderr.
    Refused(String),
}

/// dpkg-query's default format.
pub const DEFAULT_FORMAT: &str = "${binary:Package}\t${Version}\n";

/// Reads a stand-in's arguments (`name` is what it was called as).
pub fn parse(name: &str, args: &[String]) -> Call {
    let refuse = |why: &str| Call::Refused(format!("Gimbal's apt bridge: {name}: {why}"));
    match name {
        "pkexec" => match args.first() {
            Some(p) if p.starts_with('/') => Call::Pkexec(args.to_vec()),
            _ => refuse("only runs a program given by its full path"),
        },
        "apt-get" => {
            let mut it = args.iter();
            let mut sub: Option<&str> = None;
            let mut rest = Vec::new();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "-o" => {
                        it.next();
                    }
                    s if s.starts_with("-o") || s.starts_with("--option") => {}
                    "-y"
                    | "--yes"
                    | "--assume-yes"
                    | "-q"
                    | "-qq"
                    | "--quiet"
                    | "--allow-downgrades"
                    | "--reinstall"
                    | "--no-install-recommends" => {}
                    s if s.starts_with('-') => return refuse(&format!("doesn't know {s}")),
                    s if sub.is_none() => {
                        sub = Some(match s {
                            "install" | "remove" | "purge" => s,
                            other => return refuse(&format!("doesn't do “{other}”")),
                        })
                    }
                    s => rest.push(s.to_string()),
                }
            }
            match sub {
                Some("install") if !rest.is_empty() => {
                    if let Some(bad) = rest
                        .iter()
                        .find(|f| !f.ends_with(".deb") || !f.contains('/'))
                    {
                        return refuse(&format!(
                            "installs only .deb files by their path, not “{bad}”"
                        ));
                    }
                    Call::Install(rest)
                }
                Some("remove" | "purge") if !rest.is_empty() => Call::Remove(rest),
                _ => refuse("nothing to do"),
            }
        }
        "dpkg" => match args.split_first() {
            Some((flag, pkgs))
                if ["-r", "--remove", "-P", "--purge"].contains(&flag.as_str())
                    && !pkgs.is_empty() =>
            {
                Call::Remove(pkgs.to_vec())
            }
            Some((flag, files))
                if ["-i", "--install"].contains(&flag.as_str()) && !files.is_empty() =>
            {
                Call::Install(files.to_vec())
            }
            _ => refuse("does only -r, -P and -i"),
        },
        "dpkg-query" => {
            let mut format = DEFAULT_FORMAT.to_string();
            let mut mode: Option<&str> = None;
            let mut rest = Vec::new();
            let mut it = args.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "-W" | "--show" => mode = Some("W"),
                    "-S" | "--search" => mode = Some("S"),
                    "-f" | "--showformat" => match it.next() {
                        Some(f) => format = f.clone(),
                        None => return refuse("-f needs a format"),
                    },
                    s if s.starts_with("--showformat=") => {
                        format = s["--showformat=".len()..].to_string()
                    }
                    s if s.starts_with('-') => return refuse(&format!("doesn't know {s}")),
                    s => rest.push(s.to_string()),
                }
            }
            match mode {
                Some("W") => Call::Show {
                    format,
                    packages: rest,
                },
                Some("S") if !rest.is_empty() => Call::Search(rest),
                _ => refuse("does only -W and -S"),
            }
        }
        _ => refuse("isn't a stand-in"),
    }
}

/// One line of `dpkg-query -W -f FORMAT` for a package. Only the fields
/// launchers use; another `${…}` is refused (`Err` names it).
pub fn format_line(format: &str, app: &DebApp) -> Result<String, String> {
    let mut out = String::new();
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => {}
            },
            '$' if chars.peek() == Some(&'{') => {
                chars.next();
                let field: String = chars.by_ref().take_while(|c| *c != '}').collect();
                let name = field.split(';').next().unwrap_or("");
                out.push_str(match name {
                    "Package" | "binary:Package" => &app.id,
                    "Version" => &app.version,
                    "db:Status-Status" => "installed",
                    "db:Status-Abbrev" => "ii ",
                    "Status" => "install ok installed",
                    "Architecture" => "amd64",
                    other => return Err(format!("doesn't know the field {other}")),
                });
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

/// `dpkg-query -W`: Gimbal's imported `.deb`s, all of them or the named
/// ones. A named package that isn't installed is dpkg's error (exit 1).
pub fn show(apps: &Apps, format: &str, packages: &[String]) -> Result<(String, i32), String> {
    let mut out = String::new();
    let mut missing = false;
    if packages.is_empty() {
        for d in &apps.debs {
            out.push_str(&format_line(format, d)?);
        }
    } else {
        for p in packages {
            let name = p.split(':').next().unwrap_or(p);
            match apps.deb(name) {
                Some(d) => out.push_str(&format_line(format, d)?),
                None => missing = true,
            }
        }
    }
    Ok((out, if missing { 1 } else { 0 }))
}

/// The imported `.deb` a resolved store path belongs to: its package's
/// store folder is `<hash>-<id>-<version>` (gimbal-nix `lib/deb-app.nix`).
pub fn owner<'a>(apps: &'a Apps, resolved: &str) -> Option<&'a DebApp> {
    let rest = resolved.strip_prefix("/nix/store/")?;
    let dir = rest.split('/').next()?;
    let name = dir.split_once('-')?.1;
    apps.debs
        .iter()
        .find(|d| name == format!("{}-{}", d.id, d.version))
}

/// dpkg's "not found" line for `-S`.
/// Whether gimbald's answer means the password prompt was dismissed or
/// refused, which a launcher hears as pkexec's 126 ("cancelled"). gimbald
/// says "Not allowed: the password wasn't given, …" (its NotAuthorized
/// error, without the D-Bus prefix); polkit's own words are accepted too.
pub fn cancelled(message: &str) -> bool {
    let m = message.to_lowercase();
    m.starts_with("not allowed")
        || m.contains("password wasn't given")
        || m.contains("not authorized")
        || m.contains("dismissed")
        || m.contains("cancel")
}

pub fn not_found(path: &str) -> String {
    format!("dpkg-query: no path found matching pattern {path}\n")
}

/// Where a downloaded `.deb` came from, by the bridge list's pattern and the
/// file name (`deckcraft-0.20.0-linux-x86_64.deb`).
pub fn asset_url(bridged: &Bridged, file: &str) -> Option<String> {
    let pattern = bridged.asset_url.as_str();
    if pattern.is_empty() {
        return None;
    }
    let file = file.rsplit('/').next()?;
    let cut = file
        .char_indices()
        .find(|(i, c)| *c == '-' && file[i + 1..].starts_with(|d: char| d.is_ascii_digit()))?
        .0;
    let stem = &file[..cut];
    let version: String = file[cut + 1..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '+' || *c == '~')
        .collect();
    let version = version.trim_end_matches('.');
    if stem.is_empty() || version.is_empty() {
        return None;
    }
    let repo = bridged.repos.get(stem).map(String::as_str).unwrap_or(stem);
    let url = pattern
        .replace("{repo}", repo)
        .replace("{file}", file)
        .replace("{stem}", stem)
        .replace("{version}", version);
    url.starts_with("https://").then_some(url)
}

/// Removes only what this bridge put in: others are refused by name.
pub fn removable<'a>(
    apps: &Apps,
    bridge: &str,
    packages: &'a [String],
) -> Result<Vec<&'a str>, String> {
    let mut out = Vec::new();
    for p in packages {
        let name = p.split(':').next().unwrap_or(p);
        match apps.deb(name) {
            Some(d) if d.updated_by.as_deref() == Some(bridge) => out.push(name),
            Some(_) => {
                return Err(format!(
                    "{name} was installed by Gimbal Manager, not through this app; remove it in Gimbal Manager's Library."
                ));
            }
            None => return Err(format!("{name} isn't installed.")),
        }
    }
    Ok(out)
}

/// A `.deb` version as people read it: without a `-1` packaging revision.
pub fn short_version(v: &str) -> &str {
    match v.rsplit_once('-') {
        Some((up, rev))
            if !up.is_empty() && !rev.is_empty() && rev.bytes().all(|b| b.is_ascii_digit()) =>
        {
            up
        }
        _ => v,
    }
}

/// History's record of an install the bridge asked for: "ArtCraft Launcher
/// installed PhotoCraft 0.24.3." (M30 AB4: so it's clear who asked).
pub fn installed_by(bridge: &str, apps: &[String]) -> String {
    match apps {
        [] => format!("{bridge} installed nothing."),
        [one] => format!("{bridge} installed {one}."),
        [rest @ .., last] => format!(
            "{bridge} installed {} apps: {} and {last}.",
            apps.len(),
            rest.join(", ")
        ),
    }
}

/// After going back in History: what each bridged launcher will see of
/// the apps it manages, so a launcher offering an update again isn't a
/// surprise. `None` when going back changed none of them.
pub fn went_back_note(before: &Apps, after: &Apps, bridges: &List) -> Option<String> {
    let mut by: BTreeMap<&str, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for d in &before.debs {
        let Some(b) = d.updated_by.as_deref() else {
            continue;
        };
        match after.deb(&d.id) {
            Some(a) if a.version != d.version => {
                by.entry(b)
                    .or_default()
                    .0
                    .push(format!("{} {}", d.id, short_version(&a.version)))
            }
            Some(_) => {}
            None => by.entry(b).or_default().1.push(d.id.clone()),
        }
    }
    let sentences: Vec<String> = by
        .into_iter()
        .map(|(b, (changed, gone))| {
            let name = bridges.get(b).map_or(b, |x| x.name.as_str());
            let mut parts = Vec::new();
            if !changed.is_empty() {
                parts.push(format!("{} again and offer the update", join_and(&changed)));
            }
            if !gone.is_empty() {
                parts.push(format!("that {} isn't installed", join_and(&gone)));
            }
            format!("{name} will see {}.", parts.join(", and "))
        })
        .collect();
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_says_who_asked_and_what_going_back_means() {
        assert_eq!(short_version("0.24.3-1"), "0.24.3");
        assert_eq!(short_version("26.2.12"), "26.2.12");
        assert_eq!(short_version("1.0-beta"), "1.0-beta");
        assert_eq!(
            installed_by("ArtCraft Launcher", &["PhotoCraft 0.24.3".into()]),
            "ArtCraft Launcher installed PhotoCraft 0.24.3."
        );
        assert_eq!(
            installed_by(
                "ArtCraft Launcher",
                &["PhotoCraft 0.24.2".into(), "WordCraft 0.20.2".into()]
            ),
            "ArtCraft Launcher installed 2 apps: PhotoCraft 0.24.2 and WordCraft 0.20.2."
        );
        let deb = |id: &str, v: &str, by: Option<&str>| crate::apps::DebApp {
            id: id.into(),
            version: v.into(),
            updated_by: by.map(Into::into),
            ..Default::default()
        };
        let before = Apps {
            version: 1,
            debs: vec![
                deb("photocraft", "0.24.3-1", Some("artcraft-launcher")),
                deb("anicraft", "0.3.0-1", Some("artcraft-launcher")),
                deb("zoom", "6.0", None),
            ],
            ..Default::default()
        };
        let after = Apps {
            version: 1,
            debs: vec![
                deb("photocraft", "0.24.2-1", Some("artcraft-launcher")),
                deb("zoom", "5.0", None),
            ],
            ..Default::default()
        };
        let bridges: List = [(
            "artcraft-launcher".to_string(),
            Bridged {
                name: "ArtCraft Launcher".into(),
                ..Default::default()
            },
        )]
        .into();
        assert_eq!(
            went_back_note(&before, &after, &bridges).as_deref(),
            Some(
                "ArtCraft Launcher will see photocraft 0.24.2 again and offer the update, and that anicraft isn't installed."
            )
        );
        assert_eq!(went_back_note(&before, &before, &bridges), None);
    }

    #[test]
    fn a_refused_password_is_cancelled() {
        // gimbald's NotAuthorized message, as the client hands it on.
        assert!(cancelled(
            "Not allowed: the password wasn't given, or this account can't change the system."
        ));
        assert!(cancelled("Request dismissed"));
        assert!(!cancelled("The .deb couldn't be read."));
        assert!(!cancelled("Gimbal is already making a change."));
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_launchers_own_calls_are_read() {
        // Seen in the build VM (M30 step 0).
        assert_eq!(
            parse(
                "pkexec",
                &s(&[
                    "/usr/bin/apt-get",
                    "-o",
                    "DPkg::Lock::Timeout=60",
                    "install",
                    "-y",
                    "--allow-downgrades",
                    "/home/k/.cache/x/deckcraft-0.20.0-linux-x86_64.deb"
                ])
            ),
            Call::Pkexec(s(&[
                "/usr/bin/apt-get",
                "-o",
                "DPkg::Lock::Timeout=60",
                "install",
                "-y",
                "--allow-downgrades",
                "/home/k/.cache/x/deckcraft-0.20.0-linux-x86_64.deb"
            ]))
        );
        assert_eq!(
            parse(
                "apt-get",
                &s(&[
                    "-o",
                    "DPkg::Lock::Timeout=60",
                    "install",
                    "-y",
                    "--allow-downgrades",
                    "/tmp/a.deb",
                    "/tmp/b.deb"
                ])
            ),
            Call::Install(s(&["/tmp/a.deb", "/tmp/b.deb"]))
        );
        assert_eq!(
            parse(
                "apt-get",
                &s(&["-o", "DPkg::Lock::Timeout=60", "remove", "-y", "photocraft"])
            ),
            Call::Remove(s(&["photocraft"]))
        );
        assert_eq!(
            parse("dpkg", &s(&["-r", "photocraft"])),
            Call::Remove(s(&["photocraft"]))
        );
        assert_eq!(
            parse(
                "dpkg-query",
                &s(&["-W", "-f", "${Package}|${db:Status-Status}|${Version}\\n"])
            ),
            Call::Show {
                format: "${Package}|${db:Status-Status}|${Version}\\n".into(),
                packages: vec![]
            }
        );
        assert_eq!(
            parse(
                "dpkg-query",
                &s(&["-S", "/run/current-system/sw/bin/photocraft"])
            ),
            Call::Search(s(&["/run/current-system/sw/bin/photocraft"]))
        );
    }

    #[test]
    fn anything_else_is_refused_not_guessed() {
        for (name, args) in [
            ("apt-get", vec!["update"]),
            ("apt-get", vec!["install", "photocraft"]),
            ("apt-get", vec!["install", "/tmp/evil.sh"]),
            ("apt-get", vec!["--purge", "autoremove"]),
            ("dpkg", vec!["--configure", "-a"]),
            ("dpkg-query", vec!["-L", "x"]),
            ("pkexec", vec!["bash"]),
            ("sudo", vec![]),
        ] {
            assert!(
                matches!(parse(name, &s(&args)), Call::Refused(_)),
                "{name} {args:?}"
            );
        }
    }

    fn apps() -> Apps {
        Apps::parse(Some(
            r#"{"version":1,"debs":[
              {"id":"photocraft","version":"0.24.3-1","maintainer":"","summary":"","file":"f","sha256":"","size":1,"updatedBy":"artcraft-launcher"},
              {"id":"zoom","version":"7.2-1","maintainer":"","summary":"","file":"z","sha256":"","size":1}]}"#,
        ))
        .unwrap()
    }

    #[test]
    fn dpkg_query_answers_from_apps_json() {
        let a = apps();
        let (out, code) = show(&a, "${Package}|${db:Status-Status}|${Version}\\n", &[]).unwrap();
        assert_eq!(out, "photocraft|installed|0.24.3-1\nzoom|installed|7.2-1\n");
        assert_eq!(code, 0);
        let (out, code) = show(&a, "${Version}\\n", &s(&["photocraft", "nope"])).unwrap();
        assert_eq!((out.as_str(), code), ("0.24.3-1\n", 1));
        assert!(show(&a, "${Maintainer}", &[]).is_err());
        let o = owner(
            &a,
            "/nix/store/q0gmg7wzn8js6pcl8jn52npgl55cwy4d-photocraft-0.24.3-1/bin/photocraft",
        );
        assert_eq!(o.map(|d| d.id.as_str()), Some("photocraft"));
        assert!(owner(&a, "/nix/store/abc-photocraft-0.24.2-1/bin/photocraft").is_none());
        assert!(owner(&a, "/usr/bin/photocraft").is_none());
    }

    #[test]
    fn only_this_bridges_apps_are_removed() {
        let a = apps();
        assert_eq!(
            removable(&a, "artcraft-launcher", &s(&["photocraft"])).unwrap(),
            ["photocraft"]
        );
        assert!(
            removable(&a, "artcraft-launcher", &s(&["zoom"]))
                .unwrap_err()
                .contains("Library")
        );
        assert!(removable(&a, "other", &s(&["photocraft"])).is_err());
    }

    #[test]
    fn where_a_download_came_from() {
        let p = Bridged {
            name: "ArtCraft Launcher".into(),
            asset_url: "https://github.com/storytold/{repo}/releases/download/v{version}/{file}"
                .into(),
            repos: [(
                "artcraft-launcher".to_string(),
                "craft-launcher".to_string(),
            )]
            .into(),
            programs: vec![],
        };
        assert_eq!(p.programs_or("artcraft-launcher"), ["artcraft-launcher"]);
        assert_eq!(
            asset_url(
                &p,
                "/home/k/.cache/artcraft-launcher/downloads/deckcraft-0.20.0-linux-x86_64.deb"
            )
            .as_deref(),
            Some(
                "https://github.com/storytold/deckcraft/releases/download/v0.20.0/deckcraft-0.20.0-linux-x86_64.deb"
            )
        );
        assert_eq!(
            asset_url(&p, "artcraft-launcher-0.20.7-linux-x86_64.deb").as_deref(),
            Some(
                "https://github.com/storytold/craft-launcher/releases/download/v0.20.7/artcraft-launcher-0.20.7-linux-x86_64.deb"
            )
        );
        assert_eq!(asset_url(&Bridged::default(), "x-1.deb"), None);
        assert_eq!(asset_url(&p, "noversion.deb"), None);
    }
}
