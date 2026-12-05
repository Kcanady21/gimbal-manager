// SPDX-License-Identifier: GPL-3.0-or-later
//! Flatpak, as Gimbal Manager sees it (gimbal-manager-prompts/
//! P5b-flatpaks-and-search.md, F1-F9): the `flatpak` command's machine-
//! readable output, refs, `.flatpakref` files, and an app's access in plain
//! words. Flatpak keeps the only record of what's installed (F1), so nothing
//! here is written anywhere. No I/O.

/// `flatpak list --app --columns=…`: the fields `parse_list` reads, in order.
pub const LIST_COLUMNS: &str = "application,name,version,branch,arch,origin,installation";

/// `flatpak remote-ls --updates --app --columns=…`, in `parse_updates`' order.
pub const UPDATE_COLUMNS: &str = "application,version,branch,arch,origin,ref";

/// The only remote Gimbal installs from (F9).
pub const FLATHUB: &str = "flathub";
pub const FLATHUB_URL: &str = "https://dl.flathub.org/repo/";

/// Where an app is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Installation {
    /// `/var/lib/flatpak`: one copy for every account (F7's default).
    System,
    /// `~/.local/share/flatpak`: just for this account.
    User,
}

impl Installation {
    /// The command-line switch.
    pub fn flag(self) -> &'static str {
        match self {
            Installation::System => "--system",
            Installation::User => "--user",
        }
    }
}

/// An installed app, from `flatpak list`.
#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub version: String,
    pub branch: String,
    pub arch: String,
    pub origin: String,
    pub installation: Installation,
}

impl Installed {
    /// `app/ID/ARCH/BRANCH`.
    pub fn app_ref(&self) -> String {
        format!("app/{}/{}/{}", self.id, self.arch, self.branch)
    }

    /// The name to show: Flatpak's, else the id's last part.
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            self.id.rsplit('.').next().unwrap_or(&self.id)
        } else {
            &self.name
        }
    }
}

fn fields(line: &str) -> Vec<&str> {
    line.split('\t').map(str::trim).collect()
}

/// Reads `flatpak list --app --columns=LIST_COLUMNS` (tab-separated; empty
/// fields allowed). Rows without an id or with an unknown installation are
/// skipped.
pub fn parse_list(text: &str) -> Vec<Installed> {
    text.lines()
        .filter_map(|line| {
            let f = fields(line);
            if f.len() < 7 || f[0].is_empty() || !f[0].contains('.') {
                return None;
            }
            let installation = match f[6] {
                "system" => Installation::System,
                "user" => Installation::User,
                _ => return None,
            };
            Some(Installed {
                id: f[0].to_string(),
                name: f[1].to_string(),
                version: f[2].to_string(),
                branch: f[3].to_string(),
                arch: f[4].to_string(),
                origin: f[5].to_string(),
                installation,
            })
        })
        .collect()
}

/// An available update, from `flatpak remote-ls --updates`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Update {
    pub id: String,
    pub version: String,
    pub branch: String,
    pub arch: String,
    pub origin: String,
    pub app_ref: String,
}

/// Reads `flatpak remote-ls --updates --app --columns=UPDATE_COLUMNS`.
pub fn parse_updates(text: &str) -> Vec<Update> {
    text.lines()
        .filter_map(|line| {
            let f = fields(line);
            if f.len() < 6 || f[0].is_empty() || !f[5].starts_with("app/") {
                return None;
            }
            Some(Update {
                id: f[0].to_string(),
                version: f[1].to_string(),
                branch: f[2].to_string(),
                arch: f[3].to_string(),
                origin: f[4].to_string(),
                app_ref: f[5].to_string(),
            })
        })
        .collect()
}

/// `app/ID/ARCH/BRANCH` or `runtime/ID/ARCH/BRANCH`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub runtime: bool,
    pub id: String,
    pub arch: String,
    pub branch: String,
}

impl Ref {
    pub fn parse(text: &str) -> Option<Ref> {
        let mut parts = text.trim().split('/');
        let runtime = match parts.next()? {
            "app" => false,
            "runtime" => true,
            _ => return None,
        };
        let id = parts.next()?;
        let arch = parts.next()?;
        let branch = parts.next()?;
        if parts.next().is_some() || !valid_id(id) || arch.is_empty() || branch.is_empty() {
            return None;
        }
        Some(Ref {
            runtime,
            id: id.to_string(),
            arch: arch.to_string(),
            branch: branch.to_string(),
        })
    }

    /// The ref for an app on Flathub's stable branch for this computer.
    pub fn flathub_app(id: &str) -> Ref {
        Ref {
            runtime: false,
            id: id.to_string(),
            arch: "x86_64".into(),
            branch: "stable".into(),
        }
    }
}

impl std::fmt::Display for Ref {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = if self.runtime { "runtime" } else { "app" };
        write!(f, "{kind}/{}/{}/{}", self.id, self.arch, self.branch)
    }
}

/// A Flatpak application id: reverse-DNS, at least three parts, letters,
/// digits, `_` and `-` only. Anything else never reaches a command line.
pub fn valid_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    id.len() <= 255
        && parts.len() >= 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with(|c: char| c.is_ascii_digit())
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

/// `flatpak remote-info` for one app (run with `LC_ALL=C.UTF-8`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteInfo {
    pub version: String,
    pub license: String,
    pub download_size: String,
    pub installed_size: String,
    pub runtime: String,
}

/// Reads `flatpak remote-info`'s "Key: value" lines. Sizes keep Flatpak's
/// own wording ("23.4 MB"), with its no-break space made plain.
pub fn parse_remote_info(text: &str) -> RemoteInfo {
    let mut info = RemoteInfo::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim().replace('\u{a0}', " ");
        match key.trim() {
            "Version" => info.version = value,
            "License" => info.license = value,
            "Download Size" | "Download size" => info.download_size = value,
            "Installed Size" | "Installed size" => info.installed_size = value,
            "Runtime" => info.runtime = value,
            _ => {}
        }
    }
    info
}

/// The groups of a key file (`metadata`, `.flatpakref`): group -> key ->
/// value. Comments and blank lines are skipped; later keys win.
fn key_file(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            groups.push((name.to_string(), Vec::new()));
        } else if let (Some((key, value)), Some(group)) = (line.split_once('='), groups.last_mut())
        {
            group
                .1
                .push((key.trim().to_string(), value.trim().to_string()));
        }
    }
    groups
}

fn get<'a>(
    groups: &'a [(String, Vec<(String, String)>)],
    group: &str,
    key: &str,
) -> Option<&'a str> {
    groups
        .iter()
        .filter(|(g, _)| g == group)
        .flat_map(|(_, kv)| kv.iter())
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn list(value: Option<&str>) -> Vec<String> {
    value
        .unwrap_or("")
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

const ALL_FILES: &str = "Can read and change all files on this computer";
const HOME_RW: &str = "Can read and change everything in your home folder";
const HOME_RO: &str = "Can read everything in your home folder";
const ONLY_GIVEN: &str = "Can only see files you give it";
const SPAWN: &str = "Can run programs outside its sandbox";
const ALL_DEVICES: &str = "Can use all devices (cameras, game controllers, USB devices)";
const NETWORK: &str = "Can use the internet";
const X11: &str = "Uses the older X11 display system, where apps can see other windows";

/// The user folders F8 names, by Flatpak's word for them.
const FOLDERS: [(&str, &str); 6] = [
    ("xdg-download", "Downloads"),
    ("xdg-documents", "Documents"),
    ("xdg-pictures", "Pictures"),
    ("xdg-music", "Music"),
    ("xdg-videos", "Videos"),
    ("xdg-desktop", "Desktop"),
];

/// What an app can reach, in plain words (F8), from its `metadata`
/// (`flatpak remote-info --show-metadata`). The strongest file access only;
/// permissions outside F8's mapping aren't listed. Never says an app is safe.
pub fn access_lines(metadata: &str) -> Vec<String> {
    let groups = key_file(metadata);
    let filesystems: Vec<String> = list(get(&groups, "Context", "filesystems"))
        .into_iter()
        .filter(|f| !f.starts_with('!'))
        .collect();
    let mut lines: Vec<String> = Vec::new();

    let (mut all, mut home_rw, mut home_ro) = (false, false, false);
    let mut folders: Vec<(&str, bool)> = Vec::new(); // (name, read-only)
    for entry in &filesystems {
        let (base, mode) = entry.split_once(':').unwrap_or((entry, "rw"));
        let base = base.trim_end_matches('/');
        let ro = mode == "ro";
        match base {
            "host" | "host-os" | "host-etc" | "" => all = true,
            "home" | "~" => {
                if ro {
                    home_ro = true;
                } else {
                    home_rw = true;
                }
            }
            other => {
                if let Some((_, name)) = FOLDERS.iter().find(|(k, _)| *k == other) {
                    folders.push((name, ro));
                }
            }
        }
    }
    if all {
        lines.push(ALL_FILES.into());
    } else if home_rw {
        lines.push(HOME_RW.into());
    } else if home_ro {
        lines.push(HOME_RO.into());
    }
    if !all && !home_rw {
        // A read-only folder says nothing the home folder line hasn't.
        let shown: Vec<(&str, bool)> = folders
            .iter()
            .filter(|(_, ro)| !(home_ro && *ro))
            .copied()
            .collect();
        let names: Vec<&str> = shown.iter().map(|(n, _)| *n).collect();
        let verb = if shown.iter().all(|(_, ro)| *ro) {
            "Can read"
        } else {
            "Can read and change"
        };
        match names.as_slice() {
            [] => {}
            [one] => lines.push(format!("{verb} your {one} folder")),
            [rest @ .., last] => lines.push(format!(
                "{verb} your {} and {last} folders",
                rest.join(", ")
            )),
        }
    }
    if filesystems.is_empty() {
        lines.push(ONLY_GIVEN.into());
    }
    if get(&groups, "Session Bus Policy", "org.freedesktop.Flatpak") == Some("talk") {
        lines.push(SPAWN.into());
    }
    if list(get(&groups, "Context", "devices"))
        .iter()
        .any(|d| d == "all")
    {
        lines.push(ALL_DEVICES.into());
    }
    if list(get(&groups, "Context", "shared"))
        .iter()
        .any(|s| s == "network")
    {
        lines.push(NETWORK.into());
    }
    let sockets = list(get(&groups, "Context", "sockets"));
    if sockets.iter().any(|s| s == "x11")
        && !sockets
            .iter()
            .any(|s| s == "wayland" || s == "fallback-x11")
    {
        lines.push(X11.into());
    }
    lines
}

/// A `.flatpakref` file: what Flathub's website "Install" button downloads.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatpakRef {
    pub id: String,
    pub branch: String,
    pub title: String,
}

/// Reads a `.flatpakref` (F9). Only apps from Flathub are accepted.
pub fn parse_flatpakref(text: &str) -> Result<FlatpakRef, String> {
    let groups = key_file(text);
    if !groups.iter().any(|(g, _)| g == "Flatpak Ref") {
        return Err("This isn't a Flatpak install file.".into());
    }
    let field = |k| get(&groups, "Flatpak Ref", k).unwrap_or("");
    if field("IsRuntime").eq_ignore_ascii_case("true") {
        return Err("This file installs a Flatpak runtime, not an app.".into());
    }
    let url = field("Url").trim_end_matches('/');
    if url != FLATHUB_URL.trim_end_matches('/') {
        return Err("Gimbal only installs Flatpaks from Flathub.".into());
    }
    let id = field("Name");
    if !valid_id(id) {
        return Err("This Flatpak install file doesn't name an app.".into());
    }
    let branch = match field("Branch") {
        "" => "stable",
        b if b
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) =>
        {
            b
        }
        _ => return Err("This Flatpak install file doesn't name an app.".into()),
    };
    Ok(FlatpakRef {
        id: id.to_string(),
        branch: branch.to_string(),
        title: field("Title").to_string(),
    })
}

/// Whether a file's text looks like a `.flatpakref` (chosen by content, as
/// `.deb`s and AppImages are).
pub fn looks_like_flatpakref(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        == Some("[Flatpak Ref]")
}

/// A line of `--noninteractive` output as a stage: "Installing
/// app/org.x.Y/x86_64/stable" -> "Installing org.x.Y". Other lines: `None`.
pub fn stage(line: &str) -> Option<String> {
    let line = line.trim();
    for verb in ["Installing", "Updating", "Uninstalling"] {
        if let Some(rest) = line.strip_prefix(verb).map(str::trim)
            && let Some(r) = Ref::parse(rest)
        {
            let what = if r.runtime {
                format!("{} (shared parts)", r.id)
            } else {
                r.id
            };
            return Some(format!("{verb} {what}"));
        }
    }
    None
}

/// A failed command's output as plain words (F5): a refusal from polkit,
/// else Flatpak's own last error line.
pub fn plain_error(output: &str) -> String {
    if output.contains("not allowed for user") || output.contains("Not authorized") {
        return "You didn't allow the change.".into();
    }
    output
        .lines()
        .rev()
        .map(str::trim)
        .find_map(|l| {
            l.strip_prefix("error:")
                .or_else(|| l.strip_prefix("Error:"))
                .map(|e| e.trim().to_string())
        })
        .or_else(|| {
            output
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "Flatpak didn't say why.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Recorded in the build VM, Dec 4, 2026, Flatpak 1.18.4
    // (gimbal-nix-prompts/p5b-logs/recorded/).
    const LIST: &str =
        "org.localsend.localsend_app\tLocalSend\t1.18.2\tstable\tx86_64\tflathub\tsystem\n";
    const UPDATES: &str = "org.localsend.localsend_app\t1.19.0\tstable\tx86_64\tflathub\tapp/org.localsend.localsend_app/x86_64/stable\n";
    const REMOTE_INFO: &str = "\nLocalSend - Share files to nearby devices\n\n            ID: org.localsend.localsend_app\n           Ref: app/org.localsend.localsend_app/x86_64/stable\n          Arch: x86_64\n        Branch: stable\n       Version: 1.19.0\n       License: Apache-2.0\n    Collection: org.flathub.Stable\n Download Size: 23.4\u{a0}MB\nInstalled Size: 58.0\u{a0}MB\n       Runtime: org.freedesktop.Platform/x86_64/26.08\n           Sdk: org.freedesktop.Sdk/x86_64/26.08\n\n        Commit: aa216e9e6d8d99b323ff948b2d88b4aebb0af6572e0d716d2f23eb8294531bcd\n          Date: 2026-12-03 02:33:45 +0000\n";
    const METADATA: &str = "[Application]\nname=org.localsend.localsend_app\nruntime=org.freedesktop.Platform/x86_64/26.08\ncommand=localsend\n\n[Context]\nshared=ipc;network;\nsockets=fallback-x11;wayland;\ndevices=dri;\nfilesystems=xdg-download;\n\n[Session Bus Policy]\norg.kde.StatusNotifierWatcher=talk\n\n[System Bus Policy]\norg.freedesktop.NetworkManager=talk\n";
    const REFUSED: &str = "Installing runtime/org.freedesktop.Platform/x86_64/26.08\nF: Failed to get revokefs-fuse socket from system-helper: Flatpak system operation GetRevokefsFd not allowed for user\nError: Failed to install org.freedesktop.Platform: Flatpak system operation Deploy not allowed for user\n";
    const MISSING: &str = "error: No installed refs found for ‘org.nope.Nope’ with arch ‘x86_64’ with branch ‘stable’\n";

    #[test]
    fn the_list_is_read_with_both_installations() {
        let text = format!(
            "{LIST}org.example.Tool\t\t\tstable\tx86_64\tflathub\tuser\nbad line\n\tNo id\t1\tstable\tx86_64\tflathub\tsystem\norg.x.Y\tY\t1\tstable\tx86_64\tflathub\tother\n"
        );
        let apps = parse_list(&text);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].id, "org.localsend.localsend_app");
        assert_eq!(apps[0].name, "LocalSend");
        assert_eq!(apps[0].version, "1.18.2");
        assert_eq!(apps[0].installation, Installation::System);
        assert_eq!(
            apps[0].app_ref(),
            "app/org.localsend.localsend_app/x86_64/stable"
        );
        assert_eq!(apps[1].installation, Installation::User);
        assert_eq!(apps[1].display_name(), "Tool");
        assert_eq!(apps[1].version, "");
    }

    #[test]
    fn updates_are_read_and_runtimes_left_out() {
        let text = format!(
            "{UPDATES}org.freedesktop.Platform\t\t26.08\tx86_64\tflathub\truntime/org.freedesktop.Platform/x86_64/26.08\n"
        );
        let u = parse_updates(&text);
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].version, "1.19.0");
        assert_eq!(
            u[0].app_ref,
            "app/org.localsend.localsend_app/x86_64/stable"
        );
        assert!(parse_updates("exit=0\n").is_empty());
    }

    #[test]
    fn refs_parse_and_print() {
        let r = Ref::parse("app/org.localsend.localsend_app/x86_64/stable").unwrap();
        assert!(!r.runtime);
        assert_eq!(
            r.to_string(),
            "app/org.localsend.localsend_app/x86_64/stable"
        );
        assert!(
            Ref::parse("runtime/org.freedesktop.Platform/x86_64/26.08")
                .unwrap()
                .runtime
        );
        for bad in [
            "app/org.x/x86_64/stable",
            "app/org.x.Y/x86_64",
            "app/org.x.Y/x86_64/stable/extra",
            "lib/org.x.Y/x86_64/stable",
            "app/org.x.Y;rm/x86_64/stable",
            "app/../x86_64/stable",
        ] {
            assert_eq!(Ref::parse(bad), None, "{bad}");
        }
        assert_eq!(
            Ref::flathub_app("org.x.Y").to_string(),
            "app/org.x.Y/x86_64/stable"
        );
    }

    #[test]
    fn ids() {
        assert!(valid_id("com.moonlight_stream.Moonlight"));
        assert!(valid_id("org.kde.krita"));
        assert!(!valid_id("org.kde"));
        assert!(!valid_id("org..krita"));
        assert!(!valid_id("org.kde.$(x)"));
        assert!(!valid_id("org.kde.1x"));
    }

    #[test]
    fn remote_info_is_read() {
        let i = parse_remote_info(REMOTE_INFO);
        assert_eq!(i.version, "1.19.0");
        assert_eq!(i.license, "Apache-2.0");
        assert_eq!(i.download_size, "23.4 MB");
        assert_eq!(i.installed_size, "58.0 MB");
        assert_eq!(i.runtime, "org.freedesktop.Platform/x86_64/26.08");
    }

    fn ctx(lines: &str) -> String {
        format!("[Application]\nname=org.x.Y\n\n[Context]\n{lines}\n")
    }

    #[test]
    fn localsend_s_real_access() {
        assert_eq!(
            access_lines(METADATA),
            [
                "Can read and change your Downloads folder",
                "Can use the internet"
            ]
        );
    }

    #[test]
    fn every_row_of_the_mapping() {
        assert_eq!(access_lines(&ctx("filesystems=host;")), [ALL_FILES]);
        assert_eq!(access_lines(&ctx("filesystems=/;")), [ALL_FILES]);
        assert_eq!(access_lines(&ctx("filesystems=host-os;home;")), [ALL_FILES]);
        assert_eq!(access_lines(&ctx("filesystems=home;")), [HOME_RW]);
        assert_eq!(access_lines(&ctx("filesystems=~;")), [HOME_RW]);
        assert_eq!(access_lines(&ctx("filesystems=home:ro;")), [HOME_RO]);
        assert_eq!(
            access_lines(&ctx("filesystems=xdg-download;xdg-pictures:ro;xdg-music;")),
            ["Can read and change your Downloads, Pictures and Music folders"]
        );
        assert_eq!(
            access_lines(&ctx("filesystems=xdg-documents:ro;")),
            ["Can read your Documents folder"]
        );
        assert_eq!(
            access_lines(&ctx("filesystems=home:ro;xdg-download;")),
            [HOME_RO, "Can read and change your Downloads folder"]
        );
        assert_eq!(
            access_lines(&ctx("shared=network;ipc;")),
            [ONLY_GIVEN, NETWORK]
        );
        assert_eq!(
            access_lines(&ctx("devices=all;")),
            [ONLY_GIVEN, ALL_DEVICES]
        );
        assert_eq!(access_lines(&ctx("devices=dri;")), [ONLY_GIVEN]);
        assert_eq!(access_lines(&ctx("sockets=x11;")), [ONLY_GIVEN, X11]);
        assert_eq!(access_lines(&ctx("sockets=x11;wayland;")), [ONLY_GIVEN]);
        assert_eq!(
            access_lines(&ctx("sockets=fallback-x11;wayland;")),
            [ONLY_GIVEN]
        );
        let spawn = format!(
            "{}\n[Session Bus Policy]\norg.freedesktop.Flatpak=talk\n",
            ctx("filesystems=home;")
        );
        assert_eq!(access_lines(&spawn), [HOME_RW, SPAWN]);
    }

    #[test]
    fn unknown_and_negated_entries_are_left_out() {
        // Not in F8's mapping: listed as nothing, but they are file access,
        // so "only files you give it" isn't claimed.
        assert!(access_lines(&ctx("filesystems=xdg-config/kdeglobals:ro;/media;")).is_empty());
        assert_eq!(access_lines(&ctx("filesystems=!home;")), [ONLY_GIVEN]);
        assert_eq!(access_lines("[Application]\nname=org.x.Y\n"), [ONLY_GIVEN]);
    }

    #[test]
    fn flatpakref_files() {
        let good = "[Flatpak Ref]\nName=com.moonlight_stream.Moonlight\nBranch=stable\nTitle=Moonlight\nUrl=https://dl.flathub.org/repo/\nRuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo\nIsRuntime=false\nGPGKey=mQINBFlD2sABEADsiUZUO\n";
        assert!(looks_like_flatpakref(good));
        let r = parse_flatpakref(good).unwrap();
        assert_eq!(r.id, "com.moonlight_stream.Moonlight");
        assert_eq!(r.branch, "stable");
        assert_eq!(r.title, "Moonlight");
        assert_eq!(
            parse_flatpakref(&good.replace("dl.flathub.org/repo/", "example.com/repo/")),
            Err("Gimbal only installs Flatpaks from Flathub.".into())
        );
        assert!(parse_flatpakref(&good.replace("IsRuntime=false", "IsRuntime=true")).is_err());
        assert!(
            parse_flatpakref(&good.replace("Name=com.moonlight_stream.Moonlight", "Name=bad"))
                .is_err()
        );
        assert!(parse_flatpakref(&good.replace("Branch=stable", "Branch=a/b")).is_err());
        assert!(parse_flatpakref("[Desktop Entry]\nName=x\n").is_err());
        assert!(!looks_like_flatpakref("!<arch>\ndebian-binary"));
    }

    #[test]
    fn stages_and_errors() {
        assert_eq!(
            stage("Installing app/org.localsend.localsend_app/x86_64/stable").as_deref(),
            Some("Installing org.localsend.localsend_app")
        );
        assert_eq!(
            stage("Uninstalling runtime/org.freedesktop.Platform/x86_64/26.08").as_deref(),
            Some("Uninstalling org.freedesktop.Platform (shared parts)")
        );
        assert_eq!(stage("F: something"), None);
        assert_eq!(plain_error(REFUSED), "You didn't allow the change.");
        assert_eq!(
            plain_error(MISSING),
            "No installed refs found for ‘org.nope.Nope’ with arch ‘x86_64’ with branch ‘stable’"
        );
        assert_eq!(plain_error(""), "Flatpak didn't say why.");
    }
}
