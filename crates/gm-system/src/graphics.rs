// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Graphics & gaming (M28), as the person, no root:
//!
//! - the cards in `/sys/class/drm` and their `hwmon` readings (GG2);
//! - names from `lspci -mm -D`, hardware video from `vainfo`, the Mesa
//!   version from `/run/opengl-driver` (GG3);
//! - which card Mango draws with, from its own file descriptors' `fdinfo`
//!   (GG10), `~/.config/gimbal/graphics.json`, and
//!   `gimbal-session switch-card` (GG12).
//!
//! Paths are parameters so the UI tests can point them at fixtures.

use std::path::{Path, PathBuf};

use gm_core::graphics::{self as gr, Card, GraphicsFile, Reading};

fn read(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn hex(path: &Path) -> u16 {
    u16::from_str_radix(read(path).trim_start_matches("0x"), 16).unwrap_or(0)
}

fn number(path: &Path) -> Option<u64> {
    read(path).parse().ok()
}

/// The cards under `drm` (`/sys/class/drm`), in number order.
pub fn cards(drm: &Path) -> Vec<Card> {
    let Ok(entries) = std::fs::read_dir(drm) else {
        return Vec::new();
    };
    let names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let mut out: Vec<Card> = names
        .iter()
        .filter(|n| {
            n.strip_prefix("card")
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|name| {
            let dev = drm.join(name).join("device");
            let real = std::fs::canonicalize(&dev).unwrap_or_default();
            let mut screens: Vec<String> = names
                .iter()
                .filter_map(|n| n.strip_prefix(&format!("{name}-")))
                .filter(|k| read(&drm.join(format!("{name}-{k}")).join("status")) == "connected")
                .map(str::to_string)
                .collect();
            screens.sort();
            let render = std::fs::read_dir(dev.join("drm")).ok().and_then(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .find(|n| n.starts_with("renderD"))
            });
            Card {
                name: name.clone(),
                pci: real
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                vendor: hex(&dev.join("vendor")),
                device: hex(&dev.join("device")),
                driver: std::fs::read_link(dev.join("driver"))
                    .ok()
                    .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()))
                    .unwrap_or_default(),
                boot: read(&dev.join("boot_vga")) == "1",
                screens,
                render,
            }
        })
        .collect();
    out.sort_by_key(|c| c.name[4..].parse::<u32>().unwrap_or(u32::MAX));
    out
}

/// A card's live values (GG2): what's there, nothing made up.
pub fn reading(drm: &Path, card: &Card) -> Reading {
    let dev = drm.join(&card.name).join("device");
    let mut r = Reading {
        busy: number(&dev.join("gpu_busy_percent")).map(|b| b.min(100) as u8),
        vram_used: number(&dev.join("mem_info_vram_used")),
        vram_total: number(&dev.join("mem_info_vram_total")),
        gtt_total: number(&dev.join("mem_info_gtt_total")),
        ..Reading::default()
    };
    let hwmon = std::fs::read_dir(dev.join("hwmon"))
        .ok()
        .and_then(|d| d.flatten().map(|e| e.path()).next());
    if let Some(h) = hwmon {
        for i in 1..=4 {
            if let Ok(v) = read(&h.join(format!("temp{i}_input"))).parse::<i64>() {
                let label = read(&h.join(format!("temp{i}_label")));
                r.temps.push((
                    if label.is_empty() {
                        format!("temp{i}")
                    } else {
                        label
                    },
                    v,
                ));
            }
        }
        r.power_uw = number(&h.join("power1_average")).or_else(|| number(&h.join("power1_input")));
        r.power_cap_uw = number(&h.join("power1_cap")).filter(|c| *c > 0);
        r.fan_rpm = number(&h.join("fan1_input"));
    }
    r
}

/// `lspci -mm -D`'s graphics names by slot.
pub fn names(lspci: &str) -> Vec<(String, String)> {
    let out = std::process::Command::new(lspci)
        .args(["-mm", "-D"])
        .stderr(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) => gm_core::about::graphics_by_slot(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => Vec::new(),
    }
}

/// Hardware video for a render node (`vainfo` from libva-utils), in words.
pub fn video(vainfo: &str, render: &str) -> Option<String> {
    let out = std::process::Command::new(vainfo)
        .args([
            "--display",
            "drm",
            "--device",
            &format!("/dev/dri/{render}"),
        ])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    gr::video_words(&String::from_utf8_lossy(&out.stdout))
}

/// Mesa's version, from the driver folder NixOS links (`/run/opengl-driver`).
pub fn mesa(driver_dir: &Path) -> Option<String> {
    for f in [
        "lib/libGLX_mesa.so.0",
        "lib/libEGL_mesa.so.0",
        "lib/dri/radeonsi_dri.so",
    ] {
        if let Ok(real) = std::fs::canonicalize(driver_dir.join(f))
            && let Some(v) = gr::mesa_version(&real.to_string_lossy())
        {
            return Some(v);
        }
    }
    None
}

/// Mango's GPU time by card (`pci → ns`), from its file descriptors.
/// Only the person's own Mango: `/proc/<pid>/fdinfo` of others can't be read.
pub fn mango_totals(proc_dir: &Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(proc_dir) else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if read(&p.join("comm")) != "mango" {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(p.join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let target = std::fs::read_link(fd.path()).unwrap_or_default();
            if !target.to_string_lossy().starts_with("/dev/dri/") {
                continue;
            }
            let info =
                std::fs::read_to_string(p.join("fdinfo").join(fd.file_name())).unwrap_or_default();
            if let Some((pci, ns)) = gr::fdinfo(&info) {
                // Several handles on one card share one client: keep the largest.
                match out.iter_mut().find(|(k, _)| *k == pci) {
                    Some((_, n)) => *n = (*n).max(ns),
                    None => out.push((pci, ns)),
                }
            }
        }
    }
    out
}

/// `~/.config/gimbal/graphics.json`.
pub fn graphics_path() -> PathBuf {
    glib::user_config_dir()
        .join("gimbal")
        .join(gr::GRAPHICS_FILE)
}

pub fn read_graphics(path: &Path) -> GraphicsFile {
    GraphicsFile::parse(&std::fs::read_to_string(path).unwrap_or_default())
}

pub fn write_graphics(path: &Path, f: &GraphicsFile) -> Result<(), String> {
    crate::keyboard::write_whole(path, &f.to_json(), "the graphics setting")
}

/// Whether the Steam recipe is set up (`apps.json` beside `configuration.nix`).
pub fn steam_set_up(apps_json: &Path) -> bool {
    std::fs::read_to_string(apps_json)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("recipes").and_then(|r| r.as_array()).cloned())
        .is_some_and(|r| {
            r.iter()
                .any(|x| x.get("id").and_then(|i| i.as_str()) == Some("steam"))
        })
}

/// `gimbal-session switch-card` (GG12): the running session closes the apps
/// and starts the desktop again on the chosen card; the login stays. It
/// answers before anything closes.
pub fn switch_card(gimbal_session: &str) -> Result<(), String> {
    let out = std::process::Command::new(gimbal_session)
        .arg("switch-card")
        .output()
        .map_err(|e| format!("Couldn't ask the session to switch cards ({e})."))?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr);
        let last = msg.lines().last().unwrap_or("").trim();
        Err(format!(
            "The session couldn't switch cards{}",
            if last.is_empty() {
                ".".to_string()
            } else {
                format!(" ({last}).")
            }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sysfs_tree_with_hwmon() {
        let root = std::env::temp_dir().join(format!("gm-graphics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dev = root.join("devices/0000:03:00.0");
        std::fs::create_dir_all(dev.join("hwmon/hwmon3")).unwrap();
        std::fs::create_dir_all(dev.join("drm/renderD128")).unwrap();
        std::fs::create_dir_all(root.join("drivers/amdgpu")).unwrap();
        std::os::unix::fs::symlink(root.join("drivers/amdgpu"), dev.join("driver")).unwrap();
        for (f, v) in [
            ("vendor", "0x1002"),
            ("device", "0x744c"),
            ("boot_vga", "1"),
            ("gpu_busy_percent", "42"),
            ("mem_info_vram_used", "1073741824"),
            ("mem_info_vram_total", "21458059264"),
            ("hwmon/hwmon3/temp1_input", "66000"),
            ("hwmon/hwmon3/temp1_label", "edge"),
            ("hwmon/hwmon3/temp2_input", "80000"),
            ("hwmon/hwmon3/temp2_label", "junction"),
            ("hwmon/hwmon3/power1_average", "120000000"),
            ("hwmon/hwmon3/power1_cap", "290000000"),
            ("hwmon/hwmon3/fan1_input", "1200"),
        ] {
            std::fs::write(dev.join(f), format!("{v}\n")).unwrap();
        }
        let drm = root.join("class/drm");
        std::fs::create_dir_all(drm.join("card1-DP-2")).unwrap();
        std::fs::write(drm.join("card1-DP-2/status"), "connected\n").unwrap();
        std::fs::create_dir_all(drm.join("card1")).unwrap();
        std::os::unix::fs::symlink(&dev, drm.join("card1/device")).unwrap();
        let cards = cards(&drm);
        assert_eq!(cards.len(), 1);
        let c = &cards[0];
        assert_eq!((c.vendor, c.device, c.boot), (0x1002, 0x744c, true));
        assert_eq!(c.driver, "amdgpu");
        assert_eq!(c.render.as_deref(), Some("renderD128"));
        assert_eq!(c.screens, vec!["DP-2".to_string()]);
        let r = reading(&drm, c);
        assert_eq!(
            gr::reading_words(&r),
            "Busy 42% · Memory 1 GB of 20 GB · 66 °C (hottest 80 °C) · 120 of 290 W · Fan 1200 rpm"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn steam_from_apps_json() {
        let dir = std::env::temp_dir().join(format!("gm-steam-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("apps.json");
        std::fs::write(
            &p,
            r#"{"version":1,"recipes":[{"id":"steam","users":["kyle"]}]}"#,
        )
        .unwrap();
        assert!(steam_set_up(&p));
        std::fs::write(&p, r#"{"version":1,"recipes":[{"id":"docker"}]}"#).unwrap();
        assert!(!steam_set_up(&p));
        assert!(!steam_set_up(&dir.join("none.json")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
