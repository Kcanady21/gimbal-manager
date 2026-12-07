// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Appearance (gimbal-manager-prompts/M20-appearance.md): font
//! names, the title-bar button layout, `~/.config/mango/appearance.conf`
//! both ways, the pointer's `environment.d` file, Xcursor previews, pointer
//! theme names and Noctalia's answers in words.
//!
//! - Light and dark, the colors and the wallpaper are Noctalia's (D17): the
//!   page only reads them.
//! - Fonts and the title-bar buttons are GSettings'
//!   (`org.gnome.desktop.interface`, `…wm.preferences button-layout`).
//! - The pointer style goes to Mango (`cursor_theme`), GSettings
//!   (`cursor-theme`) and X11 apps (`XCURSOR_THEME`, next login).

/// The file's name beside Mango's config.
pub const FILE_NAME: &str = "appearance.conf";

/// The pointer's file in `~/.config/environment.d`.
pub const ENV_FILE: &str = "gimbal-pointer.conf";

/// Gimbal's pointer (desktop/cursor.nix).
pub const GIMBAL_POINTER: &str = "Bibata-Modern-Ice";

/// Gimbal's fonts: GSettings' defaults, which gimbal-nix installs (AP4).
pub const GIMBAL_FONT: &str = "Adwaita Sans 11";
pub const GIMBAL_DOCUMENT_FONT: &str = "Adwaita Sans 12";
pub const GIMBAL_MONOSPACE_FONT: &str = "Adwaita Mono 11";

/// Font files the page adds.
pub const FONT_EXTENSIONS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];

/// The GSettings values the page shows and sets.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Keys {
    pub font: String,
    pub document_font: String,
    pub monospace_font: String,
    pub cursor_theme: String,
    pub button_layout: String,
}

impl Default for Keys {
    fn default() -> Keys {
        Keys {
            font: GIMBAL_FONT.into(),
            document_font: GIMBAL_DOCUMENT_FONT.into(),
            monospace_font: GIMBAL_MONOSPACE_FONT.into(),
            cursor_theme: GIMBAL_POINTER.into(),
            button_layout: "appmenu:minimize,maximize,close".into(),
        }
    }
}

impl Keys {
    /// Whether the three fonts are Gimbal's.
    pub fn gimbal_fonts(&self) -> bool {
        self.font == GIMBAL_FONT
            && self.document_font == GIMBAL_DOCUMENT_FONT
            && self.monospace_font == GIMBAL_MONOSPACE_FONT
    }
}

/// A font name split into its face ("Adwaita Sans Bold") and size, as
/// Pango writes it ("Adwaita Sans Bold 11").
pub fn split_font(name: &str) -> (String, Option<f64>) {
    let name = name.trim();
    if let Some((face, last)) = name.rsplit_once(' ')
        && let Ok(size) = last.trim_end_matches("px").parse::<f64>()
    {
        return (face.trim().to_string(), Some(size));
    }
    (name.to_string(), None)
}

/// "Adwaita Sans, 11" for a row.
pub fn font_words(name: &str) -> String {
    match split_font(name) {
        (face, Some(size)) => format!("{face}, {}", trim_number(size)),
        (face, None) => face,
    }
}

fn trim_number(n: f64) -> String {
    if (n - n.round()).abs() < 1e-9 {
        format!("{}", n.round() as i64)
    } else {
        format!("{n}")
    }
}

/// The title-bar buttons (GSettings `button-layout`, "left:right").
#[derive(Debug, Clone, PartialEq)]
pub struct Buttons {
    pub minimize: bool,
    pub maximize: bool,
    /// The window buttons sit on the left.
    pub left: bool,
    /// Everything else ("appmenu", "icon", "menu"…), kept on its side.
    pub extra_left: Vec<String>,
    pub extra_right: Vec<String>,
}

const WINDOW_BUTTONS: [&str; 3] = ["minimize", "maximize", "close"];

impl Buttons {
    pub fn parse(layout: &str) -> Buttons {
        let (l, r) = layout.split_once(':').unwrap_or(("", layout));
        let items = |s: &str| -> Vec<String> {
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
                .collect()
        };
        let (l, r) = (items(l), items(r));
        let has = |x: &str| l.iter().chain(r.iter()).any(|i| i == x);
        let on_left = WINDOW_BUTTONS
            .iter()
            .filter(|b| l.iter().any(|i| i == *b))
            .count();
        let on_right = WINDOW_BUTTONS
            .iter()
            .filter(|b| r.iter().any(|i| i == *b))
            .count();
        let extra = |v: &[String]| -> Vec<String> {
            v.iter()
                .filter(|i| !WINDOW_BUTTONS.contains(&i.as_str()))
                .cloned()
                .collect()
        };
        Buttons {
            minimize: has("minimize"),
            maximize: has("maximize"),
            left: on_left > on_right,
            extra_left: extra(&l),
            extra_right: extra(&r),
        }
    }

    /// The layout string. Close is always there; on the left the order is
    /// close, minimize, maximize (as macOS and GNOME's left layout), on the
    /// right minimize, maximize, close.
    pub fn to_layout(&self) -> String {
        let mut buttons: Vec<&str> = Vec::new();
        if self.left {
            buttons.push("close");
        }
        if self.minimize {
            buttons.push("minimize");
        }
        if self.maximize {
            buttons.push("maximize");
        }
        if !self.left {
            buttons.push("close");
        }
        let mut l: Vec<String> = Vec::new();
        let mut r: Vec<String> = Vec::new();
        if self.left {
            l.extend(buttons.iter().map(|s| s.to_string()));
            l.extend(self.extra_left.iter().cloned());
            r.extend(self.extra_right.iter().cloned());
        } else {
            l.extend(self.extra_left.iter().cloned());
            r.extend(self.extra_right.iter().cloned());
            r.extend(buttons.iter().map(|s| s.to_string()));
        }
        format!("{}:{}", l.join(","), r.join(","))
    }
}

/// `appearance.conf`: only the pointer style. Unset follows Gimbal's
/// config.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MangoFile {
    pub cursor_theme: Option<String>,
    /// Settings → Appearance → Windows (M22).
    pub windows: Windows,
    /// Lines the page doesn't write, kept as they are.
    pub other: Vec<String>,
}

impl MangoFile {
    pub fn parse(text: &str) -> MangoFile {
        let mut f = MangoFile::default();
        let mut window_values: Vec<(String, String)> = Vec::new();
        let mut marker: Option<String> = None;
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty()
                || t.starts_with("# Written by Gimbal Manager")
                || t == "# Gimbal's own settings."
            {
                continue;
            }
            if let Some(rest) = t.strip_prefix(WINDOWS_MARKER) {
                marker = Some(rest.trim().to_string());
                continue;
            }
            match t.split_once('=') {
                Some((k, v)) if k.trim() == "cursor_theme" => {
                    let v = v.trim();
                    f.cursor_theme = (!v.is_empty()).then(|| v.to_string());
                }
                Some((k, v))
                    if WINDOW_KEYS.contains(&k.trim())
                        && (k.trim() != "tag_rule" || v.contains("id:*")) =>
                {
                    window_values.push((k.trim().to_string(), v.trim().to_string()));
                }
                _ => f.other.push(line.to_string()),
            }
        }
        f.windows = Windows::from_values(&window_values, marker.as_deref());
        f
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from(
            "# Written by Gimbal Manager (Settings → Appearance). Mango reads it after\n# Gimbal's own settings.\n",
        );
        for l in &self.other {
            out.push_str(l);
            out.push('\n');
        }
        if let Some(t) = &self.cursor_theme {
            out.push_str(&format!("cursor_theme={t}\n"));
        }
        out.push_str(&self.windows.lines());
        out
    }

    /// Nothing of the page's left: the file can go.
    pub fn is_empty(&self) -> bool {
        self.cursor_theme.is_none() && self.other.is_empty() && self.windows == Windows::default()
    }
}

/// The outer gaps: one value, top-and-bottom plus left-and-right, or each
/// side (M22 WG4; each side needs Mango's `gap_outer_top|bottom|left|right`,
/// A2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OuterMode {
    Same,
    Pairs,
    Sides,
}

impl OuterMode {
    fn word(self) -> &'static str {
        match self {
            OuterMode::Same => "same",
            OuterMode::Pairs => "pairs",
            OuterMode::Sides => "sides",
        }
    }
}

/// Gimbal Manager's own line in the file: how the gaps were chosen (the
/// values alone can't tell "same" from two equal pairs).
pub const WINDOWS_MARKER: &str = "# Gimbal Manager windows:";

/// The keys the Windows group writes.
const WINDOW_KEYS: [&str; 15] = [
    "border_px",
    "border_radius",
    "smart_gaps",
    "no_border_when_single",
    "gap_inner_horizontal",
    "gap_inner_vertical",
    "gap_outer_horizontal",
    "gap_outer_vertical",
    "gap_outer_top",
    "gap_outer_bottom",
    "gap_outer_left",
    "gap_outer_right",
    "blur_optimized",
    "blur",
    "tag_rule",
];

/// Ranges (WG3, WG4), logical pixels.
pub const BORDER_MAX: u32 = 20;
pub const RADIUS_MAX: u32 = 24;
pub const GAP_MAX: u32 = 100;

/// Settings → Appearance → Windows (M22). The default is Gimbal's config
/// (`desktop/mango/config.conf`).
#[derive(Debug, Clone, PartialEq)]
pub struct Windows {
    pub border: u32,
    pub radius: u32,
    /// No border or gaps with one window (`no_border_when_single`,
    /// `smart_gaps`).
    pub single_plain: bool,
    /// Between windows: across and down separately.
    pub inner_separate: bool,
    pub inner_h: u32,
    pub inner_v: u32,
    pub outer_mode: OuterMode,
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
    /// Show what's behind see-through windows (`blur_optimized=0`).
    pub see_behind: bool,
    /// Blur it (`blur=0` when off: clear glass).
    pub blur: bool,
    /// The default layout's Mango name.
    pub layout: String,
}

impl Default for Windows {
    fn default() -> Windows {
        Windows {
            border: 5,
            radius: 10,
            single_plain: false,
            inner_separate: false,
            inner_h: 5,
            inner_v: 5,
            outer_mode: OuterMode::Pairs,
            top: 2,
            bottom: 2,
            left: 10,
            right: 10,
            see_behind: false,
            blur: true,
            layout: GIMBAL_LAYOUT.into(),
        }
    }
}

/// Gimbal's layout (`tag_rule=…,layout_name:dwindle` in its config).
pub const GIMBAL_LAYOUT: &str = "dwindle";

impl Windows {
    fn from_values(values: &[(String, String)], marker: Option<&str>) -> Windows {
        let mut w = Windows::default();
        let num = |k: &str| -> Option<i64> {
            values
                .iter()
                .rev()
                .find(|(key, _)| key == k)
                .and_then(|(_, v)| v.parse::<i64>().ok())
        };
        let clamp = |v: i64, max: u32| v.clamp(0, i64::from(max)) as u32;
        if let Some(v) = num("border_px") {
            w.border = clamp(v, BORDER_MAX);
        }
        if let Some(v) = num("border_radius") {
            w.radius = clamp(v, RADIUS_MAX);
        }
        w.single_plain = num("no_border_when_single") == Some(1) && num("smart_gaps") == Some(1);
        if let Some(v) = num("gap_inner_horizontal") {
            w.inner_h = clamp(v, GAP_MAX);
        }
        if let Some(v) = num("gap_inner_vertical") {
            w.inner_v = clamp(v, GAP_MAX);
        }
        let h = num("gap_outer_horizontal")
            .map(|v| clamp(v, GAP_MAX))
            .unwrap_or(10);
        let v = num("gap_outer_vertical")
            .map(|x| clamp(x, GAP_MAX))
            .unwrap_or(2);
        let side = |k: &str, pair: u32| {
            num(k)
                .filter(|x| *x >= 0)
                .map(|x| clamp(x, GAP_MAX))
                .unwrap_or(pair)
        };
        let sides_set = [
            "gap_outer_top",
            "gap_outer_bottom",
            "gap_outer_left",
            "gap_outer_right",
        ]
        .iter()
        .any(|k| num(k).is_some_and(|x| x >= 0));
        w.top = side("gap_outer_top", v);
        w.bottom = side("gap_outer_bottom", v);
        w.left = side("gap_outer_left", h);
        w.right = side("gap_outer_right", h);
        let words: Vec<&str> = marker
            .map(|m| m.split_whitespace().collect())
            .unwrap_or_default();
        let said = |k: &str| {
            words
                .iter()
                .find_map(|w| w.strip_prefix(&format!("{k}=")[..]))
        };
        w.outer_mode = match said("outer") {
            Some("same") => OuterMode::Same,
            Some("pairs") => OuterMode::Pairs,
            Some("sides") => OuterMode::Sides,
            _ if sides_set => OuterMode::Sides,
            _ if h == v => OuterMode::Same,
            _ => OuterMode::Pairs,
        };
        w.inner_separate = match said("inner") {
            Some("separate") => true,
            Some("same") => false,
            _ => w.inner_h != w.inner_v,
        };
        w.see_behind = num("blur_optimized") == Some(0);
        w.blur = num("blur") != Some(0);
        if let Some((_, rule)) = values.iter().rev().find(|(k, _)| k == "tag_rule") {
            let parts: Vec<&str> = rule.split(',').map(str::trim).collect();
            if parts.contains(&"id:*")
                && let Some(name) = parts.iter().find_map(|p| p.strip_prefix("layout_name:"))
                && LAYOUTS.iter().any(|l| l.name == name)
            {
                w.layout = name.to_string();
            }
        }
        w
    }

    /// The outer gaps as Mango's pair (horizontal, vertical) and, for each
    /// side, the four values.
    fn outer_keys(&self) -> (u32, u32, Option<[u32; 4]>) {
        match self.outer_mode {
            OuterMode::Same => (self.top, self.top, None),
            OuterMode::Pairs => (self.left, self.top, None),
            OuterMode::Sides => (10, 2, Some([self.top, self.bottom, self.left, self.right])),
        }
    }

    /// The file's lines: only what differs from Gimbal's config, and the
    /// marker when anything does.
    pub fn lines(&self) -> String {
        let d = Windows::default();
        if *self == d {
            return String::new();
        }
        let mut out = format!(
            "{WINDOWS_MARKER} outer={} inner={}\n",
            self.outer_mode.word(),
            if self.inner_separate {
                "separate"
            } else {
                "same"
            }
        );
        let mut put = |k: &str, v: String| out.push_str(&format!("{k}={v}\n"));
        if self.border != d.border {
            put("border_px", self.border.to_string());
        }
        if self.radius != d.radius {
            put("border_radius", self.radius.to_string());
        }
        if self.single_plain {
            put("smart_gaps", "1".into());
            put("no_border_when_single", "1".into());
        }
        let (ih, iv) = if self.inner_separate {
            (self.inner_h, self.inner_v)
        } else {
            (self.inner_h, self.inner_h)
        };
        if ih != d.inner_h {
            put("gap_inner_horizontal", ih.to_string());
        }
        if iv != d.inner_v {
            put("gap_inner_vertical", iv.to_string());
        }
        let (h, v, sides) = self.outer_keys();
        if h != 10 {
            put("gap_outer_horizontal", h.to_string());
        }
        if v != 2 {
            put("gap_outer_vertical", v.to_string());
        }
        if let Some([t, b, l, r]) = sides {
            put("gap_outer_top", t.to_string());
            put("gap_outer_bottom", b.to_string());
            put("gap_outer_left", l.to_string());
            put("gap_outer_right", r.to_string());
        }
        if self.see_behind {
            put("blur_optimized", "0".into());
            if !self.blur {
                put("blur", "0".into());
            }
        }
        if self.layout != d.layout {
            put("tag_rule", format!("id:*,layout_name:{}", self.layout));
        }
        out
    }

    /// Changes how the outer gaps are chosen, keeping the first value (top,
    /// or left) when going to fewer.
    pub fn set_outer_mode(&mut self, mode: OuterMode) {
        match mode {
            OuterMode::Same => {
                self.bottom = self.top;
                self.left = self.top;
                self.right = self.top;
            }
            OuterMode::Pairs => {
                self.bottom = self.top;
                self.right = self.left;
            }
            OuterMode::Sides => {}
        }
        self.outer_mode = mode;
    }

    /// Changes whether the gaps between windows are set across and down
    /// separately.
    pub fn set_inner_separate(&mut self, separate: bool) {
        if !separate {
            self.inner_v = self.inner_h;
        }
        self.inner_separate = separate;
    }

    /// Whether the window look is Gimbal's (cursor aside).
    pub fn is_gimbal(&self) -> bool {
        *self == Windows::default()
    }
}

/// One of Mango's layouts, in words.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub name: &'static str,
    pub title: &'static str,
    pub words: &'static str,
    /// Shown behind "More layouts".
    pub more: bool,
}

/// Mango's layouts (`src/layout/arrange.c`), the main ones first.
pub const LAYOUTS: [Layout; 15] = [
    Layout {
        name: "dwindle",
        title: "Dwindle",
        words: "Each new window splits the space of the last one.",
        more: false,
    },
    Layout {
        name: "traditional",
        title: "Traditional",
        words: "Windows float where you put them; drag one to an edge to snap it.",
        more: false,
    },
    Layout {
        name: "tile",
        title: "Tile",
        words: "One big window on the left, the rest stacked on the right.",
        more: false,
    },
    Layout {
        name: "right_tile",
        title: "Right tile",
        words: "One big window on the right, the rest stacked on the left.",
        more: false,
    },
    Layout {
        name: "center_tile",
        title: "Center tile",
        words: "One big window in the middle, the rest on both sides.",
        more: false,
    },
    Layout {
        name: "scroller",
        title: "Scroller",
        words: "Windows side by side in a strip you scroll through.",
        more: false,
    },
    Layout {
        name: "grid",
        title: "Grid",
        words: "Windows in an even grid.",
        more: false,
    },
    Layout {
        name: "fair",
        title: "Fair",
        words: "Every window gets an equal share of the screen.",
        more: false,
    },
    Layout {
        name: "monocle",
        title: "Monocle",
        words: "One window at a time, filling the screen.",
        more: false,
    },
    Layout {
        name: "deck",
        title: "Deck",
        words: "One big window, the others stacked like cards beside it.",
        more: false,
    },
    Layout {
        name: "vertical_tile",
        title: "Vertical tile",
        words: "One big window on top, the rest side by side below.",
        more: true,
    },
    Layout {
        name: "vertical_scroller",
        title: "Vertical scroller",
        words: "Windows one above another in a strip you scroll through.",
        more: true,
    },
    Layout {
        name: "vertical_grid",
        title: "Vertical grid",
        words: "Windows in an even grid, filled top to bottom.",
        more: true,
    },
    Layout {
        name: "vertical_fair",
        title: "Vertical fair",
        words: "Every window gets an equal share, stacked top to bottom.",
        more: true,
    },
    Layout {
        name: "vertical_deck",
        title: "Vertical deck",
        words: "One big window on top, the others stacked like cards below.",
        more: true,
    },
];

/// A layout by its Mango name.
pub fn layout(name: &str) -> Option<&'static Layout> {
    LAYOUTS.iter().find(|l| l.name == name)
}

/// The notes in the Windows group.
pub const TOP_GAP_NOTE: &str = "The top gap is measured from below the bar.";
pub const SEE_BEHIND_NOTE: &str = "Uses more graphics power.";
pub const LAYOUT_NOTE: &str =
    "Every workspace switches to it now. You can still change one workspace from the bar.";

/// `~/.config/environment.d/gimbal-pointer.conf` for X11 apps (next login).
pub fn env_text(theme: &str) -> String {
    format!(
        "# Written by Gimbal Manager (Settings → Appearance): the pointer for apps\n# made for X11, from the next login.\nXCURSOR_THEME={theme}\n"
    )
}

/// One image from an Xcursor file: `pixels` are ARGB words, little-endian
/// (B, G, R, A bytes, premultiplied), as GDK's B8G8R8A8 premultiplied.
#[derive(Debug, Clone, PartialEq)]
pub struct CursorImage {
    pub size: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

const XCURSOR_IMAGE: u32 = 0xfffd_0002;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// The image whose nominal size is nearest `want` (the first frame of an
/// animated one). `None` for anything that isn't a sound Xcursor file.
pub fn xcursor_image(bytes: &[u8], want: u32) -> Option<CursorImage> {
    if bytes.get(0..4)? != b"Xcur" {
        return None;
    }
    let header = u32_at(bytes, 4)? as usize;
    let count = u32_at(bytes, 12)? as usize;
    if count > 1024 {
        return None;
    }
    let mut best: Option<(u32, usize)> = None;
    for i in 0..count {
        let at = header.checked_add(i.checked_mul(12)?)?;
        let (kind, size, pos) = (
            u32_at(bytes, at)?,
            u32_at(bytes, at + 4)?,
            u32_at(bytes, at + 8)?,
        );
        if kind != XCURSOR_IMAGE {
            continue;
        }
        let better = match best {
            None => true,
            Some((s, _)) => size.abs_diff(want) < s.abs_diff(want),
        };
        if better {
            best = Some((size, pos as usize));
        }
    }
    let (size, pos) = best?;
    if u32_at(bytes, pos + 4)? != XCURSOR_IMAGE {
        return None;
    }
    let (width, height) = (u32_at(bytes, pos + 16)?, u32_at(bytes, pos + 20)?);
    if width == 0 || height == 0 || width > 0x7fff || height > 0x7fff {
        return None;
    }
    let start = pos + 36;
    let len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    let pixels = bytes.get(start..start.checked_add(len)?)?.to_vec();
    Some(CursorImage {
        size,
        width,
        height,
        pixels,
    })
}

/// A pointer theme in words: Bibata's by its parts, others by their
/// index.theme Name (or folder name).
pub fn pointer_words(folder: &str, index_name: Option<&str>) -> String {
    if let Some(rest) = folder.strip_prefix("Bibata-") {
        let (rest, right) = match rest.strip_suffix("-Right") {
            Some(r) => (r, true),
            None => (rest, false),
        };
        let mut parts = rest.splitn(2, '-');
        let style = parts.next().unwrap_or_default();
        let color = match parts.next().unwrap_or_default() {
            "Ice" => "white",
            "Classic" => "black",
            "Amber" => "amber",
            other => other,
        };
        let mut s = format!("{style}, {color}");
        if right {
            s.push_str(", for the left hand");
        }
        return s;
    }
    index_name
        .filter(|n| !n.trim().is_empty())
        .unwrap_or(folder)
        .trim()
        .to_string()
}

/// What Noctalia says (D17: read only): `theme-mode-get`,
/// `color-scheme-get`, `wallpaper-get`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Noctalia {
    pub mode: String,
    pub colors: String,
    pub wallpaper: String,
}

/// The wallpaper's file name for its row, without a Nix store hash
/// ("/nix/store/sz7y…-gimbal-wallpaper.png" → "gimbal-wallpaper.png").
pub fn wallpaper_words(path: &str) -> String {
    let name = path.trim().rsplit('/').next().unwrap_or_default();
    if path.trim().starts_with("/nix/store/")
        && let Some((hash, rest)) = name.split_once('-')
        && hash.len() == 32
    {
        return rest.to_string();
    }
    name.to_string()
}

/// Noctalia's theme mode in words (`theme-mode-get`).
pub fn mode_words(mode: &str) -> String {
    match mode.trim() {
        "dark" => "Dark".into(),
        "light" => "Light".into(),
        "auto" => "Changes with the time of day".into(),
        "" => "Unknown".into(),
        other => other.to_string(),
    }
}

/// Noctalia's palette in words (`color-scheme-get`: "<source> <name>").
pub fn colors_words(answer: &str) -> String {
    let answer = answer.trim();
    let (source, name) = answer.split_once(' ').unwrap_or((answer, ""));
    let name = name.trim();
    match source {
        "wallpaper" => "From your wallpaper".into(),
        "builtin" if name.is_empty() => "Built in".into(),
        "builtin" => format!("Built in: {name}"),
        "community" if !name.is_empty() => name.to_string(),
        "custom" if !name.is_empty() => format!("Your own: {name}"),
        "" => "Unknown".into(),
        _ => answer.to_string(),
    }
}

/// The note under Fonts.
pub const FONTS_NOTE: &str = "Text size is in Accessibility.";

/// After adding fonts.
pub const NEW_FONTS_NOTE: &str = "Apps that are already open use new fonts when they start again.";

/// The note under Pointer.
pub const POINTER_NOTE: &str =
    "Size is in Accessibility. Apps made for X11 change at your next login.";

/// The note under Style.
pub const STYLE_NOTE: &str = "Set in Noctalia's settings.";

/// Whether a file name is a font the page adds.
pub fn is_font_file(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| FONT_EXTENSIONS.contains(&ext.to_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_names() {
        assert_eq!(
            split_font("Adwaita Sans 11"),
            ("Adwaita Sans".into(), Some(11.0))
        );
        assert_eq!(
            split_font("Noto Serif Bold Italic 10.5"),
            ("Noto Serif Bold Italic".into(), Some(10.5))
        );
        assert_eq!(split_font("Monospace"), ("Monospace".into(), None));
        assert_eq!(split_font("Inter 12px"), ("Inter".into(), Some(12.0)));
        assert_eq!(font_words("Adwaita Mono 11"), "Adwaita Mono, 11");
        assert_eq!(
            font_words("Liberation Serif 10.5"),
            "Liberation Serif, 10.5"
        );
        assert_eq!(font_words("Cantarell"), "Cantarell");
        assert!(Keys::default().gimbal_fonts());
        let k = Keys {
            font: "Liberation Sans 11".into(),
            ..Keys::default()
        };
        assert!(!k.gimbal_fonts());
    }

    #[test]
    fn buttons_both_ways() {
        let b = Buttons::parse("appmenu:minimize,maximize,close");
        assert!(b.minimize && b.maximize && !b.left);
        assert_eq!(b.extra_left, vec!["appmenu"]);
        assert_eq!(b.to_layout(), "appmenu:minimize,maximize,close");
        // GTK's built-in default.
        let b = Buttons::parse("appmenu:close");
        assert!(!b.minimize && !b.maximize && !b.left);
        assert_eq!(b.to_layout(), "appmenu:close");
        // On the left, then back.
        let mut b = Buttons::parse("appmenu:minimize,maximize,close");
        b.left = true;
        b.minimize = false;
        assert_eq!(b.to_layout(), "close,maximize,appmenu:");
        let back = Buttons::parse(&b.to_layout());
        assert!(back.left && back.maximize && !back.minimize);
        assert_eq!(back.extra_left, vec!["appmenu"]);
        let mut back = back;
        back.left = false;
        back.minimize = true;
        assert_eq!(back.to_layout(), "appmenu:minimize,maximize,close");
        // macOS style and unknown parts.
        let b = Buttons::parse("close,minimize,maximize:icon,menu");
        assert!(b.left && b.minimize && b.maximize);
        assert_eq!(b.extra_right, vec!["icon", "menu"]);
        assert_eq!(b.to_layout(), "close,minimize,maximize:icon,menu");
        // No colon at all is GTK's right side.
        assert!(!Buttons::parse("close").left);
    }

    #[test]
    fn windows_both_ways() {
        // Gimbal's look writes nothing.
        let f = MangoFile::parse("");
        assert!(f.windows.is_gimbal() && f.is_empty());
        assert_eq!(f.windows.outer_mode, OuterMode::Pairs);
        assert_eq!((f.windows.top, f.windows.left), (2, 10));
        // Each side on its own, with see-through clear and a layout.
        let mut w = Windows::default();
        w.set_outer_mode(OuterMode::Sides);
        w.top = 40;
        w.bottom = 0;
        w.right = 80;
        w.border = 0;
        w.see_behind = true;
        w.blur = false;
        w.layout = "traditional".into();
        let f = MangoFile {
            windows: w.clone(),
            other: vec!["foo=1".into()],
            cursor_theme: Some("X".into()),
        };
        let t = f.to_text();
        for line in [
            "# Gimbal Manager windows: outer=sides inner=same",
            "border_px=0",
            "gap_outer_top=40",
            "gap_outer_bottom=0",
            "gap_outer_left=10",
            "gap_outer_right=80",
            "blur_optimized=0",
            "blur=0",
            "tag_rule=id:*,layout_name:traditional",
            "foo=1",
            "cursor_theme=X",
        ] {
            assert!(t.lines().any(|l| l == line), "{line} in {t}");
        }
        assert!(!t.contains("border_radius") && !t.contains("gap_outer_horizontal"));
        let back = MangoFile::parse(&t);
        assert_eq!(back.windows, w);
        assert_eq!(back.other, vec!["foo=1"]);
        // The same on every side, from the top value.
        let mut w = Windows {
            top: 30,
            ..Default::default()
        };
        w.set_outer_mode(OuterMode::Same);
        assert_eq!((w.bottom, w.left, w.right), (30, 30, 30));
        let t = w.lines();
        assert!(t.contains("gap_outer_horizontal=30") && t.contains("gap_outer_vertical=30"));
        assert_eq!(MangoFile::parse(&t).windows.outer_mode, OuterMode::Same);
        // Two equal pairs stay pairs (the marker says so).
        let w = Windows {
            top: 10,
            bottom: 10,
            ..Default::default()
        };
        let t = w.lines();
        assert!(t.contains("outer=pairs"));
        assert_eq!(MangoFile::parse(&t).windows.outer_mode, OuterMode::Pairs);
        // Pairs from Sides keep top and left.
        let mut w = Windows::default();
        w.set_outer_mode(OuterMode::Sides);
        w.top = 7;
        w.bottom = 9;
        w.left = 3;
        w.right = 4;
        w.set_outer_mode(OuterMode::Pairs);
        assert_eq!((w.top, w.bottom, w.left, w.right), (7, 7, 3, 3));
        // Gaps between windows, across and down.
        let mut w = Windows::default();
        w.set_inner_separate(true);
        w.inner_h = 20;
        w.inner_v = 5;
        let t = w.lines();
        assert!(t.contains("gap_inner_horizontal=20") && !t.contains("gap_inner_vertical"));
        let back = MangoFile::parse(&t).windows;
        assert!(back.inner_separate && back.inner_h == 20 && back.inner_v == 5);
        let mut w = back;
        w.set_inner_separate(false);
        assert_eq!(w.inner_v, 20);
        // One window plain, and Gimbal's values written back out.
        let w = Windows {
            single_plain: true,
            ..Default::default()
        };
        let t = w.lines();
        assert!(t.contains("smart_gaps=1") && t.contains("no_border_when_single=1"));
        assert!(MangoFile::parse(&t).windows.single_plain);
        // Hand-written files without the marker; ranges; unknown layouts.
        let f = MangoFile::parse(
            "gap_outer_horizontal=15\ngap_outer_vertical=15\nborder_px=99\ntag_rule=id:*,layout_name:nope\n",
        );
        assert_eq!(f.windows.outer_mode, OuterMode::Same);
        assert_eq!(f.windows.border, BORDER_MAX);
        assert_eq!(f.windows.layout, "dwindle");
        let f = MangoFile::parse("gap_outer_top=30\n");
        assert_eq!(f.windows.outer_mode, OuterMode::Sides);
        assert_eq!((f.windows.top, f.windows.bottom), (30, 2));
        // A tag rule for one workspace is someone else's: kept as is.
        let f = MangoFile::parse("tag_rule=id:3,layout_name:grid\n");
        assert_eq!(f.windows.layout, "dwindle");
        assert!(f.to_text().contains("tag_rule=id:3,layout_name:grid"));
        assert!(LAYOUTS.iter().all(|l| layout(l.name).is_some()));
        assert_eq!(LAYOUTS.iter().filter(|l| !l.more).count(), 10);
    }

    #[test]
    fn mango_file_both_ways() {
        let f = MangoFile::parse("");
        assert!(f.is_empty());
        let f = MangoFile {
            cursor_theme: Some("Bibata-Original-Amber".into()),
            other: vec![],
            windows: Windows::default(),
        };
        let t = f.to_text();
        assert!(t.starts_with("# Written by Gimbal Manager (Settings → Appearance)"));
        assert!(t.ends_with("cursor_theme=Bibata-Original-Amber\n"));
        assert_eq!(MangoFile::parse(&t), f);
        // Someone else's line is kept.
        let f = MangoFile::parse("cursor_theme=X\n# mine\nfoo=1\n");
        assert_eq!(f.cursor_theme.as_deref(), Some("X"));
        assert_eq!(f.other, vec!["# mine", "foo=1"]);
        let mut g = f.clone();
        g.cursor_theme = None;
        assert!(!g.is_empty());
        assert!(g.to_text().contains("foo=1\n"));
        assert!(!g.to_text().contains("cursor_theme"));
        assert_eq!(
            env_text("Bibata-Modern-Classic").lines().last(),
            Some("XCURSOR_THEME=Bibata-Modern-Classic")
        );
    }

    #[test]
    fn xcursor_from_a_real_file() {
        let bytes = include_bytes!("../../../tests/fixtures/xcursor/bibata-modern-ice-left_ptr-24");
        let img = xcursor_image(bytes, 24).expect("an image");
        assert_eq!((img.size, img.width, img.height), (24, 24, 24));
        assert_eq!(img.pixels.len(), 24 * 24 * 4);
        // Some pixels are drawn (alpha), some are clear.
        let alphas: Vec<u8> = img.pixels.chunks(4).map(|p| p[3]).collect();
        assert!(alphas.contains(&255));
        assert!(alphas.contains(&0));
        // The nearest size when the wanted one isn't there.
        assert_eq!(xcursor_image(bytes, 96).unwrap().size, 24);
        // Broken files.
        assert!(xcursor_image(b"", 24).is_none());
        assert!(xcursor_image(b"Xcur", 24).is_none());
        assert!(xcursor_image(&bytes[..200], 24).is_none());
        let mut bad = bytes.to_vec();
        bad[0] = b'Y';
        assert!(xcursor_image(&bad, 24).is_none());
    }

    #[test]
    fn theme_and_noctalia_words() {
        assert_eq!(pointer_words("Bibata-Modern-Ice", None), "Modern, white");
        assert_eq!(
            pointer_words("Bibata-Original-Classic", None),
            "Original, black"
        );
        assert_eq!(
            pointer_words("Bibata-Modern-Amber-Right", None),
            "Modern, amber, for the left hand"
        );
        assert_eq!(
            pointer_words("DMZ-White", Some("DMZ (White)")),
            "DMZ (White)"
        );
        assert_eq!(pointer_words("Adwaita", Some(" ")), "Adwaita");
        assert_eq!(mode_words("dark\n"), "Dark");
        assert_eq!(mode_words("auto"), "Changes with the time of day");
        assert_eq!(colors_words("wallpaper m3-content"), "From your wallpaper");
        assert_eq!(colors_words("builtin Noctalia\n"), "Built in: Noctalia");
        assert_eq!(colors_words("community Oxocarbon"), "Oxocarbon");
        assert_eq!(colors_words("custom mine"), "Your own: mine");
        assert_eq!(colors_words(""), "Unknown");
        assert_eq!(
            wallpaper_words("/nix/store/sz7ypkfark0fbn82haifhs50s3lz6b3h-gimbal-wallpaper.png\n"),
            "gimbal-wallpaper.png"
        );
        assert_eq!(
            wallpaper_words("/home/kyle/Pictures/my-beach.jpg"),
            "my-beach.jpg"
        );
        assert_eq!(wallpaper_words(""), "");
        assert!(is_font_file("Inter.TTF") && is_font_file("a.otf") && !is_font_file("a.woff2"));
        assert!(!is_font_file("README"));
    }
}
