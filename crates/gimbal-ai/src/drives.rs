// SPDX-License-Identifier: GPL-3.0-or-later
//! Which drive a path is on: `/proc/self/mountinfo` (by the path's device
//! number, then the longest mount point) and `/dev/disk/by-uuid` for the
//! filesystem's UUID. No commands. A drive's name as Settings shows it comes
//! from Gimbal Manager (`names`).

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::model::DriveRef;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub dev: (u32, u32),
    pub point: PathBuf,
    pub fstype: String,
    pub source: String,
    pub read_only: bool,
}

/// `mountinfo`'s octal escapes (`\040` is a space).
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 3 < b.len()
            && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            let v = (b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0');
            out.push(v);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The mounts in a `mountinfo` file.
pub fn parse_mountinfo(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let l: Vec<&str> = left.split(' ').collect();
            let r: Vec<&str> = right.split(' ').collect();
            let (maj, min) = l.get(2)?.split_once(':')?;
            Some(Mount {
                dev: (maj.parse().ok()?, min.parse().ok()?),
                point: PathBuf::from(unescape(l.get(4)?)),
                read_only: l.get(5).is_some_and(|o| o.split(',').any(|x| x == "ro")),
                fstype: (*r.first()?).to_string(),
                source: unescape(r.get(1)?),
            })
        })
        .collect()
}

/// glibc's `major()` and `minor()`.
pub fn split_dev(dev: u64) -> (u32, u32) {
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
    let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
    (major as u32, minor as u32)
}

/// The computer's mounts and filesystem UUIDs, read once per scan.
#[derive(Debug, Clone, Default)]
pub struct Drives {
    pub mounts: Vec<Mount>,
    /// Block device (canonical) → filesystem UUID.
    pub uuids: HashMap<String, String>,
    /// UUID → the name Settings shows (from Gimbal Manager).
    pub names: HashMap<String, String>,
}

impl Drives {
    /// The real computer's.
    pub fn read() -> Self {
        let mounts =
            parse_mountinfo(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default());
        let mut uuids = HashMap::new();
        if let Ok(rd) = std::fs::read_dir("/dev/disk/by-uuid") {
            for e in rd.flatten() {
                if let Ok(dev) = std::fs::canonicalize(e.path()) {
                    uuids.insert(
                        dev.to_string_lossy().into_owned(),
                        e.file_name().to_string_lossy().into_owned(),
                    );
                }
            }
        }
        Drives {
            mounts,
            uuids,
            names: HashMap::new(),
        }
    }

    /// The mount `path` is on: the one with the path's device number and
    /// the longest mount point that holds it; else the longest mount point.
    pub fn mount_of(&self, path: &Path) -> Option<&Mount> {
        let dev = std::fs::metadata(path).ok().map(|m| split_dev(m.dev()));
        let holds = |m: &&Mount| path.starts_with(&m.point);
        let by_dev = dev.and_then(|d| {
            self.mounts
                .iter()
                .filter(|m| m.dev == d)
                .filter(holds)
                .max_by_key(|m| m.point.as_os_str().len())
        });
        by_dev.or_else(|| {
            self.mounts
                .iter()
                .filter(holds)
                .max_by_key(|m| m.point.as_os_str().len())
        })
    }

    pub fn drive_of(&self, path: &Path) -> Option<DriveRef> {
        let m = self.mount_of(path)?;
        let uuid = self.uuids.get(&m.source).cloned();
        let name = uuid
            .as_ref()
            .and_then(|u| self.names.get(u).cloned())
            .unwrap_or_else(|| m.source.clone());
        Some(DriveRef {
            uuid,
            mount: m.point.clone(),
            source: m.source.clone(),
            name,
        })
    }

    /// Whether the drive with this UUID is connected (mounted) now.
    pub fn connected(&self, uuid: &str) -> bool {
        self.mounts
            .iter()
            .any(|m| self.uuids.get(&m.source).is_some_and(|u| u == uuid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &str = "\
26 1 0:32 /@ / rw,noatime shared:1 - btrfs /dev/nvme0n1p2 rw,ssd
27 26 0:32 /@home /home rw,noatime shared:2 - btrfs /dev/nvme0n1p2 rw,ssd
90 26 259:5 / /run/media/kyle/Nvme\\040Storage rw,nosuid shared:40 - ext4 /dev/nvme1n1p1 rw
91 26 8:1 / /mnt/Old ro,nosuid shared:41 - ext4 /dev/sda1 ro
";

    #[test]
    fn mounts_are_read_with_their_devices_and_escapes() {
        let m = parse_mountinfo(INFO);
        assert_eq!(m.len(), 4);
        assert_eq!(m[1].point, Path::new("/home"));
        assert_eq!(m[1].dev, (0, 32));
        assert_eq!(m[2].point, Path::new("/run/media/kyle/Nvme Storage"));
        assert!(m[3].read_only && !m[2].read_only);
    }

    #[test]
    fn a_path_is_on_its_longest_mount_and_drives_have_uuids() {
        let d = Drives {
            mounts: parse_mountinfo(INFO),
            uuids: HashMap::from([
                ("/dev/nvme0n1p2".into(), "6db7".into()),
                ("/dev/nvme1n1p1".into(), "aa11".into()),
            ]),
            names: HashMap::from([("6db7".into(), "Samsung SSD 990 EVO 1TB".into())]),
        };
        let r = d
            .drive_of(Path::new("/home/nobody-gimbal-test/Models/x.gguf"))
            .unwrap();
        assert_eq!(r.mount, Path::new("/home"));
        assert_eq!(r.uuid.as_deref(), Some("6db7"));
        assert_eq!(r.name, "Samsung SSD 990 EVO 1TB");
        let r = d
            .drive_of(Path::new("/run/media/kyle/Nvme Storage/Models"))
            .unwrap();
        assert_eq!(r.uuid.as_deref(), Some("aa11"));
        assert_eq!(r.name, "/dev/nvme1n1p1", "no name known: the device");
        assert!(d.connected("aa11") && !d.connected("gone"));
    }

    #[test]
    fn device_numbers_split_like_glibc() {
        assert_eq!(split_dev(0x0103), (1, 3));
        assert_eq!(split_dev((259 << 8) | 5), (259, 5));
        assert_eq!(split_dev(0x20), (0, 32));
    }
}
