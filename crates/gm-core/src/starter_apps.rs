// SPDX-License-Identifier: GPL-3.0-or-later
//! The welcome's starter apps (gimbal-manager-prompts/M29-welcome.md, WL3-
//! WL5): a fixed list, so showing it needs no network, each app with one
//! source picked by the Store's rule (D13 with P5f and A12): a Gimbal recipe
//! when the app needs system setup, else NixOS's package, else the
//! developer's `.deb`, else an AppImage, else Flathub, else an install
//! command. Every attribute, id and link was checked against the pinned
//! nixpkgs (gimbald's package list), Flathub and the vendors on Dec 8
//! (`../gimbal-nix-prompts/m29-logs/sources.txt`); `scripts/
//! check-starter-apps.sh` checks them again. No I/O.

use crate::apps::Apps;
use crate::deb_update::{AptSource, GitHubSource};

/// The apps page's groups, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Games,
    Browsers,
    Chat,
    Office,
    Science,
    Ai,
    Creative,
    Connect,
    Utilities,
}

impl Group {
    pub const ALL: [Group; 9] = [
        Group::Games,
        Group::Browsers,
        Group::Chat,
        Group::Office,
        Group::Science,
        Group::Ai,
        Group::Creative,
        Group::Connect,
        Group::Utilities,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Group::Games => "Games",
            Group::Browsers => "Web browsers",
            Group::Chat => "Chat & calls",
            Group::Office => "Office & notes",
            Group::Science => "Science & coding",
            Group::Ai => "AI",
            Group::Creative => "Creative & media",
            Group::Connect => "Connect & share",
            Group::Utilities => "Utilities",
        }
    }

    /// The icon shown when an app has none of its own.
    pub fn icon(self) -> &'static str {
        match self {
            Group::Games => "applications-games-symbolic",
            Group::Browsers => "web-browser-symbolic",
            Group::Chat => "user-available-symbolic",
            Group::Office => "x-office-document-symbolic",
            Group::Science => "utilities-terminal-symbolic",
            Group::Ai => "starred-symbolic",
            Group::Creative => "applications-graphics-symbolic",
            Group::Connect => "network-workgroup-symbolic",
            Group::Utilities => "applications-utilities-symbolic",
        }
    }
}

/// A Gimbal setting that stands in for an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// Settings → Sharing's remote desktop (M21): Sunshine.
    RemoteDesktop,
}

/// Where one starter app comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A Gimbal recipe (gimbal-nix `recipes/`), by id.
    Recipe(&'static str),
    /// A top-level nixpkgs attribute in gimbald's package list.
    Nixpkgs(&'static str),
    /// The developer's `.deb` from its apt repository: repo, dist,
    /// component, package.
    DebApt(&'static str, &'static str, &'static str, &'static str),
    /// The developer's `.deb` from its GitHub releases: `owner/name` and
    /// the asset's name with its version as `*`.
    DebGitHub(&'static str, &'static str),
    /// The developer's `.deb` from a link that always leads to the newest
    /// one, its file name saying the version (Posit's RStudio).
    DebLatest(&'static str),
    /// An AppImage from GitHub releases: `owner/name` and the asset pattern.
    AppImageGitHub(&'static str, &'static str),
    /// A Flathub id.
    Flathub(&'static str),
    /// An install command, run in the sandbox as the person (P6).
    Command(&'static str),
    Setting(Setting),
}

impl Source {
    /// The small label beside the app, in the Store's words.
    pub fn label(&self) -> &'static str {
        match self {
            Source::Recipe(_) => "NixOS, set up by Gimbal",
            Source::Nixpkgs(_) => "NixOS",
            Source::DebApt(..) | Source::DebGitHub(..) | Source::DebLatest(_) => {
                "From the developer (.deb)"
            }
            Source::AppImageGitHub(..) => "AppImage",
            Source::Flathub(_) => "Flathub",
            Source::Command(_) => "Install command",
            Source::Setting(_) => "Gimbal setting",
        }
    }

    /// The order the welcome installs in (WL5): everything that changes the
    /// system goes to gimbald in one rebuild first, then the settings,
    /// Flatpaks, and install commands last (they may ask questions).
    pub fn stage(&self) -> Stage {
        match self {
            Source::Recipe(_)
            | Source::Nixpkgs(_)
            | Source::DebApt(..)
            | Source::DebGitHub(..)
            | Source::DebLatest(_)
            | Source::AppImageGitHub(..) => Stage::System,
            Source::Setting(_) => Stage::Setting,
            Source::Flathub(_) => Stage::Flatpak,
            Source::Command(_) => Stage::Command,
        }
    }

    /// The `.deb` update source the Store already knows how to read.
    pub fn deb_source(&self) -> Option<crate::deb_update::Source> {
        match *self {
            Source::DebApt(repo, dist, component, _) => {
                Some(crate::deb_update::Source::Apt(AptSource {
                    repo: repo.into(),
                    dist: dist.into(),
                    component: component.into(),
                }))
            }
            Source::DebLatest(url) => Some(crate::deb_update::Source::Latest(url.into())),
            Source::DebGitHub(repo, asset) => {
                Some(crate::deb_update::Source::GitHub(GitHubSource {
                    repo: repo.into(),
                    asset: asset.into(),
                }))
            }
            _ => None,
        }
    }
}

/// The welcome's install stages, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    System,
    Setting,
    Flatpak,
    Command,
}

/// One app on the welcome's apps page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarterApp {
    /// Unique in the list; also the widget name's end.
    pub id: &'static str,
    pub name: &'static str,
    pub line: &'static str,
    pub group: Group,
    pub source: Source,
    /// A Flathub id whose cached catalog icon is shown (the app's own
    /// icon), or empty for the group's.
    pub icon: &'static str,
    /// The package name a `.deb` installs as, for "Installed".
    pub deb_package: &'static str,
    /// Ways to install an install-command app, the first the default
    /// (Hermes: its desktop app, or the terminal only; M36). Empty: just
    /// its source.
    pub variants: &'static [Variant],
}

/// One way to install a command app (M36): the welcome's dropdown label
/// and the command it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variant {
    pub label: &'static str,
    /// What it installs, one sentence for the run's dialogs.
    pub line: &'static str,
    /// What to do once it's installed, after "Installed · " on the
    /// welcome's Done page (Hermes asks its questions when first opened).
    pub next: &'static str,
    pub command: &'static str,
}

/// Hermes's installer, without its own setup and background service
/// (Kyle, M36: they're asked when Hermes is first opened; the sandbox can't
/// make a login service, and a free-tier claim made in a throwaway home is a
/// surprise). `--include-desktop` builds its desktop app, and `hermes
/// desktop --build-only` (the build already up to date) writes its menu
/// entry and icons, which the installer itself doesn't.
pub const HERMES_DESKTOP: &str = "curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash -s -- --skip-setup --no-gateway-service --include-desktop && \"$HOME/.local/bin/hermes\" desktop --build-only";
pub const HERMES_TERMINAL: &str = "curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash -s -- --skip-setup --no-gateway-service";

const fn app(
    id: &'static str,
    name: &'static str,
    line: &'static str,
    group: Group,
    source: Source,
    icon: &'static str,
) -> StarterApp {
    StarterApp {
        id,
        name,
        line,
        group,
        source,
        icon,
        deb_package: "",
        variants: &[],
    }
}

use Group::*;
use Source::*;

/// Every starter app, in the page's order (Kyle's apps, Dec 8, plus common
/// Linux apps).
pub const LIST: &[StarterApp] = &[
    // Games
    app(
        "steam",
        "Steam",
        "Valve's game store and launcher.",
        Games,
        Recipe("steam"),
        "com.valvesoftware.Steam",
    ),
    app(
        "heroic",
        "Heroic Games Launcher",
        "Epic, GOG and Amazon games.",
        Games,
        Nixpkgs("heroic"),
        "com.heroicgameslauncher.hgl",
    ),
    app(
        "protonplus",
        "ProtonPlus",
        "Installs and updates Proton and Wine versions.",
        Games,
        Nixpkgs("protonplus"),
        "com.vysp3r.ProtonPlus",
    ),
    app(
        "amethyst",
        "Amethyst Mod Manager",
        "Mods for Bethesda games and many others.",
        Games,
        Nixpkgs("amethyst-mod-manager"),
        "",
    ),
    app(
        "lact",
        "LACT",
        "Graphics card control: clocks, power and fans.",
        Games,
        Recipe("lact"),
        "io.github.ilya_zlobintsev.LACT",
    ),
    app(
        "prismlauncher",
        "Prism Launcher",
        "Minecraft, with many instances and mods.",
        Games,
        Nixpkgs("prismlauncher"),
        "org.prismlauncher.PrismLauncher",
    ),
    app(
        "lutris",
        "Lutris",
        "Games from many stores and emulators in one place.",
        Games,
        Nixpkgs("lutris"),
        "net.lutris.Lutris",
    ),
    app(
        "bottles",
        "Bottles",
        "Runs Windows programs in their own spaces.",
        Games,
        Nixpkgs("bottles"),
        "com.usebottles.bottles",
    ),
    // Web browsers
    app(
        "firefox",
        "Firefox",
        "Mozilla's web browser.",
        Browsers,
        Nixpkgs("firefox"),
        "org.mozilla.firefox",
    ),
    app(
        "chromium",
        "Chromium",
        "The open-source browser behind Chrome.",
        Browsers,
        Nixpkgs("chromium"),
        "org.chromium.Chromium",
    ),
    app(
        "brave-origin",
        "Brave Origin",
        "Brave without its extra features.",
        Browsers,
        Nixpkgs("brave-origin"),
        "com.brave.Browser",
    ),
    app(
        "vivaldi",
        "Vivaldi",
        "A browser you can change every part of.",
        Browsers,
        Nixpkgs("vivaldi"),
        "com.vivaldi.Vivaldi",
    ),
    app(
        "brave",
        "Brave",
        "A browser that blocks ads and trackers.",
        Browsers,
        Nixpkgs("brave"),
        "com.brave.Browser",
    ),
    app(
        "google-chrome",
        "Google Chrome",
        "Google's web browser.",
        Browsers,
        Nixpkgs("google-chrome"),
        "com.google.Chrome",
    ),
    // Chat & calls
    app(
        "discord",
        "Discord",
        "Chat, voice and video for communities.",
        Chat,
        Nixpkgs("discord"),
        "com.discordapp.Discord",
    ),
    app(
        "signal",
        "Signal",
        "Private messages and calls.",
        Chat,
        Nixpkgs("signal-desktop"),
        "org.signal.Signal",
    ),
    app(
        "zoom",
        "Zoom",
        "Video meetings.",
        Chat,
        Nixpkgs("zoom-us"),
        "us.zoom.Zoom",
    ),
    app(
        "slack",
        "Slack",
        "Team chat.",
        Chat,
        Nixpkgs("slack"),
        "com.slack.Slack",
    ),
    app(
        "telegram",
        "Telegram",
        "Messages, groups and channels.",
        Chat,
        Nixpkgs("telegram-desktop"),
        "org.telegram.desktop",
    ),
    app(
        "element",
        "Element",
        "Chat on Matrix.",
        Chat,
        Nixpkgs("element-desktop"),
        "im.riot.Riot",
    ),
    app(
        "thunderbird",
        "Thunderbird",
        "Email, calendars and contacts.",
        Chat,
        Nixpkgs("thunderbird"),
        "org.mozilla.Thunderbird",
    ),
    // Office & notes
    app(
        "onlyoffice",
        "ONLYOFFICE",
        "Documents, spreadsheets and slides that open Microsoft Office files.",
        Office,
        Nixpkgs("onlyoffice-desktopeditors"),
        "org.onlyoffice.desktopeditors",
    ),
    app(
        "libreoffice",
        "LibreOffice",
        "A full office suite.",
        Office,
        Nixpkgs("libreoffice"),
        "org.libreoffice.LibreOffice",
    ),
    app(
        "obsidian",
        "Obsidian",
        "Notes in plain text files, linked together.",
        Office,
        Nixpkgs("obsidian"),
        "md.obsidian.Obsidian",
    ),
    // Flathub: nixpkgs 8ce6465's Zotero bundles a Firefox ESR marked
    // insecure, and Zotero ships no .deb (Kyle's desktop, Dec 9).
    app(
        "zotero",
        "Zotero",
        "Collects and cites your sources.",
        Office,
        Flathub("org.zotero.Zotero"),
        "org.zotero.Zotero",
    ),
    app(
        "joplin",
        "Joplin",
        "Notes and to-dos that sync.",
        Office,
        Nixpkgs("joplin-desktop"),
        "net.cozic.joplin_desktop",
    ),
    // Science & coding. R is Gimbal's R recipe (HANDOFF-16): R set up so
    // packages install as on any computer. RStudio needs it (`needs`).
    app(
        "r",
        "R",
        "R for statistics, set up so installing packages works as on any computer.",
        Science,
        Recipe("r"),
        "",
    ),
    // Posit's own .deb: nixpkgs 8ce6465's RStudio doesn't build (its
    // Quarto fails a pandoc version check; Kyle's desktop, Dec 9).
    StarterApp {
        deb_package: "rstudio",
        ..app(
            "rstudio",
            "RStudio",
            "An editor for R. Ticking it sets up R too.",
            Science,
            DebLatest(
                "https://rstudio.org/download/latest/stable/desktop/jammy/rstudio-latest-amd64.deb",
            ),
            "",
        )
    },
    app(
        "jetbrains-toolbox",
        "JetBrains Toolbox",
        "Installs and updates JetBrains' coding tools.",
        Science,
        Nixpkgs("jetbrains-toolbox"),
        "",
    ),
    app(
        "vscode",
        "Visual Studio Code",
        "Microsoft's code editor.",
        Science,
        Nixpkgs("vscode"),
        "com.visualstudio.code",
    ),
    app(
        "docker",
        "Docker",
        "Runs containers.",
        Science,
        Recipe("docker"),
        "",
    ),
    // AI
    StarterApp {
        deb_package: "claude-desktop",
        ..app(
            "claude",
            "Claude",
            "Anthropic's Claude desktop app.",
            Ai,
            DebApt(
                "https://downloads.claude.ai/claude-desktop/apt/stable",
                "stable",
                "main",
                "claude-desktop",
            ),
            "",
        )
    },
    app(
        "opencode",
        "OpenCode",
        "An AI coding agent in the terminal.",
        Ai,
        Nixpkgs("opencode"),
        "",
    ),
    StarterApp {
        variants: &[
            Variant {
                label: "Desktop app",
                line: "It installs Hermes's desktop app and its hermes command. Building the desktop app takes a few minutes.",
                next: "open Hermes Agent from your apps to set it up",
                command: HERMES_DESKTOP,
            },
            Variant {
                label: "Terminal only",
                line: "It installs only the hermes command, for a terminal.",
                next: "type hermes in a terminal to set it up",
                command: HERMES_TERMINAL,
            },
        ],
        ..app(
            "hermes",
            "Hermes Agent",
            "Nous Research's AI agent.",
            Ai,
            Command(HERMES_DESKTOP),
            "",
        )
    },
    app(
        "ollama",
        "Ollama",
        "Runs AI models on this computer.",
        Ai,
        Recipe("ollama"),
        "",
    ),
    // HANDOFF-17: asks which drive its models go on, then Maya's own setup.
    app(
        "maya",
        "Project Maya",
        "Runs big AI models on your own AMD graphics cards.",
        Ai,
        Recipe("maya"),
        "",
    ),
    // Creative & media
    app(
        "spotify",
        "Spotify",
        "Music and podcasts.",
        Creative,
        Nixpkgs("spotify"),
        "com.spotify.Client",
    ),
    app(
        "orca-slicer",
        "Orca Slicer",
        "Prepares 3D models for printing.",
        Creative,
        Nixpkgs("orca-slicer"),
        "io.github.softfever.OrcaSlicer",
    ),
    StarterApp {
        deb_package: "artcraft-launcher",
        ..app(
            "artcraft",
            "ArtCraft Launcher",
            "Installs and updates the Craft apps.",
            Creative,
            DebGitHub(
                "storytold/craft-launcher",
                "artcraft-launcher-*-linux-x86_64.deb",
            ),
            "",
        )
    },
    app(
        "obs",
        "OBS Studio",
        "Records and streams your screen.",
        Creative,
        Nixpkgs("obs-studio"),
        "com.obsproject.Studio",
    ),
    app(
        "vlc",
        "VLC",
        "Plays almost any video or music file.",
        Creative,
        Nixpkgs("vlc"),
        "org.videolan.VLC",
    ),
    app(
        "gimp",
        "GIMP",
        "Edits photos and images.",
        Creative,
        Nixpkgs("gimp"),
        "org.gimp.GIMP",
    ),
    app(
        "inkscape",
        "Inkscape",
        "Draws vector graphics.",
        Creative,
        Nixpkgs("inkscape"),
        "org.inkscape.Inkscape",
    ),
    app(
        "krita",
        "Krita",
        "Digital painting.",
        Creative,
        Nixpkgs("krita"),
        "org.kde.krita",
    ),
    app(
        "blender",
        "Blender",
        "3D modelling, animation and video.",
        Creative,
        Nixpkgs("blender"),
        "org.blender.Blender",
    ),
    app(
        "kdenlive",
        "Kdenlive",
        "Edits video.",
        Creative,
        Flathub("org.kde.kdenlive"),
        "org.kde.kdenlive",
    ),
    app(
        "audacity",
        "Audacity",
        "Records and edits sound.",
        Creative,
        Nixpkgs("audacity"),
        "org.audacityteam.Audacity",
    ),
    // Connect & share
    app(
        "tailscale",
        "Tailscale",
        "A private network between your devices.",
        Connect,
        Recipe("tailscale"),
        "",
    ),
    app(
        "sunshine",
        "Sunshine",
        "Streams this computer's screen to Moonlight.",
        Connect,
        Setting(Setting::RemoteDesktop),
        "dev.lizardbyte.app.Sunshine",
    ),
    app(
        "moonlight",
        "Moonlight",
        "Plays games streamed from another computer.",
        Connect,
        Nixpkgs("moonlight-qt"),
        "com.moonlight_stream.Moonlight",
    ),
    app(
        "syncthing",
        "Syncthing",
        "Keeps folders in step between your devices.",
        Connect,
        Recipe("syncthing"),
        "",
    ),
    app(
        "localsend",
        "LocalSend",
        "Sends files to nearby devices.",
        Connect,
        Nixpkgs("localsend"),
        "org.localsend.localsend_app",
    ),
    app(
        "mullvad",
        "Mullvad VPN",
        "Mullvad's VPN.",
        Connect,
        Recipe("mullvad-vpn"),
        "",
    ),
    app(
        "protonvpn",
        "Proton VPN",
        "Proton's VPN.",
        Connect,
        Recipe("proton-vpn"),
        "com.protonvpn.www",
    ),
    // Utilities
    app(
        "bitwarden",
        "Bitwarden",
        "A password manager.",
        Utilities,
        Nixpkgs("bitwarden-desktop"),
        "com.bitwarden.desktop",
    ),
    app(
        "keepassxc",
        "KeePassXC",
        "A password manager that keeps everything on this computer.",
        Utilities,
        Nixpkgs("keepassxc"),
        "org.keepassxc.KeePassXC",
    ),
    app(
        "proton-pass",
        "Proton Pass",
        "Proton's password manager.",
        Utilities,
        Nixpkgs("proton-pass"),
        "me.proton.Pass",
    ),
    app(
        "qbittorrent",
        "qBittorrent",
        "Downloads torrents.",
        Utilities,
        Nixpkgs("qbittorrent"),
        "org.qbittorrent.qBittorrent",
    ),
];

pub fn by_id(id: &str) -> Option<&'static StarterApp> {
    LIST.iter().find(|a| a.id == id)
}

/// The apps an app can't be installed without (HANDOFF-16, decision 10):
/// RStudio runs Gimbal's R, so ticking it ticks R.
pub fn needs(id: &str) -> &'static [&'static str] {
    match id {
        "rstudio" => &["r"],
        _ => &[],
    }
}

/// The apps that need this one (the rows that keep it ticked).
pub fn needed_by(id: &str) -> Vec<&'static str> {
    LIST.iter()
        .map(|a| a.id)
        .filter(|a| needs(a).contains(&id))
        .collect()
}

/// The ticked apps with what they need added, unless it's installed
/// already, in the list's order (R before RStudio).
pub fn with_needs(ids: &[&str], installed: &dyn Fn(&str) -> bool) -> Vec<&'static str> {
    let mut want: Vec<&str> = ids.to_vec();
    for id in ids {
        for n in needs(id) {
            if !installed(n) && !want.contains(n) {
                want.push(n);
            }
        }
    }
    LIST.iter()
        .map(|a| a.id)
        .filter(|a| want.contains(a))
        .collect()
}

/// What's installed already, as the page needs it.
#[derive(Clone, Copy)]
pub struct Installed<'a> {
    pub apps: &'a Apps,
    /// Flatpak ids installed (system or user).
    pub flatpaks: &'a [String],
    /// Remote desktop is on in Settings → Sharing.
    pub remote_desktop: bool,
    /// Commands on PATH or installed in the home folder, by program name.
    pub programs: &'a dyn Fn(&str) -> bool,
    /// The person's user name, for recipes (they're set up per person).
    pub user: &'a str,
}

impl StarterApp {
    /// Whether `command` is this app's install command, in any of its
    /// ways (the welcome finds the app from the plan's command).
    pub fn runs(&self, command: &str) -> bool {
        matches!(self.source, Command(c) if c == command)
            || self.variants.iter().any(|v| v.command == command)
    }

    /// The way `command` installs it, when it has variants.
    pub fn variant_of(&self, command: &str) -> Option<&'static Variant> {
        self.variants.iter().find(|v| v.command == command)
    }

    /// Whether this app is there already ("Installed", ticked and greyed).
    pub fn is_installed(&self, have: &Installed<'_>) -> bool {
        match self.source {
            Recipe(id) => have
                .apps
                .recipe(id)
                .is_some_and(|r| r.users.iter().any(|u| u == have.user)),
            Nixpkgs(attr) => have.apps.nix(attr).is_some(),
            DebApt(..) | DebGitHub(..) | DebLatest(_) => have.apps.deb(self.deb_package).is_some(),
            AppImageGitHub(..) => have
                .apps
                .appimages
                .iter()
                .any(|i| i.name.eq_ignore_ascii_case(self.name)),
            Flathub(id) => have.flatpaks.iter().any(|f| f == id),
            Command(_) => (have.programs)(self.id),
            Setting(Setting::RemoteDesktop) => have.remote_desktop,
        }
    }
}

/// What the welcome does with the ticked apps (WL5), in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// gimbald's `InstallMany` packages: (`nix` or `recipe`, id).
    pub packages: Vec<(String, String)>,
    /// Downloaded first, then given to the same `InstallMany`.
    pub downloads: Vec<&'static str>,
    pub settings: Vec<Setting>,
    pub flatpaks: Vec<String>,
    pub commands: Vec<String>,
    /// Every app, in install order, by id.
    pub order: Vec<&'static str>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Whether gimbald has anything to do (one password, one rebuild).
    pub fn needs_rebuild(&self) -> bool {
        !self.packages.is_empty() || !self.downloads.is_empty()
    }
}

/// The plan for the ticked apps (by id; unknown ids are ignored), each
/// app with variants in its first (default) way.
pub fn plan(ids: &[&str]) -> Plan {
    plan_picked(ids, |_| 0)
}

/// The plan, with `picked(id)` the variant chosen for an app that has
/// them (out of range: the default).
pub fn plan_picked(ids: &[&str], picked: impl Fn(&str) -> usize) -> Plan {
    let mut chosen: Vec<&StarterApp> = LIST.iter().filter(|a| ids.contains(&a.id)).collect();
    chosen.sort_by_key(|a| a.source.stage());
    let mut p = Plan::default();
    for a in chosen {
        p.order.push(a.id);
        match a.source {
            Recipe(id) => p.packages.push(("recipe".into(), id.into())),
            Nixpkgs(attr) => p.packages.push(("nix".into(), attr.into())),
            DebApt(..) | DebGitHub(..) | DebLatest(_) | AppImageGitHub(..) => {
                p.downloads.push(a.id)
            }
            Setting(s) => p.settings.push(s),
            Flathub(id) => p.flatpaks.push(id.into()),
            Command(c) => p
                .commands
                .push(a.variants.get(picked(a.id)).map_or(c, |v| v.command).into()),
        }
    }
    p
}

/// The button under the list: "Install 7 apps", "Install 1 app", or
/// "Skip" with nothing ticked.
pub fn button_label(ticked: usize) -> String {
    match ticked {
        0 => "Skip".into(),
        1 => "Install 1 app".into(),
        n => format!("Install {n} apps"),
    }
}

/// The Done page's line while apps install, and the notification at the end.
pub fn installing_line(n: usize) -> String {
    match n {
        1 => "1 app is installing. You can follow it in the Library.".into(),
        n => format!("{n} apps are installing. You can follow them in the Library."),
    }
}

/// "7 apps installed", or "6 apps installed, Zoom didn't" (WL5).
pub fn finished_line(done: &[&str], failed: &[&str]) -> String {
    let count = |n: usize| {
        if n == 1 {
            "1 app installed".to_string()
        } else {
            format!("{n} apps installed")
        }
    };
    match failed {
        [] => count(done.len()),
        [one] if done.is_empty() => format!("{one} didn't install"),
        _ if done.is_empty() => format!("{} didn't install", join_names(failed)),
        [one] => format!("{}, {one} didn't", count(done.len())),
        _ => format!("{}, {} didn't", count(done.len()), join_names(failed)),
    }
}

fn join_names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Matches the search box: name, line, group or source, any case.
pub fn matches(app: &StarterApp, text: &str) -> bool {
    let t = text.trim().to_lowercase();
    t.is_empty()
        || [app.name, app.line, app.group.title(), app.source.label()]
            .iter()
            .any(|s| s.to_lowercase().contains(&t))
}

/// The welcome's apps the Store's search can't find on its own (0.39.2): the
/// ones Gimbal installs its own way (an install command, a developer's
/// `.deb`, an AppImage), matched on their names. NixOS packages, recipes and
/// Flathub apps are in the search index already.
pub fn store_extras(text: &str) -> Vec<&'static StarterApp> {
    let t = text.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    LIST.iter()
        .filter(|app| {
            matches!(
                app.source,
                Source::Command(_)
                    | Source::DebApt(..)
                    | Source::DebGitHub(..)
                    | Source::DebLatest(_)
                    | Source::AppImageGitHub(..)
            )
        })
        .filter(|app| app.name.to_lowercase().contains(&t) || app.id.contains(t.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_store_finds_the_welcomes_own_source_apps() {
        let ids = |text: &str| store_extras(text).iter().map(|a| a.id).collect::<Vec<_>>();
        assert_eq!(ids("hermes"), ["hermes"]);
        assert_eq!(ids("RStudio"), ["rstudio"]);
        assert!(ids("").is_empty());
        // NixOS and Flathub apps come from the index, not from here.
        assert!(ids("firefox").is_empty());
        assert!(ids("zotero").is_empty());
    }

    #[test]
    fn hermes_installs_its_desktop_app_unless_told_terminal_only() {
        let hermes = by_id("hermes").unwrap();
        assert_eq!(hermes.source, Command(HERMES_DESKTOP));
        assert_eq!(plan(&["hermes"]).commands, [HERMES_DESKTOP]);
        assert_eq!(
            plan_picked(&["hermes", "claude"], |id| usize::from(id == "hermes")).commands,
            [HERMES_TERMINAL]
        );
        assert!(hermes.runs(HERMES_TERMINAL) && hermes.runs(HERMES_DESKTOP));
        assert_eq!(
            hermes.variant_of(HERMES_TERMINAL).map(|v| v.label),
            Some("Terminal only")
        );
        // Both skip Hermes's own setup and background service (M36).
        for v in hermes.variants {
            assert!(v.command.contains("--skip-setup --no-gateway-service"));
        }
        assert!(HERMES_DESKTOP.contains("--include-desktop && "));
        assert!(HERMES_DESKTOP.ends_with("desktop --build-only"));
        assert!(!HERMES_TERMINAL.contains("desktop"));
        // Only command apps have variants.
        for a in LIST {
            assert!(a.variants.is_empty() || matches!(a.source, Command(_)));
        }
    }

    #[test]
    fn every_group_has_apps_and_ids_are_unique() {
        for g in Group::ALL {
            assert!(LIST.iter().any(|a| a.group == g), "{g:?} is empty");
        }
        let ids: HashSet<_> = LIST.iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), LIST.len());
        // The page's order: groups as listed, never interleaved.
        let mut seen = Vec::new();
        for a in LIST {
            if seen.last() != Some(&a.group) {
                assert!(!seen.contains(&a.group), "{:?} split", a.group);
                seen.push(a.group);
            }
        }
        assert_eq!(seen, Group::ALL);
    }

    #[test]
    fn kyles_apps_are_all_there() {
        for name in [
            "Steam",
            "ONLYOFFICE",
            "ArtCraft Launcher",
            "Tailscale",
            "Sunshine",
            "Moonlight",
            "Brave Origin",
            "Zoom",
            "Claude",
            "OpenCode",
            "Hermes Agent",
            "Orca Slicer",
            "Spotify",
            "Discord",
            "Signal",
            "ProtonPlus",
            "LACT",
            "JetBrains Toolbox",
            "LibreOffice",
            "R",
            "RStudio",
            "Syncthing",
            "Heroic Games Launcher",
            "Amethyst Mod Manager",
            "Firefox",
            "Chromium",
            "Vivaldi",
        ] {
            assert!(LIST.iter().any(|a| a.name == name), "{name} missing");
        }
    }

    #[test]
    fn sources_are_well_formed() {
        for a in LIST {
            match a.source {
                Nixpkgs(attr) => {
                    assert!(
                        crate::packages::top_level(attr),
                        "{attr}: gimbald takes top-level only"
                    )
                }
                Recipe(id) => assert!(!id.is_empty()),
                DebApt(repo, dist, _, package) => {
                    assert!(repo.starts_with("https://") && !dist.is_empty());
                    assert_eq!(package, a.deb_package);
                }
                DebGitHub(repo, asset) => {
                    assert_eq!(repo.split('/').count(), 2);
                    assert!(asset.contains('*') && asset.ends_with(".deb"));
                    assert!(!a.deb_package.is_empty());
                }
                DebLatest(url) => {
                    assert!(url.starts_with("https://") && url.ends_with(".deb"));
                    assert!(!a.deb_package.is_empty());
                }
                AppImageGitHub(repo, asset) => {
                    assert_eq!(repo.split('/').count(), 2);
                    assert!(asset.contains('*'));
                }
                Flathub(id) => assert!(id.matches('.').count() >= 2),
                Command(c) => assert!(c.contains("https://")),
                Setting(_) => {}
            }
            assert!(!a.line.is_empty() && a.line.ends_with('.'), "{}", a.id);
        }
    }

    #[test]
    fn needs_setup_apps_are_recipes_never_packages() {
        // gimbal-nix apps.nix needsSetup: gimbald refuses these as packages.
        for attr in [
            "steam",
            "docker",
            "tailscale",
            "syncthing",
            "ollama",
            "sunshine",
            "lact",
            "mullvad-vpn",
            "proton-vpn",
        ] {
            assert!(
                !LIST.iter().any(|a| a.source == Nixpkgs(attr)),
                "{attr} must be a recipe or a setting"
            );
        }
    }

    #[test]
    fn the_plan_puts_the_system_first_and_commands_last() {
        let p = plan(&[
            "hermes", "kdenlive", "sunshine", "claude", "firefox", "steam", "nope",
        ]);
        assert_eq!(
            p.packages,
            vec![
                ("recipe".to_string(), "steam".to_string()),
                ("nix".to_string(), "firefox".to_string()),
            ]
        );
        assert_eq!(p.downloads, vec!["claude"]);
        assert_eq!(p.settings, vec![Setting::RemoteDesktop]);
        assert_eq!(p.flatpaks, vec!["org.kde.kdenlive".to_string()]);
        assert_eq!(p.commands.len(), 1);
        assert_eq!(p.order.first(), Some(&"steam"));
        assert_eq!(p.order.last(), Some(&"hermes"));
        assert!(p.needs_rebuild());
        let only_flatpak = plan(&["kdenlive"]);
        assert!(!only_flatpak.needs_rebuild() && !only_flatpak.is_empty());
        assert!(plan(&[]).is_empty());
    }

    #[test]
    fn rstudio_brings_r_and_r_installs_first() {
        assert_eq!(by_id("r").unwrap().source, Recipe("r"));
        assert_eq!(needs("rstudio"), ["r"]);
        assert_eq!(needed_by("r"), ["rstudio"]);
        assert!(needs("r").is_empty() && needed_by("rstudio").is_empty());
        let none = |_: &str| false;
        assert_eq!(with_needs(&["rstudio"], &none), ["r", "rstudio"]);
        assert_eq!(
            with_needs(&["rstudio", "firefox"], &none),
            ["firefox", "r", "rstudio"]
        );
        // R set up already: RStudio alone.
        assert_eq!(with_needs(&["rstudio"], &|id| id == "r"), ["rstudio"]);
        assert_eq!(with_needs(&["r"], &none), ["r"]);
        // One rebuild: R as a recipe, RStudio's .deb downloaded for the same
        // InstallMany, and R first in the order.
        let p = plan(&with_needs(&["rstudio"], &none));
        assert_eq!(p.packages, vec![("recipe".to_string(), "r".to_string())]);
        assert_eq!(p.downloads, vec!["rstudio"]);
        assert_eq!(p.order, vec!["r", "rstudio"]);
        assert!(p.needs_rebuild());
        let ticked_backwards = plan(&["rstudio", "r"]);
        assert_eq!(ticked_backwards.order, vec!["r", "rstudio"]);
    }

    #[test]
    fn installed_apps_are_found_by_their_kind() {
        let apps = Apps::parse(Some(
            r#"{"version":1,"nixpkgs":[{"attr":"firefox","name":"firefox","version":"1"}],
                "recipes":[{"id":"steam","name":"Steam","users":["kyle"]},{"id":"docker","name":"Docker","users":["bea"]}],
                "debs":[{"id":"claude-desktop","version":"1","maintainer":"","summary":"","file":"x.deb","sha256":"","size":1}]}"#,
        ))
        .unwrap();
        let programs = |p: &str| p == "hermes";
        let flatpaks = vec!["org.kde.kdenlive".to_string()];
        let have = Installed {
            apps: &apps,
            flatpaks: &flatpaks,
            remote_desktop: true,
            programs: &programs,
            user: "kyle",
        };
        let yes = |id| by_id(id).unwrap().is_installed(&have);
        assert!(yes("firefox") && yes("steam") && yes("claude") && yes("kdenlive"));
        assert!(yes("sunshine") && yes("hermes"));
        // Docker is set up for someone else, not for kyle.
        assert!(!yes("docker") && !yes("chromium") && !yes("artcraft"));
    }

    #[test]
    fn words() {
        assert_eq!(button_label(0), "Skip");
        assert_eq!(button_label(1), "Install 1 app");
        assert_eq!(button_label(7), "Install 7 apps");
        assert_eq!(finished_line(&["a"; 7], &[]), "7 apps installed");
        assert_eq!(
            finished_line(&["a"; 6], &["Zoom"]),
            "6 apps installed, Zoom didn't"
        );
        assert_eq!(
            finished_line(&["a"], &["Zoom", "R"]),
            "1 app installed, Zoom and R didn't"
        );
        assert_eq!(finished_line(&[], &["Zoom"]), "Zoom didn't install");
        assert_eq!(
            installing_line(3),
            "3 apps are installing. You can follow them in the Library."
        );
        let steam = by_id("steam").unwrap();
        assert!(matches(steam, "GAMES") && matches(steam, "valve") && matches(steam, ""));
        assert!(!matches(steam, "spreadsheet"));
    }
}
