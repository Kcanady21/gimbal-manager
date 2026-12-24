// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Drives (gimbal-manager-prompts/M3-drives.md): drives mounted
//! at start. gimbald writes `drives.json` beside `apps.json` (DR1) and
//! gimbal-nix's `drives.nix` turns each entry into a `fileSystems` entry
//! (and, for an encrypted drive, a crypttab line, DR9): `/etc/fstab` is never
//! edited. This is the logic without the commands: the file, which
//! partitions are the system's, the folder rules (DR5), the mount options
//! (DR2, DR6) and the plain-words messages.

use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;
/// Beside `apps.json` in the config folder.
pub const FILE_NAME: &str = "drives.json";
/// How long the start waits for a drive that isn't there (DR2).
pub const DEVICE_TIMEOUT: &str = "5s";
/// How long the start waits for an encrypted drive's password before going
/// on without it (Kyle, Dec 6: 30 seconds). Enter and Escape can't skip the
/// question on the boot screen.
pub const PASSWORD_TIMEOUT: &str = "30s";

/// One drive mounted at start.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    /// The filesystem's UUID; for an encrypted drive, the LUKS UUID.
    pub uuid: String,
    /// The filesystem inside: `ext4`, `btrfs`, `xfs`, `ntfs`, `exfat`, `vfat`.
    pub fs_type: String,
    pub mount_point: String,
    /// The name shown (the filesystem label, or the disk's name).
    pub label: String,
    #[serde(default)]
    pub read_only: bool,
    /// Who it's mounted for (NTFS, exFAT and FAT have no owners of their
    /// own, DR6): the user who added it.
    #[serde(default)]
    pub uid: u32,
    #[serde(default)]
    pub gid: u32,
    /// LUKS: unlocked at start with a password prompt (DR9).
    #[serde(default)]
    pub encrypted: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DrivesFile {
    pub version: u32,
    #[serde(default)]
    pub drives: Vec<Drive>,
}

impl DrivesFile {
    pub fn parse(text: Option<&str>) -> Result<DrivesFile, String> {
        match text {
            None => Ok(DrivesFile {
                version: SCHEMA,
                drives: Vec::new(),
            }),
            Some(t) => {
                let f: DrivesFile = serde_json::from_str(t)
                    .map_err(|e| format!("drives.json can't be read: {e}"))?;
                if f.version > SCHEMA {
                    return Err("drives.json is from a newer Gimbal Manager.".into());
                }
                Ok(f)
            }
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    pub fn get(&self, uuid: &str) -> Option<&Drive> {
        self.drives.iter().find(|d| d.uuid == uuid)
    }

    /// Adds or replaces the entry with the same UUID.
    pub fn upsert(&mut self, drive: Drive) {
        match self.drives.iter_mut().find(|d| d.uuid == drive.uuid) {
            Some(d) => *d = drive,
            None => self.drives.push(drive),
        }
    }

    pub fn remove(&mut self, uuid: &str) -> Option<Drive> {
        let i = self.drives.iter().position(|d| d.uuid == uuid)?;
        Some(self.drives.remove(i))
    }
}

/// A UUID as blkid and udisks give it: hex digits and dashes (FAT and NTFS
/// have short ones like `1A2B-3C4D` or `0123456789ABCDEF`).
pub fn valid_uuid(uuid: &str) -> bool {
    (4..=64).contains(&uuid.len()) && uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// The filesystems Gimbal mounts at start.
pub const SUPPORTED: [&str; 6] = ["ext4", "btrfs", "xfs", "ntfs", "exfat", "vfat"];

/// The kernel's type for a filesystem udisks names (NTFS uses the in-kernel
/// `ntfs3` driver).
pub fn kernel_type(fs_type: &str) -> &str {
    match fs_type {
        "ntfs" => "ntfs3",
        other => other,
    }
}

/// Filesystems with no owners of their own: mounted with the user's uid.
pub fn owner_options(fs_type: &str) -> bool {
    matches!(fs_type, "ntfs" | "exfat" | "vfat")
}

/// Linux filesystems: the top folder can be handed to the user (DR6).
pub fn linux_fs(fs_type: &str) -> bool {
    matches!(fs_type, "ext4" | "btrfs" | "xfs")
}

/// The device the mount uses: by UUID, or the unlocked mapper (DR3, DR9).
pub fn device(d: &Drive) -> String {
    if d.encrypted {
        format!("/dev/mapper/{}", mapper_name(d))
    } else {
        format!("/dev/disk/by-uuid/{}", d.uuid)
    }
}

/// The unlocked drive's name: `gimbal-` and the UUID's first block.
pub fn mapper_name(d: &Drive) -> String {
    let short: String = d.uuid.chars().take_while(|c| *c != '-').take(12).collect();
    format!("gimbal-{}", short.to_lowercase())
}

/// GVfs reads `x-gvfs-name=` with URI escapes.
fn uri_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The mount options (DR2, DR6): never stop the start for a missing drive,
/// mount on first use, show in Files, and own NTFS/exFAT/FAT as the user.
pub fn options(d: &Drive) -> Vec<String> {
    let mut o: Vec<String> = vec![
        "nofail".into(),
        format!("x-systemd.device-timeout={DEVICE_TIMEOUT}"),
        "x-systemd.automount".into(),
        "x-systemd.idle-timeout=0".into(),
        "x-gvfs-show".into(),
    ];
    if !d.label.is_empty() {
        o.push(format!("x-gvfs-name={}", uri_escape(&d.label)));
    }
    if d.read_only {
        o.push("ro".into());
    }
    if owner_options(&d.fs_type) {
        o.push(format!("uid={}", d.uid));
        o.push(format!("gid={}", d.gid));
        o.push("umask=022".into());
    }
    o
}

/// The crypttab line for an encrypted drive (DR9): the password is asked at
/// start and the start waits for it, up to 30 seconds; three wrong tries, no
/// answer in that time, or a drive not connected within the device timeout,
/// and the start goes on without it.
/// Not `nofail`: with it systemd doesn't wait, and the question was left
/// unanswered behind the desktop (found in the build VM). Without it the
/// unlock is a hard step of `cryptsetup.target`, which the start only
/// *wants*, so a failure never stops it.
pub fn crypttab_line(d: &Drive) -> Option<String> {
    d.encrypted.then(|| {
        format!(
            "{} UUID={} none luks,tries=3,timeout={PASSWORD_TIMEOUT},x-systemd.device-timeout={DEVICE_TIMEOUT}",
            mapper_name(d),
            d.uuid
        )
    })
}

/// A folder name from a label: letters, digits, `.`, `_` and `-`.
pub fn folder_name(label: &str, uuid: &str) -> String {
    let name: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = name.trim_matches(|c| c == '.' || c == '_').to_string();
    if name.is_empty() {
        format!("Drive-{}", uuid.chars().take(8).collect::<String>())
    } else {
        name
    }
}

/// The default folder (DR5): `/mnt/NAME`.
pub fn default_mount_point(label: &str, uuid: &str) -> String {
    format!("/mnt/{}", folder_name(label, uuid))
}

/// DR5: under `/mnt`, `/media` or the user's home, one level or more down,
/// with plain names. Whether the folder is empty is checked by gimbald.
pub fn check_mount_point(path: &str, home: &str) -> Result<(), String> {
    let bad = || Err::<(), String>("Choose a folder in /mnt, /media or your home folder.".into());
    if !path.starts_with('/') || path.ends_with('/') || path.contains("//") {
        return bad();
    }
    if path
        .split('/')
        .skip(1)
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return bad();
    }
    if !path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
    {
        return Err(
            "Use only letters, digits, dots, dashes and underscores in the folder name.".into(),
        );
    }
    let home = home.trim_end_matches('/');
    let under = |base: &str| {
        !base.is_empty()
            && path
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with('/') && rest.len() > 1)
    };
    if !(under("/mnt") || under("/media") || under(home)) {
        return bad();
    }
    if home.is_empty() || !under(home) {
        return Ok(());
    }
    // In the home folder: not one of its hidden folders.
    let rest = &path[home.len() + 1..];
    if rest.starts_with('.') {
        return Err("Choose a folder that isn't hidden.".into());
    }
    Ok(())
}

/// The mount points at `folder` or anywhere under it, from the text of
/// `/proc/self/mountinfo`. A drive that mounts itself when it's opened
/// counts before it has (it's there as `autofs`).
pub fn mounted_at_or_under(mountinfo: &str, folder: &std::path::Path) -> Vec<String> {
    let mut out: Vec<String> = mountinfo
        .lines()
        .filter_map(|l| l.split(' ').nth(4))
        .map(unescape_octal)
        .filter(|p| std::path::Path::new(p).starts_with(folder))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// `mountinfo`'s octal escapes (`\040` is a space).
fn unescape_octal(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let digits = tail
            .get(..3)
            .filter(|_| b == b'\\')
            .and_then(|d| std::str::from_utf8(d).ok())
            .and_then(|d| u8::from_str_radix(d, 8).ok());
        match digits {
            Some(v) => {
                out.push(v);
                rest = &tail[3..];
            }
            None => {
                out.push(b);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What happens to a Linux filesystem's top folder on the first mount (DR6).
#[derive(Debug, Clone, PartialEq)]
pub enum Top {
    /// Root's and empty (a new filesystem): it becomes the user's.
    GiveToUser,
    /// Files there belong to another account: say so, change nothing.
    OtherOwners,
    Fine,
}

/// `top_uid` owns the top folder; `entries` are its contents' names and
/// owners. Owners are never changed in bulk.
pub fn top_folder(top_uid: u32, entries: &[(String, u32)], user: u32) -> Top {
    let empty = entries.iter().all(|(n, _)| n == "lost+found");
    if top_uid == 0 && empty {
        return Top::GiveToUser;
    }
    let foreign = |uid: u32| uid != user && uid != 0;
    if foreign(top_uid)
        || entries
            .iter()
            .any(|(n, uid)| n != "lost+found" && foreign(*uid))
    {
        return Top::OtherOwners;
    }
    Top::Fine
}

/// The warning for `Top::OtherOwners`.
pub const OTHER_OWNERS: &str =
    "Some files on this drive belong to another account, so you may not be able to change them.";

/// One block device as udisks2 reports it (read by gm-system).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Part {
    /// udisks' object path.
    pub object: String,
    /// `/dev/nvme0n1p3`.
    pub device: String,
    pub uuid: String,
    /// `IdType`: `ext4`, `ntfs`, `crypto_LUKS`, `BitLocker`, `swap`, …
    pub fs_type: String,
    /// `IdUsage`: `filesystem`, `crypto`, `other`, or empty.
    pub usage: String,
    pub label: String,
    pub size: u64,
    pub mount_points: Vec<String>,
    /// The drive it's on (udisks' object path) and its name.
    pub drive: String,
    pub drive_name: String,
    pub removable: bool,
    /// A whole disk with a partition table, not a filesystem.
    pub partition_table: bool,
    /// For an unlocked drive: the encrypted partition it came from.
    pub crypto_backing: String,
    /// `HintIgnore`, loop and zram devices.
    pub ignore: bool,
}

/// What a partition is, for the page.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// A filesystem Gimbal can mount at start.
    Plain,
    /// LUKS (DR9).
    Encrypted,
    /// BitLocker: not supported (Kyle).
    BitLocker,
    /// A filesystem Gimbal doesn't mount at start (`hfsplus`, …).
    Other,
}

pub fn kind(p: &Part) -> Kind {
    match p.fs_type.as_str() {
        "crypto_LUKS" => Kind::Encrypted,
        "BitLocker" => Kind::BitLocker,
        t if SUPPORTED.contains(&t) => Kind::Plain,
        _ => Kind::Other,
    }
}

/// Mount points that make a partition the system's.
const SYSTEM_MOUNTS: [&str; 8] = [
    "/",
    "/boot",
    "/boot/efi",
    "/efi",
    "/nix",
    "/nix/store",
    "/home",
    "/var/log",
];

fn system_mount(m: &str) -> bool {
    SYSTEM_MOUNTS.contains(&m) || m == "/swap" || m.starts_with("/nix/") || m.starts_with("/var/")
}

/// Whether a partition belongs to the system (DR8): mounted at a system
/// place, swap, the system disk's LUKS (its unlocked device is mounted at a
/// system place), or not a filesystem at all.
pub fn is_system(p: &Part, all: &[Part]) -> bool {
    if p.ignore || p.partition_table || p.usage == "other" || p.fs_type == "swap" {
        return true;
    }
    if p.mount_points.iter().any(|m| system_mount(m)) {
        return true;
    }
    if p.fs_type == "crypto_LUKS" {
        return all
            .iter()
            .filter(|c| c.crypto_backing == p.object)
            .any(|c| c.mount_points.iter().any(|m| system_mount(m)) || c.fs_type == "swap");
    }
    false
}

/// The partitions the page lists, grouped by drive in the order udisks
/// gave them: no system ones, no unlocked copies of encrypted ones (the
/// encrypted partition stands for both), nothing without a filesystem.
pub fn listed(all: &[Part]) -> Vec<(String, Vec<Part>)> {
    let mut groups: Vec<(String, Vec<Part>)> = Vec::new();
    for p in all {
        if is_system(p, all) || !p.crypto_backing.is_empty() || p.usage.is_empty() {
            continue;
        }
        let name = if p.drive_name.is_empty() {
            "Other drives".to_string()
        } else {
            p.drive_name.clone()
        };
        match groups.iter_mut().find(|(n, _)| *n == name) {
            Some((_, list)) => list.push(p.clone()),
            None => groups.push((name, vec![p.clone()])),
        }
    }
    groups
}

/// An unlocked encrypted partition's open copy, if any.
pub fn cleartext<'a>(p: &Part, all: &'a [Part]) -> Option<&'a Part> {
    all.iter().find(|c| c.crypto_backing == p.object)
}

/// Where a listed partition stands, for its row (DR8).
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// In `drives.json`; `mounted` when it's open now.
    AtStart {
        drive: Drive,
        mounted: bool,
    },
    /// In `drives.json`, encrypted, and not unlocked: the password wasn't
    /// given at start (DR9).
    Locked(Drive),
    /// Opened in Files (udisks, `/run/media/…` or `/media/…`).
    Opened(String),
    /// Mounted by the system's own configuration (`configuration.nix`,
    /// `custom.nix`): Gimbal leaves it alone, so it's never mounted twice.
    Elsewhere(String),
    NotMounted,
}

fn opened_by_files(m: &str) -> bool {
    m.starts_with("/run/media/") || m.starts_with("/media/")
}

pub fn state(p: &Part, all: &[Part], file: &DrivesFile) -> State {
    let mounts: Vec<String> = match kind(p) {
        Kind::Encrypted => cleartext(p, all)
            .map(|c| c.mount_points.clone())
            .unwrap_or_default(),
        _ => p.mount_points.clone(),
    };
    if let Some(d) = file.get(&p.uuid) {
        if d.encrypted && cleartext(p, all).is_none() {
            return State::Locked(d.clone());
        }
        return State::AtStart {
            drive: d.clone(),
            mounted: mounts.contains(&d.mount_point),
        };
    }
    match mounts.first() {
        Some(m) if opened_by_files(m) => State::Opened(m.clone()),
        Some(m) => State::Elsewhere(m.clone()),
        None => State::NotMounted,
    }
}

/// The row's line under the name.
pub fn state_words(st: &State, p: &Part) -> String {
    let what = format!("{}, {}", size_label(p.size), fs_words(&p.fs_type));
    let tail = match (kind(p), st) {
        (Kind::BitLocker, _) => "Windows BitLocker drive: not supported".to_string(),
        (Kind::Other, _) => format!("Gimbal doesn't mount {} drives at start", p.fs_type),
        (_, State::AtStart { drive, .. }) => format!("Mounted at start: {}", drive.mount_point),
        (_, State::Locked(_)) => "Locked: the password wasn't given at start".to_string(),
        (_, State::Opened(m)) => format!("Open in Files at {m}"),
        (_, State::Elsewhere(m)) => format!("Mounted at {m} by the system's configuration"),
        (Kind::Encrypted, State::NotMounted) => "Encrypted, locked".to_string(),
        (_, State::NotMounted) => "Opens when you click it in Files".to_string(),
    };
    format!("{what}. {tail}")
}

/// Entries whose drive isn't connected now.
pub fn missing<'a>(file: &'a DrivesFile, all: &[Part]) -> Vec<&'a Drive> {
    file.drives
        .iter()
        .filter(|d| !all.iter().any(|p| p.uuid == d.uuid))
        .collect()
}

/// "1.0 TB", "512 GB".
pub fn size_label(bytes: u64) -> String {
    let units = ["bytes", "kB", "MB", "GB", "TB", "PB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1000.0 && i + 1 < units.len() {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} bytes")
    } else if v < 10.0 {
        format!("{v:.1} {}", units[i])
    } else {
        format!("{v:.0} {}", units[i])
    }
}

/// The name a partition is shown by.
pub fn title(p: &Part) -> String {
    if !p.label.is_empty() {
        p.label.clone()
    } else {
        format!("{} partition", size_label(p.size))
    }
}

/// The filesystem in words.
pub fn fs_words(fs_type: &str) -> String {
    match fs_type {
        "ext4" => "Linux (ext4)".into(),
        "btrfs" => "Linux (Btrfs)".into(),
        "xfs" => "Linux (XFS)".into(),
        "ntfs" => "Windows (NTFS)".into(),
        "exfat" => "exFAT".into(),
        "vfat" => "FAT".into(),
        "crypto_LUKS" => "Encrypted (LUKS)".into(),
        "BitLocker" => "Windows BitLocker".into(),
        other => other.to_string(),
    }
}

/// `ntfs-3g.probe --readwrite`'s exit status, in plain words (DR4).
pub fn ntfs_probe_message(status: i32) -> Option<&'static str> {
    match status {
        0 => None,
        14 => Some(
            "Windows didn't shut down fully on this drive (it's hibernated). Start Windows and shut it down, not restart, then try again.",
        ),
        15 => Some(
            "Windows didn't shut down fully on this drive (Fast Startup). Start Windows and shut it down while holding Shift, or turn off Fast Startup, then try again.",
        ),
        12 | 13 => Some(
            "This drive's filesystem has errors. Let Windows check it (chkdsk), then try again.",
        ),
        16 => Some("This drive is in use by another program. Close it there, then try again."),
        _ => Some("This drive couldn't be opened."),
    }
}

/// A failed trial mount's words, from `mount`'s error text (DR4).
pub fn mount_message(error: &str) -> String {
    let e = error.to_lowercase();
    if e.contains("hibernat") {
        ntfs_probe_message(14).unwrap_or_default().to_string()
    } else if e.contains("unclean") || e.contains("dirty") {
        "This drive wasn't removed safely last time, and its filesystem needs checking. Check it in Disks, then try again.".into()
    } else if e.contains("busy") {
        "This drive is in use. Close the files and apps using it, then try again.".into()
    } else if e.contains("unknown filesystem type") {
        "This computer can't read this drive's filesystem.".into()
    } else {
        "This drive couldn't be mounted, so nothing was changed. The details are under Details."
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_at_or_under_a_folder() {
        let table = "\
26 1 0:24 /@ / rw,relatime shared:1 - btrfs /dev/nvme0n1p2 rw
27 26 0:24 /@home /home rw,relatime shared:2 - btrfs /dev/nvme0n1p2 rw
40 27 0:51 / /home/ada/My\\040Media rw,relatime shared:9 - autofs systemd-1 rw,fd=68
41 40 8:17 / /home/ada/My\\040Media rw,relatime shared:10 - ext4 /dev/sdb1 rw
42 27 8:33 / /home/ada-old rw,relatime shared:11 - ext4 /dev/sdc1 rw
";
        let at = |f: &str| mounted_at_or_under(table, std::path::Path::new(f));
        assert_eq!(at("/home/ada"), ["/home/ada/My Media"]);
        assert_eq!(at("/home/ada-old"), ["/home/ada-old"]);
        assert!(at("/home/bob").is_empty());
        assert!(at("/home/ada/Documents").is_empty());
    }

    fn part(object: &str, fs: &str, mounts: &[&str]) -> Part {
        Part {
            object: object.into(),
            device: format!("/dev/{object}"),
            uuid: "1234-ABCD".into(),
            fs_type: fs.into(),
            usage: if fs == "crypto_LUKS" {
                "crypto".into()
            } else {
                "filesystem".into()
            },
            size: 500_000_000_000,
            mount_points: mounts.iter().map(|s| s.to_string()).collect(),
            drive: "d1".into(),
            drive_name: "Samsung 980 PRO".into(),
            ..Part::default()
        }
    }

    #[test]
    fn the_file_round_trips_and_upserts_by_uuid() {
        let mut f = DrivesFile::parse(None).unwrap();
        let d = Drive {
            uuid: "aaaa-bbbb".into(),
            fs_type: "ext4".into(),
            mount_point: "/mnt/Data".into(),
            label: "Data".into(),
            ..Drive::default()
        };
        f.upsert(d.clone());
        f.upsert(Drive {
            read_only: true,
            ..d.clone()
        });
        assert_eq!(f.drives.len(), 1);
        assert!(f.drives[0].read_only);
        let back = DrivesFile::parse(Some(&f.to_json())).unwrap();
        assert_eq!(back, f);
        assert!(f.to_json().contains("\"mountPoint\": \"/mnt/Data\""));
        assert_eq!(
            f.clone().remove("aaaa-bbbb").map(|d| d.label),
            Some("Data".into())
        );
        assert!(DrivesFile::parse(Some("{\"version\":9}")).is_err());
        assert!(DrivesFile::parse(Some("nope")).is_err());
    }

    #[test]
    fn options_never_stop_the_start_and_own_windows_drives() {
        let mut d = Drive {
            uuid: "1A2B-3C4D".into(),
            fs_type: "ntfs".into(),
            mount_point: "/mnt/Games".into(),
            label: "Games & Stuff".into(),
            uid: 1000,
            gid: 100,
            ..Drive::default()
        };
        let o = options(&d);
        for want in [
            "nofail",
            "x-systemd.device-timeout=5s",
            "x-systemd.automount",
            "x-gvfs-show",
            "x-gvfs-name=Games%20%26%20Stuff",
            "uid=1000",
            "gid=100",
            "umask=022",
        ] {
            assert!(o.iter().any(|x| x == want), "{want} in {o:?}");
        }
        assert!(!o.iter().any(|x| x == "ro"));
        assert_eq!(kernel_type("ntfs"), "ntfs3");
        assert_eq!(device(&d), "/dev/disk/by-uuid/1A2B-3C4D");
        d.fs_type = "ext4".into();
        d.read_only = true;
        let o = options(&d);
        assert!(o.iter().any(|x| x == "ro"));
        assert!(!o.iter().any(|x| x.starts_with("uid=")));
        assert!(crypttab_line(&d).is_none());
    }

    #[test]
    fn an_encrypted_drive_gets_a_crypttab_line_and_its_mapper() {
        let d = Drive {
            uuid: "5f3c2a10-1111-2222-3333-444455556666".into(),
            fs_type: "ext4".into(),
            mount_point: "/mnt/Vault".into(),
            label: "Vault".into(),
            encrypted: true,
            ..Drive::default()
        };
        assert_eq!(mapper_name(&d), "gimbal-5f3c2a10");
        assert_eq!(device(&d), "/dev/mapper/gimbal-5f3c2a10");
        assert_eq!(
            crypttab_line(&d).unwrap(),
            "gimbal-5f3c2a10 UUID=5f3c2a10-1111-2222-3333-444455556666 none luks,tries=3,timeout=30s,x-systemd.device-timeout=5s"
        );
    }

    #[test]
    fn folders_follow_the_rules() {
        assert_eq!(default_mount_point("My Photos", "abcd"), "/mnt/My_Photos");
        assert_eq!(default_mount_point("", "1a2b3c4d5e"), "/mnt/Drive-1a2b3c4d");
        assert_eq!(default_mount_point("../..", "77aa"), "/mnt/Drive-77aa");
        let home = "/home/kyle";
        for ok in ["/mnt/Data", "/media/Backup", "/home/kyle/Games", "/mnt/a/b"] {
            assert!(check_mount_point(ok, home).is_ok(), "{ok}");
        }
        for bad in [
            "/mnt",
            "/mnt/",
            "/etc/x",
            "/",
            "mnt/x",
            "/mnt/../etc",
            "/mnt//x",
            "/home/kyle",
            "/home/other/x",
            "/mnt/a b",
            "/home/kyle/.ssh",
            "/nix/x",
        ] {
            assert!(check_mount_point(bad, home).is_err(), "{bad}");
        }
        assert!(valid_uuid("1A2B-3C4D"));
        assert!(valid_uuid("5f3c2a10-1111-2222-3333-444455556666"));
        assert!(!valid_uuid("../x"));
        assert!(!valid_uuid(""));
    }

    #[test]
    fn the_system_is_left_out_and_drives_are_grouped() {
        let root_luks = part("p2", "crypto_LUKS", &[]);
        let root = Part {
            crypto_backing: "p2".into(),
            ..part("dm0", "btrfs", &["/", "/home", "/nix"])
        };
        let efi = part("p1", "vfat", &["/boot"]);
        let data = Part {
            label: "Data".into(),
            ..part("p3", "ext4", &[])
        };
        let usb = Part {
            drive: "d2".into(),
            drive_name: "SanDisk USB".into(),
            removable: true,
            ..part("sdb1", "exfat", &["/run/media/kyle/STICK"])
        };
        let vault = part("p4", "crypto_LUKS", &[]);
        let vault_open = Part {
            crypto_backing: "p4".into(),
            ..part("dm1", "ext4", &["/mnt/Vault"])
        };
        let bitlocker = part("p5", "BitLocker", &[]);
        let swap = part("p6", "swap", &[]);
        let whole = Part {
            partition_table: true,
            ..part("nvme0n1", "", &[])
        };
        let all = vec![
            whole, efi, root_luks, root, data, vault, vault_open, bitlocker, swap, usb,
        ];
        let groups = listed(&all);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "Samsung 980 PRO");
        let names: Vec<&str> = groups[0].1.iter().map(|p| p.object.as_str()).collect();
        assert_eq!(names, vec!["p3", "p4", "p5"]);
        assert_eq!(groups[1].0, "SanDisk USB");
        assert_eq!(kind(&groups[0].1[1]), Kind::Encrypted);
        assert_eq!(kind(&groups[0].1[2]), Kind::BitLocker);
        assert_eq!(
            cleartext(&all[5], &all).map(|c| c.object.as_str()),
            Some("dm1")
        );
    }

    #[test]
    fn each_partition_has_a_state() {
        let data = Part {
            label: "Data".into(),
            ..part("p3", "ext4", &[])
        };
        let opened = Part {
            uuid: "B".into(),
            ..part("p7", "exfat", &["/run/media/kyle/STICK"])
        };
        let theirs = Part {
            uuid: "C".into(),
            ..part("p8", "btrfs", &["/mnt/nvme-storage"])
        };
        let vault = Part {
            uuid: "V".into(),
            ..part("p4", "crypto_LUKS", &[])
        };
        let mut file = DrivesFile::parse(None).unwrap();
        file.upsert(Drive {
            uuid: "1234-ABCD".into(),
            mount_point: "/mnt/Data".into(),
            fs_type: "ext4".into(),
            ..Drive::default()
        });
        file.upsert(Drive {
            uuid: "V".into(),
            mount_point: "/mnt/Vault".into(),
            encrypted: true,
            ..Drive::default()
        });
        file.upsert(Drive {
            uuid: "GONE".into(),
            mount_point: "/mnt/Old".into(),
            ..Drive::default()
        });
        let all = vec![data.clone(), opened.clone(), theirs.clone(), vault.clone()];
        assert!(matches!(
            state(&data, &all, &file),
            State::AtStart { mounted: false, .. }
        ));
        assert_eq!(
            state(&opened, &all, &file),
            State::Opened("/run/media/kyle/STICK".into())
        );
        assert_eq!(
            state(&theirs, &all, &file),
            State::Elsewhere("/mnt/nvme-storage".into())
        );
        assert!(matches!(state(&vault, &all, &file), State::Locked(_)));
        let open_vault = Part {
            crypto_backing: "p4".into(),
            uuid: "inner".into(),
            ..part("dm1", "ext4", &["/mnt/Vault"])
        };
        let all2 = vec![vault.clone(), open_vault];
        assert!(matches!(
            state(&vault, &all2, &file),
            State::AtStart { mounted: true, .. }
        ));
        assert_eq!(
            missing(&file, &all)
                .iter()
                .map(|d| d.uuid.as_str())
                .collect::<Vec<_>>(),
            vec!["GONE"]
        );
        assert!(
            state_words(&state(&theirs, &all, &file), &theirs)
                .ends_with("by the system's configuration")
        );
        assert!(
            state_words(&State::NotMounted, &part("p9", "BitLocker", &[]))
                .ends_with("not supported")
        );
    }

    #[test]
    fn the_top_folder_is_given_only_when_new() {
        let e = |v: &[(&str, u32)]| {
            v.iter()
                .map(|(n, u)| (n.to_string(), *u))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            top_folder(0, &e(&[("lost+found", 0)]), 1000),
            Top::GiveToUser
        );
        assert_eq!(top_folder(0, &[], 1000), Top::GiveToUser);
        assert_eq!(
            top_folder(0, &e(&[("Photos", 1500)]), 1000),
            Top::OtherOwners
        );
        assert_eq!(top_folder(1500, &[], 1000), Top::OtherOwners);
        assert_eq!(
            top_folder(1000, &e(&[("Photos", 1000), ("x", 0)]), 1000),
            Top::Fine
        );
        assert_eq!(top_folder(0, &e(&[("Photos", 1000)]), 1000), Top::Fine);
    }

    #[test]
    fn plain_words_for_sizes_and_failures() {
        assert_eq!(size_label(1_000_204_886_016), "1.0 TB");
        assert_eq!(size_label(512_110_190_592), "512 GB");
        assert_eq!(
            title(&Part {
                size: 64_000_000_000,
                ..Part::default()
            }),
            "64 GB partition"
        );
        assert!(ntfs_probe_message(15).unwrap().contains("Fast Startup"));
        assert!(ntfs_probe_message(0).is_none());
        assert!(mount_message("mount: /x: target is busy.").contains("in use"));
        assert!(mount_message("Windows is hibernated, refused to mount").contains("hibernated"));
        assert!(mount_message("whatever").contains("nothing was changed"));
        assert_eq!(fs_words("ntfs"), "Windows (NTFS)");
    }
}
