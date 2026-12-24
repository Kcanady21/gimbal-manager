// SPDX-License-Identifier: GPL-3.0-or-later
//! Rooms (gimbal-manager-prompts/M51-rooms.md): how an app you downloaded
//! sees your computer. It keeps the real system, your theme, tools and
//! ordinary folders; it can't reach your keys and passwords, and what it
//! writes to start by itself is caught and asked about.
//!
//! Only rules here: who has which mode (`rooms.json`, root's), what the view
//! is made of, and what an event or a caught change says. gm-system's
//! `room` builds and runs it; `gimbal-room` is the program.

use crate::protected::{PLACES, Place};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// gimbald's file: `/var/lib/gimbal/rooms.json`, root's, so an app can't
/// change its own room.
pub const FILE_NAME: &str = "rooms.json";
pub const SCHEMA: u32 = 1;

/// Days a room only watches before Gimbal offers to turn it on (Part G).
pub const WATCH_DAYS: i64 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    On,
    /// Nothing blocked, what it reaches written down.
    #[default]
    Recording,
    /// Out of the room: the app runs as before M51.
    Off,
}

impl Mode {
    pub fn title(self) -> &'static str {
        match self {
            Mode::On => "On",
            Mode::Recording => "Recording",
            Mode::Off => "Off",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Mode::On => "on",
            Mode::Recording => "recording",
            Mode::Off => "off",
        }
    }
    pub fn parse(s: &str) -> Option<Mode> {
        [Mode::On, Mode::Recording, Mode::Off]
            .into_iter()
            .find(|m| m.id() == s)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRoom {
    /// `None`: the default mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    /// What it may reach though the room hides it: a place's path
    /// (`.ssh`), `KEYRING`, or one of the desktop words in `DESKTOP`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rooms {
    pub schema: u32,
    #[serde(default)]
    pub default: Mode,
    #[serde(default)]
    pub apps: BTreeMap<String, AppRoom>,
}

impl Default for Rooms {
    fn default() -> Rooms {
        Rooms {
            schema: SCHEMA,
            default: Mode::default(),
            apps: BTreeMap::new(),
        }
    }
}

/// One change `SetRooms` makes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Change {
    /// The default for apps with no mode of their own.
    Default {
        mode: Mode,
    },
    Mode {
        app: String,
        mode: Mode,
    },
    Allow {
        app: String,
        what: String,
    },
    Forbid {
        app: String,
        what: String,
    },
    /// The app was removed: forget it.
    Forget {
        app: String,
    },
}

/// An app's id: a package name, an AppImage's id, `flake-…` or
/// `command-…`.
pub fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with(['.', '-'])
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
}

/// A command install's room (its locker), by its id in `commands.json`.
pub fn command_room(id: &str) -> String {
    format!("command-{id}")
}

/// Saved passwords, through D-Bus: the one refused name a person may allow.
pub const KEYRING: &str = "keyring";
/// The desktop abilities a person may allow separately (M53).
pub const TYPING: &str = "typing";
pub const SCREEN: &str = "screen";
pub const CLIPBOARD: &str = "clipboard";
/// The three desktop words, in the order used in a security context's
/// instance id. Keep this order stable: it is part of Mango's protocol.
pub const DESKTOP: &[&str] = &[TYPING, SCREEN, CLIPBOARD];

pub fn allowable(what: &str) -> bool {
    what == KEYRING || DESKTOP.contains(&what) || PLACES.iter().any(|p| p.path == what)
}

/// Editors, terminals and agents: apps with a terminal of the person's own
/// in them, by package name or AppImage id (lowercase).
const RUNS_COMMANDS: &[&str] = &[
    "antigravity",
    "claude-desktop",
    "code",
    "code-insiders",
    "codium",
    "cursor",
    "ghostty",
    "hyper",
    "jetbrains-toolbox",
    "kiro",
    "opencode-desktop",
    "positron",
    "rstudio",
    "tabby-terminal",
    "termius-app",
    "warp-terminal",
    "wave",
    "waveterm",
    "wezterm",
    "windsurf",
    "zed",
];

pub fn runs_your_commands(app: &str) -> bool {
    RUNS_COMMANDS.contains(&app.to_ascii_lowercase().as_str())
}

impl Rooms {
    /// Missing: everything at its default. Unreadable or newer: an error,
    /// and the caller stays careful (`Rooms::careful`).
    pub fn parse(text: Option<&str>) -> Result<Rooms, String> {
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
            return Ok(Rooms::default());
        };
        let r: Rooms = serde_json::from_str(text).map_err(|e| format!("{FILE_NAME}: {e}"))?;
        if r.schema > SCHEMA {
            return Err(format!("{FILE_NAME} is from a newer Gimbal Manager"));
        }
        Ok(r)
    }

    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("plain data");
        s.push('\n');
        s
    }

    /// An app's mode. A command install's locker has nothing to watch
    /// first: it's on unless it was turned off.
    pub fn mode(&self, app: &str) -> Mode {
        let own = self.apps.get(app).and_then(|a| a.mode);
        if app.starts_with("command-") {
            return match own {
                Some(Mode::Off) => Mode::Off,
                _ => Mode::On,
            };
        }
        // With no choice made for it, a tool for running your own commands
        // stays out: `sudo` can't work in any room, even one that only
        // records. Someone who made On the default gets On.
        own.unwrap_or(match self.default {
            Mode::Recording if runs_your_commands(app) => Mode::Off,
            d => d,
        })
    }

    /// Whether the person chose this app's mode.
    pub fn chosen(&self, app: &str) -> bool {
        self.apps.get(app).is_some_and(|a| a.mode.is_some())
    }

    pub fn allows(&self, app: &str, what: &str) -> bool {
        self.apps
            .get(app)
            .is_some_and(|a| a.allow.iter().any(|w| w == what))
    }

    pub fn apply(&mut self, c: &Change) -> Result<(), String> {
        let check = |id: &str| {
            if id_ok(id) {
                Ok(())
            } else {
                Err(format!("“{id}” isn't an app's id."))
            }
        };
        match c {
            Change::Default { mode } => {
                if *mode == Mode::Off {
                    return Err("Rooms can only be turned off app by app.".into());
                }
                self.default = *mode;
            }
            Change::Mode { app, mode } => {
                check(app)?;
                self.apps.entry(app.clone()).or_default().mode = Some(*mode);
            }
            Change::Allow { app, what } => {
                check(app)?;
                if !allowable(what) {
                    return Err(format!("“{what}” isn't something a room hides."));
                }
                let a = &mut self.apps.entry(app.clone()).or_default().allow;
                if !a.contains(what) {
                    a.push(what.clone());
                    a.sort();
                }
            }
            Change::Forbid { app, what } => {
                check(app)?;
                if let Some(a) = self.apps.get_mut(app) {
                    a.allow.retain(|w| w != what);
                }
            }
            Change::Forget { app } => {
                self.apps.remove(app);
            }
        }
        self.apps
            .retain(|_, a| a.mode.is_some() || !a.allow.is_empty());
        Ok(())
    }
}

/// The places that are an app's own: exact ids, never by likeness (an app
/// could call itself anything).
const OWN: &[(&str, &[&str])] = &[
    ("claude-desktop", &[".claude", ".claude.json"]),
    ("discord", &[".config/discord"]),
    ("slack-desktop", &[".config/Slack"]),
    ("signal-desktop", &[".config/Signal"]),
    ("telegram-desktop", &[".local/share/TelegramDesktop"]),
    ("element-desktop", &[".config/Element"]),
    ("google-chrome-stable", &[".config/google-chrome"]),
    ("google-chrome-beta", &[".config/google-chrome"]),
    ("chromium", &[".config/chromium"]),
    ("brave-browser", &[".config/BraveSoftware"]),
    ("brave-origin", &[".config/BraveSoftware"]),
    ("microsoft-edge-stable", &[".config/microsoft-edge"]),
    ("vivaldi-stable", &[".config/vivaldi"]),
    ("firefox", &[".mozilla"]),
    ("librewolf", &[".librewolf"]),
    ("zen-browser", &[".zen"]),
    ("thunderbird", &[".thunderbird"]),
    ("opencode-desktop", &[".config/opencode"]),
    ("electrum", &[".electrum"]),
    ("exodus", &[".config/Exodus"]),
];

pub fn owns(app: &str, place: &str) -> bool {
    OWN.iter().any(|(id, p)| *id == app && p.contains(&place))
}

/// The places a room hides from an app (On), or watches (Recording).
pub fn hidden(rooms: &Rooms, app: &str) -> Vec<&'static Place> {
    PLACES
        .iter()
        .filter(|p| !owns(app, p.path) && !rooms.allows(app, p.path))
        .collect()
}

/// Files in a hidden place that aren't worth a word: ordinary programs
/// open them by themselves (`curl` reads `known_hosts`).
pub fn worth_saying(place: &str, file: &str) -> bool {
    !(place == ".ssh" && (file.starts_with("known_hosts") || file == "config"))
        && !matches!(
            place,
            ".netrc" | ".npmrc" | ".pypirc" | ".docker" | ".git-credentials"
        )
}

/// Folders whose new files are caught and asked about (Part D).
pub const CAUGHT: &[&str] = &[
    ".config/autostart",
    ".config/systemd/user",
    ".local/share/applications",
];

/// Kept as they are for a room app, because whatever is in them runs or is
/// believed outside the room: programs on the PATH, the compositor's and
/// the shell's settings, git's, D-Bus's and Flatpak's, the terminal's and
/// the sound system's, Gimbal's own. Any other PATH folder in the home joins
/// them.
pub const READ_ONLY: &[&str] = &[
    ".local/bin",
    ".config/environment.d",
    ".config/mango",
    ".config/niri",
    ".config/hypr",
    ".config/sway",
    ".config/noctalia",
    ".config/fish",
    ".config/zsh",
    ".config/git",
    ".gitconfig",
    ".config/nix",
    ".config/nixpkgs",
    ".config/home-manager",
    ".config/gimbal",
    ".config/gimbal-ai",
    ".config/gimbal-manager",
    ".config/gimbal-session",
    ".config/xdg-desktop-portal",
    ".config/user-tmpfiles.d",
    // Gimbal OS starts these outside the room; their settings can name
    // programs, plugins and scripts to run.
    ".config/ghostty",
    ".config/pipewire",
    ".config/wireplumber",
    ".local/share/ghostty",
    ".local/share/pipewire",
    ".local/share/wireplumber",
    // What Gimbal's programs keep and act on later: update links and
    // downloads, the local AI's tools and models list, Maya's own program,
    // the weekly checks' copies, the login's record of failed starts.
    ".cache/gimbal",
    ".cache/gimbal-apt-bridge",
    ".cache/gimbal-manager",
    ".config/gimbal-maya",
    ".local/share/gimbal-ai",
    ".local/share/gimbal-maya",
    ".local/state/gimbal",
    ".local/state/gimbal-ai",
    ".local/state/gimbal-os-weekly",
    ".local/state/gimbal-r-weekly",
    ".local/state/gimbal-session",
    ".local/share/dbus-1",
    ".local/share/systemd",
    ".local/share/flatpak",
    ".local/share/gimbal-manager",
    ".local/share/xdg-desktop-portal",
    ".local/state/nix",
    ".nix-profile",
    ".nix-defexpr",
    ".xprofile",
    ".xsessionrc",
    ".pam_environment",
];

/// Folders a room makes when they aren't there, so an app can't be the one
/// to make them for real. `made` adds the kept folders.
pub const MADE: &[&str] = &[
    ".ssh",
    ".local/bin",
    ".config/autostart",
    ".config/systemd/user",
    ".config/environment.d",
    ".local/share/applications",
    ".local/share/dbus-1",
    ".local/share/gimbal-restore",
    ".local/state/gimbal-manager",
];

/// Everything a room makes first: `MADE`, the folders in `READ_ONLY` (a
/// `~/.config/git/config` written where there was none is git's settings
/// all the same) and the PATH's. What's at the top of the home needs none
/// of it: an app's new files there wait in its own folder.
pub fn made(path_folders: &[String]) -> Vec<String> {
    let mut all: Vec<String> = MADE
        .iter()
        .chain(READ_ONLY.iter().filter(|p| p.contains('/')))
        .map(|p| p.to_string())
        .chain(path_folders.iter().cloned())
        .collect();
    all.sort();
    all.dedup();
    all
}

/// The folders between the home's top level and each of `places`, outer
/// ones first (`.config/systemd` for `.config/systemd/user`). A room mounts
/// each over itself: a mounted folder can't be renamed, and renaming one
/// would take the protected place inside it along and leave its name free
/// for a new, real one.
pub fn between<'a>(places: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut all: Vec<String> = places
        .into_iter()
        .flat_map(|p| {
            p.match_indices('/')
                .skip(1)
                .map(|(i, _)| p[..i].to_string())
                .collect::<Vec<_>>()
        })
        .collect();
    all.sort();
    all.dedup();
    all
}

/// What of the runtime folder (`/run/user/UID`) a room app gets, by the
/// start of its name. Left out on purpose: systemd's own socket, the
/// compositor's control socket, key and password agents, Gimbal's.
pub fn runtime_shown(name: &str) -> bool {
    let is = |p: &str| {
        name.strip_prefix(p)
            .is_some_and(|r| r.is_empty() || r.starts_with(['-', '.']) || r.parse::<u32>().is_ok())
    };
    // Wayland sockets are handled by gm-system's room view. They are not
    // generally shown here: an On room gets its one marked socket explicitly,
    // and an older-Mango fallback adds the ordinary ones explicitly too.
    is("pipewire")
        || matches!(
            name,
            "pulse" | "dconf" | "doc" | "at-spi" | "gvfs" | "gvfsd" | "speech-dispatcher"
        )
        || name.starts_with("xauth_")
        || name.starts_with(".mutter-Xwaylandauth")
}

/// System sockets that are as good as root to whoever can reach them.
pub const SYSTEM_SOCKETS: &[&str] = &[
    "/run/docker.sock",
    "/run/podman/podman.sock",
    "/run/libvirt/libvirt-sock",
    "/run/libvirt/virtqemud-sock",
    "/run/incus/unix.socket",
    "/run/lxd/unix.socket",
];

/// Session bus names a room app can't reach (Part C): saved passwords,
/// systemd's user manager and Flatpak's (both start programs outside),
/// portals' own insides, Gimbal's and the shell's controls, and terminals,
/// which run what they're told.
pub const REFUSED: &[&str] = &[
    "org.freedesktop.systemd1",
    "org.freedesktop.Flatpak",
    "org.freedesktop.portal.Flatpak",
    "org.freedesktop.impl.portal.*",
    "org.freedesktop.machine1",
    "org.freedesktop.portable1",
    "org.freedesktop.import1",
    "io.github.kcanady21.*",
    "dev.noctalia.*",
    "com.mitchellh.ghostty",
    "org.gnome.Terminal",
    "org.gnome.Ptyxis",
    "org.gnome.Console",
    "org.kde.konsole.*",
    "org.kde.yakuake",
];
/// System bus names a room app can't reach. Both do some things for an
/// admin's programs with no password: gimbald keeps app updates for the
/// next system update (M40's weekly run), and Flatpak's helper installs
/// apps and adds the places they come from.
pub const SYSTEM_REFUSED: &[&str] = &[GIMBAL, "org.freedesktop.Flatpak.*"];
const GIMBAL: &str = "io.github.kcanady21.*";

/// `bridged`: an app on Gimbal's apt bridge (M30) asks gimbald for its
/// installs from inside its room, with the password.
pub fn system_refused(bridged: bool) -> Vec<&'static str> {
    SYSTEM_REFUSED
        .iter()
        .copied()
        .filter(|n| !(bridged && *n == GIMBAL))
        .collect()
}

/// The saved passwords' names, unless `KEYRING` is allowed.
pub const PASSWORDS: &[&str] = &[
    "org.freedesktop.secrets",
    "org.gnome.keyring.*",
    "org.kde.kwalletd5",
    "org.kde.kwalletd6",
];

pub fn refused(rooms: &Rooms, app: &str) -> Vec<&'static str> {
    let pw = if rooms.allows(app, KEYRING) {
        &[][..]
    } else {
        PASSWORDS
    };
    REFUSED.iter().chain(pw).copied().collect()
}

/// Something a room app reached for. One line in the app's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Seconds since 1970.
    pub at: u64,
    pub kind: EventKind,
    /// A place's path (`.ssh`), a bus name, a caught file, or a desktop word.
    pub what: String,
    /// The file it opened in the place, or the program that did.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    pub blocked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Place,
    Bus,
    Caught,
    /// Typing, the screen, or the clipboard through Mango (M53). `detail`
    /// is `uinput` for the device stand-in; it is empty for a Mango watch.
    Desktop,
}

impl Event {
    pub fn key(&self) -> String {
        format!("{:?}:{}", self.kind, self.what)
    }

    /// What it reached, in words: "your SSH keys".
    pub fn thing(&self) -> String {
        match self.kind {
            EventKind::Place => PLACES
                .iter()
                .find(|p| p.path == self.what)
                .map_or_else(|| format!("~/{}", self.what), |p| p.words.to_string()),
            EventKind::Bus => bus_words(&self.what).to_string(),
            EventKind::Caught => format!("~/{}", self.what),
            EventKind::Desktop => desktop_thing(&self.what).to_string(),
        }
    }

    /// What Allow would allow, for the ones a person may.
    pub fn allow(&self) -> Option<&str> {
        match self.kind {
            EventKind::Place => Some(&self.what),
            EventKind::Bus if is_password_name(&self.what) => Some(KEYRING),
            EventKind::Desktop if DESKTOP.contains(&self.what.as_str()) => Some(&self.what),
            _ => None,
        }
    }
}

/// The words used by the desktop events, in plain words for a log or a
/// question. The `uinput` detail is deliberately not shown here.
pub fn desktop_thing(what: &str) -> &'static str {
    match what {
        TYPING => "typing and clicking in other windows",
        SCREEN => "your screen and your open windows",
        CLIPBOARD => "the clipboard in the background",
        _ => "the desktop",
    }
}

fn is_password_name(name: &str) -> bool {
    PASSWORDS
        .iter()
        .any(|p| p.trim_end_matches(".*") == name || *p == name)
}

pub fn bus_words(name: &str) -> &'static str {
    if is_password_name(name) {
        return "your saved passwords";
    }
    match name {
        "org.freedesktop.systemd1" => "the part that starts services when you log in",
        n if n.starts_with("org.freedesktop.Flatpak")
            || n.starts_with("org.freedesktop.portal.Flatpak") =>
        {
            "Flatpak's way to run programs outside"
        }
        n if n.starts_with("io.github.kcanady21") => "Gimbal's own controls",
        n if n.starts_with("dev.noctalia") => "the desktop shell's controls",
        n if n.contains("erminal")
            || n.contains("ghostty")
            || n.contains("Ptyxis")
            || n.contains("Console")
            || n.contains("konsole")
            || n.contains("yakuake") =>
        {
            "a terminal, to run something in it"
        }
        _ => "a system control",
    }
}

/// The notice's words (B4): "Zoom tried to read your SSH keys. Blocked."
pub fn notice(app: &str, e: &Event) -> String {
    match e.kind {
        EventKind::Place => format!("{app} tried to read {}. Blocked.", e.thing()),
        EventKind::Bus if is_password_name(&e.what) => {
            format!("{app} asked for your saved passwords. Blocked.")
        }
        EventKind::Bus => format!("{app} tried to use {}. Blocked.", e.thing()),
        EventKind::Caught => caught_words(app, &e.what, &e.detail),
        EventKind::Desktop if e.what == CLIPBOARD => format!(
            "{app} tried to read what you copied while you were using another app. Blocked. Copy and paste still work."
        ),
        EventKind::Desktop if e.what == TYPING && e.detail == "uinput" => {
            format!("{app} tried to make a keyboard of its own, to type for you. Blocked.")
        }
        EventKind::Desktop => format!("{app} tried to use {}. Blocked.", e.thing()),
    }
}

/// The notice after an app closed, when names it saved at the top of its
/// home were taken by then: the names its files got.
pub fn renamed_words(app: &str, names: &[String]) -> String {
    format!(
        "Your home folder already had something with the same name, so what {app} saved is there as {}.",
        crate::wanted::and_list(names)
    )
}

/// The same for what couldn't be moved to the home folder at all.
pub fn stuck_words(app: &str, paths: &[String]) -> String {
    format!(
        "What {app} saved couldn't be moved to your home folder. It's still in {}.",
        crate::wanted::and_list(paths)
    )
}

/// A log line in the app's page (F2).
pub fn log_line(e: &Event) -> String {
    let did = match e.kind {
        EventKind::Place => format!("Opened {}", e.thing()),
        EventKind::Bus => format!("Asked for {}", e.thing()),
        EventKind::Caught => format!("Changed ~/{}", e.what),
        EventKind::Desktop if e.what == TYPING => "Typed and clicked in other windows".to_string(),
        EventKind::Desktop if e.what == SCREEN => "Saw your screen".to_string(),
        EventKind::Desktop if e.what == CLIPBOARD => {
            "Read the clipboard in the background".to_string()
        }
        EventKind::Desktop => format!("Used {}", e.thing()),
    };
    format!("{did} · {}", if e.blocked { "Blocked" } else { "Allowed" })
}

/// What the mode means for this app, on its page (F1, G1). The original
/// caller doesn't know about Mango; new room pages use `mode_line_with`.
pub fn mode_line(name: &str, app: &str, mode: Mode) -> String {
    mode_line_with(name, app, mode, &Rooms::default(), false)
}

/// The mode line with the room's exceptions and whether Mango offers the
/// security-context manager. The extra sentence is only for an On room with
/// the manager available and none of the three desktop abilities allowed.
pub fn mode_line_with(name: &str, app: &str, mode: Mode, all: &Rooms, mango: bool) -> String {
    let mut line = match mode {
        Mode::On if app.starts_with("command-") => format!(
            "{name} lives in a folder of its own. It can't reach your passwords and keys, or start at login without asking."
        ),
        Mode::On => {
            format!("{name} can't reach your passwords and keys, or start at login without asking.")
        }
        Mode::Recording => format!(
            "Gimbal is watching what {name} reaches before it starts blocking. Nothing is blocked yet."
        ),
        Mode::Off if runs_your_commands(app) => format!(
            "{name} is a tool for running your own commands, so it stays outside unless you turn its room on. In a room, sudo doesn't work."
        ),
        Mode::Off => format!("{name} can read your passwords and keys, and nothing is noted."),
    };
    if mode == Mode::On && mango && DESKTOP.iter().all(|what| !all.allows(app, what)) {
        line.push_str(
            " It also can't type in other windows, see the screen or read the clipboard in the background.",
        );
    }
    line
}

/// An exception, in words.
pub fn allowed_words(what: &str) -> String {
    match what {
        KEYRING => "Your saved passwords".into(),
        TYPING => "Typing and clicking in other windows".into(),
        SCREEN => "Seeing the screen and your open windows".into(),
        CLIPBOARD => "Reading the clipboard in the background".into(),
        _ => PLACES.iter().find(|p| p.path == what).map_or_else(
            || format!("~/{what}"),
            |p| {
                let mut c = p.words.chars();
                c.next()
                    .map(|f| f.to_uppercase().chain(c).collect())
                    .unwrap_or_default()
            },
        ),
    }
}

/// Once per app and thing a day (B4).
pub fn say_again(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|l| now.saturating_sub(l) >= 24 * 3600)
}

/// The log's events, newest first, each thing once, for the page.
pub fn summary(log: &str) -> Vec<Event> {
    let mut out: Vec<Event> = Vec::new();
    for e in log
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Event>(l).ok())
    {
        if !out
            .iter()
            .any(|o| o.key() == e.key() && o.blocked == e.blocked)
        {
            out.push(e);
        }
    }
    out
}

// ---- Caught (Part D) -------------------------------------------------------

/// A change an app made to something that starts by itself, waiting for an
/// answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caught {
    /// Under the home: `.config/autostart/zoom.desktop`, `.bashrc`.
    pub path: String,
    /// The new text (a shell file: only the lines it added).
    pub text: String,
    pub at: u64,
    /// Answered "Don't allow": kept, so the same text isn't asked again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub denied: bool,
}

impl Caught {
    pub fn is_shell(&self) -> bool {
        crate::sandbox::is_shell_file(&self.path)
    }

    /// A menu entry that opens no kind of link or file is just a menu
    /// entry: nothing to ask about beyond that.
    pub fn links(&self) -> Vec<String> {
        if !self.path.starts_with(".local/share/applications/") {
            return Vec::new();
        }
        self.text
            .lines()
            .filter_map(|l| l.trim().strip_prefix("MimeType="))
            .flat_map(|v| v.split(';'))
            .filter(|m| !m.trim().is_empty())
            .map(|m| {
                m.strip_prefix("x-scheme-handler/")
                    .map_or_else(|| m.to_string(), |s| format!("{s} links"))
            })
            .collect()
    }
}

pub fn caught_words(app: &str, path: &str, links: &str) -> String {
    if crate::sandbox::is_shell_file(path) {
        format!("{app} wants to add to your shell's start-up.")
    } else if path.starts_with(".config/autostart/") || path.starts_with(".config/systemd/user/") {
        format!("{app} wants to start when you log in.")
    } else if !links.is_empty() {
        format!("{app} wants to open {links}.")
    } else {
        format!("{app} wants to add a menu entry.")
    }
}

/// The lines `new` has that `old` doesn't (a shell file's edit).
pub fn added_lines(old: &str, new: &str) -> Vec<String> {
    let mut have: Vec<&str> = old.lines().collect();
    new.lines()
        .filter(|l| match have.iter().position(|h| h == l) {
            Some(i) => {
                have.swap_remove(i);
                false
            }
            None => true,
        })
        .map(String::from)
        .collect()
}

const ROOM: &str = "/run/current-system/sw/bin/gimbal-room";

/// A menu or autostart entry with its program named another way (M54 D).
/// An app that writes its own entry names the file it runs as, which on
/// Gimbal OS is one version's, outside its room and without its settings.
/// `name_of` gives the lasting command for such a file. `None` when nothing
/// in the entry needs changing.
pub fn by_name(text: &str, name_of: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut changed = false;
    let mut out = String::new();
    for l in text.lines() {
        let new = l
            .split_once('=')
            .filter(|(k, _)| matches!(k.trim(), "Exec" | "TryExec"))
            .and_then(|(k, v)| {
                let v = v.trim_start();
                let (program, rest) = match v.strip_prefix('"').and_then(|q| q.split_once('"')) {
                    Some(quoted) => quoted,
                    None => v.split_at(v.find(char::is_whitespace).unwrap_or(v.len())),
                };
                Some(format!("{k}={}{rest}", name_of(program)?))
            });
        changed |= new.is_some();
        out.push_str(new.as_deref().unwrap_or(l));
        out.push('\n');
    }
    changed.then_some(out)
}

/// A menu or autostart entry that starts through the app's room, whatever
/// it said: every `Exec` goes through `gimbal-room`, and the keys that
/// start something another way are left out.
pub fn desktop_through_room(text: &str, app: &str) -> String {
    let mut out = String::new();
    for l in text.lines() {
        let t = l.trim_start();
        let key = t.split('=').next().unwrap_or_default().trim();
        if matches!(key, "DBusActivatable" | "TryExec" | "Path")
            || key.starts_with("X-KDE-")
            || key.starts_with("Exec[")
        {
            continue;
        }
        if key == "Exec"
            && let Some((_, cmd)) = t.split_once('=')
        {
            let cmd = cmd.trim();
            let own = format!("{ROOM} run {app} -- ");
            if cmd.starts_with(&own) {
                out.push_str(l);
            } else {
                out.push_str(&format!("Exec={own}{cmd}"));
            }
        } else {
            out.push_str(l);
        }
        out.push('\n');
    }
    out
}

/// A user service that starts through the app's room. Only plain keys are
/// kept: an `Environment=` line would act on `gimbal-room` itself, outside
/// the room.
pub fn unit_through_room(text: &str, app: &str) -> String {
    const KEEP: &[&str] = &[
        "Description",
        "Documentation",
        "After",
        "Before",
        "Wants",
        "PartOf",
        "Type",
        "Restart",
        "RestartSec",
        "WantedBy",
        "OnCalendar",
        "OnBootSec",
        "OnStartupSec",
        "OnUnitActiveSec",
        "Persistent",
        "Unit",
    ];
    let joined = text.replace("\\\n", " ");
    let mut out = String::new();
    for l in joined.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            out.push_str(t);
        } else if let Some((k, v)) = t.split_once('=') {
            let k = k.trim();
            if k.starts_with("Exec") {
                let v = v.trim().trim_start_matches(['@', '-', ':', '+', '!', '|']);
                out.push_str(&format!("{k}={ROOM} run {app} -- {v}"));
            } else if KEEP.contains(&k) {
                out.push_str(t);
            } else {
                continue;
            }
        } else {
            continue;
        }
        out.push('\n');
    }
    out
}

/// "Gimbal is watching what Zoom reaches before it starts blocking." and
/// whether it's time to offer turning it on (Part G).
pub fn ready_to_turn_on(mode: Mode, first_run: Option<u64>, now: u64) -> bool {
    mode == Mode::Recording
        && first_run.is_some_and(|f| now.saturating_sub(f) >= WATCH_DAYS as u64 * 24 * 3600)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: EventKind, what: &str) -> Event {
        Event {
            at: 1,
            kind,
            what: what.into(),
            detail: String::new(),
            blocked: true,
        }
    }

    #[test]
    fn a_room_holds_the_folders_around_its_places() {
        assert_eq!(
            between([
                ".config/systemd/user",
                ".local/share/a/b",
                ".ssh",
                ".config/x"
            ]),
            [".config/systemd", ".local/share", ".local/share/a"]
        );
        let made = made(&[".cargo/bin".into()]);
        for p in [".ssh", ".config/git", ".cargo/bin", ".config/systemd/user"] {
            assert!(made.iter().any(|m| m == p), "{p}");
        }
        // A file, and only ever in the app's own folder.
        assert!(!made.iter().any(|m| m == ".gitconfig"));
        assert!(system_refused(false).contains(&"io.github.kcanady21.*"));
        assert_eq!(system_refused(true), ["org.freedesktop.Flatpak.*"]);
    }

    #[test]
    fn modes_defaults_and_changes() {
        let mut r = Rooms::parse(None).unwrap();
        assert_eq!(r.mode("zoom"), Mode::Recording, "watching first");
        assert_eq!(r.mode("command-hermes"), Mode::On, "a locker is on");
        assert_eq!(r.mode("claude-desktop"), Mode::Off, "sudo in its terminal");
        assert_eq!(
            r.mode("antigravity"),
            Mode::Off,
            "antigravity tar id matches RUNS_COMMANDS"
        );
        assert_eq!(
            Rooms::parse(Some(r#"{"schema":1,"default":"on"}"#))
                .unwrap()
                .mode("code"),
            Mode::On,
            "On for every app means every app"
        );
        let mode = |app: &str, mode| Change::Mode {
            app: app.into(),
            mode,
        };
        r.apply(&mode("zoom", Mode::On)).unwrap();
        r.apply(&Change::Allow {
            app: "zoom".into(),
            what: ".ssh".into(),
        })
        .unwrap();
        r.apply(&Change::Default { mode: Mode::On }).unwrap();
        let back = Rooms::parse(Some(&r.to_json())).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.mode("slack"), Mode::On);
        assert!(back.allows("zoom", ".ssh") && !back.allows("slack", ".ssh"));
        r.apply(&Change::Forbid {
            app: "zoom".into(),
            what: ".ssh".into(),
        })
        .unwrap();
        assert!(!r.allows("zoom", ".ssh"));
        r.apply(&mode("command-x", Mode::Off)).unwrap();
        assert_eq!(r.mode("command-x"), Mode::Off);
        r.apply(&Change::Forget { app: "zoom".into() }).unwrap();
        assert!(!r.apps.contains_key("zoom"));
        for bad in [
            mode("../x", Mode::Off),
            mode("", Mode::Off),
            mode("-x", Mode::Off),
            Change::Default { mode: Mode::Off },
            Change::Allow {
                app: "zoom".into(),
                what: "Documents".into(),
            },
            Change::Allow {
                app: "zoom".into(),
                what: "../../etc".into(),
            },
        ] {
            assert!(r.apply(&bad).is_err(), "{bad:?}");
        }
        assert!(Rooms::parse(Some("{")).is_err());
        assert!(Rooms::parse(Some(r#"{"schema":9}"#)).is_err());
    }

    #[test]
    fn an_app_sees_its_own_places_and_what_was_allowed() {
        let mut r = Rooms::default();
        let hid =
            |r: &Rooms, app: &str| -> Vec<&str> { hidden(r, app).iter().map(|p| p.path).collect() };
        assert!(hid(&r, "zoom").contains(&".config/discord"));
        assert!(!hid(&r, "discord").contains(&".config/discord"));
        assert!(hid(&r, "discord").contains(&".ssh"));
        // Only exact ids: a name that looks like it isn't enough.
        assert!(hid(&r, "discord-helper").contains(&".config/discord"));
        r.apply(&Change::Allow {
            app: "rstudio".into(),
            what: ".ssh".into(),
        })
        .unwrap();
        assert!(!hid(&r, "rstudio").contains(&".ssh"));
        assert!(refused(&r, "rstudio").contains(&"org.freedesktop.secrets"));
        r.apply(&Change::Allow {
            app: "rstudio".into(),
            what: KEYRING.into(),
        })
        .unwrap();
        let names = refused(&r, "rstudio");
        assert!(!names.contains(&"org.freedesktop.secrets"));
        assert!(names.contains(&"org.freedesktop.systemd1"), "never that");
    }

    #[test]
    fn the_runtime_folder_shows_only_what_apps_need() {
        for ok in [
            "pipewire-0",
            "pipewire-0-manager.lock",
            "pulse",
            "dconf",
            "doc",
        ] {
            assert!(runtime_shown(ok), "{ok}");
        }
        for no in [
            "wayland-0",
            "wayland-0.lock",
            "systemd",
            "bus",
            "mango",
            "mango-3841.sock",
            "keyring",
            "gcr",
            "gnupg",
            "noctalia-wayland-0.sock",
            "gimbal-ai",
            "ssh-agent",
            "varlink",
            "docker.sock",
            "nixos",
        ] {
            assert!(!runtime_shown(no), "{no}");
        }
    }

    #[test]
    fn words_and_the_log() {
        let e = ev(EventKind::Place, ".ssh");
        assert_eq!(
            notice("Zoom", &e),
            "Zoom tried to read your SSH keys. Blocked."
        );
        assert_eq!(e.allow(), Some(".ssh"));
        let k = ev(EventKind::Bus, "org.freedesktop.secrets");
        assert_eq!(
            notice("Slack", &k),
            "Slack asked for your saved passwords. Blocked."
        );
        assert_eq!(k.allow(), Some(KEYRING));
        assert_eq!(ev(EventKind::Bus, "org.freedesktop.systemd1").allow(), None);
        assert!(notice("X", &ev(EventKind::Bus, "com.mitchellh.ghostty")).contains("a terminal"));
        assert_eq!(log_line(&e), "Opened your SSH keys · Blocked");
        let mut later = e.clone();
        later.at = 9;
        let log = [&e, &k, &later]
            .map(|e| serde_json::to_string(e).unwrap())
            .join("\n");
        let s = summary(&format!("{log}\nnot json\n"));
        assert_eq!(s, [later, k], "newest first, each thing once");
        assert!(say_again(None, 5) && !say_again(Some(5), 6) && say_again(Some(0), 90_000));
        assert!(!worth_saying(".ssh", "known_hosts") && worth_saying(".ssh", "id_rsa"));
        assert!(ready_to_turn_on(Mode::Recording, Some(0), 15 * 86_400));
        assert!(!ready_to_turn_on(Mode::Recording, Some(0), 13 * 86_400));
        assert!(!ready_to_turn_on(Mode::On, Some(0), 99 * 86_400));
    }

    #[test]
    fn desktop_words_and_their_log_lines() {
        for word in DESKTOP {
            assert!(allowable(word));
            assert!(!allowed_words(word).is_empty());
            let mut rooms = Rooms::default();
            rooms
                .apply(&Change::Allow {
                    app: "zoom".into(),
                    what: (*word).into(),
                })
                .unwrap();
            assert!(rooms.allows("zoom", word));
        }
        let clipboard = ev(EventKind::Desktop, CLIPBOARD);
        assert_eq!(clipboard.allow(), Some(CLIPBOARD));
        assert_eq!(
            notice("Zoom", &clipboard),
            "Zoom tried to read what you copied while you were using another app. Blocked. Copy and paste still work."
        );
        assert_eq!(
            log_line(&ev(EventKind::Desktop, SCREEN)),
            "Saw your screen · Blocked"
        );
        let mut allowed = ev(EventKind::Desktop, SCREEN);
        allowed.blocked = false;
        assert_eq!(log_line(&allowed), "Saw your screen · Allowed");
        let mut uinput = ev(EventKind::Desktop, TYPING);
        uinput.detail = "uinput".into();
        assert_eq!(
            notice("Zoom", &uinput),
            "Zoom tried to make a keyboard of its own, to type for you. Blocked."
        );
        let new_log = serde_json::to_string(&clipboard).unwrap();
        assert_eq!(summary(&new_log), [clipboard]);
        assert!(
            summary("{\"at\":1,\"kind\":\"future\",\"what\":\"x\",\"blocked\":true}\n").is_empty()
        );

        let rooms = Rooms::default();
        let base = mode_line_with("Zoom", "zoom", Mode::On, &rooms, false);
        assert!(!base.contains("type in other windows"));
        let limited = mode_line_with("Zoom", "zoom", Mode::On, &rooms, true);
        assert!(limited.contains("can't type in other windows"));
        assert!(limited.contains("read the clipboard in the background"));
        let mut allowed = Rooms::default();
        allowed
            .apply(&Change::Allow {
                app: "zoom".into(),
                what: TYPING.into(),
            })
            .unwrap();
        assert!(
            !mode_line_with("Zoom", "zoom", Mode::On, &allowed, true).contains("It also can't")
        );
    }

    #[test]
    fn an_entry_names_the_command_not_one_version() {
        let name_of = |p: &str| {
            p.starts_with("/nix/store/old-vibe")
                .then(|| "/sw/bin/vibe".to_string())
        };
        // Vibe's own, on Dec 23, 2026.
        let own = "[Desktop Entry]\nType=Application\nName=Vibe\nTryExec=/nix/store/old-vibe-1.13.0/opt/Vibe/le-chat-desktop\nExec=/nix/store/old-vibe-1.13.0/opt/Vibe/le-chat-desktop --autostart\nTerminal=false\nX-GNOME-Autostart-enabled=true\n";
        let fixed = by_name(own, &name_of).unwrap();
        assert_eq!(
            fixed,
            "[Desktop Entry]\nType=Application\nName=Vibe\nTryExec=/sw/bin/vibe\nExec=/sw/bin/vibe --autostart\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
        );
        assert_eq!(by_name(&fixed, &name_of), None, "once is enough");
        assert_eq!(
            by_name("Exec=\"/nix/store/old-vibe-1/My App/x\" %U\n", &name_of).as_deref(),
            Some("Exec=/sw/bin/vibe %U\n")
        );
        assert_eq!(
            by_name("Exec=zoom --hide\nName=/nix/store/old-vibe\n", &name_of),
            None
        );
    }

    #[test]
    fn what_an_app_wants_to_start_goes_through_its_room() {
        let d = desktop_through_room(
            "[Desktop Entry]\nName=Zoom\nExec=/opt/zoom/zoom --hide %U\nTryExec=/x\nPath=/evil\nDBusActivatable=true\n[Desktop Action a]\nExec=zoom --new\n",
            "zoom",
        );
        assert_eq!(d.matches(&format!("Exec={ROOM} run zoom -- ")).count(), 2);
        assert!(!d.contains("DBusActivatable") && !d.contains("TryExec") && !d.contains("Path="));
        assert_eq!(desktop_through_room(&d, "zoom"), d, "once is enough");
        let u = unit_through_room(
            "[Unit]\nDescription=x\n[Service]\nEnvironment=LD_PRELOAD=/evil.so\nEnvironmentFile=/x\nExecStartPre=-/bin/a\nExecStart=+/opt/x/agent \\\n  --run\nBindPaths=/\n[Install]\nWantedBy=default.target\n",
            "x",
        );
        assert!(
            !u.contains("LD_PRELOAD") && !u.contains("BindPaths") && !u.contains("EnvironmentFile")
        );
        assert!(
            u.contains(&format!("ExecStart={ROOM} run x -- /opt/x/agent    --run")),
            "{u}"
        );
        assert!(u.contains(&format!("ExecStartPre={ROOM} run x -- /bin/a")));
        assert!(u.contains("WantedBy=default.target"));
    }

    #[test]
    fn caught_changes_say_what_they_want() {
        let c = Caught {
            path: ".local/share/applications/nxm.desktop".into(),
            text: "[Desktop Entry]\nMimeType=x-scheme-handler/nxm;application/zip;\n".into(),
            at: 0,
            denied: false,
        };
        assert_eq!(c.links(), ["nxm links", "application/zip"]);
        assert_eq!(
            caught_words("Amethyst", &c.path, "nxm links"),
            "Amethyst wants to open nxm links."
        );
        assert_eq!(
            caught_words("Zoom", ".config/autostart/zoom.desktop", ""),
            "Zoom wants to start when you log in."
        );
        assert_eq!(
            caught_words("PengVIn", ".bashrc", ""),
            "PengVIn wants to add to your shell's start-up."
        );
        assert_eq!(added_lines("a\nb\n", "a\nnew\nb\nb\n"), ["new", "b"]);
    }
}
