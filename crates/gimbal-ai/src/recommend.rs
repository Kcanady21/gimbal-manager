// SPDX-License-Identifier: GPL-3.0-or-later
//! Recommended for this computer (SCOPE-AI.md AI6, AI-D7): the tier table
//! (`data/recommendations.json`, shipped in each release, never hand-edited
//! on a computer), what this computer has (RAM, graphics cards, the
//! processor, the battery), and the one tier that matches.
//!
//! **The rules** (Kyle's, Dec 12):
//! - The table's lines are the computer's own sizes, rounded to the
//!   nearest GB, so a 16 GB computer that reports 15.5 GB counts as 16 and
//!   one that reports 14 doesn't (near a line, the lower tier wins).
//! - A graphics card under 6 GB counts as none; built-in graphics that
//!   share RAM already count as none (`memory`). Two cards add up.
//! - A GPU computer with less RAM than its row asks for drops to the GPU
//!   row whose RAM it meets; tier 3 (the model lives on the card) asks for
//!   none.
//! - Without AVX2 the processor rows 1–2 drop to tier 0: llama.cpp on such
//!   a processor is too slow.
//! - "Best plugged in" on battery; "Newer models may exist" when the table
//!   is more than six months old.
//!
//! The reserves (8 GB of RAM, 1.5 GB on the card that drives the screens)
//! are what Install a model's fit words keep back (`fit`).

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const TABLE: &str = include_str!("../data/recommendations.json");

/// Six months, as the scope says it.
pub const OLD_AFTER_DAYS: i64 = 183;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub path: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    pub id: String,
    pub title: String,
    /// "4-bit", or for Maya "the version Maya picks for this computer".
    pub quant: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// The commit the files were tested at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<File>,
    /// "llama-cpp" or "maya".
    pub engine: String,
    /// The starting context (calibration raises it after install).
    pub context: u64,
    pub expect: String,
    /// Tier 3: this pick only from this much VRAM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_min_gb: Option<u64>,
    /// Maya's own name for the model (`--model`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maya_model: Option<String>,
}

impl Pick {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tier {
    pub id: String,
    /// A row for computers with a graphics card of their own.
    pub gpu: bool,
    #[serde(default)]
    pub ram_min_gb: u64,
    #[serde(default)]
    pub ram_below_gb: Option<u64>,
    #[serde(default)]
    pub vram_min_gb: u64,
    #[serde(default)]
    pub vram_below_gb: Option<u64>,
    /// Tier 0: an online provider is recommended first.
    #[serde(default)]
    pub online_first: bool,
    pub picks: Vec<Pick>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub schema: u32,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub ram_reserve_mib: u64,
    pub vram_reserve_mib: u64,
    pub tiers: Vec<Tier>,
    /// AI9: the speech models, in order of preference for each switch.
    #[serde(default)]
    pub speech: SpeechPicks,
}

/// AI9: one speech model the table offers. Picked in order: the first whose
/// needs this computer meets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechPick {
    pub id: String,
    pub title: String,
    /// "whisper", "kokoro" or "piper".
    pub format: String,
    pub repo: String,
    pub revision: String,
    /// Single files (Whisper's repo is 31 GB in all)…
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<File>,
    /// …or the whole repo (sherpa-onnx's voice folders: hundreds of small
    /// files), with its total size.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// Kokoro's voice out of the box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Only with a graphics card of its own (4 GB or more).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_card: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_avx2: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cores_min: Option<u32>,
    pub expect: String,
}

impl SpeechPick {
    pub fn total(&self) -> u64 {
        self.bytes
            .unwrap_or_else(|| self.files.iter().map(|f| f.bytes).sum())
    }

    fn fits(&self, pc: &Computer) -> bool {
        (!self.needs_card || !pc.cards.is_empty())
            && (!self.needs_avx2 || pc.avx2)
            && self.cores_min.is_none_or(|c| pc.cores >= c)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechPicks {
    #[serde(default)]
    pub to_text: Vec<SpeechPick>,
    #[serde(default)]
    pub aloud: Vec<SpeechPick>,
}

impl SpeechPicks {
    /// The pick for each switch on this computer: the first whose needs it
    /// meets (the last has none).
    pub fn choose(&self, pc: &Computer) -> (Option<SpeechPick>, Option<SpeechPick>) {
        let first = |v: &[SpeechPick]| v.iter().find(|p| p.fits(pc)).cloned();
        (first(&self.to_text), first(&self.aloud))
    }
}

impl Table {
    pub fn shipped() -> Table {
        serde_json::from_str(TABLE).expect("data/recommendations.json is checked by its test")
    }

    pub fn tier(&self, id: &str) -> Option<&Tier> {
        self.tiers.iter().find(|t| t.id == id)
    }
}

/// One graphics card with memory of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub total_mib: u64,
    /// It drives the screens.
    pub display: bool,
}

/// What Gimbal reads of this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Computer {
    pub ram_mib: u64,
    pub cards: Vec<Card>,
    pub cpu: String,
    pub cores: u32,
    pub avx2: bool,
    /// Some(true): a laptop running on its battery now.
    pub on_battery: Option<bool>,
}

/// A size in whole GB, to the nearest (15.5 counts as 16).
pub fn gb(mib: u64) -> u64 {
    (mib + 512) / 1024
}

impl Computer {
    /// Reads `/proc/meminfo`, `/proc/cpuinfo`, the cards in sysfs and the
    /// battery, under `root` (`/` on the computer).
    pub fn read(root: &Path) -> Computer {
        let free = crate::memory::free(root, None);
        let cpuinfo = std::fs::read_to_string(root.join("proc/cpuinfo")).unwrap_or_default();
        let (cpu, cores, avx2) = cpu_of(&cpuinfo);
        Computer {
            ram_mib: crate::memory::ram_total_mib(root),
            cards: free
                .cards
                .iter()
                .map(|c| Card {
                    total_mib: c.total_mib,
                    display: c.display,
                })
                .collect(),
            cpu,
            cores,
            avx2,
            on_battery: crate::memory::on_battery(root),
        }
    }

    /// The cards that count (6 GB or more each).
    fn counted(&self) -> impl Iterator<Item = &Card> {
        self.cards.iter().filter(|c| gb(c.total_mib) >= 6)
    }

    /// The graphics cards' memory for the tier, in GB.
    pub fn vram_gb(&self) -> u64 {
        gb(self.counted().map(|c| c.total_mib).sum())
    }

    pub fn ram_gb(&self) -> u64 {
        gb(self.ram_mib)
    }

    /// What a model may use on the cards: every counted card, less the
    /// reserve on the one that drives the screens.
    pub fn usable_vram_mib(&self, reserve_mib: u64) -> u64 {
        self.counted()
            .map(|c| {
                if c.display {
                    c.total_mib.saturating_sub(reserve_mib)
                } else {
                    c.total_mib
                }
            })
            .sum()
    }

    /// "32 GB of memory and no graphics card of its own".
    pub fn why(&self) -> String {
        let ram = format!("{} GB of memory", self.ram_gb());
        let n = self.counted().count();
        let cards = match n {
            0 => "no graphics card of its own".to_string(),
            1 => format!(
                "{} {} GB graphics card",
                a_or_an(self.vram_gb()),
                self.vram_gb()
            ),
            n => format!(
                "{} graphics cards with {} GB together",
                words_count(n),
                self.vram_gb()
            ),
        };
        format!("{ram} and {cards}")
    }
}

/// "an 8 GB card", "an 11 GB card", "a 12 GB card".
fn a_or_an(n: u64) -> &'static str {
    let s = n.to_string();
    if s.starts_with('8') || n == 11 || n == 18 {
        "an"
    } else {
        "a"
    }
}

fn words_count(n: usize) -> String {
    match n {
        2 => "two".into(),
        3 => "three".into(),
        4 => "four".into(),
        n => n.to_string(),
    }
}

/// The processor's name, its cores and whether it has AVX2.
pub fn cpu_of(cpuinfo: &str) -> (String, u32, bool) {
    let mut name = String::new();
    let mut cores = 0u32;
    let mut avx2 = false;
    for l in cpuinfo.lines() {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "model name" if name.is_empty() => name = v.to_string(),
            "processor" => cores += 1,
            "flags" if !avx2 => avx2 = v.split_whitespace().any(|f| f == "avx2"),
            _ => {}
        }
    }
    (name, cores, avx2)
}

/// The answer: the tier, its pick (tier 3 has two; the one that fits is
/// given), the why line and the notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recommendation {
    pub tier: String,
    pub pick: Pick,
    pub online_first: bool,
    /// "32 GB of memory and no graphics card of its own".
    pub why: String,
    /// "battery", "old_table", "no_avx2".
    pub warnings: Vec<String>,
    pub date: String,
    /// The pick is in Models already (filled by the director).
    #[serde(default)]
    pub installed: Option<String>,
}

/// The tier for `pc`, on `today` (days since 1970).
pub fn choose(table: &Table, pc: &Computer, today_days: i64) -> Recommendation {
    let ram = pc.ram_gb();
    let vram = pc.vram_gb();
    let mut warnings = Vec::new();
    let best = |gpu: bool| {
        table
            .tiers
            .iter()
            .filter(|t| t.gpu == gpu && t.ram_min_gb <= ram && (!gpu || t.vram_min_gb <= vram))
            .max_by_key(|t| (t.vram_min_gb, t.ram_min_gb))
    };
    let mut tier = if vram >= 6 { best(true) } else { None };
    if tier.is_none() {
        tier = best(false);
        if let Some(t) = tier
            && !pc.avx2
            && !t.online_first
        {
            warnings.push("no_avx2".to_string());
            tier = table.tiers.iter().find(|t| !t.gpu && t.online_first);
        }
    }
    let tier = tier
        .or_else(|| table.tiers.first())
        .expect("the table has tiers");
    let pick = tier
        .picks
        .iter()
        .find(|p| p.vram_min_gb.is_none_or(|v| vram >= v))
        .or_else(|| tier.picks.last())
        .expect("every tier has a pick")
        .clone();
    if pc.on_battery == Some(true) {
        warnings.push("battery".to_string());
    }
    if let Some(d) = days_of(&table.date)
        && today_days - d > OLD_AFTER_DAYS
    {
        warnings.push("old_table".to_string());
    }
    Recommendation {
        tier: tier.id.clone(),
        pick,
        online_first: tier.online_first,
        why: pc.why(),
        warnings,
        date: table.date.clone(),
        installed: None,
    }
}

/// Days since 1970-01-01 for `YYYY-MM-DD` (the proleptic Gregorian calendar).
pub fn days_of(date: &str) -> Option<i64> {
    let mut it = date.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    let d: i64 = it.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Today, in days since 1970.
pub fn today_days() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(0)
}

/// How a download of `bytes` would run here: "gpu" (on the graphics
/// cards), "partly" (cards and processor), or "no" (it doesn't fit; it
/// would run very slowly from the drive). The model plus room for an 8K
/// context and the engine (a tenth more, at least 512 MB).
pub fn fit(bytes: u64, pc: &Computer, table: &Table) -> &'static str {
    let mib = bytes / (1024 * 1024);
    let need = mib + (mib / 10).max(512);
    let vram = pc.usable_vram_mib(table.vram_reserve_mib);
    let ram = pc.ram_mib.saturating_sub(table.ram_reserve_mib);
    if vram > 0 && need <= vram {
        "gpu"
    } else if need <= vram + ram {
        "partly"
    } else {
        "no"
    }
}

/// The fit in words, as Install a model's rows show it.
pub fn fit_words(fit: &str, gpu: bool) -> &'static str {
    match (fit, gpu) {
        ("gpu", _) => "fits on your graphics card",
        ("partly", true) => "fits, partly on the processor (slower)",
        ("partly", false) => "fits, on the processor",
        _ => "doesn't fit: would be very slow, from the drive",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(ram_gb: f64, cards: &[(f64, bool)], avx2: bool) -> Computer {
        Computer {
            ram_mib: (ram_gb * 1024.0) as u64,
            cards: cards
                .iter()
                .map(|(g, d)| Card {
                    total_mib: (*g * 1024.0) as u64,
                    display: *d,
                })
                .collect(),
            cpu: "Test CPU".into(),
            cores: 8,
            avx2,
            on_battery: None,
        }
    }

    fn tier_of(ram: f64, cards: &[(f64, bool)]) -> (String, String) {
        let t = Table::shipped();
        let r = choose(&t, &pc(ram, cards, true), days_of(&t.date).unwrap());
        (r.tier, r.pick.id)
    }

    #[test]
    fn the_shipped_table_reads_and_every_pick_is_exact() {
        let t = Table::shipped();
        assert_eq!(t.schema, 1);
        assert!(days_of(&t.date).is_some());
        assert_eq!(t.ram_reserve_mib, 8192);
        assert_eq!(t.vram_reserve_mib, 1536);
        for tier in &t.tiers {
            assert!(!tier.picks.is_empty(), "{}", tier.id);
            for p in &tier.picks {
                match p.engine.as_str() {
                    "llama-cpp" => {
                        let rev = p.revision.as_deref().unwrap_or("");
                        assert_eq!(rev.len(), 40, "{}: a commit id", p.id);
                        assert!(p.repo.as_deref().is_some_and(|r| r.contains('/')));
                        assert!(!p.files.is_empty() && p.bytes() > 1 << 30, "{}", p.id);
                        assert!(p.files.iter().all(|f| f.path.ends_with(".gguf")));
                    }
                    "maya" => assert!(p.maya_model.is_some() && p.files.is_empty()),
                    e => panic!("{}: engine {e}", p.id),
                }
                assert!(p.context >= 4096 && p.expect.ends_with('.'), "{}", p.id);
            }
        }
    }

    #[test]
    fn each_row_of_the_scopes_table() {
        // No graphics card of its own.
        assert_eq!(tier_of(8.0, &[]).0, "0");
        assert_eq!(tier_of(11.0, &[]).0, "0");
        assert_eq!(tier_of(16.0, &[]).0, "1");
        assert_eq!(tier_of(32.0, &[]).0, "2a");
        assert_eq!(tier_of(47.0, &[]).0, "2a");
        assert_eq!(tier_of(64.0, &[]).0, "2b");
        // Graphics cards.
        assert_eq!(
            tier_of(16.0, &[(8.0, true)]),
            ("3".into(), "gemma-4-12b-q4".into())
        );
        assert_eq!(
            tier_of(16.0, &[(6.0, true)]),
            ("3".into(), "gemma-4-e4b-q4".into())
        );
        assert_eq!(tier_of(16.0, &[(12.0, true)]).0, "4a");
        assert_eq!(tier_of(32.0, &[(12.0, true)]).0, "4b");
        assert_eq!(tier_of(32.0, &[(16.0, true)]).0, "5a");
        assert_eq!(tier_of(48.0, &[(24.0, true)]).0, "5a");
        assert_eq!(tier_of(64.0, &[(24.0, true)]).0, "5b");
    }

    #[test]
    fn near_a_line_the_lower_tier_wins() {
        // 15.5 GB reported counts as 16; 14 doesn't.
        assert_eq!(tier_of(15.5, &[]).0, "1");
        assert_eq!(tier_of(11.4, &[]).0, "0");
        assert_eq!(tier_of(31.4, &[]).0, "1");
        // An 8 GB card that reports 7.98 GB is an 8 GB card.
        assert_eq!(tier_of(16.0, &[(7.98, true)]).1, "gemma-4-12b-q4");
        assert_eq!(tier_of(16.0, &[(7.4, true)]).1, "gemma-4-e4b-q4");
    }

    #[test]
    fn cards_add_small_ones_dont_count_and_short_ram_drops() {
        // Two cards add up: Kyle's desktop.
        assert_eq!(tier_of(123.0, &[(20.0, true), (20.0, false)]).0, "5b");
        assert_eq!(tier_of(32.0, &[(8.0, true), (8.0, false)]).0, "5a");
        // A card under 6 GB is no card.
        assert_eq!(tier_of(16.0, &[(4.0, true)]).0, "1");
        assert_eq!(tier_of(16.0, &[(4.0, true), (4.0, false)]).0, "1");
        // A 12 GB card with 12 GB RAM gets tier 3's 12B (the scope's example).
        assert_eq!(
            tier_of(12.0, &[(12.0, true)]),
            ("3".into(), "gemma-4-12b-q4".into())
        );
        // A 24 GB card with 20 GB RAM drops to the row its RAM meets.
        assert_eq!(tier_of(20.0, &[(24.0, true)]).0, "4a");
    }

    #[test]
    fn no_avx2_battery_and_an_old_table() {
        let t = Table::shipped();
        let today = days_of(&t.date).unwrap();
        let r = choose(&t, &pc(32.0, &[], false), today);
        assert_eq!(r.tier, "0");
        assert!(r.online_first);
        assert!(r.warnings.contains(&"no_avx2".to_string()));
        // A graphics card doesn't need AVX2.
        let r = choose(&t, &pc(16.0, &[(8.0, true)], false), today);
        assert_eq!(r.tier, "3");
        assert!(r.warnings.is_empty());
        let mut laptop = pc(16.0, &[], true);
        laptop.on_battery = Some(true);
        let r = choose(&t, &laptop, today + OLD_AFTER_DAYS);
        assert_eq!(r.warnings, vec!["battery".to_string()]);
        let r = choose(&t, &laptop, today + OLD_AFTER_DAYS + 1);
        assert_eq!(
            r.warnings,
            vec!["battery".to_string(), "old_table".to_string()]
        );
    }

    #[test]
    fn the_why_line() {
        assert_eq!(
            pc(32.0, &[], true).why(),
            "32 GB of memory and no graphics card of its own"
        );
        assert_eq!(
            pc(16.0, &[(8.0, true)], true).why(),
            "16 GB of memory and an 8 GB graphics card"
        );
        assert_eq!(
            pc(16.0, &[(12.0, true)], true).why(),
            "16 GB of memory and a 12 GB graphics card"
        );
        assert_eq!(
            pc(16.0, &[(11.0, true)], true).why(),
            "16 GB of memory and an 11 GB graphics card"
        );
        assert_eq!(
            pc(123.0, &[(20.0, true), (20.0, false)], true).why(),
            "123 GB of memory and two graphics cards with 40 GB together"
        );
    }

    #[test]
    fn the_processor_from_cpuinfo() {
        let text = "processor\t: 0\nmodel name\t: AMD Ryzen 9 7950X\nflags\t\t: fpu sse avx avx2 fma\n\nprocessor\t: 1\nmodel name\t: AMD Ryzen 9 7950X\nflags\t\t: fpu sse avx avx2 fma\n";
        assert_eq!(cpu_of(text), ("AMD Ryzen 9 7950X".into(), 2, true));
        assert!(!cpu_of("processor : 0\nflags : fpu sse avx\n").2);
    }

    #[test]
    fn reading_a_scratch_computer() {
        let root = std::env::temp_dir().join(format!("gimbal-ai-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("proc")).unwrap();
        std::fs::write(root.join("proc/meminfo"), "MemTotal:       32768000 kB\n").unwrap();
        std::fs::write(
            root.join("proc/cpuinfo"),
            "processor : 0\nmodel name : Test\nflags : avx2\n",
        )
        .unwrap();
        let dev = root.join("sys/class/drm/card1/device");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("uevent"), "PCI_SLOT_NAME=0000:03:00.0\n").unwrap();
        std::fs::write(dev.join("mem_info_vram_total"), (8u64 << 30).to_string()).unwrap();
        std::fs::write(dev.join("mem_info_vram_used"), "0").unwrap();
        let c = Computer::read(&root);
        assert_eq!(c.ram_gb(), 31);
        assert_eq!(c.vram_gb(), 8);
        assert!(c.avx2);
        let t = Table::shipped();
        assert_eq!(choose(&t, &c, 0).tier, "3");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn days_and_the_fit_words() {
        assert_eq!(days_of("1970-01-01"), Some(0));
        assert_eq!(days_of("2026-12-17"), Some(20_804));
        assert_eq!(days_of("2026-13-01"), None);
        let t = Table::shipped();
        let gpu = pc(32.0, &[(8.0, true)], true);
        assert_eq!(fit(4 << 30, &gpu, &t), "gpu");
        assert_eq!(fit(20 << 30, &gpu, &t), "partly");
        assert_eq!(fit(60 << 30, &gpu, &t), "no");
        let cpu = pc(16.0, &[], true);
        assert_eq!(fit(4 << 30, &cpu, &t), "partly");
        assert_eq!(fit_words("partly", false), "fits, on the processor");
        assert_eq!(
            fit_words("no", true),
            "doesn't fit: would be very slow, from the drive"
        );
    }

    #[test]
    fn speech_picks_follow_the_card_and_the_processor() {
        let t = Table::shipped();
        let ids = |c: Computer| {
            let (a, b) = t.speech.choose(&c);
            (a.unwrap().id, b.unwrap().id)
        };
        assert_eq!(
            ids(pc(32.0, &[(20.0, true)], true)),
            (
                "whisper-large-v3-turbo".into(),
                "kokoro-multi-lang-v1.0".into()
            )
        );
        // No card, 8 cores and AVX2: the smaller turbo.
        assert_eq!(ids(pc(16.0, &[], true)).0, "whisper-large-v3-turbo-q5");
        // 4 cores: base, and Kokoro still.
        let mut small = pc(8.0, &[], true);
        small.cores = 4;
        assert_eq!(
            ids(small.clone()),
            ("whisper-base".into(), "kokoro-multi-lang-v1.0".into())
        );
        // No AVX2: Piper.
        small.avx2 = false;
        assert_eq!(ids(small).1, "piper-en-us-lessac-medium");
        // Every pick names a revision, and a size.
        for p in t.speech.to_text.iter().chain(&t.speech.aloud) {
            assert_eq!(p.revision.len(), 40, "{}", p.id);
            assert!(p.total() > 50_000_000, "{}", p.id);
            assert!(p.all || !p.files.is_empty());
        }
    }
}
