// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Keyboard (gimbal-manager-prompts/M6-keyboard.md): the layout
//! list, the page's settings, and the two files they live in (KB2):
//! - `keyboard.json` beside `configuration.nix`: the main layout, written by
//!   gimbald and read by gimbal-nix's `keyboard.nix` (the disk password at
//!   boot, the console, the login screen and the desktop);
//! - `~/.config/mango/keyboard.conf`: everything else, written by Gimbal
//!   Manager as the user and sourced last by Mango's config, which reloads
//!   at once.
//!
//! No files are touched here.

use serde::{Deserialize, Serialize};

/// One layout, as xkeyboard-config names it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Layout {
    pub layout: String,
    pub variant: String,
    /// "English (Workman)".
    pub description: String,
}

/// Every layout and variant in xkeyboard-config's `evdev.lst`, sorted by
/// name so a variant sits next to its language. (From Gimbal Installer's
/// `gi-core/src/lists.rs`, the same list its Keyboard page shows, KB8.)
pub fn parse_evdev(evdev_lst: &str) -> Vec<Layout> {
    let mut out = Vec::new();
    let mut section = "";
    for line in evdev_lst.lines() {
        if let Some(name) = line.strip_prefix("! ") {
            section = name.trim();
            continue;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (name, rest) = match line.split_once(char::is_whitespace) {
            Some((n, r)) => (n, r.trim()),
            None => continue,
        };
        match section {
            "layout" => out.push(Layout {
                layout: name.into(),
                variant: String::new(),
                description: rest.into(),
            }),
            "variant" => {
                if let Some((layout, description)) = rest.split_once(": ") {
                    out.push(Layout {
                        layout: layout.into(),
                        variant: name.into(),
                        description: description.into(),
                    });
                }
            }
            _ => {}
        }
    }
    out.sort_by_key(|l| l.description.to_lowercase());
    out.dedup();
    out
}

/// Where `evdev.lst` usually is.
pub const EVDEV_PATHS: [&str; 2] = [
    "/run/current-system/sw/share/X11/xkb/rules/evdev.lst",
    "/usr/share/X11/xkb/rules/evdev.lst",
];

/// A layout's name in words, from the list (else its codes).
pub fn describe(list: &[Layout], layout: &str, variant: &str) -> String {
    list.iter()
        .find(|l| l.layout == layout && l.variant == variant)
        .map(|l| l.description.clone())
        .unwrap_or_else(|| {
            if variant.is_empty() {
                layout.to_string()
            } else {
                format!("{layout} ({variant})")
            }
        })
}

/// Whether a layout and variant are in the list (gimbald's check, KB4).
pub fn known(list: &[Layout], layout: &str, variant: &str) -> bool {
    list.iter()
        .any(|l| l.layout == layout && l.variant == variant)
}

/// A search: every word must appear in the name or the codes.
pub fn search<'a>(list: &'a [Layout], text: &str) -> Vec<&'a Layout> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    list.iter()
        .filter(|l| {
            let hay = format!("{} {} {}", l.description, l.layout, l.variant).to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect()
}

/// The key that switches layouts (KB1). Super+Space opens Noctalia's
/// launcher and XKB's Alt+Shift and Ctrl+Shift switches fire inside other
/// shortcuts, so the default is a Mango shortcut on a free combination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SwitchKey {
    #[default]
    SuperAltSpace,
    CtrlAltSpace,
    SuperCtrlSpace,
    /// XKB's own: Caps Lock alone switches.
    CapsLock,
    None,
}

impl SwitchKey {
    pub const ALL: [SwitchKey; 5] = [
        SwitchKey::SuperAltSpace,
        SwitchKey::CtrlAltSpace,
        SwitchKey::SuperCtrlSpace,
        SwitchKey::CapsLock,
        SwitchKey::None,
    ];

    pub fn words(self) -> &'static str {
        match self {
            SwitchKey::SuperAltSpace => "Super+Alt+Space",
            SwitchKey::CtrlAltSpace => "Ctrl+Alt+Space",
            SwitchKey::SuperCtrlSpace => "Super+Ctrl+Space",
            SwitchKey::CapsLock => "Caps Lock",
            SwitchKey::None => "No shortcut",
        }
    }

    /// Mango's bind line (the Space combinations).
    fn bind(self) -> Option<&'static str> {
        match self {
            SwitchKey::SuperAltSpace => Some("bind=SUPER+ALT,space,switch_keyboard_layout"),
            SwitchKey::CtrlAltSpace => Some("bind=CTRL+ALT,space,switch_keyboard_layout"),
            SwitchKey::SuperCtrlSpace => Some("bind=SUPER+CTRL,space,switch_keyboard_layout"),
            _ => None,
        }
    }
}

/// What Caps Lock does (KB1, KB6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CapsLock {
    #[default]
    CapsLock,
    Ctrl,
    Escape,
    Backspace,
    Nothing,
}

impl CapsLock {
    pub const ALL: [CapsLock; 5] = [
        CapsLock::CapsLock,
        CapsLock::Ctrl,
        CapsLock::Escape,
        CapsLock::Backspace,
        CapsLock::Nothing,
    ];

    pub fn words(self) -> &'static str {
        match self {
            CapsLock::CapsLock => "Caps Lock",
            CapsLock::Ctrl => "An extra Ctrl",
            CapsLock::Escape => "Escape",
            CapsLock::Backspace => "Backspace",
            CapsLock::Nothing => "Nothing",
        }
    }

    fn option(self) -> Option<&'static str> {
        match self {
            CapsLock::CapsLock => None,
            CapsLock::Ctrl => Some("ctrl:nocaps"),
            CapsLock::Escape => Some("caps:escape"),
            CapsLock::Backspace => Some("caps:backspace"),
            CapsLock::Nothing => Some("caps:none"),
        }
    }
}

/// The Compose key (KB1, KB6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compose {
    #[default]
    Off,
    RightAlt,
    Menu,
    RightCtrl,
}

impl Compose {
    pub const ALL: [Compose; 4] = [
        Compose::Off,
        Compose::RightAlt,
        Compose::Menu,
        Compose::RightCtrl,
    ];

    pub fn words(self) -> &'static str {
        match self {
            Compose::Off => "Off",
            Compose::RightAlt => "Right Alt",
            Compose::Menu => "Menu",
            Compose::RightCtrl => "Right Ctrl",
        }
    }

    fn option(self) -> Option<&'static str> {
        match self {
            Compose::Off => None,
            Compose::RightAlt => Some("compose:ralt"),
            Compose::Menu => Some("compose:menu"),
            Compose::RightCtrl => Some("compose:rctrl"),
        }
    }
}

/// Mango's defaults (gimbal-nix's config.conf).
pub const DEFAULT_DELAY: u32 = 600;
pub const DEFAULT_RATE: u32 = 25;
/// The sliders' ends (KB5).
pub const DELAY_RANGE: (u32, u32) = (150, 1000);
pub const RATE_RANGE: (u32, u32) = (10, 60);

/// The page's settings (KB1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyboardSettings {
    /// In order; the first is the main layout.
    pub layouts: Vec<(String, String)>,
    pub switch: SwitchKey,
    pub repeat: bool,
    pub delay: u32,
    pub rate: u32,
    pub caps: CapsLock,
    pub compose: Compose,
    pub numlock: bool,
}

impl Default for KeyboardSettings {
    fn default() -> Self {
        KeyboardSettings {
            layouts: vec![("us".into(), String::new())],
            switch: SwitchKey::default(),
            repeat: true,
            delay: DEFAULT_DELAY,
            rate: DEFAULT_RATE,
            caps: CapsLock::default(),
            compose: Compose::default(),
            numlock: false,
        }
    }
}

/// `keyboard.conf`'s name, beside Mango's config.
pub const CONF_NAME: &str = "keyboard.conf";

const CONF_HEAD: &str = "# Written by Gimbal Manager (Settings → Keyboard). Mango reads it last.\n";

impl KeyboardSettings {
    /// The main layout (the first).
    pub fn main(&self) -> (String, String) {
        self.layouts
            .first()
            .cloned()
            .unwrap_or_else(|| ("us".into(), String::new()))
    }

    /// Caps Lock can't both switch layouts and do something else (KB6).
    pub fn caps_conflict(&self) -> bool {
        self.layouts.len() > 1
            && self.switch == SwitchKey::CapsLock
            && self.caps != CapsLock::CapsLock
    }

    /// XKB options, in a fixed order.
    pub fn options(&self) -> Vec<&'static str> {
        let mut o = Vec::new();
        if self.layouts.len() > 1 && self.switch == SwitchKey::CapsLock {
            o.push("grp:caps_toggle");
        } else if let Some(c) = self.caps.option() {
            o.push(c);
        }
        if let Some(c) = self.compose.option() {
            o.push(c);
        }
        o
    }

    /// `keyboard.conf`'s text. Every line is written, so it replaces what
    /// Mango's main config says (Mango keeps the last value). Mango refuses
    /// an empty value but strips quotes after that check, so an empty one
    /// is written `""` (found in the build VM: a variant set by the main
    /// config couldn't be cleared otherwise).
    pub fn to_conf(&self) -> String {
        let quoted = |v: String| if v.is_empty() { "\"\"".to_string() } else { v };
        let layouts: Vec<&str> = self.layouts.iter().map(|(l, _)| l.as_str()).collect();
        let variants: Vec<&str> = self.layouts.iter().map(|(_, v)| v.as_str()).collect();
        let mut s = String::from(CONF_HEAD);
        s.push_str(&format!("xkb_rules_layout={}\n", layouts.join(",")));
        s.push_str(&format!(
            "xkb_rules_variant={}\n",
            quoted(variants.join(","))
        ));
        s.push_str(&format!(
            "xkb_rules_options={}\n",
            quoted(self.options().join(","))
        ));
        let rate = if self.repeat { self.rate } else { 0 };
        s.push_str(&format!("repeat_rate={rate}\n"));
        s.push_str(&format!("repeat_delay={}\n", self.delay));
        s.push_str(&format!("numlock_on={}\n", u8::from(self.numlock)));
        if self.layouts.len() > 1
            && let Some(b) = self.switch.bind()
        {
            s.push_str(b);
            s.push('\n');
        }
        s
    }

    /// Reads Mango config lines over these settings: first Mango's main
    /// config (what the system set), then `keyboard.conf` (the page's).
    /// Unknown lines are ignored.
    pub fn read_conf(&mut self, text: &str) {
        let mut layouts: Option<Vec<String>> = None;
        let mut variants: Option<Vec<String>> = None;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim().trim_matches('"'));
            match k {
                "xkb_rules_layout" => {
                    layouts = Some(v.split(',').map(|x| x.trim().to_string()).collect());
                }
                "xkb_rules_variant" => {
                    variants = Some(v.split(',').map(|x| x.trim().to_string()).collect());
                }
                "xkb_rules_options" => {
                    let opts: Vec<&str> = v.split(',').map(str::trim).collect();
                    self.caps = CapsLock::ALL
                        .into_iter()
                        .find(|c| c.option().is_some_and(|o| opts.contains(&o)))
                        .unwrap_or_default();
                    self.compose = Compose::ALL
                        .into_iter()
                        .find(|c| c.option().is_some_and(|o| opts.contains(&o)))
                        .unwrap_or_default();
                    if opts.contains(&"grp:caps_toggle") {
                        self.switch = SwitchKey::CapsLock;
                    }
                }
                "repeat_rate" => {
                    if let Ok(r) = v.parse::<u32>() {
                        self.repeat = r > 0;
                        if r > 0 {
                            self.rate = r;
                        }
                    }
                }
                "repeat_delay" => {
                    if let Ok(d) = v.parse() {
                        self.delay = d;
                    }
                }
                "numlock_on" => self.numlock = v == "1",
                "bind" if v.ends_with("switch_keyboard_layout") => {
                    let combo = v.split(',').next().unwrap_or("").to_uppercase();
                    self.switch = match combo.as_str() {
                        "SUPER+ALT" | "ALT+SUPER" => SwitchKey::SuperAltSpace,
                        "CTRL+ALT" | "ALT+CTRL" => SwitchKey::CtrlAltSpace,
                        "SUPER+CTRL" | "CTRL+SUPER" => SwitchKey::SuperCtrlSpace,
                        _ => self.switch,
                    };
                }
                _ => {}
            }
        }
        if let Some(ls) = layouts.filter(|l| l.iter().any(|x| !x.is_empty())) {
            let vs = variants.unwrap_or_default();
            self.layouts = ls
                .into_iter()
                .enumerate()
                .filter(|(_, l)| !l.is_empty())
                .map(|(i, l)| (l, vs.get(i).cloned().unwrap_or_default()))
                .collect();
        } else if let Some(vs) = variants
            && let Some(first) = self.layouts.first_mut()
        {
            first.1 = vs.first().cloned().unwrap_or_default();
        }
    }

    /// With one layout, a remembered switch key stays but isn't written.
    pub fn from_files(main_config: Option<&str>, own: Option<&str>) -> KeyboardSettings {
        let mut s = KeyboardSettings::default();
        if let Some(t) = main_config {
            s.read_conf(t);
        }
        if let Some(t) = own {
            s.read_conf(t);
        }
        s
    }
}

/// `keyboard.json` (KB2, KB3): the main layout, beside `configuration.nix`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyboardFile {
    pub version: u32,
    pub layout: String,
    #[serde(default)]
    pub variant: String,
}

pub const FILE_NAME: &str = "keyboard.json";

impl KeyboardFile {
    pub fn new(layout: &str, variant: &str) -> KeyboardFile {
        KeyboardFile {
            version: 1,
            layout: layout.into(),
            variant: variant.into(),
        }
    }

    pub fn parse(text: &str) -> Result<KeyboardFile, String> {
        let f: KeyboardFile =
            serde_json::from_str(text).map_err(|e| format!("keyboard.json: {e}"))?;
        if f.version != 1 {
            return Err(format!("keyboard.json: version {} isn't known", f.version));
        }
        Ok(f)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }
}

/// A layout or variant name as XKB allows it (gimbald checks this before
/// the list, as gimbal-install does).
pub fn valid_name(name: &str) -> bool {
    name.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_+-".contains(c))
}

/// A short layout list for the tests of gm-core, gimbald and the page.
#[doc(hidden)]
pub mod testing {
    pub const EVDEV: &str = "! model\n  pc105           Generic 105-key PC\n\n! layout\n  us              English (US)\n  gb              English (UK)\n  de              German\n\n! variant\n  workman         us: English (Workman)\n  nodeadkeys      de: German (no dead keys)\n\n! option\n  grp             Switching\n";
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVDEV: &str = "! model\n  pc105           Generic 105-key PC\n\n! layout\n  us              English (US)\n  gb              English (UK)\n  de              German\n\n! variant\n  workman         us: English (Workman)\n  nodeadkeys      de: German (no dead keys)\n\n! option\n  grp             Switching\n";

    #[test]
    fn the_list_and_its_search() {
        let l = parse_evdev(EVDEV);
        let names: Vec<&str> = l.iter().map(|x| x.description.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "English (UK)",
                "English (US)",
                "English (Workman)",
                "German",
                "German (no dead keys)"
            ]
        );
        assert!(known(&l, "us", "workman"));
        assert!(!known(&l, "us", "dvorak"));
        assert_eq!(describe(&l, "us", "workman"), "English (Workman)");
        assert_eq!(describe(&l, "fr", ""), "fr");
        let found: Vec<&str> = search(&l, "german dead")
            .iter()
            .map(|x| x.description.as_str())
            .collect();
        assert_eq!(found, vec!["German (no dead keys)"]);
        assert_eq!(search(&l, "workman").len(), 1);
    }

    #[test]
    fn one_layout_to_conf_and_back() {
        let s = KeyboardSettings {
            layouts: vec![("us".into(), "workman".into())],
            ..KeyboardSettings::default()
        };
        let conf = s.to_conf();
        assert!(conf.contains("xkb_rules_layout=us\n"));
        assert!(conf.contains("xkb_rules_variant=workman\n"));
        assert!(conf.contains("xkb_rules_options=\"\"\n"));
        assert!(conf.contains("repeat_rate=25\nrepeat_delay=600\nnumlock_on=0\n"));
        assert!(
            !conf.contains("switch_keyboard_layout"),
            "one layout: no shortcut"
        );
        assert_eq!(KeyboardSettings::from_files(None, Some(&conf)), s);
    }

    #[test]
    fn several_layouts_options_and_repeat_off() {
        let s = KeyboardSettings {
            layouts: vec![
                ("us".into(), "workman".into()),
                ("de".into(), String::new()),
            ],
            switch: SwitchKey::CtrlAltSpace,
            repeat: false,
            delay: 300,
            caps: CapsLock::Escape,
            compose: Compose::RightAlt,
            numlock: true,
            ..KeyboardSettings::default()
        };
        let conf = s.to_conf();
        assert!(conf.contains("xkb_rules_layout=us,de\n"));
        assert!(conf.contains("xkb_rules_variant=workman,\n"));
        assert!(conf.contains("xkb_rules_options=caps:escape,compose:ralt\n"));
        assert!(conf.contains("repeat_rate=0\nrepeat_delay=300\nnumlock_on=1\n"));
        assert!(conf.contains("bind=CTRL+ALT,space,switch_keyboard_layout\n"));
        let back = KeyboardSettings::from_files(None, Some(&conf));
        assert_eq!(back.layouts, s.layouts);
        assert_eq!(back.switch, SwitchKey::CtrlAltSpace);
        assert!(!back.repeat);
        assert_eq!(back.caps, CapsLock::Escape);
        assert_eq!(back.compose, Compose::RightAlt);
        assert!(back.numlock);
    }

    #[test]
    fn caps_lock_switching_and_remapping_exclude_each_other() {
        let mut s = KeyboardSettings {
            layouts: vec![("us".into(), String::new()), ("de".into(), String::new())],
            switch: SwitchKey::CapsLock,
            ..KeyboardSettings::default()
        };
        assert_eq!(s.options(), vec!["grp:caps_toggle"]);
        assert!(!s.caps_conflict());
        s.caps = CapsLock::Ctrl;
        assert!(s.caps_conflict());
        assert_eq!(s.options(), vec!["grp:caps_toggle"], "switching wins");
        let back = KeyboardSettings::from_files(None, Some(&s.to_conf()));
        assert_eq!(back.switch, SwitchKey::CapsLock);
    }

    #[test]
    fn the_main_config_then_the_page_file() {
        // gimbal-nix's generated config.conf: the system's layout and the
        // stock repeat; no keyboard.conf yet.
        let main = "repeat_rate=25\nrepeat_delay=600\nxkb_rules_model=pc105\nxkb_rules_layout=us\nxkb_rules_variant=workman\n";
        let s = KeyboardSettings::from_files(Some(main), None);
        assert_eq!(s.layouts, vec![("us".to_string(), "workman".to_string())]);
        assert_eq!(s.delay, 600);
        // keyboard.conf wins.
        let own = "xkb_rules_layout=de\nxkb_rules_variant=\nrepeat_delay=400\n";
        let s = KeyboardSettings::from_files(Some(main), Some(own));
        assert_eq!(s.layouts, vec![("de".to_string(), String::new())]);
        assert_eq!(s.delay, 400);
        assert_eq!(s.main(), ("de".to_string(), String::new()));
    }

    #[test]
    fn keyboard_json() {
        let f = KeyboardFile::new("us", "workman");
        let back = KeyboardFile::parse(&f.to_json()).unwrap();
        assert_eq!(back, f);
        assert!(KeyboardFile::parse("{\"version\":2,\"layout\":\"us\"}").is_err());
        assert_eq!(
            KeyboardFile::parse("{\"version\":1,\"layout\":\"de\"}")
                .unwrap()
                .variant,
            ""
        );
        assert!(valid_name("us"));
        assert!(valid_name("workman-intl"));
        assert!(!valid_name("us;rm"));
        assert!(!valid_name("US"));
    }
}
