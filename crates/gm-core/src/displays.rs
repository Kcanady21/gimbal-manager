// SPDX-License-Identifier: GPL-3.0-or-later
//! Displays (M2): the screens Mango reports, their names, the arrangement's
//! snapping, and the `monitor_rule=` lines in `~/.config/mango/monitors.conf`
//! that make a layout last. No toolkit and no Wayland here: gm-system talks
//! to the compositor, gm-ui draws the page.

use serde::{Deserialize, Serialize};

/// One mode a screen offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub width: i32,
    pub height: i32,
    /// In millihertz, as the protocol gives it.
    pub refresh_mhz: i32,
    pub preferred: bool,
}

impl Mode {
    pub fn hz(&self) -> f64 {
        f64::from(self.refresh_mhz) / 1000.0
    }
}

/// A screen as the compositor reports it, or as the page wants it.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// The connector (`DP-5`, `eDP-1`): unique while connected.
    pub connector: String,
    pub make: String,
    pub model: String,
    pub serial: String,
    pub modes: Vec<Mode>,
    pub enabled: bool,
    /// Width, height and refresh (mHz) of the mode in use.
    pub current: Option<(i32, i32, i32)>,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    /// The protocol's transform, 0–7 (0 none, 1 = 90°, 2 = 180°, 3 = 270°,
    /// 4–7 flipped); the page offers 0–3 and keeps the others.
    pub transform: u8,
    pub vrr: bool,
    pub vrr_supported: bool,
}

impl Screen {
    pub fn new(connector: &str) -> Screen {
        Screen {
            connector: connector.to_string(),
            make: String::new(),
            model: String::new(),
            serial: String::new(),
            modes: Vec::new(),
            enabled: true,
            current: None,
            x: 0,
            y: 0,
            scale: 1.0,
            transform: 0,
            vrr: false,
            vrr_supported: false,
        }
    }

    /// A laptop's own panel.
    pub fn is_builtin(&self) -> bool {
        ["eDP", "LVDS", "DSI"]
            .iter()
            .any(|p| self.connector.starts_with(p))
    }

    /// The name shown (DS3): "Built-in display", or make and model, with
    /// the connector added when another connected screen reads the same.
    pub fn name(&self, all: &[Screen]) -> String {
        let base = if self.is_builtin() {
            "Built-in display".to_string()
        } else {
            let mm = format!("{} {}", self.make.trim(), self.model.trim());
            let mm = mm.trim();
            if mm.is_empty() {
                return self.connector.clone();
            }
            mm.to_string()
        };
        let same = all
            .iter()
            .filter(|s| s.connector != self.connector)
            .any(|s| s.name_base() == base);
        if same {
            format!("{base} ({})", self.connector)
        } else {
            base
        }
    }

    fn name_base(&self) -> String {
        if self.is_builtin() {
            "Built-in display".to_string()
        } else {
            format!("{} {}", self.make.trim(), self.model.trim())
                .trim()
                .to_string()
        }
    }

    /// The size the screen takes in the layout: its mode, turned, divided
    /// by its scale. Nothing when it's off.
    pub fn logical_size(&self) -> Option<(i32, i32)> {
        if !self.enabled {
            return None;
        }
        let (w, h, _) = self.current?;
        let (w, h) = if self.transform % 2 == 1 {
            (h, w)
        } else {
            (w, h)
        };
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        Some((
            (f64::from(w) / scale).round() as i32,
            (f64::from(h) / scale).round() as i32,
        ))
    }

    /// Matched by connector instead of make, model and serial (DS10): a
    /// value Mango's rule line can't hold, a screen with no make or model,
    /// or a twin of another connected screen.
    pub fn uses_connector(&self, all: &[Screen]) -> bool {
        let unsafe_value = |v: &str| {
            v.contains([',', '#']) || v.contains("&&") || v.chars().any(|c| c.is_control())
        };
        if self.make.trim().is_empty() || self.model.trim().is_empty() {
            return true;
        }
        if [&self.make, &self.model, &self.serial]
            .iter()
            .any(|v| unsafe_value(v))
        {
            return true;
        }
        all.iter().any(|s| {
            s.connector != self.connector
                && s.make == self.make
                && s.model == self.model
                && s.serial == self.serial
        })
    }

    /// The fields that pick this screen out in a rule.
    pub fn identity(&self, all: &[Screen]) -> Vec<(String, String)> {
        if self.uses_connector(all) {
            return vec![("name".into(), format!("^{}$", self.connector))];
        }
        let mut f = vec![
            ("make".to_string(), self.make.clone()),
            ("model".to_string(), self.model.clone()),
        ];
        if !self.serial.is_empty() {
            f.push(("serial".into(), self.serial.clone()));
        }
        f
    }

    /// The screen's whole rule, identity first.
    pub fn rule_fields(&self, all: &[Screen]) -> Vec<(String, String)> {
        let mut f = self.identity(all);
        if !self.enabled {
            f.push(("disable".into(), "1".into()));
            return f;
        }
        f.push(("disable".into(), "0".into()));
        if let Some((w, h, r)) = self.current {
            f.push(("width".into(), w.to_string()));
            f.push(("height".into(), h.to_string()));
            // A screen that reports no rate (a virtual one) gets none:
            // Mango would read 0 as 0.001 Hz.
            if r > 0 {
                f.push(("refresh".into(), format!("{:.3}", f64::from(r) / 1000.0)));
            }
        }
        f.push(("x".into(), self.x.to_string()));
        f.push(("y".into(), self.y.to_string()));
        f.push(("scale".into(), number(self.scale)));
        f.push(("rr".into(), self.transform.to_string()));
        f.push(("vrr".into(), if self.vrr { "1" } else { "0" }.into()));
        f
    }
}

/// A number without trailing zeros: 1.25, 2, 1.3333.
fn number(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

/// The resolutions a screen offers, largest first, the preferred one marked.
pub fn resolutions(modes: &[Mode]) -> Vec<(i32, i32, bool)> {
    let mut out: Vec<(i32, i32, bool)> = Vec::new();
    for m in modes {
        match out.iter_mut().find(|r| r.0 == m.width && r.1 == m.height) {
            Some(r) => r.2 |= m.preferred,
            None => out.push((m.width, m.height, m.preferred)),
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse((i64::from(r.0) * i64::from(r.1), r.0)));
    out
}

/// The refresh rates for one resolution, fastest first; rates that round
/// to the same hundredth of a hertz are one choice.
pub fn refresh_rates(modes: &[Mode], width: i32, height: i32) -> Vec<Mode> {
    let mut out: Vec<Mode> = Vec::new();
    for m in modes
        .iter()
        .filter(|m| m.width == width && m.height == height)
    {
        if !out
            .iter()
            .any(|o| (o.refresh_mhz - m.refresh_mhz).abs() < 10)
        {
            out.push(*m);
        }
    }
    out.sort_by_key(|m| std::cmp::Reverse(m.refresh_mhz));
    out
}

/// The refresh rate as shown: "60 Hz", "59.94 Hz", "143.86 Hz".
pub fn hz_label(refresh_mhz: i32) -> String {
    if refresh_mhz <= 0 {
        return "Not reported".to_string();
    }
    let hz = f64::from(refresh_mhz) / 1000.0;
    let s = format!("{hz:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{s} Hz")
}

/// The scales offered (DS4), with the current one if it's another.
pub const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

pub fn scale_choices(current: f64) -> Vec<f64> {
    let mut out = SCALES.to_vec();
    if !out.iter().any(|s| (s - current).abs() < 0.001) && current > 0.0 {
        out.push(current);
        out.sort_by(|a, b| a.total_cmp(b));
    }
    out
}

pub fn scale_label(scale: f64) -> String {
    format!("{} %", number(scale * 100.0))
}

/// The rotations offered (DS4): the protocol's 0–3.
pub const ROTATIONS: [(u8, &str); 4] = [(0, "None"), (1, "90°"), (2, "180°"), (3, "270°")];

/// Whether this screen may be turned off: another one stays on.
pub fn can_turn_off(all: &[Screen], connector: &str) -> bool {
    all.iter().any(|s| s.connector != connector && s.enabled)
}

/// A rectangle in the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// How close an edge must be to line up with another (logical pixels).
const ALIGN: i32 = 48;

/// Where a dragged screen lands (DS2): touching another screen along an
/// edge, never overlapping one, as close as it can to where it was
/// dropped; edges within a short distance of another's line up.
pub fn snap(rects: &[Rect], moving: usize, x: i32, y: i32) -> (i32, i32) {
    let m = rects[moving];
    let others: Vec<Rect> = rects
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != moving)
        .map(|(_, r)| *r)
        .collect();
    if others.is_empty() {
        return (0, 0);
    }
    let align = |v: i32, lo: i32, hi: i32, starts: &[i32]| -> i32 {
        let v = v.clamp(lo, hi);
        starts
            .iter()
            .copied()
            .filter(|s| (*s - v).abs() <= ALIGN && (lo..=hi).contains(s))
            .min_by_key(|s| (*s - v).abs())
            .unwrap_or(v)
    };
    let mut best: Option<((i32, i32), i64)> = None;
    for r in &others {
        // Lined up: top with top, bottom with bottom (and the same across).
        let ys = [r.y, r.y + r.h - m.h];
        let xs = [r.x, r.x + r.w - m.w];
        let (ylo, yhi) = (r.y - m.h + 1, r.y + r.h - 1);
        let (xlo, xhi) = (r.x - m.w + 1, r.x + r.w - 1);
        let candidates = [
            (r.x + r.w, align(y, ylo, yhi, &ys)),
            (r.x - m.w, align(y, ylo, yhi, &ys)),
            (align(x, xlo, xhi, &xs), r.y + r.h),
            (align(x, xlo, xhi, &xs), r.y - m.h),
        ];
        for (cx, cy) in candidates {
            let placed = Rect { x: cx, y: cy, ..m };
            if others.iter().any(|o| placed.overlaps(o)) {
                continue;
            }
            let d = i64::from(cx - x).pow(2) + i64::from(cy - y).pow(2);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some(((cx, cy), d));
            }
        }
    }
    best.map(|(p, _)| p).unwrap_or((m.x, m.y))
}

/// Moves the screens that are on so the layout starts at 0,0.
pub fn normalize(screens: &mut [Screen]) {
    let on: Vec<&Screen> = screens.iter().filter(|s| s.enabled).collect();
    let (Some(mx), Some(my)) = (on.iter().map(|s| s.x).min(), on.iter().map(|s| s.y).min()) else {
        return;
    };
    for s in screens.iter_mut().filter(|s| s.enabled) {
        s.x -= mx;
        s.y -= my;
    }
}

/// A screen that's on but touches no other screen that's on (a gap), or
/// overlaps one: the page snaps such a layout before applying.
pub fn layout_ok(screens: &[Screen]) -> bool {
    let rects: Vec<Rect> = screens
        .iter()
        .filter_map(|s| {
            s.logical_size().map(|(w, h)| Rect {
                x: s.x,
                y: s.y,
                w,
                h,
            })
        })
        .collect();
    if rects.len() < 2 {
        return true;
    }
    for (i, a) in rects.iter().enumerate() {
        for b in &rects[i + 1..] {
            if a.overlaps(b) {
                return false;
            }
        }
        let touches = rects.iter().enumerate().any(|(j, b)| {
            j != i && {
                let x_touch = a.x + a.w == b.x || b.x + b.w == a.x;
                let y_touch = a.y + a.h == b.y || b.y + b.h == a.y;
                let x_share = a.x < b.x + b.w && b.x < a.x + a.w;
                let y_share = a.y < b.y + b.h && b.y < a.y + a.h;
                (x_touch && y_share) || (y_touch && x_share)
            }
        });
        if !touches {
            return false;
        }
    }
    true
}

// ── monitors.conf ──────────────────────────────────────────────────────────

/// The fields the page writes; any other field in a rule (HDR, ICC, custom
/// modes, primary) is kept as it was (DS9).
const MANAGED: [&str; 13] = [
    "name", "make", "model", "serial", "disable", "width", "height", "refresh", "x", "y", "scale",
    "rr", "vrr",
];

#[derive(Clone, Debug, PartialEq)]
enum Line {
    /// A rule, with its line as read until Gimbal rewrites it.
    Rule(Vec<(String, String)>, Option<String>),
    Other(String),
}

/// `~/.config/mango/monitors.conf`, read so that rewriting it keeps every
/// line and field Gimbal doesn't manage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MonitorsFile {
    lines: Vec<Line>,
}

fn parse_rule(line: &str) -> Option<Vec<(String, String)>> {
    let t = line.trim();
    let body = t
        .strip_prefix("monitor_rule")
        .or_else(|| t.strip_prefix("monitorrule"))?
        .trim_start()
        .strip_prefix('=')?;
    Some(
        body.split(',')
            .filter_map(|item| {
                let (k, v) = item.split_once(':')?;
                Some((k.trim().to_string(), v.trim().to_string()))
            })
            .collect(),
    )
}

/// The fields that pick a screen out, as a comparable key.
fn key_of(fields: &[(String, String)]) -> Vec<(String, String)> {
    let mut k: Vec<(String, String)> = fields
        .iter()
        .filter(|(k, _)| ["name", "make", "model", "serial"].contains(&k.as_str()))
        .cloned()
        .collect();
    k.sort();
    k
}

/// Whether a rule is for this screen, in either identity form: by make,
/// model and serial, or by its connector name (`^DP-5$`).
fn rule_is_for(fields: &[(String, String)], s: &Screen) -> bool {
    let get = |k: &str| fields.iter().find(|(f, _)| f == k).map(|(_, v)| v.as_str());
    if let Some(name) = get("name") {
        let bare = name.trim_start_matches('^').trim_end_matches('$');
        return bare == s.connector;
    }
    get("make") == Some(s.make.as_str())
        && get("model") == Some(s.model.as_str())
        && get("serial").unwrap_or("") == s.serial
}

impl MonitorsFile {
    pub fn parse(text: &str) -> MonitorsFile {
        MonitorsFile {
            lines: text
                .lines()
                .map(|l| match parse_rule(l) {
                    Some(f) => Line::Rule(f, Some(l.to_string())),
                    None => Line::Other(l.to_string()),
                })
                .collect(),
        }
    }

    /// Writes the rules for every connected screen (their positions depend
    /// on each other): a rule already for a screen, in either identity
    /// form, is replaced in place, keeping its unmanaged fields; the rest
    /// are added at the end. Rules for screens not connected stay.
    pub fn set(&mut self, screens: &[Screen]) {
        for s in screens {
            let mut fields = s.rule_fields(screens);
            let mut kept: Vec<(String, String)> = Vec::new();
            let mut at: Option<usize> = None;
            let mut i = 0;
            while i < self.lines.len() {
                let hit = match &self.lines[i] {
                    Line::Rule(f, _) => rule_is_for(f, s),
                    Line::Other(_) => false,
                };
                if hit {
                    if let Line::Rule(f, _) = &self.lines[i] {
                        for (k, v) in f {
                            if !MANAGED.contains(&k.as_str()) && !kept.iter().any(|(kk, _)| kk == k)
                            {
                                kept.push((k.clone(), v.clone()));
                            }
                        }
                    }
                    if at.is_none() {
                        at = Some(i);
                        i += 1;
                    } else {
                        self.lines.remove(i);
                    }
                } else {
                    i += 1;
                }
            }
            fields.extend(kept);
            match at {
                Some(i) => self.lines[i] = Line::Rule(fields, None),
                None => self.lines.push(Line::Rule(fields, None)),
            }
        }
    }

    /// The rule for a screen, if the file has one.
    pub fn rule_for(&self, s: &Screen) -> Option<Vec<(String, String)>> {
        self.lines.iter().find_map(|l| match l {
            Line::Rule(f, _) if rule_is_for(f, s) => Some(f.clone()),
            _ => None,
        })
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for l in &self.lines {
            match l {
                Line::Rule(_, Some(raw)) => out.push_str(raw),
                Line::Rule(f, None) => {
                    let body: Vec<String> = f.iter().map(|(k, v)| format!("{k}:{v}")).collect();
                    out.push_str("monitor_rule=");
                    out.push_str(&body.join(","));
                }
                Line::Other(t) => out.push_str(t),
            }
            out.push('\n');
        }
        out
    }

    /// How many rules the file has (for tests and the log).
    pub fn rule_count(&self) -> usize {
        self.lines
            .iter()
            .filter(|l| matches!(l, Line::Rule(..)))
            .count()
    }

    /// Whether two rules pick out the same screen.
    pub fn same_key(a: &[(String, String)], b: &[(String, String)]) -> bool {
        key_of(a) == key_of(b)
    }
}

// ── custom resolutions ─────────────────────────────────────────────────────

/// A resolution the person added for one screen because the screen doesn't
/// list it (Dec 16, Kyle: 2256 × 1504 to match the laptop when streaming;
/// replaces DS5's "custom modes left out"). Kept in
/// `~/.config/gimbal/custom-resolutions.json`, so each computer has its own.
/// Picking one sends a custom mode; Mango keeps it from the saved rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomResolution {
    /// The screen it's for: make, model and serial, and the connector for
    /// screens matched by connector (twins, no make or model).
    pub connector: String,
    pub make: String,
    pub model: String,
    pub serial: String,
    pub width: i32,
    pub height: i32,
    /// In millihertz, like [`Mode`].
    pub refresh_mhz: i32,
}

impl CustomResolution {
    /// Whether it's for this screen: the same make, model and serial, and
    /// the same connector when the screen is told apart by its connector.
    pub fn is_for(&self, s: &Screen, all: &[Screen]) -> bool {
        self.make == s.make
            && self.model == s.model
            && self.serial == s.serial
            && (!s.uses_connector(all) || self.connector == s.connector)
    }

    pub fn mode(&self) -> Mode {
        Mode {
            width: self.width,
            height: self.height,
            refresh_mhz: self.refresh_mhz,
            preferred: false,
        }
    }

    /// As listed: "2256 × 1504 at 60 Hz".
    pub fn label(&self) -> String {
        format!(
            "{} × {} at {}",
            self.width,
            self.height,
            hz_label(self.refresh_mhz)
        )
    }
}

/// The file's content: schema 1.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomResolutions {
    pub schema: u32,
    pub resolutions: Vec<CustomResolution>,
}

/// Why a custom resolution can't be added, in words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustomError {
    Width,
    Height,
    Refresh,
    Listed,
    Added,
}

impl CustomError {
    pub fn message(&self) -> &'static str {
        match self {
            CustomError::Width => "The width must be a whole number from 320 to 15360.",
            CustomError::Height => "The height must be a whole number from 200 to 8640.",
            CustomError::Refresh => "The refresh rate must be a number from 1 to 500 Hz.",
            CustomError::Listed => "This screen already offers that resolution.",
            CustomError::Added => "That resolution is already added.",
        }
    }
}

/// The three fields as typed ("2256", "1504", "60" or "59.94"), checked.
pub fn parse_custom(width: &str, height: &str, hz: &str) -> Result<(i32, i32, i32), CustomError> {
    let whole = |t: &str, lo: i32, hi: i32| {
        t.trim()
            .parse::<i32>()
            .ok()
            .filter(|v| (lo..=hi).contains(v))
    };
    let w = whole(width, 320, 15360).ok_or(CustomError::Width)?;
    let h = whole(height, 200, 8640).ok_or(CustomError::Height)?;
    let r = hz
        .trim()
        .trim_end_matches("Hz")
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (1.0..=500.0).contains(v))
        .ok_or(CustomError::Refresh)?;
    Ok((w, h, (r * 1000.0).round() as i32))
}

impl CustomResolutions {
    /// The file as read; anything unreadable is an empty list.
    pub fn parse(text: &str) -> CustomResolutions {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn text(&self) -> String {
        let mut c = self.clone();
        c.schema = 1;
        serde_json::to_string_pretty(&c).unwrap_or_default() + "\n"
    }

    /// The ones added for this screen, in the order they were added.
    pub fn for_screen(&self, s: &Screen, all: &[Screen]) -> Vec<CustomResolution> {
        self.resolutions
            .iter()
            .filter(|c| c.is_for(s, all))
            .cloned()
            .collect()
    }

    /// Adds one for this screen. `reported` is what the screen itself
    /// lists: a resolution it already offers isn't added.
    pub fn add(
        &mut self,
        s: &Screen,
        all: &[Screen],
        reported: &[Mode],
        (width, height, refresh_mhz): (i32, i32, i32),
    ) -> Result<CustomResolution, CustomError> {
        let same =
            |w: i32, h: i32, r: i32| w == width && h == height && (r - refresh_mhz).abs() < 10;
        if reported
            .iter()
            .any(|m| same(m.width, m.height, m.refresh_mhz))
        {
            return Err(CustomError::Listed);
        }
        if self
            .for_screen(s, all)
            .iter()
            .any(|c| same(c.width, c.height, c.refresh_mhz))
        {
            return Err(CustomError::Added);
        }
        let c = CustomResolution {
            connector: s.connector.clone(),
            make: s.make.clone(),
            model: s.model.clone(),
            serial: s.serial.clone(),
            width,
            height,
            refresh_mhz,
        };
        self.resolutions.push(c.clone());
        Ok(c)
    }

    /// Removes this screen's entry with that size and rate.
    pub fn remove(
        &mut self,
        s: &Screen,
        all: &[Screen],
        width: i32,
        height: i32,
        refresh_mhz: i32,
    ) {
        self.resolutions.retain(|c| {
            !(c.is_for(s, all)
                && c.width == width
                && c.height == height
                && c.refresh_mhz == refresh_mhz)
        });
    }
}

/// The screen's own modes with its custom resolutions added, each once
/// (a custom mode in use is also reported by the desktop).
pub fn with_custom(modes: &[Mode], custom: &[CustomResolution]) -> Vec<Mode> {
    let mut out = modes.to_vec();
    for c in custom {
        let m = c.mode();
        if !out.iter().any(|o| {
            o.width == m.width && o.height == m.height && (o.refresh_mhz - m.refresh_mhz).abs() < 10
        }) {
            out.push(m);
        }
    }
    out
}

// ── mirroring ──────────────────────────────────────────────────────────────

/// One screen showing another's picture (DS6), kept in
/// `~/.config/gimbal/mirror.json`: Mango has no mirroring of its own, so
/// Gimbal's `gimbal-mirror` user service runs `wl-mirror` from it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mirror {
    /// The screen whose picture is shown (connector).
    pub source: String,
    /// The screen that shows it (connector).
    pub target: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(c: &str, make: &str, model: &str, serial: &str, w: i32, h: i32) -> Screen {
        let mut s = Screen::new(c);
        s.make = make.into();
        s.model = model.into();
        s.serial = serial.into();
        s.modes = vec![Mode {
            width: w,
            height: h,
            refresh_mhz: 60000,
            preferred: true,
        }];
        s.current = Some((w, h, 60000));
        s
    }

    #[test]
    fn screens_are_named_plainly() {
        let laptop = screen("eDP-1", "BOE", "0x0BCA", "", 2256, 1504);
        let lg = screen(
            "HDMI-A-1",
            "LG Electronics",
            "LG ULTRAGEAR",
            "123",
            2560,
            1440,
        );
        let all = vec![laptop.clone(), lg.clone()];
        assert_eq!(laptop.name(&all), "Built-in display");
        assert_eq!(lg.name(&all), "LG Electronics LG ULTRAGEAR");
        // Kyle's twins: the same make and model read the same, so each
        // gets its connector.
        let a = screen(
            "DP-5",
            "Element Labs, Inc",
            "S27C1QK",
            "0x00000001",
            2560,
            1440,
        );
        let b = screen(
            "DP-6",
            "Element Labs, Inc",
            "S27C1QK",
            "0x00000001",
            2560,
            1440,
        );
        let all = vec![a.clone(), b.clone()];
        assert_eq!(a.name(&all), "Element Labs, Inc S27C1QK (DP-5)");
        assert_eq!(b.name(&all), "Element Labs, Inc S27C1QK (DP-6)");
        // No make or model: the connector.
        let bare = Screen::new("HEADLESS-1");
        assert_eq!(bare.name(std::slice::from_ref(&bare)), "HEADLESS-1");
    }

    #[test]
    fn a_screen_is_picked_out_by_identity_unless_it_cant_be() {
        let lg = screen(
            "HDMI-A-1",
            "LG Electronics",
            "LG ULTRAGEAR",
            "123",
            2560,
            1440,
        );
        assert_eq!(
            lg.identity(std::slice::from_ref(&lg)),
            [
                ("make".to_string(), "LG Electronics".to_string()),
                ("model".to_string(), "LG ULTRAGEAR".to_string()),
                ("serial".to_string(), "123".to_string()),
            ]
        );
        // A comma in the make (Kyle's Element Labs) would split the rule.
        let el = screen("DP-5", "Element Labs, Inc", "S27C1QK", "1", 2560, 1440);
        assert_eq!(
            el.identity(std::slice::from_ref(&el)),
            [("name".to_string(), "^DP-5$".to_string())]
        );
        // Twins with safe values: the connector too.
        let a = screen("DP-1", "Acme", "X27", "0x00000001", 1920, 1080);
        let b = screen("DP-2", "Acme", "X27", "0x00000001", 1920, 1080);
        assert!(a.uses_connector(&[a.clone(), b.clone()]));
        assert!(!a.uses_connector(std::slice::from_ref(&a)));
        for bad in ["A#B", "A&&B", "A\nB"] {
            let s = screen("DP-1", bad, "X", "", 1, 1);
            assert!(s.uses_connector(std::slice::from_ref(&s)), "{bad:?}");
        }
    }

    #[test]
    fn a_rule_holds_the_whole_screen() {
        let mut s = screen("HDMI-A-1", "LG", "U", "", 2560, 1440);
        s.current = Some((2560, 1440, 143_856));
        s.x = 1504;
        s.scale = 1.25;
        s.transform = 1;
        let f = s.rule_fields(std::slice::from_ref(&s));
        let line: Vec<String> = f.iter().map(|(k, v)| format!("{k}:{v}")).collect();
        assert_eq!(
            line.join(","),
            "make:LG,model:U,disable:0,width:2560,height:1440,refresh:143.856,x:1504,y:0,scale:1.25,rr:1,vrr:0"
        );
        s.current = Some((1920, 1080, 0));
        assert!(
            !s.rule_fields(std::slice::from_ref(&s))
                .iter()
                .any(|(k, _)| k == "refresh")
        );
        s.enabled = false;
        assert_eq!(
            s.rule_fields(std::slice::from_ref(&s)).last().unwrap(),
            &("disable".to_string(), "1".to_string())
        );
    }

    #[test]
    fn custom_resolutions_are_checked_kept_per_screen_and_listed_once() {
        assert_eq!(
            parse_custom("2256", " 1504 ", "60"),
            Ok((2256, 1504, 60000))
        );
        assert_eq!(
            parse_custom("2256", "1504", "59.94 Hz"),
            Ok((2256, 1504, 59940))
        );
        assert_eq!(parse_custom("22.5", "1504", "60"), Err(CustomError::Width));
        assert_eq!(
            parse_custom("2256", "99999", "60"),
            Err(CustomError::Height)
        );
        assert_eq!(parse_custom("2256", "1504", ""), Err(CustomError::Refresh));
        assert_eq!(
            parse_custom("2256", "1504", "NaN"),
            Err(CustomError::Refresh)
        );

        // Kyle's twins are told apart by connector; a lone LG by identity.
        let a = screen(
            "DP-5",
            "Element Labs, Inc",
            "S27C1QK",
            "0x00000001",
            2560,
            1440,
        );
        let b = screen(
            "DP-6",
            "Element Labs, Inc",
            "S27C1QK",
            "0x00000001",
            2560,
            1440,
        );
        let all = vec![a.clone(), b.clone()];
        let mut file = CustomResolutions::default();
        let added = file.add(&a, &all, &a.modes, (2256, 1504, 60000)).unwrap();
        assert_eq!(added.label(), "2256 × 1504 at 60 Hz");
        assert_eq!(file.for_screen(&a, &all).len(), 1);
        assert!(file.for_screen(&b, &all).is_empty(), "only the one twin");
        assert_eq!(
            file.add(&a, &all, &a.modes, (2256, 1504, 60005)),
            Err(CustomError::Added)
        );
        assert_eq!(
            file.add(&a, &all, &a.modes, (2560, 1440, 60000)),
            Err(CustomError::Listed)
        );
        // Kept as written and read back.
        let back = CustomResolutions::parse(&file.text());
        assert_eq!(back.schema, 1);
        assert_eq!(back.for_screen(&a, &all), std::slice::from_ref(&added));
        assert_eq!(
            CustomResolutions::parse("not json"),
            CustomResolutions::default()
        );

        // Listed with the screen's own, once even when the desktop reports
        // the custom mode in use.
        let merged = with_custom(&a.modes, std::slice::from_ref(&added));
        assert_eq!(
            resolutions(&merged),
            [(2560, 1440, true), (2256, 1504, false)]
        );
        let mut in_use = a.modes.clone();
        in_use.push(added.mode());
        assert_eq!(with_custom(&in_use, std::slice::from_ref(&added)).len(), 2);

        file.remove(&a, &all, 2256, 1504, 60000);
        assert!(file.for_screen(&a, &all).is_empty());
    }

    #[test]
    fn modes_read_plainly() {
        let m = |w, h, r, p| Mode {
            width: w,
            height: h,
            refresh_mhz: r,
            preferred: p,
        };
        let modes = vec![
            m(1920, 1080, 60000, false),
            m(2560, 1440, 59951, false),
            m(2560, 1440, 143_856, true),
            m(2560, 1440, 143_860, false),
            m(1280, 720, 60000, false),
        ];
        assert_eq!(
            resolutions(&modes),
            [(2560, 1440, true), (1920, 1080, false), (1280, 720, false)]
        );
        let rates = refresh_rates(&modes, 2560, 1440);
        assert_eq!(rates.len(), 2, "143.856 and 143.860 are one choice");
        assert_eq!(hz_label(rates[0].refresh_mhz), "143.86 Hz");
        assert_eq!(hz_label(60000), "60 Hz");
        assert_eq!(hz_label(59940), "59.94 Hz");
        assert_eq!(hz_label(0), "Not reported");
        assert_eq!(scale_choices(1.25).len(), 5);
        assert_eq!(scale_choices(1.6), [1.0, 1.25, 1.5, 1.6, 1.75, 2.0]);
        assert_eq!(scale_label(1.25), "125 %");
        assert_eq!(scale_label(1.0), "100 %");
    }

    #[test]
    fn the_size_in_the_layout_follows_scale_and_rotation() {
        let mut s = screen("DP-1", "A", "B", "", 2560, 1440);
        s.scale = 1.25;
        assert_eq!(s.logical_size(), Some((2048, 1152)));
        s.transform = 3;
        assert_eq!(s.logical_size(), Some((1152, 2048)));
        s.enabled = false;
        assert_eq!(s.logical_size(), None);
    }

    #[test]
    fn the_last_screen_stays_on() {
        let a = screen("eDP-1", "", "", "", 1920, 1080);
        let mut b = screen("DP-1", "A", "B", "", 1920, 1080);
        assert!(can_turn_off(&[a.clone(), b.clone()], "eDP-1"));
        b.enabled = false;
        assert!(!can_turn_off(&[a.clone(), b.clone()], "eDP-1"));
        assert!(!can_turn_off(std::slice::from_ref(&a), "eDP-1"));
    }

    #[test]
    fn a_dragged_screen_snaps_edge_to_edge() {
        let r = |x, y, w, h| Rect { x, y, w, h };
        let rects = [r(0, 0, 1920, 1080), r(1920, 0, 2560, 1440)];
        // Dropped with a gap to the right of the first: it touches it, and
        // its top lines up (within 48 px).
        assert_eq!(snap(&rects, 1, 2000, 30), (1920, 0));
        // Dropped overlapping: pushed out to the nearest edge.
        assert_eq!(snap(&rects, 1, 1500, 0), (1920, 0));
        // Above the first, lined up on its left edge.
        assert_eq!(snap(&rects, 1, 20, -1500), (0, -1440));
        // Bottoms line up too.
        assert_eq!(snap(&rects, 1, -2600, -330), (-2560, -360));
        // Left of the first, partway down: kept where dropped.
        assert_eq!(snap(&rects, 1, -2700, 400), (-2560, 400));
        // Three screens: the middle one can't be overlapped.
        let rects = [
            r(0, 0, 1920, 1080),
            r(1920, 0, 1920, 1080),
            r(4000, 0, 1920, 1080),
        ];
        let (x, y) = snap(&rects, 2, 3000, 0);
        assert_eq!((x, y), (3840, 0));
    }

    #[test]
    fn a_layout_must_touch_and_not_overlap() {
        let mut a = screen("eDP-1", "", "", "", 1920, 1080);
        let mut b = screen("DP-1", "A", "B", "", 1920, 1080);
        b.x = 1920;
        assert!(layout_ok(&[a.clone(), b.clone()]));
        b.x = 2000;
        assert!(!layout_ok(&[a.clone(), b.clone()]), "a gap");
        b.x = 1000;
        assert!(!layout_ok(&[a.clone(), b.clone()]), "overlapping");
        b.x = 1920;
        b.y = 1080;
        assert!(!layout_ok(&[a.clone(), b.clone()]), "corners only");
        a.x = 500;
        a.y = 300;
        b.x = 2420;
        b.y = 300;
        let mut all = vec![a, b];
        normalize(&mut all);
        assert_eq!((all[0].x, all[0].y, all[1].x, all[1].y), (0, 0, 1920, 0));
    }

    #[test]
    fn monitors_conf_keeps_what_gimbal_doesnt_manage() {
        let text = "\
# written by hand
monitorrule=make:LG,model:U,serial:1,width:1920,height:1080,refresh:60.000,x:0,y:0,scale:1.0000,rr:0,hdr:1,icc:/home/k/lg.icc
monitor_rule=name:^HDMI-A-9$,disable:1
monitor_rule=name:^DP-5$,width:2560,height:1440
monitor_rule=make:Element Labs, Inc,model:S27C1QK,serial:0x00000001,width:2560
";
        let mut f = MonitorsFile::parse(text);
        assert_eq!(f.rule_count(), 4);
        let mut lg = screen("DP-1", "LG", "U", "1", 2560, 1440);
        lg.x = 2560;
        let el = screen(
            "DP-5",
            "Element Labs, Inc",
            "S27C1QK",
            "0x00000001",
            2560,
            1440,
        );
        let all = vec![lg.clone(), el.clone()];
        f.set(&all);
        let out = f.text();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "# written by hand");
        // Replaced in place, the new spelling, HDR and ICC kept.
        assert_eq!(
            lines[1],
            "monitor_rule=make:LG,model:U,serial:1,disable:0,width:2560,height:1440,refresh:60.000,x:2560,y:0,scale:1,rr:0,vrr:0,hdr:1,icc:/home/k/lg.icc"
        );
        // A screen not connected keeps its rule.
        assert_eq!(lines[2], "monitor_rule=name:^HDMI-A-9$,disable:1");
        // A rule Mango can't read right (the comma'd make, from before the
        // connector fallback) is left exactly as it was.
        assert_eq!(
            lines[4],
            "monitor_rule=make:Element Labs, Inc,model:S27C1QK,serial:0x00000001,width:2560"
        );
        // The comma'd make goes by its connector, replacing its old rule.
        assert!(lines[3].starts_with("monitor_rule=name:^DP-5$,disable:0,width:2560"));
        assert_eq!(f.rule_count(), 4, "{out}");
        // Read back: the same.
        let again = MonitorsFile::parse(&out);
        assert_eq!(again.text(), out);
        assert!(again.rule_for(&lg).is_some());
    }

    #[test]
    fn a_rule_can_move_between_identity_forms() {
        // Two twins were saved by make, model and serial (one rule for
        // both): saving them now writes one rule each, by connector, and
        // drops the shared one.
        let text = "monitor_rule=make:Acme,model:X27,serial:7,width:1920,height:1080,x:0,y:0\n";
        let mut f = MonitorsFile::parse(text);
        let a = screen("DP-1", "Acme", "X27", "7", 1920, 1080);
        let mut b = screen("DP-2", "Acme", "X27", "7", 1920, 1080);
        b.x = 1920;
        f.set(&[a.clone(), b.clone()]);
        let out = f.text();
        assert!(!out.contains("make:Acme"), "{out}");
        assert!(out.contains("name:^DP-1$"), "{out}");
        assert!(out.contains("name:^DP-2$"), "{out}");
        assert_eq!(f.rule_count(), 2, "{out}");
        assert!(MonitorsFile::same_key(
            &a.identity(&[a.clone(), b.clone()]),
            &[("name".into(), "^DP-1$".into())]
        ));
    }
}
