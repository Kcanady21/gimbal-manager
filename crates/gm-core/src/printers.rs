// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Printers (gimbal-manager-prompts/M13-printers.md): CUPS's
//! answers read and put in words. gm-system asks CUPS with `ipptool -c`
//! (one CSV row per printer or job, step 0) and `lpoptions`; this reads
//! them:
//! - printers: their own names, states and state reasons in words, ink or
//!   toner, and what they can do (paper sizes, two-sided, color, quality);
//! - jobs: yours with their names, others' without (CUPS keeps those
//!   private);
//! - a person's choices (`lpoptions`: the default printer, paper size,
//!   two-sided, color, quality);
//! - an address typed by hand made into an IPP address, and a queue name
//!   from a printer's name.
//!
//! No D-Bus, no GTK.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// `ipptool -c`'s CSV: a header, then rows. Fields with commas are quoted;
/// `""` is a quote.
pub fn csv_rows(text: &str) -> Vec<HashMap<String, String>> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let Some(header) = lines.next() else {
        return Vec::new();
    };
    let names = csv_fields(header);
    lines
        .map(|l| {
            names
                .iter()
                .cloned()
                .zip(
                    csv_fields(l)
                        .into_iter()
                        .chain(std::iter::repeat(String::new())),
                )
                .collect()
        })
        .collect()
}

fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out
}

fn list(v: Option<&String>) -> Vec<String> {
    v.map(|s| {
        s.split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

/// Ink or toner, as the printer reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Marker {
    pub name: String,
    /// 0–100; below 0: unknown (-1, -2) or "some left" (-3).
    pub level: i32,
    /// `#RRGGBB`, maybe several joined with `#`, or "none".
    pub color: String,
}

impl Marker {
    pub fn level_words(&self) -> String {
        match self.level {
            l if l >= 0 => format!("{}%", l.min(100)),
            -3 => "Some left".into(),
            _ => "Unknown".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Printer {
    /// CUPS's queue name: `Canon_G3070_series`.
    pub name: String,
    /// "Gimbal Test Printer".
    pub info: String,
    /// "Canon G3070 series".
    pub make_model: String,
    /// idle, processing or stopped.
    pub state: String,
    pub reasons: Vec<String>,
    /// CUPS's own words about it (in English: the page asks for them so).
    #[serde(default)]
    pub message: String,
    pub device_uri: String,
    pub markers: Vec<Marker>,
    pub sides: Vec<String>,
    pub media: Vec<String>,
    pub color_modes: Vec<String>,
    pub qualities: Vec<String>,
    pub media_default: String,
}

impl Printer {
    /// Its own name, in words.
    pub fn title(&self) -> String {
        if !self.info.is_empty() && self.info != self.name {
            self.info.clone()
        } else if !self.make_model.is_empty() {
            // CUPS adds how it prints: "…, driverless, cups-filters 2.0.1",
            // "… - IPP Everywhere".
            let m = self.make_model.as_str();
            let m = m.split(", driverless").next().unwrap_or(m);
            m.trim_end_matches(" - IPP Everywhere").to_string()
        } else {
            self.name.replace('_', " ")
        }
    }

    pub fn paused(&self) -> bool {
        self.state == "stopped"
    }

    /// "Ready", "Printing", "Paused", or what's wrong (PR1).
    pub fn state_words(&self) -> String {
        if let Some(w) = self.reasons.iter().find_map(|r| reason_words(r)) {
            return w.to_string();
        }
        // CUPS says it only in its message while it keeps trying (seen in
        // the build VM: "processing", no reason).
        if message_unreachable(&self.message) {
            return "Can't be reached".into();
        }
        match self.state.as_str() {
            "idle" => "Ready".into(),
            "processing" => "Printing".into(),
            "stopped" => "Paused".into(),
            other => other.to_string(),
        }
    }

    /// Whether the printer needs a driver Gimbal doesn't include (PR5).
    pub fn needs_driver(&self) -> bool {
        self.reasons
            .iter()
            .any(|r| r.starts_with("cups-missing-filter"))
    }

    /// The paper sizes in words, as (keyword, words).
    pub fn media_choices(&self) -> Vec<(String, String)> {
        self.media
            .iter()
            .map(|m| (m.clone(), media_words(m)))
            .collect()
    }

    pub fn two_sided(&self) -> bool {
        self.sides.iter().any(|s| s.starts_with("two-sided"))
    }
}

/// What the page shows: the printers, the jobs not finished, and this
/// person's default (PR3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PrintersState {
    pub printers: Vec<Printer>,
    pub jobs: Vec<Job>,
    pub default: Option<String>,
}

/// `lpstat -d` (in the C locale): the default printer, if any.
pub fn parse_default(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("system default destination: "))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

/// A state reason in words, or `None` for ones nobody needs to see.
pub fn reason_words(reason: &str) -> Option<&'static str> {
    let r = reason
        .trim_end_matches("-error")
        .trim_end_matches("-warning")
        .trim_end_matches("-report");
    Some(match r {
        "media-empty" | "media-needed" => "Out of paper",
        "media-jam" => "Paper jam",
        "toner-low" | "marker-supply-low" => "Ink or toner is low",
        "toner-empty" | "marker-supply-empty" => "Out of ink or toner",
        "door-open" | "cover-open" | "interlock-open" => "A door or cover is open",
        "offline" | "connecting-to-device" | "timed-out" | "shutdown" => "Can't be reached",
        "input-tray-missing" => "A paper tray is missing",
        "output-area-full" => "The output tray is full",
        "cups-missing-filter" => "Needs a driver that Gimbal doesn't include",
        _ => return None,
    })
}

/// Whether CUPS's state message says the printer can't be reached.
pub fn message_unreachable(m: &str) -> bool {
    let m = m.to_lowercase();
    m.contains("may not exist or is unavailable")
        || m.contains("unable to locate printer")
        || m.contains("waiting for printer to become available")
        || m.contains("unable to connect")
}

/// A paper size in words: "A4", "Letter", "4 × 6 in".
pub fn media_words(keyword: &str) -> String {
    let known = [
        ("iso_a3_", "A3"),
        ("iso_a4_", "A4"),
        ("iso_a5_", "A5"),
        ("iso_a6_", "A6"),
        ("iso_b5_", "B5"),
        ("jis_b5_", "B5 (JIS)"),
        ("na_letter_", "Letter"),
        ("na_legal_", "Legal"),
        ("na_executive_", "Executive"),
        ("na_number-10_", "Envelope #10"),
        ("na_monarch_", "Envelope Monarch"),
        ("iso_dl_", "Envelope DL"),
        ("iso_c5_", "Envelope C5"),
        ("na_index-4x6_", "4 × 6 in photo"),
        ("na_5x7_", "5 × 7 in photo"),
        ("na_govt-letter_", "8 × 10 in"),
        ("oe_photo-l_", "L photo (3.5 × 5 in)"),
    ];
    if let Some((_, w)) = known.iter().find(|(p, _)| keyword.starts_with(p)) {
        return w.to_string();
    }
    // The size at the end: `..._210x297mm`, `..._4x6in`.
    let size = keyword.rsplit('_').next().unwrap_or(keyword);
    for unit in ["mm", "in"] {
        if let Some(dims) = size.strip_suffix(unit)
            && let Some((w, h)) = dims.split_once('x')
        {
            return format!("{w} × {h} {unit}");
        }
    }
    keyword.to_string()
}

pub fn sides_words(s: &str) -> &'static str {
    match s {
        "one-sided" => "One-sided",
        "two-sided-long-edge" => "Two-sided (long edge)",
        "two-sided-short-edge" => "Two-sided (short edge)",
        _ => "Other",
    }
}

pub fn color_words(s: &str) -> &'static str {
    match s {
        "color" => "Color",
        "monochrome" => "Black and white",
        "auto" => "Automatic",
        "bi-level" => "Black and white, no gray",
        "auto-monochrome" => "Automatic, black and white",
        _ => "Other",
    }
}

pub fn quality_words(s: &str) -> &'static str {
    match s {
        "draft" | "3" => "Draft",
        "normal" | "4" => "Normal",
        "high" | "5" => "High",
        _ => "Other",
    }
}

/// IPP's number for a quality keyword (lpoptions takes the number).
pub fn quality_number(s: &str) -> &'static str {
    match s {
        "draft" => "3",
        "high" => "5",
        _ => "4",
    }
}

/// The printers in a `CUPS-Get-Printers` CSV (step 0's test file).
pub fn parse_printers(csv: &str) -> Vec<Printer> {
    csv_rows(csv)
        .into_iter()
        .filter(|r| r.get("printer-name").is_some_and(|n| !n.is_empty()))
        .map(|r| {
            let names = list(r.get("marker-names"));
            let levels = list(r.get("marker-levels"));
            let colors = list(r.get("marker-colors"));
            let markers = names
                .iter()
                .enumerate()
                .map(|(i, n)| Marker {
                    name: n.clone(),
                    level: levels.get(i).and_then(|l| l.parse().ok()).unwrap_or(-1),
                    color: colors.get(i).cloned().unwrap_or_default(),
                })
                .collect();
            Printer {
                name: r["printer-name"].clone(),
                info: r.get("printer-info").cloned().unwrap_or_default(),
                make_model: r.get("printer-make-and-model").cloned().unwrap_or_default(),
                state: r.get("printer-state").cloned().unwrap_or_default(),
                reasons: list(r.get("printer-state-reasons"))
                    .into_iter()
                    .filter(|x| x != "none")
                    .collect(),
                message: r.get("printer-state-message").cloned().unwrap_or_default(),
                device_uri: r.get("device-uri").cloned().unwrap_or_default(),
                markers,
                sides: list(r.get("sides-supported")),
                media: list(r.get("media-supported")),
                color_modes: list(r.get("print-color-mode-supported")),
                qualities: list(r.get("print-quality-supported")),
                media_default: r.get("media-default").cloned().unwrap_or_default(),
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Job {
    pub id: u32,
    /// Empty for someone else's job (CUPS keeps it private).
    pub name: String,
    pub user: String,
    /// pending, held, processing, stopped…
    pub state: String,
    /// The queue's name.
    pub printer: String,
    pub pages_done: u32,
}

impl Job {
    pub fn name_words(&self) -> String {
        if self.name.is_empty() {
            "Someone else's document".into()
        } else {
            self.name.clone()
        }
    }

    pub fn state_words(&self) -> String {
        match self.state.as_str() {
            "pending" => "Waiting".into(),
            "pending-held" | "held" => "Held".into(),
            // `job-impressions-completed` counts sides, not pages (a
            // one-page test page showed "page 3" in the build VM).
            "processing" => "Printing".into(),
            "processing-stopped" | "stopped" => "Stopped".into(),
            other => other.to_string(),
        }
    }

    pub fn mine(&self, me: &str) -> bool {
        self.user == me
    }
}

/// The jobs in a `Get-Jobs` CSV.
pub fn parse_jobs(csv: &str) -> Vec<Job> {
    csv_rows(csv)
        .into_iter()
        .filter_map(|r| {
            let id = r.get("job-id")?.parse().ok()?;
            Some(Job {
                id,
                name: r.get("job-name").cloned().unwrap_or_default(),
                user: r
                    .get("job-originating-user-name")
                    .cloned()
                    .unwrap_or_default(),
                state: r.get("job-state").cloned().unwrap_or_default(),
                printer: r
                    .get("job-printer-uri")
                    .and_then(|u| u.rsplit('/').next())
                    .unwrap_or_default()
                    .to_string(),
                pages_done: r
                    .get("job-impressions-completed")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(0),
            })
        })
        .collect()
}

/// A person's choices for a printer (PR3), as `lpoptions -p NAME` prints
/// them: `key=value key='a b'`.
pub fn parse_lpoptions(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut chars = text.trim().chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        let key: String = chars
            .by_ref()
            .take_while(|c| *c != '=' && !c.is_whitespace())
            .collect();
        if key.is_empty() {
            break;
        }
        let mut value = String::new();
        let mut quote: Option<char> = None;
        while let Some(&c) = chars.peek() {
            match (c, quote) {
                ('\'' | '"', None) => quote = Some(c),
                (q, Some(open)) if q == open => quote = None,
                ('\\', _) => {
                    chars.next();
                    if let Some(n) = chars.next() {
                        value.push(n);
                    }
                    continue;
                }
                (c, None) if c.is_whitespace() => break,
                (c, _) => value.push(c),
            }
            chars.next();
        }
        out.insert(key, value);
    }
    out
}

/// What the page shows and changes for a printer, from a person's choices
/// and the printer's own defaults.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choices {
    pub media: String,
    pub sides: String,
    pub color: String,
    pub quality: String,
}

impl Choices {
    pub fn from(p: &Printer, opts: &HashMap<String, String>) -> Choices {
        let pick = |key: &str, fallback: &str| opts.get(key).cloned().unwrap_or(fallback.into());
        Choices {
            media: pick("media", &p.media_default),
            sides: pick("sides", "one-sided"),
            color: pick(
                "print-color-mode",
                p.color_modes.first().map(String::as_str).unwrap_or(""),
            ),
            quality: match opts.get("print-quality").map(String::as_str) {
                Some("3") => "draft".into(),
                Some("5") => "high".into(),
                _ => "normal".into(),
            },
        }
    }

    /// `lpoptions -p NAME -o …` arguments for what differs from `old`.
    pub fn lpoptions_args(&self, old: &Choices) -> Vec<String> {
        let mut out = Vec::new();
        let mut set = |k: &str, v: &str, was: &str| {
            if !v.is_empty() && v != was {
                out.push("-o".to_string());
                out.push(format!("{k}={v}"));
            }
        };
        set("media", &self.media, &old.media);
        set("sides", &self.sides, &old.sides);
        set("print-color-mode", &self.color, &old.color);
        set(
            "print-quality",
            quality_number(&self.quality),
            if old.quality.is_empty() {
                ""
            } else {
                quality_number(&old.quality)
            },
        );
        out
    }
}

/// An address typed by hand (PR1): an IP address or a name, maybe with a
/// port, or a whole `ipp://`/`ipps://` address. Driverless printers answer
/// at `/ipp/print`.
pub fn address_uri(input: &str) -> Result<String, String> {
    let t = input.trim();
    if t.is_empty() {
        return Err("Type the printer's address, like 192.168.1.20.".into());
    }
    let lower = t.to_lowercase();
    if lower.starts_with("ipp://") || lower.starts_with("ipps://") {
        let host = t
            .split("://")
            .nth(1)
            .unwrap_or("")
            .split('/')
            .next()
            .unwrap_or("");
        if host.is_empty() || !host_ok(host) {
            return Err("That address doesn't look right.".into());
        }
        return Ok(t.to_string());
    }
    if lower.contains("://") {
        return Err("Use the printer's address, or an ipp:// one.".into());
    }
    let host = t.trim_end_matches('/');
    if !host_ok(host) {
        return Err("That address doesn't look right.".into());
    }
    Ok(format!("ipp://{host}/ipp/print"))
}

fn host_ok(h: &str) -> bool {
    !h.is_empty()
        && h.len() < 256
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c))
}

/// A CUPS queue name from a printer's name: letters, digits and `_`, at
/// most 127 characters, not taken.
pub fn queue_name(words: &str, taken: &[String]) -> String {
    let mut base = String::new();
    for c in crate::locales::fold(words).chars() {
        if c.is_ascii_alphanumeric() {
            base.push(c);
        } else if !base.ends_with('_') && !base.is_empty() {
            base.push('_');
        }
    }
    let mut base: String = base.trim_matches('_').chars().take(120).collect();
    if base.is_empty() {
        base = "Printer".into();
    }
    // Capitalize words, as CUPS's own names look.
    let base: String = base
        .split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("_");
    let mut name = base.clone();
    let mut n = 2;
    while taken.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

/// What `ippfind -s -p` printed: (service name, URI) pairs.
pub fn parse_found(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        if lines[i + 1].contains("://") && !lines[i].contains("://") {
            let pair = (lines[i].to_string(), lines[i + 1].to_string());
            if !out.iter().any(|(n, _)| *n == pair.0) {
                out.push(pair);
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

/// A printer an address answered for: whether Gimbal can print to it
/// without a driver (PR5), from `document-format-supported`.
pub fn driverless(formats: &[String]) -> bool {
    formats.iter().any(|f| {
        matches!(
            f.as_str(),
            "image/pwg-raster" | "image/urf" | "application/pdf"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Step 0's real answers (build VM, ippeveprinter).
    const PRINTERS: &str = "printer-name,printer-info,printer-make-and-model,printer-state,printer-state-reasons,device-uri,marker-names,marker-levels,marker-colors,sides-supported,media-supported,print-color-mode-supported,print-quality-supported,media-default\n\
Gimbal_Test,Gimbal Test Printer,Test Printer - IPP Everywhere,stopped,none,ipp://localhost:8631/ipp/print,,,,\"one-sided,two-sided-long-edge,two-sided-short-edge\",\"iso_a4_210x297mm,na_number-10_4.125x9.5in,iso_dl_110x220mm,na_legal_8.5x14in,na_letter_8.5x11in\",monochrome,\"draft,normal,high\",na_letter_8.5x11in\n\
Canon_G3070_series,Canon G3070 series,\"Canon G3070 series, driverless, cups-filters 2.0.1\",idle,\"media-empty-error,marker-supply-low-warning\",implicitclass://Canon_G3070_series/,\"Black,Cyan,Magenta,Yellow\",\"80,-3,12,-1\",\"#000000,#00FFFF,#FF00FF,#FFFF00\",one-sided,\"na_letter_8.5x11in,na_index-4x6_4x6in,oe_photo-l_3.5x5in,custom_min_89x127mm\",\"color,monochrome\",,na_letter_8.5x11in\n";

    const JOBS: &str = "job-id,job-name,job-originating-user-name,job-state,job-state-reasons,job-printer-uri,job-impressions-completed\n\
5,Kyles page,kyle,processing,job-printing,ipp://localhost:631/printers/Gimbal_Test,2\n\
6,,bea,pending,none,ipp://localhost:631/printers/Gimbal_Test,0\n";

    #[test]
    fn printers_in_words() {
        let p = parse_printers(PRINTERS);
        assert_eq!(p.len(), 2);
        let t = &p[0];
        assert_eq!(t.title(), "Gimbal Test Printer");
        assert_eq!(t.state_words(), "Paused");
        assert!(t.paused());
        assert!(t.two_sided());
        assert_eq!(t.qualities, vec!["draft", "normal", "high"]);
        assert_eq!(
            t.media_choices()
                .iter()
                .map(|(_, w)| w.as_str())
                .collect::<Vec<_>>(),
            vec!["A4", "Envelope #10", "Envelope DL", "Legal", "Letter"]
        );
        let c = &p[1];
        // A reason wins over the state.
        assert_eq!(c.state_words(), "Out of paper");
        assert!(!c.two_sided());
        assert_eq!(c.markers.len(), 4);
        assert_eq!(c.markers[0].level_words(), "80%");
        assert_eq!(c.markers[1].level_words(), "Some left");
        assert_eq!(c.markers[3].level_words(), "Unknown");
        assert_eq!(media_words("custom_min_89x127mm"), "89 × 127 mm");
        assert_eq!(media_words("oe_photo-l_3.5x5in"), "L photo (3.5 × 5 in)");
        let mut d = c.clone();
        d.info = String::new();
        d.name = "X".into();
        assert_eq!(d.title(), "Canon G3070 series");
        d.reasons = vec!["cups-missing-filter-warning".into()];
        assert!(d.needs_driver());
        assert_eq!(
            d.state_words(),
            "Needs a driver that Gimbal doesn't include"
        );
        d.reasons = vec!["offline-report".into()];
        assert_eq!(d.state_words(), "Can't be reached");
        d.reasons = vec!["something-new".into()];
        d.state = "processing".into();
        assert_eq!(d.state_words(), "Printing");
        d.message = "The printer may not exist or is unavailable at this time.".into();
        assert_eq!(d.state_words(), "Can't be reached");
    }

    #[test]
    fn jobs_in_words() {
        let j = parse_jobs(JOBS);
        assert_eq!(j.len(), 2);
        assert_eq!(j[0].printer, "Gimbal_Test");
        assert_eq!(j[0].state_words(), "Printing");
        assert!(j[0].mine("kyle"));
        assert_eq!(j[1].name_words(), "Someone else's document");
        assert_eq!(j[1].state_words(), "Waiting");
        assert!(!j[1].mine("kyle"));
        assert!(parse_jobs("").is_empty());
    }

    #[test]
    fn a_persons_choices() {
        let o = parse_lpoptions(
            "copies=1 device-uri=ipp://x/ipp/print media=iso_a4_210x297mm sides=two-sided-long-edge printer-info='Gimbal Test Printer' print-quality=5",
        );
        assert_eq!(o["media"], "iso_a4_210x297mm");
        assert_eq!(o["printer-info"], "Gimbal Test Printer");
        let p = &parse_printers(PRINTERS)[0];
        let c = Choices::from(p, &o);
        assert_eq!(c.media, "iso_a4_210x297mm");
        assert_eq!(c.sides, "two-sided-long-edge");
        assert_eq!(c.color, "monochrome");
        assert_eq!(c.quality, "high");
        let none = Choices::from(p, &HashMap::new());
        assert_eq!(none.media, "na_letter_8.5x11in");
        assert_eq!(none.quality, "normal");
        assert_eq!(
            c.lpoptions_args(&none),
            vec![
                "-o",
                "media=iso_a4_210x297mm",
                "-o",
                "sides=two-sided-long-edge",
                "-o",
                "print-quality=5"
            ]
        );
        assert!(c.lpoptions_args(&c).is_empty());
        assert_eq!(sides_words("two-sided-long-edge"), "Two-sided (long edge)");
        assert_eq!(color_words("monochrome"), "Black and white");
        assert_eq!(quality_words("5"), "High");
    }

    #[test]
    fn addresses_names_and_found_printers() {
        assert_eq!(
            address_uri("192.168.1.63").unwrap(),
            "ipp://192.168.1.63/ipp/print"
        );
        assert_eq!(
            address_uri(" printer.local:8631 ").unwrap(),
            "ipp://printer.local:8631/ipp/print"
        );
        assert_eq!(
            address_uri("ipps://10.0.0.5/ipp/print").unwrap(),
            "ipps://10.0.0.5/ipp/print"
        );
        assert!(address_uri("").is_err());
        assert!(address_uri("http://x").is_err());
        assert!(address_uri("my printer").is_err());
        assert!(address_uri("ipp://").is_err());
        let taken = vec!["Gimbal_Test_Printer".to_string()];
        assert_eq!(
            queue_name("Gimbal Test Printer", &taken),
            "Gimbal_Test_Printer_2"
        );
        assert_eq!(queue_name("café printer #2", &[]), "Cafe_Printer_2");
        assert_eq!(queue_name("!!!", &[]), "Printer");
        assert_eq!(
            parse_found(
                "Gimbal Test Printer\nipp://gimbal-vm.local:8631/ipp/print\nGimbal Test Printer\nipp://gimbal-vm.local:8631/ipp/print\nOffice\nipps://o.local:631/ipp/print\n"
            ),
            vec![
                (
                    "Gimbal Test Printer".to_string(),
                    "ipp://gimbal-vm.local:8631/ipp/print".to_string()
                ),
                (
                    "Office".to_string(),
                    "ipps://o.local:631/ipp/print".to_string()
                )
            ]
        );
        assert!(driverless(&["application/pdf".to_string()]));
        assert_eq!(
            parse_default("system default destination: Gimbal_Test\n"),
            Some("Gimbal_Test".into())
        );
        assert_eq!(parse_default("no system default destination\n"), None);
        assert!(!driverless(&["application/postscript".to_string()]));
    }

    #[test]
    fn csv_quotes() {
        let r = csv_rows("a,b,c\n\"x, y\",\"he said \"\"hi\"\"\",\n");
        assert_eq!(r[0]["a"], "x, y");
        assert_eq!(r[0]["b"], "he said \"hi\"");
        assert_eq!(r[0]["c"], "");
        assert!(csv_rows("").is_empty());
    }
}
