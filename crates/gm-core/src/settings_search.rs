// SPDX-License-Identifier: GPL-3.0-or-later
//! Searching Settings (Kyle, Dec 9: "Gimbal Manager doesn't have any way to
//! search its settings"). Every page, and the settings on it by the title
//! the page shows, with plain words people might type instead ("wallpaper",
//! "dark mode", "resolution"). A hit names its page; picking a setting opens
//! the page at that setting. The UI test
//! `every_searchable_setting_is_on_its_page` keeps the titles here in step
//! with the pages. No I/O.

use crate::search::fold;

/// A page of Settings, by its tag in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub tag: &'static str,
    pub title: &'static str,
    /// Other words for the page, space-separated.
    pub words: &'static str,
}

/// A setting on a page: a group, or a row (inside a group, or anywhere on
/// the page when `group` is empty), by the titles the page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub page: &'static str,
    pub group: &'static str,
    /// Empty for the group itself.
    pub row: &'static str,
    /// What a result says, when the row's or group's own title isn't clear
    /// alone ("Speed" twice on Mouse & touchpad).
    pub label: &'static str,
    /// Other words for the setting, space-separated.
    pub words: &'static str,
}

impl Setting {
    /// What a result says.
    pub fn title(&self) -> &'static str {
        if !self.label.is_empty() {
            self.label
        } else if !self.row.is_empty() {
            self.row
        } else {
            self.group
        }
    }
}

/// One search result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub page: Page,
    /// `None` for the page itself.
    pub setting: Option<Setting>,
}

impl Hit {
    /// What the result says.
    pub fn title(&self) -> &'static str {
        self.setting.map_or(self.page.title, |s| s.title())
    }
}

const fn p(tag: &'static str, title: &'static str, words: &'static str) -> Page {
    Page { tag, title, words }
}

/// A setting whose title says it all.
const fn s(
    page: &'static str,
    group: &'static str,
    row: &'static str,
    words: &'static str,
) -> Setting {
    Setting {
        page,
        group,
        row,
        label: "",
        words,
    }
}

/// A setting shown as `label`.
const fn named(
    label: &'static str,
    page: &'static str,
    group: &'static str,
    row: &'static str,
    words: &'static str,
) -> Setting {
    Setting {
        page,
        group,
        row,
        label,
        words,
    }
}

/// At most this many results.
pub const MAX_HITS: usize = 40;

/// The sidebar's pages, in its order.
pub const PAGES: &[Page] = &[
    p(
        "wifi",
        "Wi-Fi",
        "wireless wlan internet network hotspot eduroam password",
    ),
    p(
        "network",
        "Network",
        "ethernet wired vpn wireguard openvpn ip address dns tailscale internet connection lan",
    ),
    p(
        "sharing",
        "Sharing",
        "ssh remote login samba smb share folders sunshine remote desktop stream moonlight",
    ),
    p(
        "firewall",
        "Firewall",
        "ports security open port block incoming",
    ),
    p(
        "displays",
        "Displays",
        "monitor screen resolution scale refresh rate hz rotate mirror arrange",
    ),
    p(
        "graphics",
        "Graphics & gaming",
        "gpu graphics card nvidia amd intel driver games steam gamemode proton gamescope",
    ),
    p(
        "appearance",
        "Appearance",
        "theme dark mode light colors wallpaper background fonts cursor pointer windows borders gaps blur look",
    ),
    p(
        "sound",
        "Sound",
        "audio volume speakers headphones microphone mic output input mute",
    ),
    p(
        "bluetooth",
        "Bluetooth",
        "pair headphones earbuds wireless devices",
    ),
    p("printers", "Printers", "print printer cups"),
    p(
        "keyboard",
        "Keyboard",
        "layout typing input repeat caps lock compose accents shortcuts hotkeys keys",
    ),
    p(
        "mouse",
        "Mouse & touchpad",
        "touchpad trackpad pointer cursor scroll click tap gestures swipe",
    ),
    p(
        "accessibility",
        "Accessibility",
        "a11y vision large text zoom contrast bigger cursor motion",
    ),
    p(
        "privacy",
        "Privacy",
        "permissions recent files history trash location flatpak sandbox",
    ),
    p(
        "power",
        "Power",
        "battery sleep suspend hibernate lid idle screen off energy performance saver",
    ),
    p(
        "users",
        "Users",
        "accounts password login fingerprint people user",
    ),
    p(
        "time",
        "Time & language",
        "date clock zone timezone language locale region formats computer name hostname",
    ),
    p(
        "default-apps",
        "Default apps",
        "browser email mail open with file types associations",
    ),
    p("startup", "Startup apps", "autostart login launch start"),
    p(
        "drives",
        "Drives",
        "disks mount partitions usb external encryption",
    ),
    p(
        "storage",
        "Storage",
        "disk space free space cleanup clean garbage cache trash",
    ),
    p(
        "export",
        "Export & restore",
        "backup migrate move copy restore transfer",
    ),
    p(
        "history",
        "History",
        "rollback undo go back generations earlier system changes",
    ),
    p(
        "about",
        "About",
        "system info version hardware cpu processor memory ram firmware bios kernel",
    ),
];

/// The settings on each page.
pub const SETTINGS: &[Setting] = &[
    s("wifi", "", "Wi-Fi", "turn on off airplane wireless"),
    s("wifi", "Networks", "", "nearby available connect join"),
    s("network", "Connections", "", "ethernet wired lan cable"),
    s("network", "VPN", "", "wireguard openvpn ipsec openconnect"),
    s("network", "VPN", "Add a VPN…", "wireguard openvpn import"),
    s("network", "Tailscale", "", "tailnet"),
    s(
        "network",
        "Tailscale",
        "Exit node",
        "tailscale vpn mullvad country region fastest server",
    ),
    s(
        "network",
        "Tailscale",
        "Show on the top bar",
        "tailscale exit node vpn mullvad bar panel",
    ),
    s("sharing", "Remote login", "", "ssh"),
    named(
        "SSH keys",
        "sharing",
        "Your keys",
        "",
        "authorized keys public key",
    ),
    s(
        "sharing",
        "Shared folders",
        "",
        "samba smb windows share network",
    ),
    s(
        "sharing",
        "Remote desktop",
        "",
        "sunshine moonlight stream games",
    ),
    s(
        "sharing",
        "Remote desktop",
        "Remote desktop sign-in",
        "sunshine password user name change forgot",
    ),
    s(
        "firewall",
        "This network",
        "Treat as a home network",
        "trusted private",
    ),
    s("firewall", "Open on this computer", "", "ports open"),
    s("firewall", "Your openings", "Open a port…", "allow port"),
    s(
        "displays",
        "Arrangement",
        "",
        "arrange position multiple monitors",
    ),
    s("displays", "Screen", "Resolution", "size pixels"),
    s("displays", "Screen", "Refresh rate", "hz fps"),
    s("displays", "Screen", "Scale", "zoom size hidpi bigger"),
    s(
        "displays",
        "Screen",
        "Rotation",
        "rotate portrait orientation",
    ),
    s(
        "displays",
        "Screen",
        "Use this screen",
        "turn off monitor disable",
    ),
    named(
        "Mirror screens",
        "displays",
        "Screen",
        "Show the same picture on",
        "mirror duplicate same",
    ),
    s(
        "displays",
        "Screen",
        "Custom resolutions",
        "custom resolution mode size pixels add",
    ),
    s(
        "graphics",
        "Desktop",
        "Draw the desktop with",
        "gpu card switch",
    ),
    s("graphics", "Graphics cards", "", "gpu"),
    s("graphics", "Gaming", "", "games steam"),
    s("graphics", "Gaming", "GameMode", "performance"),
    s(
        "graphics",
        "Gaming",
        "Frame rate overlay in Steam games",
        "fps mangohud",
    ),
    s(
        "graphics",
        "Gaming",
        "GE-Proton in Steam",
        "proton windows games",
    ),
    s("graphics", "Gaming", "Gamescope", "scaling"),
    s(
        "graphics",
        "Gaming",
        "Steam at the login screen",
        "big picture console",
    ),
    s(
        "appearance",
        "Style",
        "Light or dark",
        "dark mode theme night",
    ),
    s("appearance", "Style", "Colors", "accent colour theme"),
    s("appearance", "Style", "Wallpaper", "background picture"),
    s(
        "appearance",
        "Style",
        "Flatpak apps use this style",
        "theme flathub gtk",
    ),
    s("appearance", "Fonts", "", "text typeface"),
    s("appearance", "Your fonts", "Add fonts…", "install font"),
    named("Pointer style", "appearance", "Pointer", "", "cursor theme"),
    s(
        "appearance",
        "Title bar buttons",
        "",
        "minimize maximize close",
    ),
    s("appearance", "Windows", "", "window look"),
    s("appearance", "Windows", "Border width", "outline"),
    s(
        "appearance",
        "Windows",
        "Corner roundness",
        "rounded corners radius",
    ),
    s("appearance", "Windows", "Gaps between windows", "spacing"),
    s(
        "appearance",
        "Windows",
        "Gaps around the edges",
        "margin spacing",
    ),
    s(
        "appearance",
        "Windows",
        "Show what's behind see-through windows",
        "transparency transparent blur opacity",
    ),
    s("sound", "Output", "", "speakers headphones"),
    named(
        "Output volume",
        "sound",
        "Output",
        "Volume",
        "loud speakers",
    ),
    s("sound", "Output", "Balance", "left right"),
    s("sound", "Output", "Test the speakers", ""),
    s(
        "sound",
        "Output",
        "Allow louder than 100 %",
        "boost amplify",
    ),
    s("sound", "Input", "", "microphone mic recording"),
    named(
        "Microphone volume",
        "sound",
        "Input",
        "Volume",
        "mic input level",
    ),
    s("sound", "Apps playing sound", "", "per app volume"),
    s("sound", "Devices", "", "sound cards profiles"),
    s("bluetooth", "", "Bluetooth", "turn on off"),
    s("bluetooth", "", "This computer's name", ""),
    s("bluetooth", "My devices", "", "paired"),
    s("bluetooth", "", "Add a device…", "pair connect"),
    s(
        "bluetooth",
        "",
        "Let a phone or computer find this one…",
        "discoverable visible",
    ),
    s("printers", "Printers", "", ""),
    s("printers", "", "Add a printer…", "network ip address"),
    s(
        "keyboard",
        "",
        "Keyboard shortcuts",
        "hotkeys keybindings super keys",
    ),
    named(
        "Keyboard layouts",
        "keyboard",
        "Layouts",
        "",
        "language input qwerty azerty dvorak",
    ),
    s("keyboard", "Key repeat", "", "held delay speed"),
    s("keyboard", "Special keys", "Caps Lock key", "escape ctrl"),
    s(
        "keyboard",
        "Special keys",
        "Compose key",
        "special characters",
    ),
    s(
        "keyboard",
        "Special keys",
        "Num Lock on at start",
        "numlock number pad",
    ),
    s(
        "keyboard",
        "Accents",
        "Hold a key for accents",
        "diacritics special characters",
    ),
    named(
        "Touchpad speed",
        "mouse",
        "Touchpad",
        "Speed",
        "sensitivity",
    ),
    s("mouse", "Touchpad", "Tap to click", ""),
    named(
        "Touchpad natural scrolling",
        "mouse",
        "Touchpad",
        "Natural scrolling",
        "reverse invert direction",
    ),
    s("mouse", "Touchpad", "Scroll with", "two finger edge"),
    s("mouse", "Touchpad", "Right-click", "secondary click corner"),
    s("mouse", "Touchpad", "Off while typing", "disable palm"),
    s("mouse", "Touchpad swipes", "", "gestures"),
    named("Mouse speed", "mouse", "Mouse", "Speed", "sensitivity dpi"),
    s("mouse", "Mouse", "Pointer acceleration", "accel"),
    named(
        "Mouse natural scrolling",
        "mouse",
        "Mouse",
        "Natural scrolling",
        "reverse invert wheel",
    ),
    s("mouse", "Mouse", "Left-handed", "swap buttons"),
    s("mouse", "", "Middle click pastes", "paste"),
    s(
        "accessibility",
        "Seeing",
        "Text size",
        "bigger larger font zoom",
    ),
    s("accessibility", "Seeing", "High contrast", ""),
    s(
        "accessibility",
        "Seeing",
        "Pointer size",
        "cursor bigger larger",
    ),
    s(
        "accessibility",
        "Seeing",
        "Shake to find the pointer",
        "cursor locate",
    ),
    s(
        "accessibility",
        "Seeing",
        "Reduce animation",
        "motion animations",
    ),
    named(
        "App permissions",
        "privacy",
        "Sandboxed apps",
        "",
        "flatpak permissions camera microphone files",
    ),
    s(
        "privacy",
        "Rooms",
        "Apps you haven't set",
        "room block watch passwords keys ssh downloaded apps",
    ),
    s(
        "privacy",
        "Rooms",
        "Pause room apps",
        "freeze stop downloaded apps",
    ),
    s(
        "privacy",
        "History",
        "Remember recently used files",
        "recent",
    ),
    s("privacy", "History", "Clear history…", "recent delete"),
    s(
        "privacy",
        "Clean up automatically",
        "Empty the Trash automatically",
        "delete",
    ),
    named(
        "Location services",
        "privacy",
        "Location",
        "",
        "gps geoclue",
    ),
    s("power", "Battery", "", "charge"),
    s(
        "power",
        "Battery",
        "Preserve battery health",
        "charge limit",
    ),
    s(
        "power",
        "Power mode",
        "",
        "performance balanced saver profile",
    ),
    s(
        "power",
        "When the lid is closed",
        "",
        "laptop sleep suspend",
    ),
    s(
        "power",
        "When the lid is closed",
        "Hibernate after sleeping for",
        "hibernate",
    ),
    s("power", "", "Power button", ""),
    s(
        "power",
        "When idle",
        "",
        "screen off lock sleep timeout blank",
    ),
    s("users", "You", "Your name", "full name display"),
    s("users", "You", "Password", "change password"),
    s(
        "users",
        "You",
        "Log in automatically",
        "autologin automatic login",
    ),
    s("users", "Fingerprints", "", "fingerprint reader unlock"),
    s("users", "Other people", "", "accounts add user"),
    s(
        "time",
        "Time",
        "Set the time zone automatically",
        "timezone automatic",
    ),
    s("time", "Time", "Time zone", "timezone"),
    s("time", "Time", "Clock", "ntp internet time sync"),
    s(
        "time",
        "Language & formats",
        "Language",
        "locale translation",
    ),
    s(
        "time",
        "Language & formats",
        "Formats",
        "region date number currency units",
    ),
    named("Computer name", "time", "This computer", "Name", "hostname"),
    s(
        "default-apps",
        "Open with",
        "Web browser",
        "browser firefox chrome",
    ),
    s("default-apps", "Open with", "Email", "mail"),
    s("default-apps", "Open with", "Folders", "file manager"),
    s("default-apps", "Open with", "PDFs", "pdf reader"),
    s(
        "default-apps",
        "Open with",
        "Images",
        "photos pictures viewer",
    ),
    s("default-apps", "Open with", "Music", "audio player"),
    s("default-apps", "Open with", "Video", "movies player"),
    s("default-apps", "Open with", "Text files", "editor"),
    s("default-apps", "", "Other file types…", "file types"),
    s("startup", "Your startup apps", "", "login"),
    named("Add a startup app", "startup", "", "Add an app…", "login"),
    s("storage", "System drive", "", "disk usage space"),
    s("storage", "Free up space", "", "clean cleanup"),
    named(
        "Remove earlier systems",
        "storage",
        "Free up space",
        "Earlier systems",
        "generations old",
    ),
    named(
        "Empty the Trash",
        "storage",
        "Free up space",
        "Trash",
        "delete",
    ),
    s("storage", "Caches and build folders", "", "cache"),
    s("export", "Export", "Export…", "backup"),
    s("export", "Restore", "Restore…", "backup"),
    s(
        "history",
        "Go back to an earlier system",
        "",
        "rollback undo previous",
    ),
    named(
        "Mark a system as known good",
        "history",
        "Go back to an earlier system",
        "Earlier systems",
        "star keep working last boot menu",
    ),
    s(
        "history",
        "Change history",
        "Keep a history of system changes",
        "log",
    ),
    s("about", "This computer", "", "hardware specs"),
    s("about", "Software", "", "version"),
    s("about", "Software", "Welcome & tour…", "welcome tour new"),
    s("about", "", "Copy details", "system information"),
    s("about", "Firmware", "", "bios uefi update fwupd"),
];

/// Gimbal Manager's other tabs, found by name, never by what's in them
/// (M40: "automatic updates" finds the Library, where each app has its
/// switch, not every app). The tag is the tab's name in the window. AI &
/// Agents is the AI tab (AI1): found by its name alone, so with AI off
/// nothing else about the assistant is offered (D16).
pub const TABS: &[Page] = &[
    p(
        "library",
        "Library",
        "automatic updates auto-update update all installed apps",
    ),
    // M41: the Library's "When you install an app" row, at the top of its
    // apps.
    p(
        "library-versions",
        "When you install an app",
        "stable up to date most latest newest versions releases",
    ),
    p(
        "ai",
        "AI & Agents",
        "ai assistant claude chatgpt llm model agents",
    ),
    // AI2: the AI tab's Local AI section, found by its name only, and only
    // while AI is on (the window leaves it out otherwise, D16).
    p(
        "local-ai",
        "Local AI",
        "local ai models engines gguf ollama llama maya lm studio vllm strata default model context size unload calibrate calibration largest context",
    ),
];

/// The window's tab a tab entry opens (Local AI is a section of the AI
/// tab).
pub fn tab_of(tag: &str) -> &str {
    match tag {
        "local-ai" => "ai",
        "library-versions" => "library",
        t => t,
    }
}

/// Entries shown only while AI is on (D16).
pub fn needs_ai(tag: &str) -> bool {
    tag == "local-ai"
}

/// Whether a hit's tag is a tab, not a Settings page.
pub fn is_tab(tag: &str) -> bool {
    TABS.iter().any(|t| t.tag == tag)
}

/// The page with this tag.
pub fn page(tag: &str) -> Option<Page> {
    PAGES.iter().copied().find(|p| p.tag == tag)
}

/// Whether a query word matches text: the start of one of its words, or,
/// for four letters or more, anywhere in it ("tooth" finds "Bluetooth").
fn word_in(word: &str, text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .any(|w| w.starts_with(word))
        || (word.chars().count() >= 4 && text.contains(word))
}

/// How well `words` (folded) match a title and its other words; 0 is not
/// at all. Every word must match somewhere in `title`, `other` or `context`,
/// and at least one in `title` or `other`.
fn score(query: &str, words: &[String], title: &str, other: &str, context: &str) -> u32 {
    let title = fold(title);
    let other = fold(other);
    let context = fold(context);
    let mut own = false;
    for w in words {
        if word_in(w, &title) || word_in(w, &other) {
            own = true;
        } else if !word_in(w, &context) {
            return 0;
        }
    }
    if !own {
        return 0;
    }
    if title == query {
        100
    } else if title.starts_with(query) {
        80
    } else if words.iter().all(|w| word_in(w, &title)) {
        60
    } else if words.iter().any(|w| word_in(w, &title)) {
        40
    } else {
        20
    }
}

/// Pages and settings matching `text`, best first, then in the sidebar's
/// order. Empty text finds nothing.
pub fn query(text: &str) -> Vec<Hit> {
    let folded = fold(text.trim());
    let words: Vec<String> = folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let query = words.join(" ");
    let mut scored: Vec<(u32, usize, Hit)> = Vec::new();
    for (i, p) in PAGES.iter().enumerate() {
        // A page found by its name is a little ahead of its settings; found
        // only by its other words, a little behind the setting they're for
        // ("hostname" is Computer name before Time & language).
        let s = match score(&query, &words, p.title, p.words, "") {
            0 => continue,
            20 => 19,
            n => n + 1,
        };
        scored.push((
            s,
            i * 1000,
            Hit {
                page: *p,
                setting: None,
            },
        ));
    }
    for (j, t) in TABS.iter().enumerate() {
        let s = match score(&query, &words, t.title, t.words, "") {
            0 => continue,
            20 => 19,
            n => n + 1,
        };
        scored.push((
            s,
            (PAGES.len() + j) * 1000,
            Hit {
                page: *t,
                setting: None,
            },
        ));
    }
    for (j, s) in SETTINGS.iter().enumerate() {
        let Some(p) = page(s.page) else { continue };
        let at = PAGES.iter().position(|x| x.tag == p.tag).unwrap_or(0);
        let own = format!("{} {}", s.row, s.words);
        let context = format!("{} {}", p.title, s.group);
        let n = score(&query, &words, s.title(), &own, &context);
        if n > 0 {
            scored.push((
                n,
                at * 1000 + j + 1,
                Hit {
                    page: p,
                    setting: Some(*s),
                },
            ));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored
        .into_iter()
        .map(|(_, _, h)| h)
        .take(MAX_HITS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_updates_finds_the_library_tab_once() {
        for text in ["automatic updates", "auto update", "Library"] {
            let hits = query(text);
            assert_eq!(hits.len(), 1, "{text}: {:?}", hits);
            assert_eq!(hits[0].page.tag, "library");
            assert!(hits[0].setting.is_none());
            assert!(is_tab(hits[0].page.tag));
        }
        assert!(!is_tab("wifi"));
    }

    #[test]
    fn stable_and_up_to_date_find_the_librarys_version_row() {
        for text in ["stable", "up to date", "versions", "most up to date"] {
            let hits = query(text);
            assert!(
                hits.iter().any(|h| h.page.tag == "library-versions"),
                "{text}: {hits:?}"
            );
        }
        assert_eq!(tab_of("library-versions"), "library");
        assert!(is_tab("library-versions"));
    }

    fn titles(text: &str) -> Vec<String> {
        query(text)
            .iter()
            .map(|h| format!("{} · {}", h.title(), h.page.title))
            .collect()
    }

    fn first(text: &str) -> String {
        titles(text).into_iter().next().unwrap_or_default()
    }

    #[test]
    fn nothing_typed_finds_nothing() {
        assert!(query("").is_empty());
        assert!(query("  ·  ").is_empty());
    }

    #[test]
    fn a_page_by_its_name_comes_first() {
        assert_eq!(first("sound"), "Sound · Sound");
        assert_eq!(first("Bluetooth"), "Bluetooth · Bluetooth");
        assert_eq!(first("time"), "Time & language · Time & language");
    }

    #[test]
    fn a_setting_by_its_title() {
        assert_eq!(first("text size"), "Text size · Accessibility");
        assert_eq!(first("wallpaper"), "Wallpaper · Appearance");
        assert_eq!(first("resolution"), "Resolution · Displays");
    }

    #[test]
    fn other_words_find_it_too() {
        assert_eq!(first("dark mode"), "Light or dark · Appearance");
        assert_eq!(first("hostname"), "Computer name · Time & language");
        assert_eq!(first("mic"), "Microphone volume · Sound");
        assert!(titles("mic").contains(&"Input · Sound".to_owned()));
        assert!(titles("vpn").contains(&"VPN · Network".to_owned()));
        assert!(titles("cursor").contains(&"Pointer size · Accessibility".to_owned()));
    }

    #[test]
    fn the_page_narrows_a_title_that_repeats() {
        assert_eq!(first("touchpad speed"), "Touchpad speed · Mouse & touchpad");
        assert_eq!(first("mouse speed"), "Mouse speed · Mouse & touchpad");
        assert_eq!(first("microphone volume"), "Microphone volume · Sound");
    }

    #[test]
    fn case_and_accents_dont_matter_and_parts_of_words_do() {
        assert_eq!(first("WALLPAPER"), "Wallpaper · Appearance");
        assert_eq!(first("wallp"), "Wallpaper · Appearance");
        assert_eq!(first("fìrewall"), "Firewall · Firewall");
        // Four letters or more match inside a word.
        assert_eq!(first("tooth"), "Bluetooth · Bluetooth");
    }

    #[test]
    fn every_word_must_match() {
        assert!(query("wallpaper zzzz").is_empty());
        assert!(query("xylophone").is_empty());
    }

    #[test]
    fn the_index_is_whole_and_in_step() {
        let mut seen = std::collections::HashSet::new();
        for page in PAGES {
            assert!(seen.insert(page.tag), "{} twice", page.tag);
        }
        let mut shown = std::collections::HashSet::new();
        for s in SETTINGS {
            assert!(
                page(s.page).is_some(),
                "{} has no page {}",
                s.title(),
                s.page
            );
            assert!(!s.group.is_empty() || !s.row.is_empty());
            assert!(
                shown.insert((s.page, s.title())),
                "{} twice on {}",
                s.title(),
                s.page
            );
        }
        assert!(query("e").len() <= MAX_HITS);
    }

    /// AI & Agents is found by its name alone: with AI off, nothing else
    /// about the assistant is shown (D16). It is the AI tab now (AI1).
    #[test]
    fn ai_and_agents_is_only_its_page() {
        assert!(
            SETTINGS
                .iter()
                .all(|s| s.page != "ai" && s.page != "agents")
        );
        assert!(page("agents").is_none() && page("ai").is_none());
        for text in ["assistant", "agents", "claude", "AI & Agents"] {
            assert_eq!(titles(text), ["AI & Agents · AI & Agents"], "{text}");
            assert!(is_tab(query(text)[0].page.tag));
            assert_eq!(query(text)[0].page.tag, "ai");
        }
        // "ai" also starts Wi-Fi's "airplane"; the AI tab comes first.
        assert_eq!(first("ai"), "AI & Agents · AI & Agents");
    }

    /// AI2: "models" and the engines' names find Local AI by its name, a
    /// section of the AI tab shown only while AI is on.
    #[test]
    fn local_ai_is_found_by_its_name_and_opens_the_ai_tab() {
        for text in [
            "models",
            "local ai",
            "ollama",
            "gguf",
            "lm studio",
            "strata",
        ] {
            assert_eq!(titles(text), ["Local AI · Local AI"], "{text}");
        }
        // AI4: its settings' words.
        for text in ["default model", "context size", "unload"] {
            assert_eq!(first(text), "Local AI · Local AI", "{text}");
        }
        // AI4b: calibration's.
        for text in ["calibrate", "largest context"] {
            assert_eq!(first(text), "Local AI · Local AI", "{text}");
        }
        assert_eq!(tab_of("local-ai"), "ai");
        assert_eq!(tab_of("library"), "library");
        assert!(needs_ai("local-ai") && !needs_ai("ai"));
    }
}
