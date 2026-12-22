// SPDX-License-Identifier: GPL-3.0-or-later
//! Export (gimbal-manager-prompts/M24-export-restore.md, ER4–ER7): what an
//! export folder holds and what it leaves out, in plain data.
//!
//! An export is a folder `Gimbal export – <name> – <date>` with:
//! - `manifest.json` ([`Manifest`]);
//! - `choices/`: Gimbal's choice files from `/etc/nixos` ([`CHOICE_FILES`]);
//! - `apps/`: the imported `.deb` files and AppImages `apps.json` names;
//! - `flatpaks.json` ([`Flatpaks`]);
//! - `home.tar.zst` (or `home.tar.zst.age` with a password), cut into
//!   pieces `….000`, `….001`… on FAT drives only;
//! - `SHA256SUMS`, one line per file, as `sha256sum` writes it.

use serde::{Deserialize, Serialize};

use crate::apps::Apps;

/// The format this code writes and reads.
pub const FORMAT: u32 = 1;
pub const MANIFEST: &str = "manifest.json";
pub const FLATPAKS: &str = "flatpaks.json";
pub const SUMS: &str = "SHA256SUMS";
pub const CHOICES_DIR: &str = "choices";
pub const APPS_DIR: &str = "apps";
pub const HOME: &str = "home.tar.zst";
pub const HOME_PROTECTED: &str = "home.tar.zst.age";
/// The size of a piece on a FAT drive (FAT32 holds files under 4 GiB).
pub const PIECE: u64 = 4000 * 1024 * 1024;
/// The folder name's start.
pub const FOLDER_START: &str = "Gimbal export – ";

/// Gimbal's choice files an export takes from `/etc/nixos`. Never
/// `configuration.nix`, `hardware-configuration.nix`, the flake files,
/// `users.json` (other people's homes aren't brought) or `kernel-skip.json`
/// (about this computer's kernel).
pub const CHOICE_FILES: [&str; 9] = [
    "apps.json",
    "apps-pinned.json",
    "keyboard.json",
    "power.json",
    "computer.json",
    "sharing.json",
    "firewall.json",
    "gaming.json",
    "drives.json",
];

/// Folders inside home every export and restore leaves out (ER5), as paths
/// from the home folder.
pub const ALWAYS_LEFT_OUT: [&str; 8] = [
    ".cache",
    ".local/share/Trash",
    ".local/share/flatpak",
    ".nix-profile",
    ".nix-defexpr",
    ".local/state/nix",
    ".local/state/home-manager",
    ".local/share/gimbal-restore",
];

/// Whether `rel` (a path from the home folder, no leading `/`) is inside
/// one of [`ALWAYS_LEFT_OUT`].
pub fn always_left_out(rel: &str) -> bool {
    ALWAYS_LEFT_OUT.iter().any(|p| {
        rel == *p
            || rel
                .strip_prefix(p)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// A link Home Manager or Nix made (into the store): the new system makes
/// its own.
pub fn store_link(target: &str) -> bool {
    target.starts_with("/nix/store/")
}

/// The top-level part of `rel`: `Documents` for `Documents/a.txt`.
pub fn top(rel: &str) -> &str {
    rel.split('/').next().unwrap_or(rel)
}

/// An app's file in `apps/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppFile {
    /// The name the system stores it under (`apps.json`'s `file`).
    pub file: String,
    pub sha256: String,
    pub size: u64,
    /// The name shown.
    pub name: String,
}

/// What `manifest.json` says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Manifest {
    pub format: u32,
    /// gimbal-nix's commit the system was built from, if known.
    pub gimbal_os: String,
    /// When it was made: `2026-12-07 19:40`.
    pub made: String,
    pub username: String,
    /// The person's full name.
    pub name: String,
    pub computer: String,
    /// The home part's size before compression.
    pub home_bytes: u64,
    /// How many pieces the home part was cut into (0: one file).
    pub pieces: u32,
    /// The home part is protected with a password (`age`).
    pub password: bool,
    /// Top-level folders and files of home that are in it.
    pub included: Vec<String>,
    /// Top-level folders the person left out.
    pub left_out: Vec<String>,
    /// Choice files in `choices/`.
    pub choices: Vec<String>,
    /// Files in `apps/`.
    pub apps: Vec<AppFile>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, String> {
        let m: Manifest = serde_json::from_str(text)
            .map_err(|_| "This export's description can't be read.".to_string())?;
        if m.format == 0 || m.format > FORMAT {
            return Err(
                "This export was made by a newer Gimbal Manager. Update Gimbal OS first.".into(),
            );
        }
        Ok(m)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// The home part's file name.
    pub fn home_file(&self) -> &'static str {
        if self.password { HOME_PROTECTED } else { HOME }
    }

    /// The home part's files, in order.
    pub fn home_files(&self) -> Vec<String> {
        let base = self.home_file();
        if self.pieces == 0 {
            vec![base.to_string()]
        } else {
            (0..self.pieces).map(|n| piece_name(base, n)).collect()
        }
    }

    /// One line for the Restore dialog's list.
    pub fn words(&self) -> String {
        let who = if self.name.trim().is_empty() {
            self.username.clone()
        } else {
            self.name.trim().to_string()
        };
        let mut w = format!("{who}'s files from {}", self.computer);
        if !self.made.is_empty() {
            w.push_str(&format!(", {}", self.made));
        }
        w
    }
}

/// `home.tar.zst.003`.
pub fn piece_name(base: &str, n: u32) -> String {
    format!("{base}.{n:03}")
}

/// Whether the drive's filesystem needs pieces (FAT holds files under
/// 4 GiB).
pub fn needs_pieces(fs_type: &str) -> bool {
    matches!(
        fs_type.to_ascii_lowercase().as_str(),
        "vfat" | "fat" | "fat32" | "msdos"
    )
}

/// The export folder's name: `Gimbal export – Kyle Canady – 2026-12-07`.
/// Characters FAT and NTFS refuse are left out.
pub fn folder_name(name: &str, date: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .filter(|c| !c.is_control() && !"/\\:*?\"<>|".contains(*c))
            .collect::<String>()
            .trim()
            .to_string()
    };
    format!("{FOLDER_START}{} – {}", clean(name), clean(date))
}

/// Whether a folder's name looks like an export's.
pub fn is_export_folder(name: &str) -> bool {
    name.starts_with(FOLDER_START)
}

/// One Flatpak app as the export lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FlatpakApp {
    pub id: String,
    pub name: String,
    pub branch: String,
    pub origin: String,
    /// `system` or `user`.
    pub installation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Remote {
    pub name: String,
    pub url: String,
}

/// `flatpaks.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Flatpaks {
    pub apps: Vec<FlatpakApp>,
    pub remotes: Vec<Remote>,
}

impl Flatpaks {
    pub fn parse(text: &str) -> Flatpaks {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }
}

/// `flatpak remotes --columns=name,url` → remotes.
pub fn parse_remotes(text: &str) -> Vec<Remote> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let name = f.next()?.trim().to_string();
            let url = f.next().unwrap_or("").trim().to_string();
            (!name.is_empty()).then_some(Remote { name, url })
        })
        .collect()
}

/// The files `apps/` takes: every imported `.deb` and AppImage.
pub fn app_files(apps: &Apps) -> Vec<AppFile> {
    let mut out: Vec<AppFile> = apps
        .debs
        .iter()
        .map(|d| AppFile {
            file: d.file.clone(),
            sha256: d.sha256.clone(),
            size: d.size,
            name: if d.summary.is_empty() {
                d.id.clone()
            } else {
                d.summary.clone()
            },
        })
        .collect();
    out.extend(apps.appimages.iter().map(|a| AppFile {
        file: a.file.clone(),
        sha256: a.sha256.clone(),
        size: a.size,
        name: a.name.clone(),
    }));
    out.extend(apps.tars.iter().map(|t| AppFile {
        file: t.file.clone(),
        sha256: t.sha256.clone(),
        size: t.size,
        name: t.name.clone(),
    }));
    out
}

/// A plain file name (nothing that could leave `apps/` or `choices/`).
pub fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

/// One `SHA256SUMS` line.
pub fn sum_line(sha256: &str, rel: &str) -> String {
    format!("{sha256}  {rel}\n")
}

/// `SHA256SUMS` → (sum, path).
pub fn parse_sums(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (sum, rest) = l.split_once("  ")?;
            let sum = sum.trim();
            (sum.len() == 64 && sum.chars().all(|c| c.is_ascii_hexdigit())).then(|| {
                (
                    sum.to_ascii_lowercase(),
                    rest.trim_start_matches('*').to_string(),
                )
            })
        })
        .collect()
}

/// Whether the drive has room: the home part's size (an upper bound; it
/// shrinks when compressed) with 5 % to spare, at least 50 MB. (1 GB to
/// spare refused a 241 MB export on a stick with 1.1 GB free, in the build
/// VM.)
pub fn has_room(need: u64, free: u64) -> bool {
    need.saturating_add((need / 20).max(50_000_000)) <= free
}

/// The space line under the folder list.
pub fn space_words(need: u64, free: u64) -> String {
    use crate::drives::size_label;
    if has_room(need, free) {
        format!(
            "Up to {} on a drive with {} free.",
            size_label(need),
            size_label(free)
        )
    } else {
        format!(
            "Up to {} is needed, and this drive has {} free. Leave out a large folder or use a bigger drive.",
            size_label(need),
            size_label(free)
        )
    }
}

/// Apps that keep databases open (ER6), by the app id their windows report.
/// Copied while open, their files may not match each other.
pub fn keeps_files_open(app_id: &str) -> bool {
    let id = app_id.to_ascii_lowercase();
    [
        "zen",
        "firefox",
        "librewolf",
        "chromium",
        "chrome",
        "brave",
        "vivaldi",
        "thunderbird",
        "evolution",
        "geary",
        "signal",
        "discord",
        "telegram",
        "element",
        "slack",
        "spotify",
        "steam",
    ]
    .iter()
    .any(|k| id.contains(k))
}

/// The words for the password switch (ER7).
pub const PASSWORD_NOTE: &str = "The export holds your saved browser passwords, keys and messages. With a password, nobody can read it without that password. Without one, anyone with the drive can.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_out_and_links() {
        for p in [
            ".cache",
            ".cache/thumbnails/x.png",
            ".local/share/Trash/files/a",
            ".local/share/flatpak",
            ".nix-profile",
            ".local/state/home-manager/gcroots",
            ".local/share/gimbal-restore/staged/a",
        ] {
            assert!(always_left_out(p), "{p}");
        }
        for p in [
            ".cachet",
            "Documents",
            ".local/share/Trash2",
            ".local/share/flatpak-notes",
            ".local/state/nixie",
            ".config/zen",
        ] {
            assert!(!always_left_out(p), "{p}");
        }
        assert!(store_link(
            "/nix/store/x4b0-home-manager-files/.config/mango/config.conf"
        ));
        assert!(!store_link("/home/kyle/Documents"));
        assert_eq!(top("Documents/a/b.txt"), "Documents");
        assert_eq!(top(".bashrc"), ".bashrc");
    }

    #[test]
    fn manifest_round_trip_and_files() {
        let m = Manifest {
            format: FORMAT,
            made: "2026-12-07 19:40".into(),
            username: "kyle".into(),
            name: "Kyle Canady".into(),
            computer: "kyle-framework".into(),
            home_bytes: 584_000_000,
            pieces: 3,
            password: true,
            included: vec!["Documents".into()],
            choices: vec!["apps.json".into()],
            ..Manifest::default()
        };
        let back = Manifest::parse(&m.to_json()).unwrap();
        assert_eq!(back, m);
        assert_eq!(
            back.home_files(),
            vec![
                "home.tar.zst.age.000",
                "home.tar.zst.age.001",
                "home.tar.zst.age.002"
            ]
        );
        let one = Manifest {
            pieces: 0,
            password: false,
            ..m.clone()
        };
        assert_eq!(one.home_files(), vec!["home.tar.zst"]);
        assert_eq!(
            m.words(),
            "Kyle Canady's files from kyle-framework, 2026-12-07 19:40"
        );
        assert!(Manifest::parse("{\"format\":2}").is_err());
        assert!(Manifest::parse("{}").is_err());
        assert!(Manifest::parse("not json").is_err());
    }

    #[test]
    fn names_pieces_and_space() {
        assert_eq!(
            folder_name("Kyle Canady", "2026-12-07"),
            "Gimbal export – Kyle Canady – 2026-12-07"
        );
        assert_eq!(
            folder_name("A/B: C?", "2026-12-07"),
            "Gimbal export – AB C – 2026-12-07"
        );
        assert!(is_export_folder("Gimbal export – Kyle – 2026-12-07"));
        assert!(!is_export_folder("Documents"));
        assert!(needs_pieces("vfat"));
        assert!(!needs_pieces("exfat"));
        assert!(!needs_pieces("ext4"));
        assert_eq!(piece_name(HOME, 7), "home.tar.zst.007");
        assert!(has_room(1_000_000_000, 2_000_000_000));
        assert!(has_room(241_000_000, 1_100_000_000));
        assert!(!has_room(1_950_000_000, 2_000_000_000));
        assert!(!has_room(10_000_000, 50_000_000));
        assert_eq!(
            space_words(584_000_000, 30_000_000_000),
            "Up to 584 MB on a drive with 30 GB free."
        );
        assert!(space_words(40_000_000_000, 30_000_000_000).contains("Leave out"));
        assert!(plain_name("brave-origin_1.100.62_amd64.deb"));
        assert!(!plain_name("../x"));
        assert!(!plain_name(".."));
    }

    #[test]
    fn sums_and_remotes() {
        let a = "a".repeat(64);
        let text = sum_line(&a, "choices/apps.json") + &sum_line(&"B".repeat(64), "home.tar.zst");
        assert_eq!(
            parse_sums(&text),
            vec![
                (a.clone(), "choices/apps.json".to_string()),
                ("b".repeat(64), "home.tar.zst".to_string())
            ]
        );
        assert!(parse_sums("xyz  file\n").is_empty());
        assert_eq!(
            parse_remotes("flathub\thttps://dl.flathub.org/repo/\n\n"),
            vec![Remote {
                name: "flathub".into(),
                url: "https://dl.flathub.org/repo/".into()
            }]
        );
    }

    #[test]
    fn apps_files() {
        let apps = Apps::parse(Some(
            r#"{"version":1,"debs":[{"id":"brave-origin","version":"1","maintainer":"","summary":"The web browser from Brave","file":"brave-origin_1_amd64.deb","sha256":"86ce","size":5,"depends":[],"mode":"fhs"}],
            "appimages":[{"id":"md.obsidian.Obsidian","name":"Obsidian","version":"1.8.9","publisher":"","summary":"","file":"md.obsidian.Obsidian-1.8.9.AppImage","sha256":"aa","size":7}]}"#,
        ))
        .unwrap();
        let f = app_files(&apps);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].name, "The web browser from Brave");
        assert_eq!(f[1].file, "md.obsidian.Obsidian-1.8.9.AppImage");
        assert!(keeps_files_open("zen"));
        assert!(keeps_files_open("com.discordapp.Discord"));
        assert!(!keeps_files_open("com.mitchellh.ghostty"));
    }
}
