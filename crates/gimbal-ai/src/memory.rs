// SPDX-License-Identifier: GPL-3.0-or-later
//! The memory check before a load (AI4 T5, AI-D13).
//!
//! **What's free:** RAM is `MemAvailable` from `/proc/meminfo`; an AMD
//! card's VRAM is `mem_info_vram_total` − `mem_info_vram_used` in
//! `/sys/class/drm/cardN/device/`; NVIDIA's comes from `nvidia-smi` when
//! it's installed. A card with less than 4 GiB of its own (an integrated
//! one, with shared memory) counts as RAM only. **The display card** is the
//! one with a connected connector (`/sys/class/drm/cardN-*/status`): the
//! reserve (`reserve_mib`, 3.5 GB out of the box) stays free on it.
//!
//! **What's needed:** the engine's own number first (Ollama's last
//! `/api/ps` size; Maya measured on its last load, since Maya can't say what
//! a config needs before it loads); otherwise, from the GGUF: the files
//! (projector included) plus the key–value cache at the context size, plus
//! 10% (it errs high; AI4b's calibration replaces it with a measurement); a
//! safetensors folder is its size plus 20%.
//!
//! Everything reads under a root folder, so tests give fixture trees.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{Format, Model};
use crate::sys::Sys;

const MIB: u64 = 1 << 20;
/// Cards with less of their own memory than this share the RAM.
const SHARED_BELOW_MIB: u64 = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// `card1`, or `nvidia0`.
    pub name: String,
    /// The PCI address, `0000:03:00.0`.
    pub pci: String,
    pub total_mib: u64,
    pub free_mib: u64,
    /// It drives the screens.
    pub display: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Free {
    pub ram_mib: u64,
    /// Cards with memory of their own.
    pub cards: Vec<Card>,
}

impl Free {
    pub fn vram_mib(&self) -> u64 {
        self.cards.iter().map(|c| c.free_mib).sum()
    }

    /// What a load may use: everything free, less the reserve on the
    /// display card (or overall, with no display card).
    pub fn usable_mib(&self, reserve_mib: u64) -> u64 {
        (self.ram_mib + self.vram_mib()).saturating_sub(reserve_mib)
    }

    /// The PCI address of the card that drives the screens.
    pub fn display_pci(&self) -> Option<&str> {
        self.cards
            .iter()
            .find(|c| c.display)
            .map(|c| c.pci.as_str())
    }
}

fn read(root: &Path, p: &str) -> Option<String> {
    std::fs::read_to_string(root.join(p.trim_start_matches('/'))).ok()
}

fn number(p: &Path) -> Option<u64> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// `MemAvailable` in MiB.
pub fn ram_free_mib(root: &Path) -> u64 {
    read(root, "/proc/meminfo")
        .and_then(|t| {
            t.lines()
                .find(|l| l.starts_with("MemAvailable:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .map(|kib| kib / 1024)
        .unwrap_or(0)
}

/// `MemTotal` in MiB.
pub fn ram_total_mib(root: &Path) -> u64 {
    read(root, "/proc/meminfo")
        .and_then(|t| {
            t.lines()
                .find(|l| l.starts_with("MemTotal:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .map(|kib| kib / 1024)
        .unwrap_or(0)
}

/// The DRM cards (`card0`, `card1`, …) with their PCI addresses.
fn drm_cards(root: &Path) -> Vec<(String, String, PathBuf)> {
    let dir = root.join("sys/class/drm");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(n) = name.strip_prefix("card") else {
            continue;
        };
        if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let dev = e.path().join("device");
        let pci = std::fs::read_to_string(dev.join("uevent"))
            .ok()
            .and_then(|t| {
                t.lines()
                    .find_map(|l| l.strip_prefix("PCI_SLOT_NAME=").map(str::to_string))
            })
            .or_else(|| {
                std::fs::read_link(&dev)
                    .ok()
                    .and_then(|l| l.file_name().map(|f| f.to_string_lossy().into_owned()))
            })
            .unwrap_or_default();
        out.push((name, pci, dev));
    }
    out.sort();
    out
}

/// The PCI addresses of cards with a connected connector.
pub fn display_pcis(root: &Path) -> Vec<String> {
    let cards = drm_cards(root);
    let dir = root.join("sys/class/drm");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((card, _)) = name.split_once('-') else {
            continue;
        };
        let connected =
            std::fs::read_to_string(e.path().join("status")).is_ok_and(|s| s.trim() == "connected");
        if connected
            && let Some((_, pci, _)) = cards.iter().find(|(c, _, _)| c == card)
            && !out.contains(pci)
        {
            out.push(pci.clone());
        }
    }
    out
}

/// NVIDIA's cards from `nvidia-smi` (MiB): (PCI, total, used).
fn nvidia(sys: &Sys) -> Vec<(String, u64, u64)> {
    let Some(p) = sys.run.find("nvidia-smi") else {
        return Vec::new();
    };
    let Some(o) = sys.run.run(
        &p,
        &[
            "--query-gpu=pci.bus_id,memory.total,memory.used",
            "--format=csv,noheader,nounits",
        ],
        crate::engines::QUICK,
    ) else {
        return Vec::new();
    };
    o.stdout
        .lines()
        .filter_map(|l| {
            let mut f = l.split(',').map(str::trim);
            let bus = f.next()?.to_lowercase();
            let total = f.next()?.parse().ok()?;
            let used = f.next()?.parse().ok()?;
            // nvidia-smi says 00000000:01:00.0; sysfs says 0000:01:00.0.
            let pci = match bus.split_once(':') {
                Some((dom, rest)) if dom.len() > 4 => format!("{}:{rest}", &dom[dom.len() - 4..]),
                _ => bus,
            };
            Some((pci, total, used))
        })
        .collect()
}

/// What's free now, under `root` (`/` on the computer).
pub fn free(root: &Path, sys: Option<&Sys>) -> Free {
    let displays = display_pcis(root);
    let mut cards = Vec::new();
    for (name, pci, dev) in drm_cards(root) {
        let (Some(total), Some(used)) = (
            number(&dev.join("mem_info_vram_total")),
            number(&dev.join("mem_info_vram_used")),
        ) else {
            continue;
        };
        let total_mib = total / MIB;
        if total_mib < SHARED_BELOW_MIB {
            continue;
        }
        cards.push(Card {
            display: displays.contains(&pci),
            name,
            pci,
            total_mib,
            free_mib: total.saturating_sub(used) / MIB,
        });
    }
    if let Some(sys) = sys {
        for (i, (pci, total, used)) in nvidia(sys).into_iter().enumerate() {
            if cards.iter().any(|c| c.pci == pci) {
                continue;
            }
            cards.push(Card {
                display: displays.contains(&pci),
                name: format!("nvidia{i}"),
                pci,
                total_mib: total,
                free_mib: total.saturating_sub(used),
            });
        }
    }
    Free {
        ram_mib: ram_free_mib(root),
        cards,
    }
}

/// ROCm's device order: the GPU nodes of the KFD topology, by node number,
/// as PCI addresses. llama.cpp's ROCm devices (`ROCm0`, `ROCm1`, …) follow
/// it (step 0, Dec 13: ROCm0 = 03:00.0, ROCm1 = 11:00.0, ROCm2 = the
/// integrated card).
pub fn rocm_order(root: &Path) -> Vec<String> {
    let dir = root.join("sys/class/kfd/kfd/topology/nodes");
    let mut nodes: Vec<(u32, String)> = Vec::new();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let Ok(n) = e.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(e.path().join("properties")) else {
            continue;
        };
        let field = |k: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(k)?.trim().parse::<u64>().ok())
        };
        if field("simd_count ").unwrap_or(0) == 0 {
            continue;
        }
        let loc = field("location_id ").unwrap_or(0);
        let dom = field("domain ").unwrap_or(0);
        nodes.push((
            n,
            format!(
                "{dom:04x}:{:02x}:{:02x}.{:x}",
                loc >> 8,
                (loc >> 3) & 31,
                loc & 7
            ),
        ));
    }
    nodes.sort();
    nodes.into_iter().map(|(_, p)| p).collect()
}

/// MiB in use on each card now, by PCI address (sysfs counts every
/// program's use, the desktop's included).
pub fn used_mib(root: &Path) -> Vec<(String, u64)> {
    drm_cards(root)
        .into_iter()
        .filter_map(|(_, pci, dev)| Some((pci, number(&dev.join("mem_info_vram_used"))? / MIB)))
        .collect()
}

/// Whether this computer runs on its battery now: None on a computer with
/// no battery (a desktop).
pub fn on_battery(root: &Path) -> Option<bool> {
    let dir = root.join("sys/class/power_supply");
    let mut battery = false;
    let mut mains_online = false;
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let p = e.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        let name = e.file_name().to_string_lossy().into_owned();
        if kind.trim() == "Battery" || name.starts_with("BAT") {
            battery = true;
        } else if kind.trim() == "Mains"
            && std::fs::read_to_string(p.join("online")).is_ok_and(|o| o.trim() == "1")
        {
            mains_online = true;
        }
    }
    battery.then_some(!mains_online)
}

/// Minutes idle before the loaded model unloads: the setting, else this
/// computer's default (off on desktops; on a laptop, 15 while on battery).
/// None: never.
pub fn idle_minutes(setting: Option<u32>, root: &Path) -> Option<u32> {
    match setting {
        Some(0) => None,
        Some(n) => Some(n),
        None => (on_battery(root) == Some(true)).then_some(15),
    }
}

/// Where a "needed" number came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    /// The engine's own number.
    Engine,
    /// What its last load used, measured.
    Measured,
    /// From the files.
    Estimate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Need {
    pub mib: u64,
    pub source: Source,
}

/// The GGUF a model runs from: its main file, or (Ollama) the blob that is
/// a model.
fn gguf_of(m: &Model) -> Option<crate::gguf::Header> {
    std::iter::once(&m.main)
        .chain(m.files.iter())
        .filter(|p| p.is_file())
        .filter_map(|p| crate::gguf::read(p).ok())
        .find(|h| h.block_count.is_some())
}

fn files_bytes(m: &Model) -> u64 {
    if m.size > 0 {
        m.size
    } else {
        m.files
            .iter()
            .filter_map(|f| f.metadata().ok())
            .map(|x| x.len())
            .sum()
    }
}

/// Bytes of key–value cache per token, from the model's GGUF.
pub fn kv_per_token(m: &Model) -> Option<u64> {
    gguf_of(m).and_then(|h| h.kv_bytes_per_token())
}

/// What the files say `m` needs at `context` tokens (MiB), or None when
/// they can't say (Maya's, Strata's).
pub fn estimate(m: &Model, context: u64) -> Option<u64> {
    match m.format {
        Format::Gguf | Format::Ollama => {
            let kv = kv_per_token(m)?.saturating_mul(context);
            let total = files_bytes(m).saturating_add(kv);
            Some(total.saturating_add(total / 10) / MIB)
        }
        Format::Safetensors => {
            let b = files_bytes(m);
            Some(b.saturating_add(b / 5) / MIB)
        }
        Format::Maya | Format::Strata => None,
        // AI9's step 0 (Dec 18): Whisper large-v3-turbo (1,625 MB) used
        // 1,818 MiB on a card and peaked at 1,783 MiB in RAM; Kokoro's
        // 401 MB peaked at 596 MB for a paragraph; Piper's 81 MB at 273 MB.
        Format::Whisper => {
            let b = files_bytes(m);
            Some((b.saturating_add(b / 5) / MIB).saturating_add(256))
        }
        Format::Kokoro => {
            let b = files_bytes(m);
            Some(b.saturating_add(b * 3 / 5) / MIB)
        }
        Format::Piper => Some(files_bytes(m) / MIB + 256),
    }
}

/// The largest context that fits in `usable_mib` by the estimate, capped at
/// the trained maximum, rounded down to 1K. None when the files can't say.
pub fn fits_context(m: &Model, usable_mib: u64) -> Option<u64> {
    if !matches!(m.format, Format::Gguf | Format::Ollama) {
        return None;
    }
    let per = kv_per_token(m)?.max(1);
    // need = (files + per × ctx) × 1.1 ≤ usable
    let budget = (usable_mib.saturating_mul(MIB) as f64 / 1.1) as u64;
    let ctx = budget.saturating_sub(files_bytes(m)) / per;
    let ctx = match m.trained_context {
        Some(t) => ctx.min(t),
        None => ctx,
    };
    Some(ctx / 1024 * 1024)
}

/// The context a model loads at: the person's setting, else the engine's
/// set size, else the trained maximum capped at what fits (AI-D14), else
/// 8K.
pub fn default_context(m: &Model, set: Option<u64>, usable_mib: u64) -> u64 {
    if let Some(c) = set.filter(|c| *c > 0) {
        return c;
    }
    if let Some(c) = m.context.filter(|c| *c > 0) {
        return c;
    }
    match (m.trained_context, fits_context(m, usable_mib)) {
        (Some(t), Some(f)) => t.min(f.max(4096)),
        (Some(t), None) => t.min(32_768),
        (None, Some(f)) => f.clamp(4096, 32_768),
        (None, None) => 8192,
    }
}

/// Memory in words, binary units as the reserve is set: "34 GB", "3.5 GB".
pub fn mem_words(mib: u64) -> String {
    let gb = mib as f64 / 1024.0;
    if gb >= 10.0 {
        format!("{} GB", gb.round() as u64)
    } else if gb >= 1.0 {
        let s = format!("{gb:.1}");
        format!("{} GB", s.trim_end_matches(".0"))
    } else {
        format!("{mib} MB")
    }
}

/// The check's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub fits: bool,
    pub need_mib: Option<u64>,
    pub usable_mib: u64,
    /// "Needs about 34 GB; 28 GB is free (RAM 20 GB, graphics cards 8 GB),
    /// keeping 3.5 GB for the screens."
    pub sentence: String,
}

/// Does `need` fit, with `frees_mib` coming back from models unloaded
/// first? No number (Maya's first load): it's the engine's own check.
pub fn check(need: Option<Need>, free: &Free, reserve_mib: u64, frees_mib: u64) -> Verdict {
    let ram = free.ram_mib;
    let vram = free.vram_mib();
    let usable = free.usable_mib(reserve_mib) + frees_mib;
    let have = format!(
        "{} is free ({}{})",
        mem_words(ram + vram + frees_mib),
        format_args!("RAM {}", mem_words(ram)),
        if free.cards.is_empty() {
            String::new()
        } else {
            format!(", graphics cards {}", mem_words(vram))
        }
    );
    let keep = if reserve_mib == 0 {
        String::new()
    } else {
        format!(", keeping {} for the screens", mem_words(reserve_mib))
    };
    match need {
        None => Verdict {
            fits: true,
            need_mib: None,
            usable_mib: usable,
            sentence: format!("The engine checks its own memory; {have}{keep}."),
        },
        Some(n) => Verdict {
            fits: n.mib <= usable,
            need_mib: Some(n.mib),
            usable_mib: usable,
            sentence: format!("Needs about {}; {have}{keep}.", mem_words(n.mib)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gguf::test_file::{self, Kv};

    fn put(root: &Path, p: &str, text: &str) {
        let f = root.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }

    /// Kyle's desktop on Dec 13: two RX 7900s (screens on 03:00.0), the
    /// integrated card, 116 GiB available.
    fn desktop(root: &Path) {
        let _ = std::fs::remove_dir_all(root);
        put(
            root,
            "proc/meminfo",
            "MemTotal:       129000000 kB\nMemFree:  1 kB\nMemAvailable:   121634816 kB\n",
        );
        for (card, pci, total, used) in [
            ("card0", "0000:11:00.0", 21_458_059_264u64, 27_947_008u64),
            ("card1", "0000:03:00.0", 21_458_059_264, 1_273_368_576),
            ("card2", "0000:79:00.0", 2_147_483_648, 20_914_176),
        ] {
            let d = format!("sys/class/drm/{card}/device");
            put(
                root,
                &format!("{d}/uevent"),
                &format!("DRIVER=amdgpu\nPCI_SLOT_NAME={pci}\n"),
            );
            put(
                root,
                &format!("{d}/mem_info_vram_total"),
                &format!("{total}\n"),
            );
            put(
                root,
                &format!("{d}/mem_info_vram_used"),
                &format!("{used}\n"),
            );
        }
        put(root, "sys/class/drm/card1-DP-2/status", "connected\n");
        put(root, "sys/class/drm/card1-DP-3/status", "connected\n");
        put(root, "sys/class/drm/card0-DP-1/status", "disconnected\n");
        put(root, "sys/class/drm/card0-Writeback-2/status", "unknown\n");
        for (n, loc, simd) in [(0, 0, 0), (1, 768, 168), (2, 4352, 168), (3, 30976, 4)] {
            put(
                root,
                &format!("sys/class/kfd/kfd/topology/nodes/{n}/properties"),
                &format!("simd_count {simd}\nlocation_id {loc}\ndomain 0\n"),
            );
        }
    }

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("gimbal-ai4-mem-{name}-{}", std::process::id()))
    }

    #[test]
    fn free_memory_and_the_display_card_from_fixture_trees() {
        let root = scratch("free");
        desktop(&root);
        let f = free(&root, None);
        assert_eq!(f.ram_mib, 118_784);
        assert_eq!(f.cards.len(), 2, "the integrated card shares the RAM");
        let display: Vec<&str> = f
            .cards
            .iter()
            .filter(|c| c.display)
            .map(|c| c.pci.as_str())
            .collect();
        assert_eq!(display, ["0000:03:00.0"]);
        assert_eq!(f.display_pci(), Some("0000:03:00.0"));
        assert_eq!(f.cards[1].free_mib, (21_458_059_264 - 1_273_368_576) / MIB);
        assert_eq!(
            rocm_order(&root),
            ["0000:03:00.0", "0000:11:00.0", "0000:79:00.0"]
        );
        assert_eq!(on_battery(&root), None, "a desktop");
        assert_eq!(idle_minutes(None, &root), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_laptop_unloads_after_15_minutes_only_on_battery() {
        let root = scratch("laptop");
        let _ = std::fs::remove_dir_all(&root);
        put(&root, "sys/class/power_supply/BAT1/type", "Battery\n");
        put(&root, "sys/class/power_supply/ACAD/type", "Mains\n");
        put(&root, "sys/class/power_supply/ACAD/online", "0\n");
        assert_eq!(on_battery(&root), Some(true));
        assert_eq!(idle_minutes(None, &root), Some(15));
        assert_eq!(idle_minutes(Some(0), &root), None, "Off");
        assert_eq!(idle_minutes(Some(60), &root), Some(60));
        put(&root, "sys/class/power_supply/ACAD/online", "1\n");
        assert_eq!(idle_minutes(None, &root), None, "on mains");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn gguf_model(root: &Path, file_mib: usize) -> Model {
        let p = root.join("m.gguf");
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(
            &p,
            test_file::bytes(
                &[
                    Kv::Str("general.architecture", "llama"),
                    Kv::U32("llama.block_count", 32),
                    Kv::U32("llama.embedding_length", 4096),
                    Kv::U32("llama.attention.head_count", 32),
                    Kv::U32("llama.attention.head_count_kv", 8),
                    Kv::U32("llama.context_length", 131_072),
                ],
                0,
            ),
        )
        .unwrap();
        let mut m = Model::stub("path:m");
        m.main = p.clone();
        m.files = vec![p];
        m.size = (file_mib as u64) * MIB;
        m.trained_context = Some(131_072);
        m
    }

    /// The estimate from a hand-made header: 32 layers × 8 heads × 256 × 2
    /// bytes = 128 KiB a token; 8 GiB of files at 32K = 8 + 4 GiB, + 10%.
    #[test]
    fn the_estimate_from_the_gguf_header() {
        let root = scratch("estimate");
        let m = gguf_model(&root, 8192);
        assert_eq!(kv_per_token(&m), Some(131_072));
        assert_eq!(estimate(&m, 32_768), Some((12_288.0 * 1.1) as u64));
        // What fits in 20 GiB: (20/1.1 − 8) GiB / 128 KiB.
        let ctx = fits_context(&m, 20_480).unwrap();
        assert!((80_000..90_000).contains(&ctx), "{ctx}");
        assert_eq!(ctx % 1024, 0);
        // Plenty of room: capped at the trained maximum.
        assert_eq!(fits_context(&m, 1_000_000), Some(131_072));
        assert_eq!(default_context(&m, None, 1_000_000), 131_072);
        assert_eq!(default_context(&m, Some(16_384), 1_000_000), 16_384);
        let mut maya = Model::stub("maya:x");
        maya.format = Format::Maya;
        maya.context = Some(1_048_576);
        assert_eq!(estimate(&maya, 1_048_576), None);
        assert_eq!(default_context(&maya, None, 0), 1_048_576);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_check_says_the_numbers() {
        let f = Free {
            ram_mib: 20 * 1024,
            cards: vec![Card {
                name: "card1".into(),
                pci: "0000:03:00.0".into(),
                total_mib: 20 * 1024,
                free_mib: 8 * 1024,
                display: true,
            }],
        };
        let v = check(
            Some(Need {
                mib: 34 * 1024,
                source: Source::Estimate,
            }),
            &f,
            RESERVE,
            0,
        );
        assert!(!v.fits);
        assert_eq!(
            v.sentence,
            "Needs about 34 GB; 28 GB is free (RAM 20 GB, graphics cards 8 GB), keeping 3.5 GB for the screens."
        );
        // What the old model frees on unload counts.
        let v = check(
            Some(Need {
                mib: 34 * 1024,
                source: Source::Estimate,
            }),
            &f,
            RESERVE,
            10 * 1024,
        );
        assert!(v.fits);
        // No number: the engine's own check.
        let v = check(None, &f, RESERVE, 0);
        assert!(v.fits && v.sentence.starts_with("The engine checks its own memory"));
    }

    const RESERVE: u64 = crate::settings::RESERVE_MIB;
}
