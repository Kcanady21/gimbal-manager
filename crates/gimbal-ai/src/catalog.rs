// SPDX-License-Identifier: GPL-3.0-or-later
//! `~/.local/state/gimbal-ai/catalog.json`: what the last scan found in
//! each models folder, with the folder's drive. A drive that isn't
//! connected still shows its models from here, greyed; one that comes back
//! is scanned again.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::drives::Drives;
use crate::model::{DriveRef, Model};

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub path: PathBuf,
    #[serde(default)]
    pub drive: Option<DriveRef>,
    #[serde(default)]
    pub models: Vec<Model>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub schema: u32,
    #[serde(default)]
    pub folders: Vec<Folder>,
}

impl Default for Catalog {
    fn default() -> Self {
        Catalog {
            schema: SCHEMA,
            folders: Vec::new(),
        }
    }
}

impl Catalog {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Catalog>(&t).ok())
            .filter(|c| c.schema <= SCHEMA)
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string(self).map_err(std::io::Error::other)?;
        crate::dirs::write_whole(path, &(text + "\n"))
    }

    /// The next catalog, from this scan: each folder found now replaces its
    /// entry; a folder that isn't there keeps its entry, greyed, only while
    /// its drive is disconnected. Returns the catalog and the greyed models.
    pub fn next(
        &self,
        scanned: &[Folder],
        missing: &[PathBuf],
        drives: &Drives,
    ) -> (Catalog, Vec<Model>) {
        let mut out = Catalog::default();
        let mut offline = Vec::new();
        out.folders.extend(scanned.iter().cloned());
        for path in missing {
            let Some(old) = self.folders.iter().find(|f| &f.path == path) else {
                continue;
            };
            let gone_drive = old
                .drive
                .as_ref()
                .and_then(|d| d.uuid.as_deref())
                .is_some_and(|u| !drives.connected(u));
            if !gone_drive {
                continue;
            }
            for m in &old.models {
                let mut m = m.clone();
                m.offline = true;
                m.loaded = false;
                offline.push(m);
            }
            out.folders.push(old.clone());
        }
        (out, offline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;
    use std::collections::HashMap;

    fn drive(uuid: &str) -> DriveRef {
        DriveRef {
            uuid: Some(uuid.into()),
            mount: "/run/media/k/Big".into(),
            source: "/dev/sdb1".into(),
            name: "Big drive".into(),
        }
    }

    #[test]
    fn a_drive_that_goes_away_keeps_its_models_greyed_and_comes_back_fresh() {
        let folder = PathBuf::from("/run/media/k/Big/Models");
        let mut m = Model::stub("path:/run/media/k/Big/Models/a.gguf");
        m.loaded = true;
        let scanned = Folder {
            path: folder.clone(),
            drive: Some(drive("u1")),
            models: vec![m],
        };
        let none = Drives::default();
        let (first, off) = Catalog::default().next(std::slice::from_ref(&scanned), &[], &none);
        assert!(off.is_empty());
        // Unplugged: the folder is missing and its drive isn't mounted.
        let (second, off) = first.next(&[], std::slice::from_ref(&folder), &none);
        assert_eq!(off.len(), 1);
        assert!(off[0].offline && !off[0].loaded);
        assert_eq!(second.folders.len(), 1, "kept for next time");
        // Mounted again but the folder deleted: it goes.
        let back = Drives {
            mounts: crate::drives::parse_mountinfo(
                "90 26 8:17 / /run/media/k/Big rw - ext4 /dev/sdb1 rw\n",
            ),
            uuids: HashMap::from([("/dev/sdb1".into(), "u1".into())]),
            names: HashMap::new(),
        };
        let (third, off) = second.next(&[], std::slice::from_ref(&folder), &back);
        assert!(off.is_empty() && third.folders.is_empty());
        // Back with the folder: scanned fresh.
        let (fourth, off) = second.next(&[scanned], &[], &back);
        assert!(off.is_empty() && !fourth.folders[0].models[0].offline);
    }

    #[test]
    fn saved_and_read_back() {
        let dir = std::env::temp_dir().join(format!("gimbal-ai-catalog-{}", std::process::id()));
        let path = dir.join("catalog.json");
        let c = Catalog {
            schema: 1,
            folders: vec![Folder {
                path: "/m".into(),
                drive: Some(drive("u")),
                models: vec![Model::stub("k")],
            }],
        };
        c.save(&path).unwrap();
        assert_eq!(Catalog::load(&path), c);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
