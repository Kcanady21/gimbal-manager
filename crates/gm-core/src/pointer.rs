// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Mouse & touchpad (gimbal-manager-prompts/M8-mouse-and-touchpad.md):
//! the touchpad's and the mouse's settings, each mouse's own speed, and the
//! devices Mango sees. Everything lives in `~/.config/mango/pointer.conf`
//! (MT2), written by Gimbal Manager and sourced last by Mango's config;
//! Mango re-applies pointer settings to connected devices when it reloads.
//! No files are touched here.

/// The touchpad: on, off, or off while a mouse is plugged in (Mango's
/// `trackpad_send_events_mode` 0, 1, 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TouchpadMode {
    #[default]
    On,
    Off,
    OffWithMouse,
}

impl TouchpadMode {
    pub const ALL: [TouchpadMode; 3] = [
        TouchpadMode::On,
        TouchpadMode::Off,
        TouchpadMode::OffWithMouse,
    ];

    pub fn words(self) -> &'static str {
        match self {
            TouchpadMode::On => "On",
            TouchpadMode::Off => "Off",
            TouchpadMode::OffWithMouse => "Off while a mouse is plugged in",
        }
    }

    fn value(self) -> u8 {
        match self {
            TouchpadMode::On => 0,
            TouchpadMode::Off => 1,
            TouchpadMode::OffWithMouse => 2,
        }
    }

    fn from_value(v: &str) -> TouchpadMode {
        match v {
            "1" => TouchpadMode::Off,
            "2" => TouchpadMode::OffWithMouse,
            _ => TouchpadMode::On,
        }
    }
}

/// Scrolling on the touchpad (`trackpad_scroll_method` 1, 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollWith {
    #[default]
    TwoFingers,
    Edge,
}

impl ScrollWith {
    pub const ALL: [ScrollWith; 2] = [ScrollWith::TwoFingers, ScrollWith::Edge];

    pub fn words(self) -> &'static str {
        match self {
            ScrollWith::TwoFingers => "Two fingers",
            ScrollWith::Edge => "The right edge",
        }
    }
}

/// Right-click on the touchpad (`trackpad_click_method`: 1 button areas,
/// Mango's default; 2 clickfinger).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightClick {
    #[default]
    Corner,
    TwoFingers,
}

impl RightClick {
    pub const ALL: [RightClick; 2] = [RightClick::Corner, RightClick::TwoFingers];

    pub fn words(self) -> &'static str {
        match self {
            RightClick::Corner => "Press the bottom-right corner",
            RightClick::TwoFingers => "Press with two fingers",
        }
    }
}

/// One mouse's own speed and acceleration (MT3), by Mango's device name.
#[derive(Debug, Clone, PartialEq)]
pub struct MouseRule {
    pub name: String,
    pub speed: f64,
    pub accel: bool,
}

/// The page's settings (MT1, MT3).
#[derive(Debug, Clone, PartialEq)]
pub struct PointerSettings {
    pub touchpad: TouchpadMode,
    /// −1 (slowest) to 1 (fastest); 0 is libinput's normal.
    pub tp_speed: f64,
    pub tap: bool,
    pub tap_drag: bool,
    pub drag_lock: bool,
    pub tp_natural: bool,
    pub tp_scroll: ScrollWith,
    /// Scroll speed, 0.2 to 3 (1 is normal).
    pub tp_scroll_speed: f64,
    pub right_click: RightClick,
    pub off_while_typing: bool,
    pub mouse_speed: f64,
    /// Adaptive acceleration (on) or flat (off).
    pub mouse_accel: bool,
    pub mouse_natural: bool,
    pub mouse_scroll_speed: f64,
    pub left_handed: bool,
    /// Linux's middle-click paste (the primary selection).
    pub middle_paste: bool,
    pub mice: Vec<MouseRule>,
}

impl Default for PointerSettings {
    /// Mango's defaults, as gimbal-nix sets them.
    fn default() -> Self {
        PointerSettings {
            touchpad: TouchpadMode::On,
            tp_speed: 0.0,
            tap: true,
            tap_drag: true,
            drag_lock: true,
            tp_natural: false,
            tp_scroll: ScrollWith::TwoFingers,
            tp_scroll_speed: 1.0,
            right_click: RightClick::Corner,
            off_while_typing: true,
            mouse_speed: 0.0,
            mouse_accel: true,
            mouse_natural: false,
            mouse_scroll_speed: 1.0,
            left_handed: false,
            middle_paste: true,
            mice: Vec::new(),
        }
    }
}

pub const CONF_NAME: &str = "pointer.conf";
pub const SPEED_RANGE: (f64, f64) = (-1.0, 1.0);
pub const SCROLL_RANGE: (f64, f64) = (0.2, 3.0);

const HEAD: &str =
    "# Written by Gimbal Manager (Settings → Mouse & touchpad). Mango reads it last.\n";

fn b(v: bool) -> u8 {
    u8::from(v)
}

/// Two decimals, as Mango reads them.
fn n(v: f64) -> String {
    format!("{:.2}", v)
}

impl PointerSettings {
    /// `pointer.conf`: every line, so it replaces what Mango's main config
    /// says (Mango keeps the last value).
    pub fn to_conf(&self) -> String {
        let mut s = String::from(HEAD);
        let mut line = |k: &str, v: String| {
            s.push_str(k);
            s.push('=');
            s.push_str(&v);
            s.push('\n');
        };
        line("disable_trackpad", "0".into());
        line(
            "trackpad_send_events_mode",
            self.touchpad.value().to_string(),
        );
        line("trackpad_accel_speed", n(self.tp_speed));
        line("tap_to_click", b(self.tap).to_string());
        line("tap_and_drag", b(self.tap_drag).to_string());
        line("drag_lock", b(self.drag_lock).to_string());
        line("trackpad_natural_scrolling", b(self.tp_natural).to_string());
        line(
            "trackpad_scroll_method",
            match self.tp_scroll {
                ScrollWith::TwoFingers => "1".into(),
                ScrollWith::Edge => "2".into(),
            },
        );
        line("trackpad_scroll_factor", n(self.tp_scroll_speed));
        line(
            "trackpad_click_method",
            match self.right_click {
                RightClick::Corner => "1".into(),
                RightClick::TwoFingers => "2".into(),
            },
        );
        line(
            "trackpad_disable_while_typing",
            b(self.off_while_typing).to_string(),
        );
        line("mouse_accel_speed", n(self.mouse_speed));
        line(
            "mouse_accel_profile",
            if self.mouse_accel {
                "2".into()
            } else {
                "1".into()
            },
        );
        line("mouse_natural_scrolling", b(self.mouse_natural).to_string());
        line("axis_scroll_factor", n(self.mouse_scroll_speed));
        line("mouse_left_handed", b(self.left_handed).to_string());
        line("trackpad_left_handed", b(self.left_handed).to_string());
        line("disable_middle_paste", b(!self.middle_paste).to_string());
        for m in &self.mice {
            line(
                "device_rule",
                format!(
                    "name:{},accel_profile:{},accel_speed:{}",
                    m.name,
                    if m.accel { 2 } else { 1 },
                    n(m.speed)
                ),
            );
        }
        s
    }

    /// Reads Mango config lines over these settings: Mango's main config
    /// first (what the system set), then `pointer.conf`. A mouse rule in the
    /// file replaces the earlier list.
    pub fn read_conf(&mut self, text: &str) {
        let mut mice: Option<Vec<MouseRule>> = None;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            let f = || v.parse::<f64>().ok();
            let on = v == "1";
            match k {
                "trackpad_send_events_mode" => self.touchpad = TouchpadMode::from_value(v),
                "disable_trackpad" if on => self.touchpad = TouchpadMode::Off,
                "trackpad_accel_speed" => self.tp_speed = f().unwrap_or(self.tp_speed),
                "tap_to_click" => self.tap = on,
                "tap_and_drag" => self.tap_drag = on,
                "drag_lock" => self.drag_lock = on,
                "trackpad_natural_scrolling" => self.tp_natural = on,
                "trackpad_scroll_method" => {
                    self.tp_scroll = if v == "2" {
                        ScrollWith::Edge
                    } else {
                        ScrollWith::TwoFingers
                    }
                }
                "trackpad_scroll_factor" => {
                    self.tp_scroll_speed = f().unwrap_or(self.tp_scroll_speed)
                }
                "trackpad_click_method" => {
                    self.right_click = if v == "2" {
                        RightClick::TwoFingers
                    } else {
                        RightClick::Corner
                    }
                }
                "trackpad_disable_while_typing" => self.off_while_typing = on,
                "mouse_accel_speed" => self.mouse_speed = f().unwrap_or(self.mouse_speed),
                "mouse_accel_profile" => self.mouse_accel = v != "1" && v != "0",
                "mouse_natural_scrolling" => self.mouse_natural = on,
                "axis_scroll_factor" => {
                    self.mouse_scroll_speed = f().unwrap_or(self.mouse_scroll_speed)
                }
                "mouse_left_handed" => self.left_handed = on,
                "disable_middle_paste" => self.middle_paste = !on,
                "device_rule" => {
                    if let Some(rule) = mouse_rule(v) {
                        mice.get_or_insert_with(Vec::new).push(rule);
                    }
                }
                _ => {}
            }
        }
        if let Some(m) = mice {
            self.mice = m;
        }
    }

    pub fn from_files(main_config: Option<&str>, own: Option<&str>) -> PointerSettings {
        let mut s = PointerSettings::default();
        if let Some(t) = main_config {
            s.read_conf(t);
        }
        if let Some(t) = own {
            s.read_conf(t);
        }
        s
    }

    pub fn rule(&self, name: &str) -> Option<&MouseRule> {
        self.mice.iter().find(|m| m.name == name)
    }
}

/// A `device_rule` value with a name and pointer speed or acceleration.
fn mouse_rule(v: &str) -> Option<MouseRule> {
    let mut name = None;
    let mut speed = 0.0;
    let mut accel = true;
    for part in v.split(',') {
        let (k, val) = part.split_once(':')?;
        match k.trim() {
            "name" => name = Some(val.trim().to_string()),
            "accel_speed" => speed = val.trim().parse().unwrap_or(0.0),
            "accel_profile" => accel = val.trim() == "2",
            _ => {}
        }
    }
    Some(MouseRule {
        name: name?,
        speed,
        accel,
    })
}

/// An input device as Mango lists it (`mmsg get all-devices`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub types: Vec<String>,
    pub vendor: u32,
    pub product: u32,
}

impl Device {
    pub fn is_touchpad(&self) -> bool {
        self.types
            .iter()
            .any(|t| t == "trackpad" || t == "touchpad")
    }
}

/// Mango's device list.
pub fn parse_devices(json: &str) -> Vec<Device> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    v.get("devices")
        .and_then(|d| d.as_array())
        .map(|a| {
            a.iter()
                .map(|d| Device {
                    name: d
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    types: d
                        .get("types")
                        .and_then(|x| x.as_array())
                        .map(|t| {
                            t.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                    vendor: d.get("vendor").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                    product: d.get("product").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The mice among the devices: pointers that aren't a touchpad's own twin
/// (a touchpad also lists a "Mouse" device), a keyboard's media keys
/// ("Consumer Control"), or a tablet. Each name once: a mouse can list
/// several devices under one name (seen in the build VM), and a rule
/// matches them all by name.
pub fn mice(devices: &[Device]) -> Vec<&Device> {
    let mut out: Vec<&Device> = Vec::new();
    for d in devices
        .iter()
        .filter(|d| d.types.iter().any(|t| t == "pointer") && !d.is_touchpad())
        .filter(|d| {
            !devices
                .iter()
                .any(|t| t.is_touchpad() && t.vendor == d.vendor && t.product == d.product)
        })
        .filter(|d| !d.name.contains("Consumer Control") && !d.name.contains("System Control"))
    {
        if !out.iter().any(|o| o.name == d.name) {
            out.push(d);
        }
    }
    out
}

/// A mouse's name in words: keyd's pointer said plainly.
pub fn mouse_words(name: &str) -> String {
    if name == "keyd virtual pointer" {
        "Mice that keyd handles (keyd virtual pointer)".into()
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The laptop's list (m8-logs/step0-laptop.log), shortened.
    const LAPTOP: &str = r#"{"devices":[{"name":"keyd virtual pointer","types":["pointer"],"vendor":4012,"product":6878},{"name":"keyd virtual keyboard","types":["keyboard"],"vendor":4012,"product":2782},{"name":"PIXA3854:00 093A:0274 Touchpad","types":["trackpad"],"vendor":2362,"product":628},{"name":"PIXA3854:00 093A:0274 Mouse","types":["pointer"],"vendor":2362,"product":628},{"name":"FRMW0004:00 32AC:0006 Consumer Control","types":["pointer","keyboard"],"vendor":12972,"product":6},{"name":"Logitech MX Master 3","types":["pointer"],"vendor":1133,"product":16514}]}"#;

    #[test]
    fn devices_and_mice() {
        let d = parse_devices(LAPTOP);
        assert_eq!(d.len(), 6);
        assert!(d.iter().any(Device::is_touchpad));
        let m: Vec<&str> = mice(&d).iter().map(|x| x.name.as_str()).collect();
        assert_eq!(m, vec!["keyd virtual pointer", "Logitech MX Master 3"]);
        assert!(mouse_words("keyd virtual pointer").contains("keyd"));
        assert!(parse_devices("not json").is_empty());
        // Two devices under one name (the build VM's mouse): listed once.
        let twice = r#"{"devices":[{"name":"VirtualPS/2 VMware VMMouse","types":["pointer"],"vendor":2,"product":19},{"name":"VirtualPS/2 VMware VMMouse","types":["pointer"],"vendor":2,"product":19}]}"#;
        assert_eq!(mice(&parse_devices(twice)).len(), 1);
    }

    #[test]
    fn the_file_both_ways() {
        let s = PointerSettings {
            touchpad: TouchpadMode::OffWithMouse,
            tp_speed: 0.25,
            tap: false,
            tp_natural: true,
            tp_scroll: ScrollWith::Edge,
            tp_scroll_speed: 1.5,
            right_click: RightClick::TwoFingers,
            off_while_typing: false,
            mouse_speed: -0.5,
            mouse_accel: false,
            mouse_scroll_speed: 2.0,
            left_handed: true,
            middle_paste: false,
            mice: vec![MouseRule {
                name: "Logitech MX Master 3".into(),
                speed: 0.3,
                accel: false,
            }],
            ..PointerSettings::default()
        };
        let conf = s.to_conf();
        for want in [
            "trackpad_send_events_mode=2\n",
            "trackpad_accel_speed=0.25\n",
            "tap_to_click=0\n",
            "trackpad_natural_scrolling=1\n",
            "trackpad_scroll_method=2\n",
            "trackpad_scroll_factor=1.50\n",
            "trackpad_click_method=2\n",
            "trackpad_disable_while_typing=0\n",
            "mouse_accel_speed=-0.50\n",
            "mouse_accel_profile=1\n",
            "axis_scroll_factor=2.00\n",
            "mouse_left_handed=1\n",
            "disable_middle_paste=1\n",
            "device_rule=name:Logitech MX Master 3,accel_profile:1,accel_speed:0.30\n",
        ] {
            assert!(conf.contains(want), "{want} in {conf}");
        }
        assert_eq!(PointerSettings::from_files(None, Some(&conf)), s);
    }

    #[test]
    fn the_main_config_then_the_page_file() {
        // gimbal-nix's generated values.
        let main = "disable_trackpad=0\ntap_to_click=1\ntap_and_drag=1\ndrag_lock=1\ntrackpad_natural_scrolling=0\ntrackpad_disable_while_typing=1\nmouse_natural_scrolling=0\n";
        let s = PointerSettings::from_files(Some(main), None);
        assert_eq!(s, PointerSettings::default());
        let s = PointerSettings::from_files(Some(main), Some("trackpad_natural_scrolling=1\n"));
        assert!(s.tp_natural);
        assert!(s.tap);
        // An old "disable_trackpad=1" reads as off.
        let s = PointerSettings::from_files(Some("disable_trackpad=1\n"), None);
        assert_eq!(s.touchpad, TouchpadMode::Off);
    }
}
