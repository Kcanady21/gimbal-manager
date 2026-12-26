// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Keyboard → Keyboard shortcuts (gimbal-manager-prompts/
//! M6b-keyboard-shortcuts.md): every Mango binding in plain words, the
//! actions that have no key yet, and the user's changes.
//!
//! Mango uses the first binding that matches and can't unbind one, so a file
//! sourced later can't change a default (SK4). gimbal-nix keeps its defaults
//! in `default-shortcuts.conf`; Mango's config sources
//! `~/.config/mango/shortcuts.conf`, which Gimbal Manager writes as the
//! defaults with the user's changes (kept apart in
//! `~/.config/gimbal/shortcuts.json`), so new defaults from an update arrive
//! and the changes stay.

use serde::{Deserialize, Serialize};

/// The groups on the page, in order (SK1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Apps,
    Windows,
    Workspaces,
    Layout,
    Monitors,
    Sound,
    System,
    Screenshots,
    Gimbal,
    Custom,
    /// Mouse buttons, the scroll wheel and touchpad gestures: listed only
    /// (SK6).
    Mouse,
}

impl Group {
    pub const ALL: [Group; 11] = [
        Group::Apps,
        Group::Windows,
        Group::Workspaces,
        Group::Layout,
        Group::Monitors,
        Group::Sound,
        Group::System,
        Group::Screenshots,
        Group::Gimbal,
        Group::Custom,
        Group::Mouse,
    ];

    pub fn words(self) -> &'static str {
        match self {
            Group::Apps => "Apps and the launcher",
            Group::Windows => "Windows",
            Group::Workspaces => "Workspaces",
            Group::Layout => "Window layout",
            Group::Monitors => "Monitors",
            Group::Sound => "Sound, media and brightness",
            Group::System => "System",
            Group::Screenshots => "Screenshots",
            Group::Gimbal => "Gimbal",
            Group::Custom => "Your own",
            Group::Mouse => "Mouse, scroll wheel and touchpad",
        }
    }
}

/// A modifier key, in Mango's order of display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mod {
    Super,
    Ctrl,
    Alt,
    Shift,
}

impl Mod {
    fn parse(s: &str) -> Option<Mod> {
        match s.trim().to_ascii_uppercase().as_str() {
            "SUPER" | "LOGO" | "WIN" => Some(Mod::Super),
            "CTRL" | "CONTROL" => Some(Mod::Ctrl),
            "ALT" => Some(Mod::Alt),
            "SHIFT" => Some(Mod::Shift),
            _ => None,
        }
    }

    pub fn mango(self) -> &'static str {
        match self {
            Mod::Super => "SUPER",
            Mod::Ctrl => "CTRL",
            Mod::Alt => "ALT",
            Mod::Shift => "SHIFT",
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Mod::Super => "Super",
            Mod::Ctrl => "Ctrl",
            Mod::Alt => "Alt",
            Mod::Shift => "Shift",
        }
    }
}

/// A key combination as Mango writes it (`SUPER+SHIFT,Up`).
#[derive(Debug, Clone, Eq, Serialize, Deserialize)]
pub struct Combo {
    pub mods: Vec<Mod>,
    /// The key's name (an XKB keysym name, or a mouse button).
    pub key: String,
}

impl Serialize for Mod {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.mango())
    }
}

impl<'de> Deserialize<'de> for Mod {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Mod::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown key {s}")))
    }
}

impl PartialEq for Combo {
    /// Mango matches keys case-insensitively, and modifiers as a set.
    fn eq(&self, other: &Combo) -> bool {
        let mut a = self.mods.clone();
        let mut b = other.mods.clone();
        a.sort();
        a.dedup();
        b.sort();
        b.dedup();
        a == b && self.key.eq_ignore_ascii_case(&other.key)
    }
}

impl Combo {
    pub fn new(mods: &[Mod], key: &str) -> Combo {
        let mut m = mods.to_vec();
        m.sort();
        m.dedup();
        Combo {
            mods: m,
            key: key.to_string(),
        }
    }

    /// From Mango's two fields: `SUPER+SHIFT` (or `NONE`) and the key.
    pub fn parse(mods: &str, key: &str) -> Option<Combo> {
        let mut m = Vec::new();
        for part in mods.split('+') {
            let p = part.trim();
            if p.is_empty() || p.eq_ignore_ascii_case("none") {
                continue;
            }
            m.push(Mod::parse(p)?);
        }
        let key = key.trim();
        if key.is_empty() {
            return None;
        }
        Some(Combo::new(&m, key))
    }

    /// Mango's text: `SUPER+SHIFT,Up`, `NONE,Print`.
    pub fn mango(&self) -> String {
        let mods = if self.mods.is_empty() {
            "NONE".to_string()
        } else {
            self.mods
                .iter()
                .map(|m| m.mango())
                .collect::<Vec<_>>()
                .join("+")
        };
        format!("{mods},{}", self.key)
    }

    /// The keys as key caps: `["Super", "Shift", "↑"]`.
    pub fn caps(&self) -> Vec<String> {
        if self.key == "XF86Tools" && self.mods.is_empty() {
            return vec!["Tap Super".into()];
        }
        let mut v: Vec<String> = self.mods.iter().map(|m| m.words().to_string()).collect();
        v.push(key_words(&self.key));
        v
    }

    /// "Super+Shift+↑".
    pub fn words(&self) -> String {
        self.caps().join("+")
    }
}

/// A key's name in words.
pub fn key_words(key: &str) -> String {
    let named = match key {
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        "Return" => "Enter",
        "space" => "Space",
        "Tab" => "Tab",
        "Print" => "Print Screen",
        "backslash" => "\\",
        "slash" => "/",
        "question" => "?",
        "comma" => ",",
        "period" => ".",
        "minus" => "-",
        "equal" => "=",
        "grave" => "`",
        "Escape" => "Esc",
        "BackSpace" => "Backspace",
        "Delete" => "Delete",
        "XF86Tools" => "F13",
        "XF86Launch5" => "Extra mouse button (F14)",
        "XF86MonBrightnessUp" => "Brightness Up key",
        "XF86MonBrightnessDown" => "Brightness Down key",
        "XF86AudioRaiseVolume" => "Volume Up key",
        "XF86AudioLowerVolume" => "Volume Down key",
        "XF86AudioMute" => "Mute key",
        "XF86AudioMicMute" => "Microphone Mute key",
        "XF86AudioPlay" => "Play key",
        "XF86AudioNext" => "Next Track key",
        "XF86AudioPrev" => "Previous Track key",
        "btn_left" => "Left mouse button",
        "btn_right" => "Right mouse button",
        "btn_middle" => "Middle mouse button",
        "UP" => "Scroll up",
        "DOWN" => "Scroll down",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_string();
    }
    if key.chars().count() == 1 {
        return key.to_uppercase();
    }
    key.to_string()
}

/// What a binding line is: `bind` (with Mango's flags, like `bindr`),
/// `mousebind`, `axisbind`, `gesturebind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: String,
    pub combo: Combo,
    /// The action and its arguments as Mango writes them, trailing empty
    /// ones dropped: `killclient`, `view,1,0`, `spawn,noctalia msg …`.
    pub action: String,
}

impl Line {
    /// Keyboard bindings can be changed; the others are listed only.
    pub fn is_key(&self) -> bool {
        self.kind.starts_with("bind")
    }

    pub fn parse(line: &str) -> Option<Line> {
        let line = line.trim();
        if line.starts_with('#') {
            return None;
        }
        let (kind, value) = line.split_once('=')?;
        let kind = kind.trim();
        let known = kind.starts_with("bind")
            || kind == "mousebind"
            || kind == "axisbind"
            || kind == "gesturebind";
        if !known {
            return None;
        }
        if kind == "gesturebind" {
            // gesturebind=MODS,direction,fingers,action,args
            let parts: Vec<&str> = value.splitn(4, ',').collect();
            if parts.len() < 4 {
                return None;
            }
            let combo = Combo::parse(
                parts[0],
                &format!("{} {}", parts[2].trim(), parts[1].trim()),
            )?;
            return Some(Line {
                kind: kind.into(),
                combo,
                action: action_text(parts[3]),
            });
        }
        let parts: Vec<&str> = value.splitn(3, ',').collect();
        if parts.len() < 3 {
            return None;
        }
        Some(Line {
            kind: kind.into(),
            combo: Combo::parse(parts[0], parts[1])?,
            action: action_text(parts[2]),
        })
    }

    pub fn to_conf(&self) -> String {
        if self.kind == "gesturebind" {
            let (fingers, dir) = self.combo.key.split_once(' ').unwrap_or(("3", ""));
            let mods = Combo::new(&self.combo.mods, "x").mango();
            let mods = mods.trim_end_matches(",x");
            return format!("gesturebind={mods},{dir},{fingers},{}", self.action);
        }
        format!("{}={},{}", self.kind, self.combo.mango(), self.action)
    }
}

/// `killclient,` → `killclient`; `view,1,0` stays; spaces around commas go.
fn action_text(s: &str) -> String {
    // A spawn's command may hold commas and spaces: kept whole.
    if let Some((first, cmd)) = s.split_once(',')
        && first.trim().starts_with("spawn")
    {
        return format!("{},{}", first.trim(), cmd.trim());
    }
    let mut parts: Vec<String> = s.split(',').map(|p| p.trim().to_string()).collect();
    while parts.len() > 1 && parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    parts.join(",")
}

/// One known action: what it does, its group, and whether the system relies
/// on its key (SK3).
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub action: &'static str,
    pub words: &'static str,
    pub group: Group,
    pub important: bool,
}

const fn e(action: &'static str, words: &'static str, group: Group) -> Entry {
    Entry {
        action,
        words,
        group,
        important: false,
    }
}

const fn important(action: &'static str, words: &'static str, group: Group) -> Entry {
    Entry {
        action,
        words,
        group,
        important: true,
    }
}

/// The page's show-the-shortcuts command (SK8).
pub const SHOW_SHORTCUTS: &str = "spawn,gimbal-manager --shortcuts";

/// Every action the page knows: gimbal-nix's defaults and the useful ones
/// with no key yet (SK2). Workspace 1–9 are added by `catalog()`.
const ENTRIES: &[Entry] = &[
    // Apps and the launcher.
    important(
        "spawn,noctalia msg panel-toggle launcher",
        "Open or close the app launcher",
        Group::Apps,
    ),
    e(
        "spawn,noctalia msg panel-toggle control-center",
        "Open or close the Control Center",
        Group::Apps,
    ),
    // The default terminal, whichever that is: gimbal-nix's desktop/terminal.nix,
    // or the person's own ~/.config/xdg-terminals.list.
    e(
        "spawn,gimbal-session app -- xdg-terminal-exec",
        "Open a terminal",
        Group::Apps,
    ),
    e("spawn,ghostty", "Open Ghostty", Group::Apps),
    e("spawn,gimbal-manager", "Open Gimbal Manager", Group::Apps),
    e(
        "spawn,noctalia msg settings-toggle",
        "Open or close Noctalia's settings",
        Group::Apps,
    ),
    e(
        "spawn,noctalia msg window-switcher",
        "Open the window switcher",
        Group::Apps,
    ),
    // Windows.
    important("killclient", "Close the window", Group::Windows),
    e("focusstack,next", "Focus the next window", Group::Windows),
    e(
        "focusstack,prev",
        "Focus the previous window",
        Group::Windows,
    ),
    e("focusdir,up", "Focus the window above", Group::Windows),
    e("focusdir,down", "Focus the window below", Group::Windows),
    e(
        "focusdir,left",
        "Focus the window to the left",
        Group::Windows,
    ),
    e(
        "focusdir,right",
        "Focus the window to the right",
        Group::Windows,
    ),
    e("move_client,up", "Move the window up", Group::Windows),
    e("move_client,down", "Move the window down", Group::Windows),
    e("move_client,left", "Move the window left", Group::Windows),
    e("move_client,right", "Move the window right", Group::Windows),
    e(
        "toggleglobal",
        "Show the window on every workspace, or not",
        Group::Windows,
    ),
    e(
        "togglefloating",
        "Float the window, or put it back in the layout",
        Group::Windows,
    ),
    e("togglefullscreen", "Full screen, or back", Group::Windows),
    e(
        "togglefakefullscreen",
        "Full screen inside its own space, or back",
        Group::Windows,
    ),
    e(
        "togglemaximizescreen,0",
        "Maximize the window, or restore it",
        Group::Windows,
    ),
    e("minimized", "Minimize the window", Group::Windows),
    e(
        "restore_minimized",
        "Bring back a minimized window",
        Group::Windows,
    ),
    e(
        "toggleoverlay",
        "Keep the window above the others, or not",
        Group::Windows,
    ),
    e(
        "toggle_scratchpad",
        "Show or hide the scratchpad windows",
        Group::Windows,
    ),
    e(
        "togglegroupbar",
        "Show or hide the windows' title bars",
        Group::Windows,
    ),
    e("centerwin", "Center the floating window", Group::Windows),
    e(
        "movewin,+0,-50",
        "Move the floating window up",
        Group::Windows,
    ),
    e(
        "movewin,+0,+50",
        "Move the floating window down",
        Group::Windows,
    ),
    e(
        "movewin,-50,+0",
        "Move the floating window left",
        Group::Windows,
    ),
    e(
        "movewin,+50,+0",
        "Move the floating window right",
        Group::Windows,
    ),
    e(
        "resizewin,+0,-50",
        "Make the window shorter",
        Group::Windows,
    ),
    e("resizewin,+0,+50", "Make the window taller", Group::Windows),
    e(
        "resizewin,-50,+0",
        "Make the window narrower",
        Group::Windows,
    ),
    e("resizewin,+50,+0", "Make the window wider", Group::Windows),
    // Workspaces.
    e(
        "toggleoverview",
        "Show every window at once (overview), or close it",
        Group::Workspaces,
    ),
    e(
        "toggleworkspaceoverview,all",
        "Show every workspace at once, or close it",
        Group::Workspaces,
    ),
    e(
        "viewtoleft_have_client,0",
        "Go to the previous workspace that has windows",
        Group::Workspaces,
    ),
    e(
        "viewtoright_have_client,0",
        "Go to the next workspace that has windows",
        Group::Workspaces,
    ),
    e(
        "viewtoleft,0",
        "Go to the previous workspace",
        Group::Workspaces,
    ),
    e(
        "viewtoright,0",
        "Go to the next workspace, even an empty one",
        Group::Workspaces,
    ),
    e(
        "tagtoleft,0",
        "Move the window to the previous workspace",
        Group::Workspaces,
    ),
    e(
        "tagtoright,0",
        "Move the window to the next workspace",
        Group::Workspaces,
    ),
    // Window layout.
    e(
        "spawn,~/.config/mango/scripts/switch-layout.sh",
        "Switch the window layout (tiles, columns, …)",
        Group::Layout,
    ),
    e(
        "set_proportion,1.0",
        "Make the window full width (scrolling layout)",
        Group::Layout,
    ),
    e(
        "switch_proportion_preset",
        "Cycle the window's width (scrolling layout)",
        Group::Layout,
    ),
    e(
        "dwindle_toggle_split_direction",
        "Split the next window across instead of down, or back",
        Group::Layout,
    ),
    e("incgaps,1", "Bigger gaps between windows", Group::Layout),
    e("incgaps,-1", "Smaller gaps between windows", Group::Layout),
    e(
        "togglegaps",
        "Gaps between windows on or off",
        Group::Layout,
    ),
    // Monitors.
    e(
        "focusmon,left",
        "Go to the monitor on the left",
        Group::Monitors,
    ),
    e(
        "focusmon,right",
        "Go to the monitor on the right",
        Group::Monitors,
    ),
    e(
        "tagmon,left",
        "Move the window to the monitor on the left",
        Group::Monitors,
    ),
    e(
        "tagmon,right",
        "Move the window to the monitor on the right",
        Group::Monitors,
    ),
    // Sound, media and brightness.
    e("spawn,noctalia msg volume-up", "Volume up", Group::Sound),
    e(
        "spawn,noctalia msg volume-down",
        "Volume down",
        Group::Sound,
    ),
    e(
        "spawn,noctalia msg volume-mute",
        "Mute or unmute",
        Group::Sound,
    ),
    e(
        "spawn,noctalia msg mic-mute",
        "Mute or unmute the microphone",
        Group::Sound,
    ),
    e(
        "spawn,noctalia msg media toggle",
        "Play or pause",
        Group::Sound,
    ),
    e("spawn,noctalia msg media next", "Next track", Group::Sound),
    e(
        "spawn,noctalia msg media previous",
        "Previous track",
        Group::Sound,
    ),
    e(
        "spawn,noctalia msg brightness-up",
        "Brightness up",
        Group::Sound,
    ),
    e(
        "spawn,noctalia msg brightness-down",
        "Brightness down",
        Group::Sound,
    ),
    // System.
    e(
        "spawn,noctalia msg session lock",
        "Lock the screen",
        Group::System,
    ),
    e("spawn,noctalia msg session suspend", "Sleep", Group::System),
    e(
        "spawn,noctalia msg wifi-toggle",
        "Wi-Fi on or off",
        Group::System,
    ),
    e(
        "spawn,noctalia msg bluetooth-toggle",
        "Bluetooth on or off",
        Group::System,
    ),
    e(
        "spawn,noctalia msg nightlight-toggle",
        "Night light on or off",
        Group::System,
    ),
    e(
        "spawn,noctalia msg notification-dnd-toggle",
        "Do Not Disturb on or off",
        Group::System,
    ),
    e(
        "spawn,noctalia msg caffeine-toggle",
        "Keep the screen awake, or not",
        Group::System,
    ),
    e(
        "spawn,noctalia msg theme-mode-toggle",
        "Dark or light theme",
        Group::System,
    ),
    e(
        "spawn,noctalia msg power-cycle",
        "Next power mode",
        Group::System,
    ),
    e(
        "spawn,noctalia msg keyboard-layout-cycle",
        "Next keyboard layout",
        Group::System,
    ),
    e(
        "switch_keyboard_layout",
        "Next keyboard layout",
        Group::System,
    ),
    e(
        "spawn,noctalia msg notification-clear-active",
        "Dismiss the notifications on screen",
        Group::System,
    ),
    e(
        "spawn,noctalia msg wallpaper-next",
        "Next wallpaper",
        Group::System,
    ),
    // Screenshots.
    e(
        "spawn,noctalia msg screenshot-region",
        "Screenshot of an area you choose",
        Group::Screenshots,
    ),
    e(
        "spawn,noctalia msg screenshot-fullscreen",
        "Screenshot of the whole screen",
        Group::Screenshots,
    ),
    e(
        "spawn,noctalia msg screenshot-window",
        "Screenshot of the window",
        Group::Screenshots,
    ),
    e(
        "spawn,noctalia msg screenshot-annotate",
        "Screenshot, then draw on it",
        Group::Screenshots,
    ),
    // Gimbal.
    e(SHOW_SHORTCUTS, "Show the keyboard shortcuts", Group::Gimbal),
    e("reload_config", "Reload Mango's settings", Group::Gimbal),
    important("quit", "Log out (closes every app)", Group::Gimbal),
];

/// The catalog: the entries, then workspaces 1–9.
pub fn catalog() -> Vec<(String, &'static str, Group, bool)> {
    let mut v: Vec<(String, &'static str, Group, bool)> = ENTRIES
        .iter()
        .map(|x| (x.action.to_string(), x.words, x.group, x.important))
        .collect();
    const SHOW: [&str; 9] = [
        "Show workspace 1",
        "Show workspace 2",
        "Show workspace 3",
        "Show workspace 4",
        "Show workspace 5",
        "Show workspace 6",
        "Show workspace 7",
        "Show workspace 8",
        "Show workspace 9",
    ];
    const MOVE: [&str; 9] = [
        "Move the window to workspace 1",
        "Move the window to workspace 2",
        "Move the window to workspace 3",
        "Move the window to workspace 4",
        "Move the window to workspace 5",
        "Move the window to workspace 6",
        "Move the window to workspace 7",
        "Move the window to workspace 8",
        "Move the window to workspace 9",
    ];
    for (i, (show, mv)) in SHOW.iter().zip(MOVE).enumerate() {
        let n = i + 1;
        v.push((format!("view,{n},0"), show, Group::Workspaces, false));
        v.push((format!("tag,{n},0"), mv, Group::Workspaces, false));
    }
    v
}

/// What an action does and its group: the catalog, else in Mango's words.
pub fn describe(action: &str) -> (String, Group, bool) {
    if let Some((_, w, g, i)) = catalog().into_iter().find(|(a, ..)| a == action) {
        return (w.to_string(), g, i);
    }
    if let Some(cmd) = action.strip_prefix("spawn,") {
        return (format!("Run “{cmd}”"), Group::Custom, false);
    }
    // The mouse's own actions.
    let words = match action {
        "moveresize,curmove" => "Move the window",
        "moveresize,curresize" => "Resize the window",
        "enteroverview" => "Show every window at once (overview)",
        "leaveoverview" => "Close the overview",
        "viewprev_have_client" => "Go to the previous workspace that has windows",
        "viewnext_have_client" => "Go to the next workspace that has windows",
        "viewtoleft_have_client" => "Go to the previous workspace that has windows",
        "viewtoright_have_client" => "Go to the next workspace that has windows",
        _ => "",
    };
    if !words.is_empty() {
        return (words.to_string(), Group::Mouse, false);
    }
    (
        format!("Mango: {}", action.replace(',', " ")),
        Group::Custom,
        false,
    )
}

/// A binding's kind as Mango's line names it: `bind` (keys; its flagged
/// forms count as keys), `mousebind`, `axisbind`, `gesturebind`.
pub const KEY: &str = "bind";
pub const MOUSE: &str = "mousebind";
pub const AXIS: &str = "axisbind";
pub const GESTURE: &str = "gesturebind";

/// Keys, mouse buttons, the scroll wheel and gestures don't clash with each
/// other: "Alt + left button" isn't "Alt+L".
pub fn family(kind: &str) -> &str {
    if kind.starts_with("bind") { KEY } else { kind }
}

fn key_kind() -> String {
    KEY.to_string()
}

fn is_key_kind(k: &String) -> bool {
    k == KEY
}

/// One of the user's changes (SK4): `from` is the default binding it
/// replaces or removes (`None`: a new one); `to` its keys now (`None`:
/// removed). `kind`: keys unless it says otherwise (M8: mouse buttons, the
/// scroll wheel, gestures).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub action: String,
    #[serde(default = "key_kind", skip_serializing_if = "is_key_kind")]
    pub kind: String,
    pub from: Option<Combo>,
    pub to: Option<Combo>,
}

/// `~/.config/gimbal/shortcuts.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Changes {
    pub version: u32,
    pub changes: Vec<Change>,
}

pub const CHANGES_NAME: &str = "shortcuts.json";
pub const DEFAULTS_NAME: &str = "default-shortcuts.conf";
pub const CONF_NAME: &str = "shortcuts.conf";

impl Changes {
    pub fn parse(text: Option<&str>) -> Changes {
        text.and_then(|t| serde_json::from_str::<Changes>(t).ok())
            .filter(|c| c.version == 1)
            .unwrap_or(Changes {
                version: 1,
                changes: Vec::new(),
            })
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&Changes {
            version: 1,
            changes: self.changes.clone(),
        })
        .unwrap_or_default()
            + "\n"
    }

    /// Records "this binding now has these keys" (or none). A change to a
    /// binding that was already changed replaces it; back where it started,
    /// the change goes.
    pub fn set(
        &mut self,
        action: &str,
        kind: &str,
        current: Option<&Combo>,
        default: Option<&Combo>,
        to: Option<Combo>,
    ) {
        let fam = family(kind);
        // The change that made the binding what it is now, if any.
        let at = self.changes.iter().position(|c| {
            c.action == action
                && family(&c.kind) == fam
                && c.to.as_ref() == current
                && current.is_some()
        });
        let from = match at {
            Some(i) => self.changes.remove(i).from,
            None => default.cloned(),
        };
        if from == to && from.is_some() {
            return;
        }
        if from.is_none() && to.is_none() {
            return;
        }
        self.changes.push(Change {
            action: action.to_string(),
            kind: fam.to_string(),
            from,
            to,
        });
    }

    /// Back to the defaults for this binding.
    pub fn reset(
        &mut self,
        action: &str,
        kind: &str,
        current: Option<&Combo>,
        default: Option<&Combo>,
    ) {
        let fam = family(kind);
        self.changes.retain(|c| {
            !(c.action == action
                && family(&c.kind) == fam
                && ((current.is_some() && c.to.as_ref() == current)
                    || (default.is_some() && c.from.as_ref() == default)))
        });
    }
}

/// Every binding in effect: the defaults' lines with the changes applied,
/// and the new ones. Keys (or a button, a scroll, a gesture) the user gave
/// to one action are taken from any default that had them (the first match
/// wins in Mango, and the list should say what really happens).
pub fn effective(defaults: &str, changes: &Changes) -> Vec<Line> {
    let mut lines: Vec<Line> = defaults.lines().filter_map(Line::parse).collect();
    let mut added: Vec<Line> = Vec::new();
    for c in &changes.changes {
        let fam = family(&c.kind);
        let at = c.from.as_ref().and_then(|f| {
            lines
                .iter()
                .position(|l| family(&l.kind) == fam && l.action == c.action && &l.combo == f)
        });
        match (at, &c.to) {
            (Some(i), Some(to)) => lines[i].combo = to.clone(),
            (Some(i), None) => {
                lines.remove(i);
            }
            // A new one, or the default it changed is gone upstream: kept as
            // the user's own.
            (None, Some(to)) => added.push(Line {
                kind: fam.to_string(),
                combo: to.clone(),
                action: c.action.clone(),
            }),
            (None, None) => {}
        }
    }
    // The user's keys win over a default that had them.
    let mine: Vec<(String, Combo)> = changes
        .changes
        .iter()
        .filter_map(|c| c.to.clone().map(|t| (family(&c.kind).to_string(), t)))
        .collect();
    let mut out: Vec<Line> = Vec::new();
    for l in added.into_iter().chain(lines) {
        let fam = family(&l.kind);
        let taken = out
            .iter()
            .any(|o| family(&o.kind) == fam && o.combo == l.combo);
        if taken {
            continue;
        }
        let user_key = mine.iter().any(|(f, c)| f == fam && *c == l.combo);
        let from_user = changes.changes.iter().any(|c| {
            c.action == l.action && family(&c.kind) == fam && c.to.as_ref() == Some(&l.combo)
        });
        if user_key && !from_user {
            continue;
        }
        out.push(l);
    }
    out
}

const CONF_HEAD: &str = "# Written by Gimbal Manager (Settings → Keyboard → Keyboard shortcuts):\n# Gimbal's defaults with your changes. Change them there; this file is\n# written again after each update.\n";

/// `shortcuts.conf`: the bindings in effect.
pub fn to_conf(defaults: &str, changes: &Changes) -> String {
    let mut s = String::from(CONF_HEAD);
    for l in effective(defaults, changes) {
        s.push_str(&l.to_conf());
        s.push('\n');
    }
    s
}

/// One row on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub action: String,
    /// `bind`, `mousebind`, `axisbind` or `gesturebind`.
    pub kind: String,
    pub words: String,
    pub group: Group,
    /// Its keys now (`None`: no shortcut).
    pub keys: Option<Combo>,
    /// The default keys of this binding, if it is one.
    pub default: Option<Combo>,
    pub important: bool,
    /// Changeable on the shortcuts page: keys, mouse buttons and the scroll
    /// wheel (M8 MT4). Gestures are changed on Mouse & touchpad.
    pub editable: bool,
}

impl Row {
    pub fn changed(&self) -> bool {
        self.keys != self.default
    }

    pub fn is_gesture(&self) -> bool {
        self.kind == GESTURE
    }
}

/// The page's rows: every binding in effect, the defaults that were
/// removed (no shortcut now), and the catalog's actions with no key (SK2).
pub fn rows(defaults: &str, changes: &Changes) -> Vec<Row> {
    let default_lines: Vec<Line> = defaults.lines().filter_map(Line::parse).collect();
    let now = effective(defaults, changes);
    let mut out: Vec<Row> = Vec::new();
    for l in &now {
        let (words, group, important) = describe(&l.action);
        let fam = family(&l.kind);
        let group = if l.is_key() { group } else { Group::Mouse };
        // Which default this is, if it's one (changed or not).
        let default = changes
            .changes
            .iter()
            .find(|c| {
                c.action == l.action && family(&c.kind) == fam && c.to.as_ref() == Some(&l.combo)
            })
            .map(|c| c.from.clone())
            .unwrap_or_else(|| Some(l.combo.clone()));
        out.push(Row {
            action: l.action.clone(),
            kind: fam.to_string(),
            words,
            group,
            keys: Some(l.combo.clone()),
            default,
            important,
            editable: fam != GESTURE,
        });
    }
    // Defaults with no key now.
    for d in &default_lines {
        let fam = family(&d.kind);
        let still = now
            .iter()
            .any(|l| family(&l.kind) == fam && l.action == d.action && l.combo == d.combo)
            || out.iter().any(|r| {
                r.kind == fam && r.action == d.action && r.default.as_ref() == Some(&d.combo)
            });
        if !still {
            let (words, group, important) = describe(&d.action);
            out.push(Row {
                action: d.action.clone(),
                kind: fam.to_string(),
                words,
                group: if d.is_key() { group } else { Group::Mouse },
                keys: None,
                default: Some(d.combo.clone()),
                important,
                editable: fam != GESTURE,
            });
        }
    }
    // The catalog's actions with no key anywhere.
    for (action, words, group, important) in catalog() {
        if !out.iter().any(|r| r.action == action) {
            out.push(Row {
                action,
                kind: KEY.to_string(),
                words: words.to_string(),
                group,
                keys: None,
                default: None,
                important,
                editable: true,
            });
        }
    }
    out
}

/// The row that uses these keys (of this kind) now, if any.
pub fn who_uses<'a>(rows: &'a [Row], kind: &str, keys: &Combo) -> Option<&'a Row> {
    let fam = family(kind);
    rows.iter()
        .find(|r| r.kind == fam && r.keys.as_ref() == Some(keys))
}

/// A gesture in words: "Swipe three fingers left".
pub fn gesture_words(c: &Combo) -> String {
    let (fingers, dir) = c.key.split_once(' ').unwrap_or(("3", ""));
    let n = match fingers {
        "3" => "three",
        "4" => "four",
        "5" => "five",
        other => other,
    };
    format!("Swipe {n} fingers {dir}")
}

/// What a gesture can do (MT4): the moves that fit a swipe. "Nothing" is
/// the page's own choice (no binding).
pub const GESTURE_ACTIONS: &[&str] = &[
    "focusdir,left",
    "focusdir,right",
    "focusdir,up",
    "focusdir,down",
    "viewprev_have_client",
    "viewnext_have_client",
    "viewtoleft,0",
    "viewtoright,0",
    "enteroverview",
    "leaveoverview",
    "toggleoverview",
    "toggleworkspaceoverview,all",
    "spawn,noctalia msg panel-toggle launcher",
    "spawn,noctalia msg panel-toggle control-center",
    "minimized",
    "togglefullscreen",
];

/// The swipes on the Mouse & touchpad page (MT4): each default swipe and any
/// the user gave an action, with what it does now (`None`: nothing).
pub fn gestures(defaults: &str, changes: &Changes) -> Vec<(Combo, Option<String>)> {
    let now = effective(defaults, changes);
    let mut out: Vec<(Combo, Option<String>)> = Vec::new();
    let all = defaults
        .lines()
        .filter_map(Line::parse)
        .chain(now.iter().cloned())
        .filter(|l| l.kind == GESTURE);
    for l in all {
        if out.iter().any(|(c, _)| *c == l.combo) {
            continue;
        }
        let action = now
            .iter()
            .find(|n| n.kind == GESTURE && n.combo == l.combo)
            .map(|n| n.action.clone());
        out.push((l.combo, action));
    }
    out
}

impl Changes {
    /// A swipe now does `action` (`None`: nothing). Its default action
    /// again drops every change to that swipe.
    pub fn set_gesture(&mut self, defaults: &str, swipe: &Combo, action: Option<&str>) {
        self.changes.retain(|c| {
            !(family(&c.kind) == GESTURE
                && (c.from.as_ref() == Some(swipe) || c.to.as_ref() == Some(swipe)))
        });
        let default = defaults
            .lines()
            .filter_map(Line::parse)
            .find(|l| l.kind == GESTURE && l.combo == *swipe)
            .map(|l| l.action);
        if default.as_deref() == action {
            return;
        }
        if let Some(d) = default {
            self.changes.push(Change {
                action: d,
                kind: GESTURE.into(),
                from: Some(swipe.clone()),
                to: None,
            });
        }
        if let Some(a) = action {
            self.changes.push(Change {
                action: a.into(),
                kind: GESTURE.into(),
                from: None,
                to: Some(swipe.clone()),
            });
        }
    }
}

/// A search over words and keys: "close", "super+q", "screenshot".
pub fn matches(row: &Row, text: &str) -> bool {
    let t = text.trim().to_lowercase();
    if t.is_empty() {
        return true;
    }
    let keys = row
        .keys
        .as_ref()
        .map(|k| k.words().to_lowercase())
        .unwrap_or_default();
    let compact = |s: &str| s.replace([' ', '+'], "");
    if !keys.is_empty() && (keys.contains(&t) || compact(&keys).contains(&compact(&t))) {
        return true;
    }
    let hay = format!("{} {}", row.words, row.group.words()).to_lowercase();
    t.split_whitespace().all(|w| hay.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULTS: &str = "# windows\nbind=ALT,q,killclient,\nbind=SUPER,space,spawn,noctalia msg panel-toggle launcher\nbind=NONE,XF86Tools,spawn,noctalia msg panel-toggle launcher\nbind=SUPER+SHIFT,I,restore_minimized\nbind=Ctrl,1,view,1,0\nmousebind=ALT,btn_left,moveresize,curmove\ngesturebind=none,up,4,enteroverview\n";

    #[test]
    fn every_gesture_choice_has_words() {
        for a in GESTURE_ACTIONS {
            let (w, ..) = describe(a);
            assert!(
                !w.starts_with("Mango:") && !w.starts_with("Run "),
                "{a}: {w}"
            );
        }
    }

    #[test]
    fn a_swipe_does_something_else_then_its_default_again() {
        let swipe = Combo::parse("none", "4 up").unwrap();
        let mut c = Changes::parse(None);
        let g = gestures(DEFAULTS, &c);
        assert_eq!(g, vec![(swipe.clone(), Some("enteroverview".into()))]);
        c.set_gesture(DEFAULTS, &swipe, Some("toggleoverview"));
        let conf = to_conf(DEFAULTS, &c);
        assert!(
            conf.contains("gesturebind=NONE,up,4,toggleoverview\n"),
            "{conf}"
        );
        assert!(!conf.contains("enteroverview"), "{conf}");
        assert_eq!(
            gestures(DEFAULTS, &c)[0].1.as_deref(),
            Some("toggleoverview")
        );
        // Nothing: no line for the swipe.
        c.set_gesture(DEFAULTS, &swipe, None);
        assert!(!to_conf(DEFAULTS, &c).contains("gesturebind"));
        assert_eq!(gestures(DEFAULTS, &c), vec![(swipe.clone(), None)]);
        // Back to its default: no changes left.
        c.set_gesture(DEFAULTS, &swipe, Some("enteroverview"));
        assert!(c.changes.is_empty());
        // Saved and read back.
        c.set_gesture(DEFAULTS, &swipe, Some("toggleoverview"));
        let back = Changes::parse(Some(&c.to_json()));
        assert_eq!(back, c);
        assert!(c.to_json().contains("\"gesturebind\""));
    }

    #[test]
    fn lines_and_keys() {
        let l = Line::parse("bind=SUPER+SHIFT,Up,move_client,up").unwrap();
        assert_eq!(l.combo.words(), "Super+Shift+↑");
        assert_eq!(l.action, "move_client,up");
        assert_eq!(l.to_conf(), "bind=SUPER+SHIFT,Up,move_client,up");
        let k = Line::parse("bind=ALT,q,killclient,").unwrap();
        assert_eq!(k.action, "killclient");
        assert_eq!(k.combo.caps(), vec!["Alt", "Q"]);
        let t =
            Line::parse("bind=NONE,XF86Tools,spawn,noctalia msg panel-toggle launcher").unwrap();
        assert_eq!(t.combo.caps(), vec!["Tap Super"]);
        // Mango compares keys case-insensitively and modifiers as a set.
        assert_eq!(
            Combo::parse("SUPER+SHIFT", "I").unwrap(),
            Combo::parse("shift+super", "i").unwrap()
        );
        let g = Line::parse("gesturebind=none,up,4,enteroverview").unwrap();
        assert!(!g.is_key());
        assert_eq!(g.to_conf(), "gesturebind=NONE,up,4,enteroverview");
        let s = Line::parse("bind=ALT,t,spawn,sh -c 'a, b'").unwrap();
        assert_eq!(s.action, "spawn,sh -c 'a, b'");
        assert!(Line::parse("# bind=Alt,1,tagsilent,1").is_none());
        assert!(Line::parse("repeat_rate=25").is_none());
    }

    #[test]
    fn every_gimbal_default_has_words() {
        let conf = include_str!("../tests/fixtures/gimbal-default-shortcuts.conf");
        let lines: Vec<Line> = conf.lines().filter_map(Line::parse).collect();
        assert!(lines.len() > 90, "{}", lines.len());
        for l in lines {
            let (words, group, _) = describe(&l.action);
            assert!(
                group != Group::Custom && !words.starts_with("Mango:"),
                "no words for {}",
                l.to_conf()
            );
        }
    }

    /// Alt+T opened Ghostty until Gimbal Terminal came. Whoever had given Ghostty
    /// a key of their own keeps it, and Alt+T opens the default terminal.
    #[test]
    fn a_key_of_ones_own_for_ghostty_outlives_the_new_terminal() {
        let conf = include_str!("../tests/fixtures/gimbal-default-shortcuts.conf");
        let c = Changes::parse(Some(
            r#"{"version":1,"changes":[{"action":"spawn,ghostty",
                "from":{"mods":["ALT"],"key":"t"},"to":{"mods":["SUPER"],"key":"Return"}}]}"#,
        ));
        assert_eq!(c.changes.len(), 1);
        let conf = to_conf(conf, &c);
        assert!(
            conf.contains("bind=ALT,t,spawn,gimbal-session app -- xdg-terminal-exec\n"),
            "{conf}"
        );
        assert!(conf.contains("bind=SUPER,Return,spawn,ghostty\n"), "{conf}");
        assert_eq!(describe("spawn,ghostty").0, "Open Ghostty");
    }

    #[test]
    fn changes_over_defaults() {
        let q = Combo::parse("ALT", "q").unwrap();
        let w = Combo::parse("SUPER", "w").unwrap();
        let mut c = Changes::parse(None);
        // Close the window: Alt+Q → Super+W.
        c.set("killclient", KEY, Some(&q), Some(&q), Some(w.clone()));
        let conf = to_conf(DEFAULTS, &c);
        assert!(conf.contains("bind=SUPER,w,killclient\n"), "{conf}");
        assert!(!conf.contains("ALT,q"), "{conf}");
        // And back: the change goes.
        c.set("killclient", KEY, Some(&w), Some(&q), Some(q.clone()));
        assert!(c.changes.is_empty(), "{c:?}");
        // Remove the Super+Space launcher; the tap stays.
        let sp = Combo::parse("SUPER", "space").unwrap();
        c.set(
            "spawn,noctalia msg panel-toggle launcher",
            KEY,
            Some(&sp),
            Some(&sp),
            None,
        );
        let conf = to_conf(DEFAULTS, &c);
        assert!(!conf.contains("SUPER,space"), "{conf}");
        assert!(conf.contains("NONE,XF86Tools"), "{conf}");
        // A new one for an action with none.
        let n = Combo::parse("SUPER", "n").unwrap();
        c.set(
            "spawn,noctalia msg nightlight-toggle",
            KEY,
            None,
            None,
            Some(n.clone()),
        );
        let conf = to_conf(DEFAULTS, &c);
        assert!(
            conf.contains("bind=SUPER,n,spawn,noctalia msg nightlight-toggle\n"),
            "{conf}"
        );
        // The mouse and gesture lines pass through.
        assert!(conf.contains("mousebind=ALT,btn_left,moveresize,curmove\n"));
        assert!(conf.contains("gesturebind=NONE,up,4,enteroverview\n"));
        // A default that changed upstream: the user's keys stay, as theirs.
        let upstream = DEFAULTS.replace("bind=ALT,q,killclient,", "bind=ALT,x,killclient,");
        let mut c2 = Changes::parse(None);
        c2.set("killclient", KEY, Some(&q), Some(&q), Some(w.clone()));
        let conf = to_conf(&upstream, &c2);
        assert!(conf.contains("bind=SUPER,w,killclient\n"), "{conf}");
        // Saved and read back.
        assert_eq!(Changes::parse(Some(&c.to_json())), c);
    }

    #[test]
    fn a_key_given_to_another_action_leaves_the_old_one() {
        let sp = Combo::parse("SUPER", "space").unwrap();
        let mut c = Changes::parse(None);
        // Super+Space now switches the keyboard layout; the launcher keeps
        // its other keys.
        c.set("switch_keyboard_layout", KEY, None, None, Some(sp.clone()));
        let lines = effective(DEFAULTS, &c);
        let on_space: Vec<&Line> = lines.iter().filter(|l| l.combo == sp).collect();
        assert_eq!(on_space.len(), 1);
        assert_eq!(on_space[0].action, "switch_keyboard_layout");
        let r = rows(DEFAULTS, &c);
        assert_eq!(
            who_uses(&r, KEY, &sp).unwrap().words,
            "Next keyboard layout"
        );
    }

    #[test]
    fn gestures_and_mouse_bindings_change_too() {
        let up = Combo::parse("none", "4 up").unwrap();
        let mut c = Changes::parse(None);
        // A four-finger swipe up: the overview → the launcher.
        c.set("enteroverview", GESTURE, Some(&up), Some(&up), None);
        c.set(
            "spawn,noctalia msg panel-toggle launcher",
            GESTURE,
            None,
            None,
            Some(up.clone()),
        );
        let conf = to_conf(DEFAULTS, &c);
        assert!(
            conf.contains("gesturebind=NONE,up,4,spawn,noctalia msg panel-toggle launcher\n"),
            "{conf}"
        );
        assert!(!conf.contains("enteroverview"), "{conf}");
        // A key with the same name as a gesture's direction doesn't clash.
        assert!(conf.contains("bind=SUPER,space"), "{conf}");
        // Alt + left button to move → Super + left button.
        let alt = Combo::parse("ALT", "btn_left").unwrap();
        let sup = Combo::parse("SUPER", "btn_left").unwrap();
        c.set(
            "moveresize,curmove",
            MOUSE,
            Some(&alt),
            Some(&alt),
            Some(sup.clone()),
        );
        let conf = to_conf(DEFAULTS, &c);
        assert!(
            conf.contains("mousebind=SUPER,btn_left,moveresize,curmove\n"),
            "{conf}"
        );
        let r = rows(DEFAULTS, &c);
        let mv = r.iter().find(|x| x.action == "moveresize,curmove").unwrap();
        assert!(mv.editable && mv.changed());
        assert_eq!(
            who_uses(&r, MOUSE, &sup).unwrap().action,
            "moveresize,curmove"
        );
        assert!(who_uses(&r, KEY, &sup).is_none());
        let g = r.iter().find(|x| x.is_gesture()).unwrap();
        assert!(!g.editable, "gestures are changed on Mouse & touchpad");
        assert_eq!(gesture_words(&up), "Swipe four fingers up");
        // Saved and read back; an M6b file with no kinds still reads.
        assert_eq!(Changes::parse(Some(&c.to_json())), c);
        let old = r#"{"version":1,"changes":[{"action":"killclient","from":{"mods":["ALT"],"key":"q"},"to":{"mods":["SUPER"],"key":"x"}}]}"#;
        assert_eq!(Changes::parse(Some(old)).changes[0].kind, KEY);
    }

    #[test]
    fn rows_list_defaults_removed_ones_and_potential_ones() {
        let q = Combo::parse("ALT", "q").unwrap();
        let mut c = Changes::parse(None);
        c.set("killclient", KEY, Some(&q), Some(&q), None);
        let r = rows(DEFAULTS, &c);
        let close = r.iter().find(|x| x.action == "killclient").unwrap();
        assert_eq!(close.keys, None);
        assert_eq!(close.default, Some(q.clone()));
        assert!(close.changed());
        let wifi = r
            .iter()
            .find(|x| x.action == "spawn,noctalia msg wifi-toggle")
            .unwrap();
        assert_eq!(wifi.keys, None);
        assert_eq!(wifi.group, Group::System);
        assert!(!wifi.changed());
        let gesture = r.iter().find(|x| x.action == "enteroverview").unwrap();
        assert_eq!(gesture.group, Group::Mouse);
        assert!(!gesture.editable);
        // Search by words and by keys.
        let launcher = r
            .iter()
            .find(|x| x.keys.as_ref().is_some_and(|k| k.key == "space"))
            .unwrap();
        assert!(matches(launcher, "super+space"));
        assert!(matches(launcher, "Super Space"));
        assert!(matches(launcher, "launcher"));
        assert!(!matches(launcher, "screenshot"));
        assert_eq!(r.iter().filter(|x| x.action == "view,1,0").count(), 1);
    }
}
