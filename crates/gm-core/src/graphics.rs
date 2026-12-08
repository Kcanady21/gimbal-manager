// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Graphics & gaming (gimbal-manager-prompts/M28-graphics-and-gaming.md):
//!
//! - **Cards** (GG2, GG3): what `/sys/class/drm/card*` and its `hwmon` say,
//!   in words; the drivers by maker; hardware video from `vainfo`.
//! - **Which card the desktop draws with** (GG10): the choice in
//!   `~/.config/gimbal/graphics.json` (gimbal-session reads it at every
//!   start), the card the screens are on, and Mango's real card from its
//!   file descriptors' `fdinfo`.
//! - **The switch popup's words** (GG11): "switch", never "restart" (Kyle).
//! - **`gaming.json`** (GG4–GG6): GameMode, the Steam overlay, GE-Proton,
//!   Gamescope and the Steam session; gimbald's `SetGaming` checks it.

use serde::{Deserialize, Serialize};

/// Gimbal Manager's file for the desktop's card, in `~/.config/gimbal`.
pub const GRAPHICS_FILE: &str = "graphics.json";
/// The gaming switches, beside `configuration.nix`.
pub const GAMING_FILE: &str = "gaming.json";

/// The launch texts the page offers to copy (GG4).
pub const GAMEMODE_LAUNCH: &str = "gamemoderun %command%";
pub const GAMESCOPE_LAUNCH: &str = "gamescope -f -- %command%";

/// One card, as sysfs says.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Card {
    /// `card1`.
    pub name: String,
    /// `0000:03:00.0`.
    pub pci: String,
    pub vendor: u16,
    pub device: u16,
    /// The kernel driver: `amdgpu`, `i915`, `xe`, `nouveau`, `nvidia`.
    pub driver: String,
    pub boot: bool,
    /// Connected connectors: `eDP-1`, `DP-2`.
    pub screens: Vec<String>,
    /// `renderD128`.
    pub render: Option<String>,
}

/// A card's live values; anything the card doesn't report is `None` (GG2).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Reading {
    pub busy: Option<u8>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub gtt_total: Option<u64>,
    /// `(label, millidegrees)`: hwmon's `edge`, `junction`, `mem`.
    pub temps: Vec<(String, i64)>,
    pub power_uw: Option<u64>,
    pub power_cap_uw: Option<u64>,
    pub fan_rpm: Option<u64>,
}

/// The maker by PCI vendor id.
pub fn maker(vendor: u16) -> &'static str {
    match vendor {
        0x1002 => "AMD",
        0x8086 => "Intel",
        0x10de => "NVIDIA",
        0x1af4 => "Virtual",
        _ => "Unknown maker",
    }
}

/// The drivers in words (GG3).
pub fn driver_words(vendor: u16, driver: &str) -> String {
    match (vendor, driver) {
        (_, "nvidia") => "NVIDIA's own driver".into(),
        (0x1002, _) => "RADV (Vulkan), radeonsi (OpenGL)".into(),
        (0x8086, _) => "ANV (Vulkan), iris (OpenGL)".into(),
        (0x10de, _) => "NVK (Vulkan), nouveau (OpenGL)".into(),
        (0x1af4, _) => "Venus (Vulkan), VirGL (OpenGL), through the host".into(),
        (_, d) if !d.is_empty() => format!("Kernel driver {d}"),
        _ => "No driver".into(),
    }
}

/// "eDP-1" → "Built-in screen"; others stay as they are.
pub fn screen_word(connector: &str) -> String {
    if connector.starts_with("eDP") || connector.starts_with("LVDS") || connector.starts_with("DSI")
    {
        "Built-in screen".into()
    } else {
        connector.to_string()
    }
}

pub fn screens_words(c: &Card) -> String {
    if c.screens.is_empty() {
        "No screens connected".into()
    } else {
        format!(
            "Screens: {}",
            c.screens
                .iter()
                .map(|s| screen_word(s))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1_073_741_824.0;
    if g >= 10.0 {
        format!("{g:.0} GB")
    } else {
        format!("{:.1} GB", g).replace(".0 GB", " GB")
    }
}

/// The live line: "Busy 12% · Memory 15.6 of 20 GB · 66 °C (hottest 108
/// °C) · 268 of 290 W · Fan 1979 rpm". Built-in graphics (a small reserve
/// and a large shared part) say "Reserved 2 GB · shared up to 30 GB".
pub fn reading_words(r: &Reading) -> String {
    let mut parts = Vec::new();
    if let Some(b) = r.busy {
        parts.push(format!("Busy {b}%"));
    }
    match (r.vram_used, r.vram_total, r.gtt_total) {
        (Some(u), Some(t), Some(g)) if t <= 4 * 1_073_741_824 && g > t => {
            parts.push(format!(
                "Reserved {} ({} used) · shared up to {}",
                gb(t),
                gb(u),
                gb(g)
            ));
        }
        (Some(u), Some(t), _) => parts.push(format!("Memory {} of {}", gb(u), gb(t))),
        _ => {}
    }
    let edge = r
        .temps
        .iter()
        .find(|(l, _)| l == "edge")
        .or(r.temps.first())
        .map(|(_, m)| *m);
    let hottest = r.temps.iter().map(|(_, m)| *m).max();
    match (edge, hottest) {
        (Some(e), Some(h)) if h > e + 1000 => {
            parts.push(format!("{} °C (hottest {} °C)", e / 1000, h / 1000))
        }
        (Some(e), _) => parts.push(format!("{} °C", e / 1000)),
        _ => {}
    }
    match (r.power_uw, r.power_cap_uw) {
        (Some(p), Some(c)) => parts.push(format!("{} of {} W", p / 1_000_000, c / 1_000_000)),
        (Some(p), None) => parts.push(format!("{} W", p / 1_000_000)),
        _ => {}
    }
    if let Some(f) = r.fan_rpm {
        parts.push(format!("Fan {f} rpm"));
    }
    if parts.is_empty() {
        "No readings".into()
    } else {
        parts.join(" · ")
    }
}

/// `vainfo`'s profiles in words (GG3): "Plays H.264, H.265, VP9, AV1 ·
/// records H.264, H.265, AV1". None when it lists nothing.
pub fn video_words(vainfo: &str) -> Option<String> {
    const ORDER: [(&str, &str); 8] = [
        ("H264", "H.264"),
        ("HEVC", "H.265"),
        ("VP8", "VP8"),
        ("VP9", "VP9"),
        ("AV1", "AV1"),
        ("MPEG2", "MPEG-2"),
        ("VC1", "VC-1"),
        ("JPEG", "JPEG"),
    ];
    let mut plays = Vec::new();
    let mut records = Vec::new();
    for line in vainfo.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("VAProfile") else {
            continue;
        };
        let Some((profile, entry)) = rest.split_once(':') else {
            continue;
        };
        let Some(codec) = ORDER.iter().find(|(k, _)| profile.trim().starts_with(k)) else {
            continue;
        };
        let entry = entry.trim();
        if entry == "VAEntrypointVLD" && !plays.contains(&codec.1) {
            plays.push(codec.1);
        }
        if entry.starts_with("VAEntrypointEnc") && !records.contains(&codec.1) {
            records.push(codec.1);
        }
    }
    let sort = |v: &mut Vec<&str>| v.sort_by_key(|c| ORDER.iter().position(|(_, w)| w == c));
    sort(&mut plays);
    sort(&mut records);
    let mut out = Vec::new();
    if !plays.is_empty() {
        out.push(format!("Plays {}", plays.join(", ")));
    }
    if !records.is_empty() {
        out.push(format!("records {}", records.join(", ")));
    }
    (!out.is_empty()).then(|| out.join(" · "))
}

/// Mesa's version from a store path inside it: `…-mesa-26.3.1/lib/…`.
pub fn mesa_version(path: &str) -> Option<String> {
    let i = path.find("-mesa-")?;
    let v: String = path[i + 6..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    (!v.is_empty()).then_some(v)
}

/// One `fdinfo` file's DRM device and its graphics-engine time (ns).
pub fn fdinfo(text: &str) -> Option<(String, u64)> {
    let mut pdev = None;
    let mut gfx = 0;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("drm-pdev:") {
            pdev = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("drm-engine-gfx:") {
            gfx = v.trim().trim_end_matches("ns").trim().parse().unwrap_or(0);
        }
    }
    pdev.map(|p| (p, gfx))
}

/// The card that drew between two samples of Mango's fdinfo totals
/// (`pci → ns`): the one whose time grew most, else the one with most time.
pub fn drawing_card(before: &[(String, u64)], after: &[(String, u64)]) -> Option<String> {
    let total = |v: &[(String, u64)], p: &str| -> u64 {
        v.iter().filter(|(k, _)| k == p).map(|(_, n)| *n).sum()
    };
    let mut pcis: Vec<&String> = after.iter().map(|(p, _)| p).collect();
    pcis.sort();
    pcis.dedup();
    let grew = pcis
        .iter()
        .map(|p| (*p, total(after, p).saturating_sub(total(before, p))))
        .filter(|(_, d)| *d > 0)
        .max_by_key(|(_, d)| *d);
    grew.map(|(p, _)| p.clone()).or_else(|| {
        pcis.iter()
            .map(|p| (*p, total(after, p)))
            .filter(|(_, n)| *n > 0)
            .max_by_key(|(_, n)| *n)
            .map(|(p, _)| p.clone())
    })
}

/// `graphics.json` (GG10). `desktop_card`: `auto` or `pci-0000:03:00.0`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphicsFile {
    pub desktop_card: String,
}

impl Default for GraphicsFile {
    fn default() -> Self {
        GraphicsFile {
            desktop_card: "auto".into(),
        }
    }
}

impl GraphicsFile {
    pub fn parse(text: &str) -> GraphicsFile {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// The chosen card's PCI name, or None for automatic.
    pub fn pci(&self) -> Option<&str> {
        self.desktop_card.strip_prefix("pci-")
    }
}

/// The card the desktop should draw with, as gimbal-session picks it: the
/// chosen card if present; for automatic, the card with screens (the boot
/// card among several), else the boot card.
pub fn wanted<'a>(cards: &'a [Card], file: &GraphicsFile) -> Option<&'a Card> {
    if let Some(pci) = file.pci()
        && let Some(c) = cards.iter().find(|c| c.pci == pci)
    {
        return Some(c);
    }
    let with: Vec<&Card> = cards.iter().filter(|c| !c.screens.is_empty()).collect();
    with.iter()
        .find(|c| c.boot)
        .or(with.first())
        .copied()
        .or_else(|| cards.iter().find(|c| c.boot))
        .or(cards.first())
}

fn slot(pci: &str) -> &str {
    pci.strip_prefix("0000:").unwrap_or(pci)
}

/// A card's name in lists: "Slot 03:00.0: AMD Radeon RX 7900 XT/…" when
/// two cards share a name (the slot first, so a cut-off name still tells
/// them apart; seen in the build VM), else just the name.
pub fn card_label(name: &str, pci: &str, same_name_elsewhere: bool) -> String {
    if same_name_elsewhere {
        format!("Slot {}: {name}", slot(pci))
    } else {
        name.to_string()
    }
}

/// A card in a sentence: "the card in slot 03:00.0" when two share a name.
pub fn card_phrase(name: &str, pci: &str, same_name_elsewhere: bool) -> String {
    if same_name_elsewhere {
        format!("the card in slot {}", slot(pci))
    } else {
        name.to_string()
    }
}

/// The popup (GG11, Kyle: it must not sound like the computer restarts).
pub const SWITCH_BODY: &str = "Your apps and windows will close while the desktop moves to the other card. Save your work first. The computer keeps running, you stay logged in, and things running in the background carry on. The screens go dark for a few seconds.";

pub fn switch_heading(card: &str) -> String {
    format!("Switch the desktop to {card}?")
}

/// The switch row's words when the desktop draws with one card but should
/// draw with another.
pub fn mismatch_words(screens_card: &str) -> String {
    format!("Your screens are on {screens_card}. Switch cards to draw there.")
}

/// `gaming.json` (GG6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GamingFile {
    pub version: u32,
    #[serde(default)]
    pub gamemode: bool,
    #[serde(default)]
    pub overlay: bool,
    #[serde(default)]
    pub ge_proton: bool,
    #[serde(default)]
    pub gamescope: bool,
    #[serde(default)]
    pub steam_session: bool,
}

impl GamingFile {
    pub const VERSION: u32 = 1;

    pub fn parse(text: &str) -> Result<GamingFile, String> {
        let f: GamingFile = serde_json::from_str(text).map_err(|e| format!("gaming.json: {e}"))?;
        if f.version != Self::VERSION {
            return Err(format!("gaming.json: version {} isn't known", f.version));
        }
        Ok(f)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// The job's words: "GameMode on, the Steam overlay off".
    pub fn changes(old: &GamingFile, new: &GamingFile) -> Vec<String> {
        let mut out = Vec::new();
        for (name, a, b) in [
            ("GameMode", old.gamemode, new.gamemode),
            (
                "the frame rate overlay in Steam games",
                old.overlay,
                new.overlay,
            ),
            ("GE-Proton in Steam", old.ge_proton, new.ge_proton),
            ("Gamescope", old.gamescope, new.gamescope),
            (
                "Steam at the login screen",
                old.steam_session,
                new.steam_session,
            ),
        ] {
            if a != b {
                out.push(format!("{name} {}", if b { "on" } else { "off" }));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_in_words() {
        // The desktop's AI card (step 0).
        let dgpu = Reading {
            busy: Some(100),
            vram_used: Some(15_649_779_712),
            vram_total: Some(21_458_059_264),
            gtt_total: Some(32_550_633_472),
            temps: vec![("edge".into(), 66_000), ("junction".into(), 108_000)],
            power_uw: Some(268_000_000),
            power_cap_uw: Some(290_000_000),
            fan_rpm: Some(1979),
        };
        assert_eq!(
            reading_words(&dgpu),
            "Busy 100% · Memory 15 GB of 20 GB · 66 °C (hottest 108 °C) · 268 of 290 W · Fan 1979 rpm"
        );
        // The laptop's 780M.
        let apu = Reading {
            busy: Some(0),
            vram_used: Some(774_098_944),
            vram_total: Some(2_147_483_648),
            gtt_total: Some(32_550_633_472),
            temps: vec![("edge".into(), 45_000)],
            power_uw: Some(4_000_000),
            ..Reading::default()
        };
        assert_eq!(
            reading_words(&apu),
            "Busy 0% · Reserved 2 GB (0.7 GB used) · shared up to 30 GB · 45 °C · 4 W"
        );
        assert_eq!(reading_words(&Reading::default()), "No readings");
    }

    #[test]
    fn drivers_screens_and_makers() {
        assert_eq!(
            driver_words(0x1002, "amdgpu"),
            "RADV (Vulkan), radeonsi (OpenGL)"
        );
        assert_eq!(driver_words(0x10de, "nvidia"), "NVIDIA's own driver");
        assert_eq!(
            driver_words(0x10de, "nouveau"),
            "NVK (Vulkan), nouveau (OpenGL)"
        );
        assert_eq!(maker(0x8086), "Intel");
        let c = Card {
            screens: vec!["eDP-1".into(), "DP-3".into()],
            ..Card::default()
        };
        assert_eq!(screens_words(&c), "Screens: Built-in screen, DP-3");
        assert_eq!(screens_words(&Card::default()), "No screens connected");
    }

    #[test]
    fn hardware_video() {
        let vainfo = "vainfo: Driver version: Mesa Gallium driver 26.3.1 for AMD Radeon 780M
vainfo: Supported profile and entrypoints
      VAProfileMPEG2Simple            : VAEntrypointVLD
      VAProfileH264Main               : VAEntrypointVLD
      VAProfileH264Main               : VAEntrypointEncSlice
      VAProfileHEVCMain               : VAEntrypointVLD
      VAProfileHEVCMain               : VAEntrypointEncSlice
      VAProfileVP9Profile0            : VAEntrypointVLD
      VAProfileAV1Profile0            : VAEntrypointVLD
      VAProfileAV1Profile0            : VAEntrypointEncSlice
      VAProfileNone                   : VAEntrypointVideoProc";
        assert_eq!(
            video_words(vainfo).as_deref(),
            Some("Plays H.264, H.265, VP9, AV1, MPEG-2 · records H.264, H.265, AV1")
        );
        assert_eq!(video_words("vainfo: error"), None);
    }

    #[test]
    fn mesa_and_fdinfo() {
        assert_eq!(
            mesa_version("/nix/store/abc-mesa-26.3.1/lib/libGLX_mesa.so.0").as_deref(),
            Some("26.3.1")
        );
        assert_eq!(mesa_version("/usr/lib/x86_64-linux-gnu"), None);
        let info = "pos:\t0\ndrm-driver:\tamdgpu\ndrm-pdev:\t0000:03:00.0\ndrm-engine-gfx:\t424829023172 ns\n";
        assert_eq!(fdinfo(info), Some(("0000:03:00.0".into(), 424_829_023_172)));
        let before = vec![("0000:03:00.0".into(), 100), ("0000:11:00.0".into(), 900)];
        let after = vec![("0000:03:00.0".into(), 400), ("0000:11:00.0".into(), 900)];
        assert_eq!(
            drawing_card(&before, &after).as_deref(),
            Some("0000:03:00.0")
        );
        // Nothing drew in between: the card with most time.
        assert_eq!(
            drawing_card(&before, &before).as_deref(),
            Some("0000:11:00.0")
        );
        assert_eq!(drawing_card(&[], &[]), None);
    }

    fn card(name: &str, pci: &str, boot: bool, screens: &[&str]) -> Card {
        Card {
            name: name.into(),
            pci: pci.into(),
            boot,
            screens: screens.iter().map(|s| s.to_string()).collect(),
            ..Card::default()
        }
    }

    #[test]
    fn the_desktop_card_follows_the_screens_or_the_choice() {
        let cards = vec![
            card("card1", "0000:03:00.0", false, &["DP-2"]),
            card("card2", "0000:11:00.0", true, &[]),
        ];
        let auto = GraphicsFile::default();
        assert_eq!(wanted(&cards, &auto).unwrap().name, "card1");
        let chosen = GraphicsFile {
            desktop_card: "pci-0000:11:00.0".into(),
        };
        assert_eq!(wanted(&cards, &chosen).unwrap().name, "card2");
        assert_eq!(GraphicsFile::parse(&chosen.to_json()), chosen);
        assert_eq!(GraphicsFile::parse("junk"), auto);
        assert_eq!(
            card_label("AMD Radeon RX 7900 XT", "0000:03:00.0", true),
            "Slot 03:00.0: AMD Radeon RX 7900 XT"
        );
        assert_eq!(
            card_phrase("x", "0000:03:00.0", true),
            "the card in slot 03:00.0"
        );
        assert_eq!(
            card_phrase("AMD Radeon 780M", "0000:c1:00.0", false),
            "AMD Radeon 780M"
        );
    }

    #[test]
    fn the_popup_never_says_restart() {
        let words = format!("{} {}", switch_heading("x"), SWITCH_BODY).to_lowercase();
        assert!(!words.contains("restart") && !words.contains("reboot"));
        assert!(words.contains("apps and windows will close"));
        assert!(words.contains("computer keeps running"));
    }

    #[test]
    fn the_gaming_file() {
        let f = GamingFile {
            version: 1,
            gamemode: true,
            overlay: true,
            ..GamingFile::default()
        };
        assert_eq!(GamingFile::parse(&f.to_json()).unwrap(), f);
        assert!(GamingFile::parse("{\"version\":2}").is_err());
        assert!(GamingFile::parse("{\"version\":1,\"cheats\":true}").is_err());
        assert!(GamingFile::parse("{\"version\":1,\"gamemode\":\"yes\"}").is_err());
        let old = GamingFile {
            version: 1,
            ..GamingFile::default()
        };
        assert_eq!(
            GamingFile::changes(&old, &f),
            vec!["GameMode on", "the frame rate overlay in Steam games on"]
        );
    }
}
