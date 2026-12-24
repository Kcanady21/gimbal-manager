// SPDX-License-Identifier: GPL-3.0-or-later
//! Restore (gimbal-manager-prompts/M24-export-restore.md, ER3, ER8–ER10):
//! the rules for bringing a home folder and Gimbal's choices over, in plain
//! data.
//!
//! - **Staging:** the home folder is unpacked into
//!   `~/.local/share/gimbal-restore/staged/` and put in place at the next
//!   restart by `gimbal-client finish-restore`, before Home Manager and the
//!   login screen. What was there goes to `replaced/`.
//! - **From another Linux only:** settings that clash with Gimbal's go to
//!   `set-aside/` instead ([`set_aside`]).
//! - **"Same kind as before"** (Kyle, Dec 7): an app comes back the way it
//!   was installed. Only apps Gimbal bundles natively that the old system had
//!   as Flatpaks have their profiles moved ([`PROFILE_MOVES`]) and aren't
//!   reinstalled as Flatpaks ([`BUNDLED_FLATPAKS`]).

use serde::{Deserialize, Serialize};

use crate::apps::Apps;
use crate::drives::DrivesFile;

/// The restore's own folder, from the home folder.
pub const DIR: &str = ".local/share/gimbal-restore";
pub const STAGED: &str = "staged";
pub const REPLACED: &str = "replaced";
pub const SET_ASIDE: &str = "set-aside";
/// Present while a restore waits for the restart ([`Pending`]).
pub const PENDING: &str = "pending";
/// Written by the restart, read by the page ([`Report`]).
pub const REPORT: &str = "report.json";
/// The one-time autostart entry that opens the report after the restart.
pub const REPORT_AUTOSTART: &str = "gimbal-restore-report.desktop";

/// Where the restore came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// An export made by Gimbal Manager.
    #[default]
    Export,
    /// A home folder on a drive with Gimbal OS on it.
    Gimbal,
    /// A home folder from another Linux.
    OtherLinux,
}

/// Folders the restart goes into instead of replacing them whole: the new
/// system already has some of what's inside (Home Manager's links, Gimbal's
/// own files).
pub const SPLIT: [&str; 9] = [
    ".config",
    ".config/autostart",
    ".config/systemd",
    ".config/systemd/user",
    ".local",
    ".local/share",
    ".local/state",
    ".var",
    ".var/app",
];

/// Whether the restart goes into `rel` instead of replacing it whole:
/// [`SPLIT`], and the user units' `.wants`/`.requires` folders (the new
/// system's own startup entries and units stay beside the restored ones;
/// found in the build VM).
pub fn is_split(rel: &str) -> bool {
    SPLIT.contains(&rel)
        || rel.strip_prefix(".config/systemd/user/").is_some_and(|d| {
            !d.contains('/') && (d.ends_with(".wants") || d.ends_with(".requires"))
        })
}

/// Settings another Linux leaves that clash with Gimbal's (ER8), as paths
/// from home. A path ending in `*` matches by its start.
pub const CLASHES: [&str; 37] = [
    ".config/kdeglobals",
    ".config/kwinrc",
    ".config/kwinrulesrc",
    ".config/kwinoutputconfig.json",
    ".config/kglobalshortcutsrc",
    ".config/khotkeysrc",
    ".config/ksmserverrc",
    ".config/kscreenlockerrc",
    ".config/kcminputrc",
    ".config/kded5rc",
    ".config/kded6rc",
    ".config/kdedefaults",
    ".config/plasma*",
    ".config/xfce4",
    ".config/cinnamon*",
    ".config/gnome-session",
    ".config/niri",
    ".config/hypr",
    ".config/sway",
    ".config/i3",
    ".config/waybar",
    ".config/mango",
    ".config/noctalia",
    ".config/dconf",
    ".config/gtk-3.0/settings.ini",
    ".config/gtk-3.0/gtk.css",
    ".config/gtk-4.0/settings.ini",
    ".config/gtk-4.0/gtk.css",
    ".config/mimeapps.list",
    ".config/monitors.xml",
    ".config/environment.d",
    ".config/xsettingsd",
    ".local/share/plasma*",
    ".local/share/kwin",
    ".local/share/gnome-shell",
    ".local/share/applications/mimeapps.list",
    ".config/kwalletrc",
];

/// Whether `rel` is one of [`CLASHES`] (or inside one).
pub fn clashes(rel: &str) -> bool {
    CLASHES.iter().any(|c| match c.strip_suffix('*') {
        Some(start) => {
            rel.starts_with(start)
                && !rel[start.len()..].contains('/')
                && rel.matches('/').count() == start.matches('/').count()
        }
        None => {
            rel == *c
                || rel
                    .strip_prefix(c)
                    .is_some_and(|rest| rest.starts_with('/'))
        }
    })
}

/// An autostart entry or user unit's program: `Exec=`/`TryExec=` or
/// `ExecStart=`'s first word, without systemd's prefixes.
pub fn program(text: &str) -> Option<String> {
    let mut exec = None;
    for line in text.lines() {
        let line = line.trim();
        let value = line
            .strip_prefix("TryExec=")
            .or_else(|| line.strip_prefix("ExecStart="))
            .or_else(|| line.strip_prefix("Exec="));
        if let Some(v) = value {
            let v = v.trim_start_matches(['-', '@', '+', '!', ':']).trim();
            let word = v.split_whitespace().next().unwrap_or("").trim_matches('"');
            if !word.is_empty() && word != "env" {
                // TryExec wins; otherwise the first Exec/ExecStart.
                if line.starts_with("TryExec=") {
                    return Some(word.to_string());
                }
                exec.get_or_insert(word.to_string());
            }
        }
    }
    exec
}

/// Whether an autostart entry or user unit belongs set aside: from another
/// Linux, its program isn't on this system. `found` says whether a program
/// (a path or a name on `PATH`) exists here.
pub fn set_aside_entry(text: &str, found: &dyn Fn(&str) -> bool) -> bool {
    match program(text) {
        Some(p) => !found(&p),
        None => false,
    }
}

/// Whether `rel` is an autostart entry or a user unit (checked one by one).
pub fn is_entry(rel: &str) -> bool {
    let in_dir = |dir: &str| {
        rel.strip_prefix(dir)
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
    };
    (in_dir(".config/autostart/") && rel.ends_with(".desktop"))
        || (in_dir(".config/systemd/user/")
            && [".service", ".timer", ".socket", ".path"]
                .iter()
                .any(|s| rel.ends_with(s)))
}

/// Whether a `.wants` link in `.config/systemd/user/*.wants/` points at a
/// unit that was set aside.
pub fn wants_link_of(rel: &str) -> Option<&str> {
    let rest = rel.strip_prefix(".config/systemd/user/")?;
    let (dir, name) = rest.split_once('/')?;
    (dir.ends_with(".wants") || dir.ends_with(".requires")).then_some(name)
}

/// Flatpak apps Gimbal OS has built in: not reinstalled as Flatpaks.
pub const BUNDLED_FLATPAKS: [&str; 8] = [
    "app.zen_browser.zen",
    "com.mitchellh.ghostty",
    "io.missioncenter.MissionCenter",
    "io.github.celluloid_player.Celluloid",
    "org.gnome.Calculator",
    "org.gnome.DiskUtility",
    "org.gnome.baobab",
    "org.qalculate.Qalculate",
];

pub fn bundled(id: &str) -> bool {
    BUNDLED_FLATPAKS.contains(&id)
}

/// Profiles moved from a Flatpak's folder to where Gimbal's built-in app
/// looks (from home): (Flatpak, native). Only when the native one isn't
/// there yet.
pub const PROFILE_MOVES: [(&str, &str); 6] = [
    (".var/app/app.zen_browser.zen/config/zen", ".config/zen"),
    (".var/app/app.zen_browser.zen/.zen", ".zen"),
    (
        ".var/app/com.mitchellh.ghostty/config/ghostty",
        ".config/ghostty",
    ),
    (
        ".var/app/io.missioncenter.MissionCenter/config/missioncenter",
        ".config/missioncenter",
    ),
    (
        ".var/app/io.github.celluloid_player.Celluloid/config/celluloid",
        ".config/celluloid",
    ),
    (
        ".var/app/org.qalculate.Qalculate/config/qalculate",
        ".config/qalculate",
    ),
];

/// What's waiting for the restart (`pending`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Pending {
    pub version: u32,
    pub kind: Kind,
    /// The source in words: "Kyle's files from kyle-framework…".
    pub source: String,
    pub made: String,
    /// Paths from home the restart puts in place, in order.
    pub entries: Vec<String>,
    /// Paths set aside (from another Linux), for the report.
    pub set_aside: Vec<String>,
    /// Profiles moved (native paths), for the report.
    pub moved: Vec<String>,
    /// What Gimbal's choices and the Flatpak apps came to, for the report.
    pub done: Vec<String>,
    /// What couldn't come over, for the report.
    pub not_brought: Vec<String>,
    /// Apps the old system had from its package manager (another Linux).
    pub old_apps: Vec<String>,
    /// The old username, when it differs (paths in settings).
    pub old_username: String,
    /// The last restart's error, if it stopped half-way.
    pub error: Option<String>,
}

impl Pending {
    pub fn parse(text: &str) -> Option<Pending> {
        serde_json::from_str(text).ok()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }
}

/// What the restart did (`report.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Report {
    pub pending: Pending,
    /// Paths put in place.
    pub restored: Vec<String>,
    /// Paths that were there and went to `replaced/`.
    pub replaced: Vec<String>,
    /// Paths that couldn't be put in place, with why; their copies stay in
    /// `staged/` (a folder the person doesn't own, such as a drive's mount
    /// point, can't be moved aside; found in the build VM).
    pub problems: Vec<String>,
    /// The report was seen (the autostart entry is gone).
    pub seen: bool,
}

impl Report {
    pub fn parse(text: &str) -> Option<Report> {
        serde_json::from_str(text).ok()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// The report's first line.
    pub fn summary(&self) -> String {
        let n = self.restored.len();
        let things = if n == 1 { "item" } else { "items" };
        format!(
            "Brought over from {}: {n} {things} of your home folder.",
            if self.pending.source.is_empty() {
                "your old system"
            } else {
                &self.pending.source
            }
        )
    }
}

/// The restart's order: for each staged path, `rel` from home. Paths in
/// [`SPLIT`] folders are put in one by one.
pub fn entries(staged_tops: &[(String, Vec<String>)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (dir, names) in staged_tops {
        for n in names {
            let rel = if dir.is_empty() {
                n.clone()
            } else {
                format!("{dir}/{n}")
            };
            if !is_split(&rel) {
                out.push(rel);
            }
        }
    }
    out.sort();
    out
}

/// The note shown when the login password may differ (ER10).
pub const KEYRING_NOTE: &str = "If your password here isn't the one you used before, your saved passwords ask for the old one once.";

/// What's never brought (ER10).
pub const NEVER: [&str; 3] = [
    "Wi-Fi networks: join them again.",
    "Bluetooth devices: pair them again.",
    "Printers: add them again.",
];

/// Merges an export's `apps.json` into this system's: what's here stays,
/// what isn't is added. Recipes are set up for `user` (the restoring
/// person). `.deb` files and AppImages whose files didn't arrive
/// (`have_file`) are left out, and so is an app from a flake whose entry
/// gimbald doesn't take (`flake::entry_problem`).
pub fn merge_apps(
    current: &Apps,
    incoming: &Apps,
    user: &str,
    have_file: &dyn Fn(&str) -> bool,
) -> Apps {
    let mut out = current.clone();
    for d in &incoming.debs {
        if out.deb(&d.id).is_none() && have_file(&d.sha256) {
            out.debs.push(d.clone());
        }
    }
    for a in &incoming.appimages {
        if out.appimage(&a.id).is_none() && have_file(&a.sha256) {
            out.appimages.push(a.clone());
        }
    }
    for t in &incoming.tars {
        if out.tar(&t.id).is_none() && have_file(&t.sha256) {
            out.tars.push(t.clone());
        }
    }
    for n in &incoming.nixpkgs {
        if out.nix(&n.attr).is_none() {
            out.nixpkgs.push(n.clone());
        }
    }
    for r in &incoming.recipes {
        out.add_recipe_user(&r.id, &r.name, user, &r.instead_of);
    }
    for t in &incoming.translated {
        if out.translated(&t.id).is_none() {
            out.translated.push(t.clone());
        }
    }
    for f in &incoming.flakes {
        if out.flake(&f.id).is_none() && crate::flake::entry_problem(f).is_none() {
            out.flakes.push(f.clone());
        }
    }
    out
}

/// The export's drives this system keeps (ER8): connected ones (`present`
/// by UUID), owned by the restoring person, not already listed, and not on a
/// mount point already in use. Returns the merged file and the names left
/// out.
pub fn merge_drives(
    current: &DrivesFile,
    incoming: &DrivesFile,
    present: &dyn Fn(&str) -> bool,
    uid: u32,
    gid: u32,
) -> (DrivesFile, Vec<String>) {
    let mut out = current.clone();
    let mut left = Vec::new();
    for d in &incoming.drives {
        let name = if d.label.is_empty() {
            d.mount_point.clone()
        } else {
            d.label.clone()
        };
        if out.get(&d.uuid).is_some() {
            continue;
        }
        if !present(&d.uuid) || out.drives.iter().any(|o| o.mount_point == d.mount_point) {
            left.push(name);
            continue;
        }
        let mut d = d.clone();
        d.uid = uid;
        d.gid = gid;
        out.upsert(d);
    }
    (out, left)
}

/// Whether a folder's entries look like someone's home folder.
pub fn looks_like_home(names: &[String]) -> bool {
    let has = |n: &str| names.iter().any(|x| x == n);
    has(".config") || has(".bashrc") || has(".profile") || (has(".local") && has("Documents"))
}

/// Where home folders are on a mounted partition: `home/*` (a whole
/// system), `@home/*` (btrfs, Ubuntu and Gimbal), `@/home/*`, or the
/// partition itself is `/home` (`*`).
pub const HOME_PLACES: [&str; 4] = ["home", "@home", "@/home", ""];

/// Where an old system's root is on a mounted partition (for its Flatpak
/// apps and package list).
pub const ROOT_PLACES: [&str; 2] = ["@", ""];

/// From another Linux's dpkg (Debian, Ubuntu, Mint…): the apps installed by
/// hand that have a desktop entry. `status` is `/var/lib/dpkg/status`,
/// `auto` is `/var/lib/apt/extended_states`, `desktop_of` gives a package's
/// app name from its `.list` file's desktop entries.
pub fn debian_apps(
    status: &str,
    auto: &str,
    desktop_of: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut automatic: Vec<String> = Vec::new();
    for stanza in auto.split("\n\n") {
        let mut pkg = None;
        let mut is_auto = false;
        for l in stanza.lines() {
            if let Some(p) = l.strip_prefix("Package: ") {
                pkg = Some(p.trim().to_string());
            }
            if l.trim() == "Auto-Installed: 1" {
                is_auto = true;
            }
        }
        if let (Some(p), true) = (pkg, is_auto) {
            automatic.push(p);
        }
    }
    let mut out: Vec<String> = Vec::new();
    for stanza in status.split("\n\n") {
        let mut pkg = None;
        let mut installed = false;
        for l in stanza.lines() {
            if let Some(p) = l.strip_prefix("Package: ") {
                pkg = Some(p.trim().to_string());
            }
            if l.starts_with("Status: ") && l.trim_end().ends_with(" installed") {
                installed = true;
            }
        }
        let Some(p) = pkg else { continue };
        if !installed || automatic.contains(&p) {
            continue;
        }
        if let Some(name) = desktop_of(&p)
            && !out.contains(&name)
        {
            out.push(name);
        }
    }
    out.sort_by_key(|n| n.to_lowercase());
    out
}

/// The desktop entries a dpkg `.list` file installs.
pub fn desktop_files(list: &str) -> Vec<String> {
    list.lines()
        .filter(|l| l.starts_with("/usr/share/applications/") && l.ends_with(".desktop"))
        .map(str::to_string)
        .collect()
}

/// Words for what Gimbal's choices came to.
pub fn choice_words(file: &str) -> &'static str {
    match file {
        "apps.json" => "Your apps",
        "apps-pinned.json" => "Your pinned apps",
        "keyboard.json" => "The keyboard layout",
        "power.json" => "Power settings",
        "computer.json" => "Language, formats, time zone and the computer's name",
        "sharing.json" => "Sharing settings",
        "firewall.json" => "Firewall openings",
        "gaming.json" => "Gaming settings",
        "drives.json" => "Drives mounted at start",
        _ => "Other settings",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drives::Drive;

    #[test]
    fn clashing_settings() {
        for p in [
            ".config/kdeglobals",
            ".config/plasmashellrc",
            ".config/plasma-org.kde.plasma.desktop-appletsrc",
            ".config/niri",
            ".config/niri/config.kdl",
            ".config/mango/config.conf",
            ".config/noctalia/settings.json",
            ".config/gtk-3.0/settings.ini",
            ".config/dconf/user",
            ".config/mimeapps.list",
            ".local/share/plasmashell",
        ] {
            assert!(clashes(p), "{p}");
        }
        for p in [
            ".config/gtk-3.0/bookmarks",
            ".config/zen",
            ".config/dolphinrc",
            ".config/mangoes",
            ".config/plasma/x",
            ".local/share/keyrings/login.keyring",
            "Documents",
        ] {
            assert!(!clashes(p), "{p}");
        }
    }

    #[test]
    fn programs_of_entries() {
        let desktop = "[Desktop Entry]\nType=Application\nExec=/usr/bin/im-launch true\n";
        assert_eq!(program(desktop).as_deref(), Some("/usr/bin/im-launch"));
        let try_exec =
            "[Desktop Entry]\nExec=jetbrains-toolbox --minimize\nTryExec=/opt/jb/toolbox\n";
        assert_eq!(program(try_exec).as_deref(), Some("/opt/jb/toolbox"));
        let unit = "[Service]\nExecStart=-/home/kyle/.local/bin/llama-swap --config x\n";
        assert_eq!(
            program(unit).as_deref(),
            Some("/home/kyle/.local/bin/llama-swap")
        );
        assert_eq!(program("[Unit]\nDescription=x\n"), None);
        let found = |p: &str| p == "syncthing" || p == "/home/kyle/.local/bin/llama-swap";
        assert!(set_aside_entry(desktop, &found));
        assert!(!set_aside_entry(
            "[Service]\nExecStart=syncthing serve\n",
            &found
        ));
        assert!(!set_aside_entry(unit, &found));
        assert!(is_entry(".config/autostart/im-launch.desktop"));
        assert!(is_entry(".config/systemd/user/sunshine.service"));
        assert!(!is_entry(
            ".config/systemd/user/default.target.wants/x.service"
        ));
        assert_eq!(
            wants_link_of(".config/systemd/user/default.target.wants/sunshine.service"),
            Some("sunshine.service")
        );
        assert_eq!(wants_link_of(".config/systemd/user/sunshine.service"), None);
    }

    #[test]
    fn restart_entries() {
        let tops = vec![
            (
                String::new(),
                vec![
                    "Documents".to_string(),
                    ".config".to_string(),
                    ".local".to_string(),
                    ".bashrc".to_string(),
                ],
            ),
            (
                ".config".to_string(),
                vec!["zen".to_string(), "ghostty".to_string()],
            ),
            (
                ".local".to_string(),
                vec!["share".to_string(), "bin".to_string()],
            ),
            (".local/share".to_string(), vec!["keyrings".to_string()]),
        ];
        assert!(is_split(".config/autostart"));
        assert!(is_split(".config/systemd/user/default.target.wants"));
        assert!(!is_split(".config/systemd/user/x.service"));
        assert!(!is_split(".config/zen"));
        assert_eq!(
            entries(&tops),
            vec![
                ".bashrc",
                ".config/ghostty",
                ".config/zen",
                ".local/bin",
                ".local/share/keyrings",
                "Documents"
            ]
        );
    }

    #[test]
    fn apps_merge() {
        let current = Apps::parse(Some(
            r#"{"version":1,"nixpkgs":[{"attr":"vscode","name":"VS Code","version":"1"}],
            "recipes":[{"id":"docker","name":"Docker","users":["anna"]}]}"#,
        ))
        .unwrap();
        let incoming = Apps::parse(Some(
            r#"{"version":1,
            "debs":[{"id":"brave-origin","version":"1","maintainer":"","summary":"","file":"b.deb","sha256":"aa","size":1,"depends":[],"mode":"fhs"},
                    {"id":"zoom","version":"1","maintainer":"","summary":"","file":"z.deb","sha256":"bb","size":1,"depends":[]}],
            "nixpkgs":[{"attr":"vscode","name":"VS Code","version":"0"},{"attr":"gimp","name":"GIMP","version":"3"}],
            "recipes":[{"id":"docker","name":"Docker","users":["kyle"]},{"id":"tailscale","name":"Tailscale","users":["kyle"]}],
            "translated":[{"id":"command-uv","name":"uv","debs":["curl"]}]}"#,
        ))
        .unwrap();
        let m = merge_apps(&current, &incoming, "kyle2", &|sha| sha == "aa");
        assert_eq!(m.debs.len(), 1);
        assert_eq!(m.debs[0].id, "brave-origin");
        assert_eq!(m.nixpkgs.len(), 2);
        assert_eq!(m.nix("vscode").unwrap().version, "1");
        assert_eq!(m.recipe("docker").unwrap().users, vec!["anna", "kyle2"]);
        assert_eq!(m.recipe("tailscale").unwrap().users, vec!["kyle2"]);
        assert_eq!(m.translated.len(), 1);
    }

    #[test]
    fn flake_apps_merge() {
        let app = |id: &str, url: &str, rev: char| crate::apps::FlakeApp {
            id: id.into(),
            name: "Tool".into(),
            url: url.into(),
            r#ref: String::new(),
            rev: String::from(rev).repeat(40),
            nar_hash: "sha256-8bL1LAQNq3B2I1f8jW4zVi+q2+T+by00DWG73eTKMdY=".into(),
            last_modified: 1,
            attr: "default".into(),
            menu: None,
            instead_of: String::new(),
        };
        let mut current = Apps::default();
        current.upsert_flake(app("flake-a", "github:o/a", '1'));
        let mut incoming = Apps::default();
        incoming.upsert_flake(app("flake-a", "github:o/a", '2'));
        incoming.upsert_flake(app("flake-b", "github:o/b", '2'));
        incoming.upsert_flake(app("flake-c", "path:/etc", '2'));
        let m = merge_apps(&current, &incoming, "kyle", &|_| true);
        let got: Vec<_> = m
            .flakes
            .iter()
            .map(|f| (f.id.as_str(), &f.rev[..1]))
            .collect();
        assert_eq!(got, [("flake-a", "1"), ("flake-b", "2")]);
    }

    #[test]
    fn drives_merge() {
        let drive = |uuid: &str, mp: &str, label: &str| Drive {
            uuid: uuid.into(),
            fs_type: "ext4".into(),
            mount_point: mp.into(),
            label: label.into(),
            uid: 1000,
            gid: 100,
            ..Drive::default()
        };
        let current = DrivesFile {
            version: 1,
            drives: vec![drive("u1", "/mnt/a", "A")],
        };
        let incoming = DrivesFile {
            version: 1,
            drives: vec![
                drive("u1", "/mnt/a", "A"),
                drive("u2", "/mnt/b", "Games"),
                drive("u3", "/mnt/c", "Old"),
                drive("u4", "/mnt/a", "Clash"),
            ],
        };
        let (m, left) = merge_drives(&current, &incoming, &|u| u != "u3", 1001, 100);
        assert_eq!(m.drives.len(), 2);
        assert_eq!(m.get("u2").unwrap().uid, 1001);
        assert_eq!(left, vec!["Old", "Clash"]);
    }

    #[test]
    fn homes_and_debian_apps() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(looks_like_home(&names(&[".config", "Downloads"])));
        assert!(looks_like_home(&names(&[".bashrc"])));
        assert!(!looks_like_home(&names(&["lost+found", "data"])));
        let status = "Package: gimp\nStatus: install ok installed\n\nPackage: libfoo\nStatus: install ok installed\n\nPackage: vlc\nStatus: deinstall ok config-files\n\nPackage: inkscape\nStatus: install ok installed\n";
        let auto = "Package: libfoo\nArchitecture: amd64\nAuto-Installed: 1\n\nPackage: inkscape\nAuto-Installed: 0\n";
        let apps = debian_apps(status, auto, &|p| match p {
            "gimp" => Some("GNU Image Manipulation Program".into()),
            "inkscape" => Some("Inkscape".into()),
            "vlc" => Some("VLC".into()),
            _ => None,
        });
        assert_eq!(apps, vec!["GNU Image Manipulation Program", "Inkscape"]);
        assert_eq!(
            desktop_files("/usr/bin/gimp\n/usr/share/applications/gimp.desktop\n"),
            vec!["/usr/share/applications/gimp.desktop"]
        );
    }

    #[test]
    fn pending_and_report() {
        let p = Pending {
            version: 1,
            kind: Kind::OtherLinux,
            source: "the home folder kyle on Samsung SSD".into(),
            entries: vec!["Documents".into()],
            set_aside: vec![".config/niri".into()],
            ..Pending::default()
        };
        assert_eq!(Pending::parse(&p.to_json()).unwrap(), p);
        assert!(p.to_json().contains("\"kind\": \"other-linux\""));
        let r = Report {
            pending: p,
            restored: vec!["Documents".into(), ".bashrc".into()],
            ..Report::default()
        };
        assert_eq!(
            r.summary(),
            "Brought over from the home folder kyle on Samsung SSD: 2 items of your home folder."
        );
        assert!(bundled("app.zen_browser.zen"));
        assert!(!bundled("com.discordapp.Discord"));
        assert_eq!(choice_words("keyboard.json"), "The keyboard layout");
    }
}
