// SPDX-License-Identifier: GPL-3.0-or-later
//! Local AI's system facts for Gimbal Manager (AI2 + AI3): the graphics
//! cards with AMD's ROCm targets (for llama.cpp's package), whether the
//! home folder has hourly snapshots (for Remove's "space comes back later"),
//! making a models folder by AI-D12's subvolume rule, and setting Strata's
//! data folder after its install. The rules are gm-core's `local_ai` and
//! `place`; finding models and talking to engines is the `gimbal-ai` crate.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gm_core::local_ai::{Gpu, gfx_target};

/// `/sys/class/kfd/kfd/topology/nodes/*/properties`: AMD's ROCm target per
/// PCI device id.
fn kfd_targets(kfd_nodes: &Path) -> HashMap<u16, String> {
    let mut out = HashMap::new();
    for e in std::fs::read_dir(kfd_nodes).into_iter().flatten().flatten() {
        let Ok(text) = std::fs::read_to_string(e.path().join("properties")) else {
            continue;
        };
        let field = |k: &str| {
            text.lines().find_map(|l| {
                let (key, v) = l.split_once(' ')?;
                (key == k).then(|| v.trim().parse::<u32>().ok()).flatten()
            })
        };
        if let (Some(dev), Some(v)) = (field("device_id"), field("gfx_target_version"))
            && let (Ok(dev), Some(t)) = (u16::try_from(dev), gfx_target(v))
        {
            out.insert(dev, t);
        }
    }
    out
}

/// The graphics cards, each with its ROCm target when it's AMD's.
pub fn gpus(drm: &Path, kfd_nodes: &Path) -> Vec<Gpu> {
    let targets = kfd_targets(kfd_nodes);
    crate::graphics::cards(drm)
        .into_iter()
        .map(|c| Gpu {
            vendor: c.vendor,
            gfx: targets.get(&c.device).cloned(),
        })
        .collect()
}

/// This computer's cards.
pub fn system_gpus() -> Vec<Gpu> {
    gpus(
        Path::new("/sys/class/drm"),
        Path::new("/sys/class/kfd/kfd/topology/nodes"),
    )
}

/// Whether the home folder has hourly snapshots: the snapshot tool's
/// `space.json` (the file Settings → Storage reads) counts some.
pub fn home_snapshots(snapshot_dir: &Path) -> bool {
    std::fs::read_to_string(snapshot_dir.join("space.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<gm_core::storage::SnapshotSpace>(&t).ok())
        .is_some_and(|s| s.snapshots > 0)
}

fn on_btrfs(path: &Path) -> bool {
    const BTRFS: i64 = 0x9123_683e;
    let mut p = path.to_path_buf();
    while !p.exists() {
        if !p.pop() {
            return false;
        }
    }
    rustix::fs::statfs(&p).is_ok_and(|s| s.f_type == BTRFS)
}

/// Makes `folder` for models (AI-D12): an existing folder is used as it is;
/// a new one in the home folder on Btrfs is a subvolume of its own, so the
/// hourly snapshots skip it; anything else is a plain folder.
pub fn make_models_folder(folder: &Path, home: &Path) -> Result<(), String> {
    if folder.is_dir() {
        return Ok(());
    }
    if gm_core::place::as_subvolume(folder, home, false, on_btrfs(home)) {
        if let Some(parent) = folder.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let btrfs = ["/run/current-system/sw/bin/btrfs"]
            .iter()
            .map(PathBuf::from)
            .find(|p| p.exists());
        if let Some(b) = btrfs {
            let ok = Command::new(b)
                .args(["subvolume", "create"])
                .arg(folder)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                return Ok(());
            }
        }
    }
    std::fs::create_dir_all(folder)
        .map_err(|e| format!("{} couldn't be made: {e}", folder.display()))
}

/// Strata's `data_dir` (in its `app-settings.json`), if it has one.
pub fn strata_data_dir(data_home: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(data_home.join("strata/app-settings.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("data_dir")?.as_str().map(PathBuf::from)
}

/// Sets Strata's data folder before it first starts (the answer to AI-D12's
/// question after its install). Its other settings are kept; the file stays
/// private to the person, as Strata writes it.
pub fn set_strata_data_dir(data_home: &Path, dir: &Path, now_secs: f64) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = data_home.join("strata/app-settings.json");
    let mut v: serde_json::Value = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    v["data_dir"] = serde_json::Value::String(dir.display().to_string());
    v["data_dir_at"] = serde_json::json!(now_secs);
    let parent = file.parent().unwrap_or(data_home);
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = parent.join(".app-settings.json.gimbal");
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        f.write_all(
            serde_json::to_string_pretty(&v)
                .map_err(|e| e.to_string())?
                .as_bytes(),
        )
        .map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gimbal-ai-sys-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn rocm_targets_come_from_kfd_by_device() {
        let root = scratch("kfd");
        let nodes = root.join("nodes");
        for (i, (dev, v)) in [(0, 0), (29772, 110000), (5056, 100306)].iter().enumerate() {
            let n = nodes.join(i.to_string());
            std::fs::create_dir_all(&n).unwrap();
            std::fs::write(
                n.join("properties"),
                format!(
                    "cpu_cores_count 0\ngfx_target_version {v}\nvendor_id 4098\ndevice_id {dev}\n"
                ),
            )
            .unwrap();
        }
        let t = kfd_targets(&nodes);
        assert_eq!(t.get(&29772).map(String::as_str), Some("gfx1100"));
        assert_eq!(t.get(&5056).map(String::as_str), Some("gfx1036"));
        assert!(!t.contains_key(&0));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshots_are_on_when_the_tool_counts_some() {
        let root = scratch("snap");
        assert!(!home_snapshots(&root));
        std::fs::write(
            root.join("space.json"),
            r#"{"bytes": 1, "snapshots": 24, "measured": true}"#,
        )
        .unwrap();
        assert!(home_snapshots(&root));
        std::fs::write(root.join("space.json"), r#"{"bytes": 0, "snapshots": 0}"#).unwrap();
        assert!(!home_snapshots(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stratas_data_folder_is_set_and_its_other_settings_kept() {
        let root = scratch("strata");
        assert_eq!(strata_data_dir(&root), None);
        std::fs::create_dir_all(root.join("strata")).unwrap();
        std::fs::write(
            root.join("strata/app-settings.json"),
            r#"{"theme": "dark"}"#,
        )
        .unwrap();
        set_strata_data_dir(&root, Path::new("/home/k/Models/Strata"), 1.5).unwrap();
        assert_eq!(
            strata_data_dir(&root).as_deref(),
            Some(Path::new("/home/k/Models/Strata"))
        );
        let v: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("strata/app-settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["data_dir_at"], 1.5);
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(root.join("strata/app-settings.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_models_folder_outside_the_home_folder_is_a_plain_folder() {
        let root = scratch("mk");
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let f = root.join("elsewhere/Models");
        make_models_folder(&f, &home).unwrap();
        assert!(f.is_dir());
        make_models_folder(&f, &home).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }
}
