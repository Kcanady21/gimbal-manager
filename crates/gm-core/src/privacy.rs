// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Privacy (gimbal-manager-prompts/M18-privacy.md): what a
//! sandboxed (Flatpak) app may do, as switches; the overrides and
//! permission-store entries that change it; the Trash cleanup's rules; the
//! words.
//!
//! Flatpak's permissions come from `flatpak info --show-permissions APP`
//! (the app's own with the person's overrides applied), its `[Context]`
//! section. A switch is changed with `flatpak override --user` (Flatpak
//! 1.18.4 writes e.g. `devices=!dri;`), so only this person's copy of the
//! app changes. Location and running in the background are the portal's
//! permission store (`location`/`location`, `background`/`background`).

use std::collections::BTreeMap;

/// The switches, in the dialog's order: (id, title, subtitle).
pub const SWITCHES: [(&str, &str, &str); 6] = [
    (
        "devices",
        "Camera and other devices",
        "Webcams, game controllers and USB devices",
    ),
    (
        "sound",
        "Sound and microphone",
        "Flatpak can't allow one without the other",
    ),
    ("network", "Network", "The internet and your local network"),
    (
        "files",
        "Your files",
        "Read and change everything in your home folder",
    ),
    ("location", "Location", "Where this computer is"),
    (
        "background",
        "Run in the background",
        "Keep running with no window open, and start at login if it asks. Off: stopped when its last window closes.",
    ),
];

/// An app's `[Context]` section: key → its `;`-separated values.
pub fn context(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    let mut in_context = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_context = line == "[Context]";
            continue;
        }
        if !in_context {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            out.insert(
                k.trim().to_string(),
                v.split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect(),
            );
        }
    }
    out
}

fn has(ctx: &BTreeMap<String, Vec<String>>, key: &str, value: &str) -> bool {
    ctx.get(key).is_some_and(|v| v.iter().any(|x| x == value))
}

/// The file switch is on for read-write access to the whole home folder or
/// the whole system (`home`, `host`, without `:ro`).
fn has_files(ctx: &BTreeMap<String, Vec<String>>) -> bool {
    ctx.get("filesystems").is_some_and(|v| {
        v.iter()
            .any(|f| f == "home" || f == "host" || f == "home:rw" || f == "host:rw")
    })
}

/// The portal store's state for an app in one table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stored {
    /// No entry: the app is asked (location) or allowed (background).
    #[default]
    Unset,
    Allowed,
    Denied,
}

/// What an app may do now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Permissions {
    pub devices: bool,
    pub sound: bool,
    pub network: bool,
    pub files: bool,
    pub location: Stored,
    pub background: Stored,
}

impl Permissions {
    pub fn read(show_permissions: &str, location: Stored, background: Stored) -> Permissions {
        let ctx = context(show_permissions);
        Permissions {
            devices: has(&ctx, "devices", "all"),
            sound: has(&ctx, "sockets", "pulseaudio"),
            network: has(&ctx, "shared", "network"),
            files: has_files(&ctx),
            location,
            background,
        }
    }

    /// A switch's state; location shows on only when allowed, background
    /// unless denied.
    pub fn get(&self, id: &str) -> bool {
        match id {
            "devices" => self.devices,
            "sound" => self.sound,
            "network" => self.network,
            "files" => self.files,
            "location" => self.location == Stored::Allowed,
            "background" => self.background != Stored::Denied,
            _ => false,
        }
    }

    /// The row's subtitle: what it may use.
    pub fn summary(&self) -> String {
        let mut on = Vec::new();
        if self.devices {
            on.push("camera and devices");
        }
        if self.sound {
            on.push("sound and microphone");
        }
        if self.network {
            on.push("network");
        }
        if self.files {
            on.push("your files");
        }
        if self.location == Stored::Allowed {
            on.push("location");
        }
        match on.as_slice() {
            [] => "Uses none of these".to_string(),
            [one] => format!("Uses {one}"),
            [rest @ .., last] => format!("Uses {} and {last}", rest.join(", ")),
        }
    }
}

/// `flatpak override --user` arguments for a switch (before the app id).
/// `None` for the store's switches.
pub fn override_args(id: &str, on: bool) -> Option<Vec<&'static str>> {
    Some(match (id, on) {
        ("devices", true) => vec!["--device=all"],
        ("devices", false) => vec!["--nodevice=all"],
        ("sound", true) => vec!["--socket=pulseaudio"],
        ("sound", false) => vec!["--nosocket=pulseaudio"],
        ("network", true) => vec!["--share=network"],
        ("network", false) => vec!["--unshare=network"],
        ("files", true) => vec!["--filesystem=home"],
        ("files", false) => vec!["--nofilesystem=home", "--nofilesystem=host"],
        _ => return None,
    })
}

/// The permission store's table and entry for a switch: (table, id,
/// value). Location stores an accuracy and a time; `NONE` denies it.
pub fn store_entry(id: &str, on: bool) -> Option<(&'static str, &'static str, Vec<String>)> {
    match id {
        "location" => Some((
            "location",
            "location",
            vec![if on { "EXACT" } else { "NONE" }.to_string(), "0".into()],
        )),
        "background" => Some((
            "background",
            "background",
            vec![if on { "yes" } else { "no" }.to_string()],
        )),
        _ => None,
    }
}

/// A store entry's value in words of `Stored`.
pub fn stored(table: &str, value: Option<&[String]>) -> Stored {
    let Some(v) = value.and_then(|v| v.first()) else {
        return Stored::Unset;
    };
    match (table, v.as_str()) {
        ("location", "NONE") | (_, "no") => Stored::Denied,
        _ => Stored::Allowed,
    }
}

/// The Trash cleanup's ages in days, and the default.
pub const TRASH_DAYS: [u32; 3] = [7, 30, 90];
pub const TRASH_DEFAULT: u32 = 30;
/// Its rules file under `~/.config/user-tmpfiles.d`.
pub const TRASH_RULES: &str = "gimbal-trash.conf";

/// The rules: systemd's daily user cleanup deletes what was trashed more
/// than `days` ago, and its `.trashinfo` (both by the time they were
/// trashed: a rename sets the change time).
pub fn trash_rules(days: u32) -> String {
    format!(
        "# Written by Gimbal Manager (Settings → Privacy): empty the Trash of things\n# trashed more than {days} days ago. systemd's daily user cleanup runs it.\ne %h/.local/share/Trash/files - - - {days}d\ne %h/.local/share/Trash/info - - - {days}d\n"
    )
}

/// The age in the rules file, if it's Gimbal's.
pub fn trash_days(text: &str) -> Option<u32> {
    text.lines()
        .filter(|l| l.starts_with("e %h/.local/share/Trash/files"))
        .find_map(|l| l.split_whitespace().nth(5)?.strip_suffix('d')?.parse().ok())
}

/// History's ages (`recent-files-max-age`): -1 is always.
pub const HISTORY_AGES: [(i32, &str); 3] = [(7, "7 days"), (30, "30 days"), (-1, "Always")];

/// The nearest history age's index.
pub fn history_index(age: i32) -> usize {
    if age < 0 {
        return 2;
    }
    if age <= 7 { 0 } else { 1 }
}

/// How many files `recently-used.xbel` lists.
pub fn recent_count(xbel: &str) -> usize {
    xbel.matches("<bookmark ").count()
}

/// An empty `recently-used.xbel` (GTK reloads it when it changes).
pub const EMPTY_XBEL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\"\n      xmlns:bookmark=\"http://www.freedesktop.org/standards/desktop-bookmarks\"\n      xmlns:mime=\"http://www.freedesktop.org/standards/shared-mime-info\"\n>\n</xbel>\n";

/// "12 files", "1 file", "Nothing yet".
pub fn recent_words(n: usize) -> String {
    match n {
        0 => "Nothing remembered".to_string(),
        1 => "1 file remembered".to_string(),
        n => format!("{n} files remembered"),
    }
}

/// The location row.
pub fn location_words(on: bool) -> (&'static str, &'static str) {
    if on {
        (
            "Location services are on",
            "Automatic time zone uses them. Sandboxed apps ask first; each one's answer is in its permissions above.",
        )
    } else {
        (
            "Location services are off",
            "Automatic time zone can't follow where you are.",
        )
    }
}

/// The note above the apps (PR2).
pub const SANDBOX_NOTE: &str = "Apps from Flathub run in a sandbox, and these switches limit them. Gimbal OS's own apps, NixOS apps and imported .deb apps aren't sandboxed: they can use the camera, microphone and your files like any program you run.";

#[cfg(test)]
mod tests {
    use super::*;

    /// Moonlight on the laptop, Dec 7.
    const MOONLIGHT: &str = "[Context]\nshared=ipc;network;\nsockets=fallback-x11;pulseaudio;wayland;\ndevices=all;\nfilesystems=host-os:ro;xdg-config/kdeglobals:ro;xdg-run/gamescope-0;\nunset-environment=LIBVA_DRIVER_NAME;LIBVA_DRIVERS_PATH;\n\n[Session Bus Policy]\ncom.canonical.AppMenu.Registrar=talk\n\n[Environment]\nQT_QUICK_CONTROLS_STYLE=Material\n";

    /// Flatseal in the VM with the overrides step 0 made.
    const FLATSEAL_OVERRIDDEN: &str = "[Context]\nshared=ipc;network;\nsockets=fallback-x11;wayland;x11;\nfilesystems=home;xdg-data/flatpak/overrides:create;/var/lib/flatpak/app:ro;xdg-data/flatpak/app:ro;\n\n[Session Bus Policy]\norg.gnome.Software=talk\n";

    #[test]
    fn permissions_from_real_apps() {
        let m = Permissions::read(MOONLIGHT, Stored::Unset, Stored::Unset);
        assert!(m.devices && m.sound && m.network);
        assert!(!m.files, "host-os:ro isn't your files");
        assert!(!m.get("location") && m.get("background"));
        assert_eq!(
            m.summary(),
            "Uses camera and devices, sound and microphone and network"
        );
        let f = Permissions::read(FLATSEAL_OVERRIDDEN, Stored::Denied, Stored::Denied);
        assert!(!f.devices && !f.sound && f.network && f.files);
        assert!(!f.get("background"));
        assert_eq!(f.summary(), "Uses network and your files");
        let none = Permissions::read("[Context]\nshared=ipc;\n", Stored::Unset, Stored::Unset);
        assert_eq!(none.summary(), "Uses none of these");
        // Only [Context] counts.
        assert!(context("[Environment]\ndevices=all;\n").is_empty());
    }

    #[test]
    fn switches_to_overrides_and_store_entries() {
        assert_eq!(
            override_args("devices", false),
            Some(vec!["--nodevice=all"])
        );
        assert_eq!(
            override_args("sound", true),
            Some(vec!["--socket=pulseaudio"])
        );
        assert_eq!(
            override_args("network", false),
            Some(vec!["--unshare=network"])
        );
        assert_eq!(
            override_args("files", false),
            Some(vec!["--nofilesystem=home", "--nofilesystem=host"])
        );
        assert_eq!(override_args("location", true), None);
        assert_eq!(
            store_entry("location", false),
            Some(("location", "location", vec!["NONE".into(), "0".into()]))
        );
        assert_eq!(
            store_entry("background", true),
            Some(("background", "background", vec!["yes".into()]))
        );
        assert_eq!(store_entry("network", true), None);
        assert_eq!(
            stored("location", Some(&["NONE".into(), "0".into()])),
            Stored::Denied
        );
        assert_eq!(
            stored("location", Some(&["EXACT".into(), "1".into()])),
            Stored::Allowed
        );
        assert_eq!(stored("background", Some(&["no".into()])), Stored::Denied);
        assert_eq!(stored("background", None), Stored::Unset);
        assert_eq!(SWITCHES.len(), 6);
    }

    #[test]
    fn the_trash_rules_both_ways() {
        let r = trash_rules(30);
        assert!(r.contains(
            "e %h/.local/share/Trash/files - - - 30d\ne %h/.local/share/Trash/info - - - 30d\n"
        ));
        assert_eq!(trash_days(&r), Some(30));
        assert_eq!(trash_days(&trash_rules(7)), Some(7));
        assert_eq!(trash_days("e /tmp - - - 3d\n"), None);
        assert_eq!(trash_days(""), None);
    }

    #[test]
    fn history_and_location_words() {
        assert_eq!(history_index(-1), 2);
        assert_eq!(history_index(7), 0);
        assert_eq!(history_index(30), 1);
        assert_eq!(history_index(14), 1);
        assert_eq!(
            recent_count("<xbel><bookmark href=\"a\"/><bookmark href=\"b\"/></xbel>"),
            2
        );
        assert_eq!(recent_count(EMPTY_XBEL), 0);
        assert_eq!(recent_words(2), "2 files remembered");
        assert_eq!(recent_words(1), "1 file remembered");
        assert_eq!(recent_words(0), "Nothing remembered");
        assert_eq!(location_words(true).0, "Location services are on");
        assert!(SANDBOX_NOTE.contains("aren't sandboxed"));
    }
}
