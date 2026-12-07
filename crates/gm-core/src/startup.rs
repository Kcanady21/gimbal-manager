// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Startup apps (gimbal-manager-prompts/M19-startup-apps.md):
//! XDG autostart entries as the page shows them, and the files that change
//! them.
//!
//! On Gimbal, systemd's `systemd-xdg-autostart-generator` makes each entry
//! an `app-NAME@autostart.service` unit started at login. Found in the
//! build VM (Dec 7):
//! - `Hidden=true` in the person's `~/.config/autostart/NAME.desktop` (the
//!   same file name) stops a system entry;
//! - GNOME's `X-GNOME-Autostart-enabled=false` is ignored: the entry still
//!   starts;
//! - a drop-in with `ExecStartPre=sleep N` starts it N seconds later.

/// Gimbal's own pieces (SA3): not listed; turning them off breaks saved
/// passwords, user folders or location.
pub const GIMBAL_OWN: [&str; 6] = [
    "gnome-keyring-secrets.desktop",
    "gnome-keyring-pkcs11.desktop",
    "gnome-keyring-ssh.desktop",
    "xdg-user-dirs.desktop",
    "geoclue-demo-agent.desktop",
    "at-spi-dbus-bus.desktop",
];

/// The desktop name Mango sets (`XDG_CURRENT_DESKTOP`).
pub const DESKTOP: &str = "mango";

/// Start later's choices, in seconds.
pub const DELAYS: [u32; 4] = [0, 10, 30, 60];

/// The drop-in's file name.
pub const DROPIN: &str = "gimbal-delay.conf";

/// One `.desktop` file's keys that matter here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Desktop {
    pub name: String,
    pub icon: String,
    pub exec: String,
    pub hidden: bool,
    /// GNOME's `X-GNOME-Autostart-enabled=false` (ignored on Gimbal).
    pub gnome_disabled: bool,
    pub only_show_in: Vec<String>,
    pub not_show_in: Vec<String>,
}

/// Reads the `[Desktop Entry]` group.
pub fn parse(text: &str) -> Desktop {
    let mut d = Desktop::default();
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        let list = || {
            v.split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        };
        match k {
            "Name" => d.name = v.to_string(),
            "Icon" => d.icon = v.to_string(),
            "Exec" => d.exec = v.to_string(),
            "Hidden" => d.hidden = v.eq_ignore_ascii_case("true"),
            "X-GNOME-Autostart-enabled" => d.gnome_disabled = v.eq_ignore_ascii_case("false"),
            "OnlyShowIn" => d.only_show_in = list(),
            "NotShowIn" => d.not_show_in = list(),
            _ => {}
        }
    }
    d
}

/// Whether an entry applies on this desktop (`OnlyShowIn`/`NotShowIn`, as
/// the generator's condition checks `XDG_CURRENT_DESKTOP`).
pub fn applies(d: &Desktop, desktop: &str) -> bool {
    let is = |list: &[String]| list.iter().any(|x| x.eq_ignore_ascii_case(desktop));
    if !d.only_show_in.is_empty() && !is(&d.only_show_in) {
        return false;
    }
    !is(&d.not_show_in)
}

/// One startup app as the page shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The file name (`print-applet.desktop`).
    pub file: String,
    pub name: String,
    pub icon: String,
    /// Starts at login.
    pub on: bool,
    /// The system has an entry by this name (so off is an override).
    pub system: bool,
    /// The person has a file by this name.
    pub person: bool,
    /// The app's own off switch is set, but it starts anyway.
    pub gnome_disabled: bool,
    /// Written by the Background portal for this Flatpak app (`X-Flatpak`,
    /// M23): "Added by the app".
    pub flatpak: Option<String>,
}

impl Entry {
    /// The person added it (no system entry): Remove is offered.
    pub fn removable(&self) -> bool {
        self.person && !self.system
    }
}

/// The page's list: the person's files over the system's, by file name,
/// without Gimbal's own pieces and those that don't apply on Mango. A
/// person's override of a system entry still shows the system's name and
/// icon. Sorted by name.
pub fn entries(person: &[(String, String)], system: &[(String, String)]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut files: Vec<&String> = person.iter().chain(system.iter()).map(|(f, _)| f).collect();
    files.sort();
    files.dedup();
    for f in files {
        if GIMBAL_OWN.contains(&f.as_str()) {
            continue;
        }
        let p = person.iter().find(|(x, _)| x == f).map(|(_, t)| parse(t));
        let s = system.iter().find(|(x, _)| x == f).map(|(_, t)| parse(t));
        let shown = s.as_ref().or(p.as_ref()).cloned().unwrap_or_default();
        let effective = p.as_ref().or(s.as_ref()).cloned().unwrap_or_default();
        if !applies(&effective, DESKTOP) {
            continue;
        }
        let name = if shown.name.is_empty() {
            effective.name.clone()
        } else {
            shown.name.clone()
        };
        out.push(Entry {
            file: f.clone(),
            name: if name.is_empty() {
                f.trim_end_matches(".desktop").to_string()
            } else {
                name
            },
            icon: if shown.icon.is_empty() {
                effective.icon.clone()
            } else {
                shown.icon.clone()
            },
            on: !effective.hidden,
            system: s.is_some(),
            person: p.is_some(),
            gnome_disabled: !effective.hidden && effective.gnome_disabled,
            flatpak: person
                .iter()
                .find(|(x, _)| x == f)
                .and_then(|(_, t)| flatpak_id(t)),
        });
    }
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

/// The Flatpak app a portal-written autostart file is for (`X-Flatpak`).
pub fn flatpak_id(text: &str) -> Option<String> {
    if !crate::background::added_by_app(text) {
        return None;
    }
    text.lines().find_map(|l| {
        l.trim()
            .strip_prefix("X-Flatpak=")
            .map(|v| v.trim().to_string())
    })
}

/// A system entry's override that turns it off.
pub fn override_off(name: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nHidden=true\n# Turned off in Gimbal Manager (Settings → Startup apps).\n"
    )
}

/// The person's own file with `Hidden` set or cleared; other lines kept.
pub fn with_hidden(text: &str, hidden: bool) -> String {
    let mut out = Vec::new();
    let mut in_entry = false;
    let mut placed = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_entry && hidden && !placed {
                out.push("Hidden=true".to_string());
                placed = true;
            }
            in_entry = t == "[Desktop Entry]";
            out.push(line.to_string());
            continue;
        }
        if in_entry && t.split_once('=').is_some_and(|(k, _)| k.trim() == "Hidden") {
            if hidden && !placed {
                out.push("Hidden=true".to_string());
                placed = true;
            }
            continue;
        }
        out.push(line.to_string());
    }
    if in_entry && hidden && !placed {
        out.push("Hidden=true".to_string());
    }
    out.join("\n") + "\n"
}

/// systemd's escaping of a unit name part (`systemd-escape`): `-`, `/`
/// and other bytes outside `[A-Za-z0-9:_.]` become `\xNN`; a leading `.`
/// too.
pub fn escape(s: &str) -> String {
    let mut out = String::new();
    for (i, b) in s.bytes().enumerate() {
        let ok = b.is_ascii_alphanumeric() || b == b':' || b == b'_' || (b == b'.' && i > 0);
        if ok {
            out.push(b as char);
        } else {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    out
}

/// The generator's unit for a file: `app-print\x2dapplet@autostart.service`.
pub fn unit(file: &str) -> String {
    format!(
        "app-{}@autostart.service",
        escape(file.trim_end_matches(".desktop"))
    )
}

/// The delay drop-in's text (`sleep` from the system's path).
pub fn dropin(seconds: u32) -> String {
    format!(
        "# Written by Gimbal Manager (Settings → Startup apps): start {seconds} seconds after login.\n[Service]\nExecStartPre=/run/current-system/sw/bin/sleep {seconds}\n"
    )
}

/// The delay in a drop-in, if it's Gimbal's.
pub fn dropin_delay(text: &str) -> Option<u32> {
    text.lines().find_map(|l| {
        l.trim()
            .strip_prefix("ExecStartPre=")?
            .rsplit_once("sleep ")?
            .1
            .trim()
            .parse()
            .ok()
    })
}

/// "Starts at login", "Starts 30 seconds after login", "Starts 1 minute
/// after login".
pub fn delay_words(seconds: u32) -> String {
    match seconds {
        0 => "Starts at login".to_string(),
        60 => "Starts 1 minute after login".to_string(),
        s if s % 60 == 0 => format!("Starts {} minutes after login", s / 60),
        s => format!("Starts {s} seconds after login"),
    }
}

/// Start later's menu words.
pub fn delay_choice(seconds: u32) -> String {
    match seconds {
        0 => "Right away".to_string(),
        60 => "1 minute later".to_string(),
        s => format!("{s} seconds later"),
    }
}

/// The note for an app whose own switch is off but starts anyway (SA2).
pub const GNOME_DISABLED_NOTE: &str =
    "This app's own setting says off, but it starts anyway. Switch it off here.";

#[cfg(test)]
mod tests {
    use super::*;

    const PRINT: &str = "[Desktop Entry]\nName=Print Queue Applet\nComment=System tray icon for managing print jobs\nExec=system-config-printer-applet\nTerminal=false\nType=Application\nIcon=printer\nNotShowIn=KDE;GNOME;\nStartupNotify=false\nX-GNOME-Autostart-Delay=30\n";
    const USER_DIRS: &str = "[Desktop Entry]\nType=Application\nName=User folders update\nExec=xdg-user-dirs-update\nOnlyShowIn=GNOME;LXDE;LXQt;MATE;Unity;XFCE;\nNoDisplay=true\n";
    const KDE_ONLY: &str =
        "[Desktop Entry]\nType=Application\nName=KDE thing\nExec=kthing\nOnlyShowIn=KDE;\n";

    fn f(n: &str, t: &str) -> (String, String) {
        (n.to_string(), t.to_string())
    }

    #[test]
    fn portal_written_entries() {
        // As xdg-desktop-portal 1.22 writes them (M23).
        let portal = "[Desktop Entry]\nType=Application\nName=com.github.tchx84.Flatseal\nExec=flatpak run --command=flatseal com.github.tchx84.Flatseal\nX-Flatpak=com.github.tchx84.Flatseal\n";
        let e = entries(&[f("com.github.tchx84.Flatseal.desktop", portal)], &[]);
        assert_eq!(e[0].flatpak.as_deref(), Some("com.github.tchx84.Flatseal"));
        assert!(e[0].removable());
        let e = entries(
            &[f("mine.desktop", "[Desktop Entry]\nName=Mine\nExec=mine\n")],
            &[],
        );
        assert_eq!(e[0].flatpak, None);
    }

    #[test]
    fn entries_from_real_files() {
        let d = parse(PRINT);
        assert_eq!(d.name, "Print Queue Applet");
        assert_eq!(d.icon, "printer");
        assert_eq!(d.not_show_in, vec!["KDE", "GNOME"]);
        assert!(applies(&d, "mango"));
        assert!(!applies(&d, "GNOME"));
        assert!(!applies(&parse(KDE_ONLY), "mango"));
        assert!(!applies(&parse(USER_DIRS), "mango"));
        // Other groups don't count.
        assert_eq!(parse("[Desktop Action x]\nName=Not me\n").name, "");
    }

    #[test]
    fn the_list_the_person_over_the_system_without_gimbals_own() {
        let system = vec![
            f("print-applet.desktop", PRINT),
            f("xdg-user-dirs.desktop", USER_DIRS),
            f(
                "gnome-keyring-secrets.desktop",
                "[Desktop Entry]\nName=Secret Storage Service\n",
            ),
            f("kde.desktop", KDE_ONLY),
        ];
        let person = vec![
            f("print-applet.desktop", &override_off("Print Queue Applet")),
            f(
                "org.gnome.TextEditor.desktop",
                "[Desktop Entry]\nName=Text Editor\nIcon=text-editor\nExec=gnome-text-editor\n",
            ),
            f(
                "chat.desktop",
                "[Desktop Entry]\nName=Chat\nExec=chat --tray\nX-GNOME-Autostart-enabled=false\n",
            ),
        ];
        let e = entries(&person, &system);
        let names: Vec<&str> = e.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, vec!["Chat", "Print Queue Applet", "Text Editor"]);
        let print = &e[1];
        assert!(!print.on && print.system && print.person && !print.removable());
        assert_eq!(print.icon, "printer", "the system's icon is kept");
        let chat = &e[0];
        assert!(chat.on, "enabled=false still starts on Gimbal");
        assert!(chat.gnome_disabled && chat.removable());
        let text = &e[2];
        assert!(text.on && !text.gnome_disabled && text.removable());
    }

    #[test]
    fn hidden_set_and_cleared_in_the_persons_file() {
        let t = "[Desktop Entry]\nName=Chat\nExec=chat\n\n[Desktop Action quit]\nName=Quit\n";
        let off = with_hidden(t, true);
        assert!(parse(&off).hidden);
        assert!(off.contains("[Desktop Action quit]\nName=Quit"));
        assert_eq!(off.matches("Hidden=true").count(), 1);
        let on = with_hidden(&off, false);
        assert!(!parse(&on).hidden && !on.contains("Hidden"));
        // Already hidden: not doubled.
        assert_eq!(with_hidden(&off, true).matches("Hidden").count(), 1);
        assert!(parse(&with_hidden("[Desktop Entry]\nName=X\n", true)).hidden);
    }

    #[test]
    fn unit_names_and_drop_ins() {
        assert_eq!(
            unit("print-applet.desktop"),
            "app-print\\x2dapplet@autostart.service"
        );
        assert_eq!(
            unit("org.gnome.SettingsDaemon.DiskUtilityNotify.desktop"),
            "app-org.gnome.SettingsDaemon.DiskUtilityNotify@autostart.service"
        );
        assert_eq!(
            unit("m19-test.desktop"),
            "app-m19\\x2dtest@autostart.service"
        );
        assert_eq!(escape(".hidden"), "\\x2ehidden");
        assert_eq!(escape("a b"), "a\\x20b");
        let d = dropin(30);
        assert!(d.contains("[Service]\nExecStartPre=/run/current-system/sw/bin/sleep 30\n"));
        assert_eq!(dropin_delay(&d), Some(30));
        assert_eq!(
            dropin_delay("[Service]\nExecStartPre=/run/current-system/sw/bin/sleep 3\n"),
            Some(3)
        );
        assert_eq!(dropin_delay("[Service]\nNice=5\n"), None);
    }

    #[test]
    fn words() {
        assert_eq!(delay_words(0), "Starts at login");
        assert_eq!(delay_words(10), "Starts 10 seconds after login");
        assert_eq!(delay_words(60), "Starts 1 minute after login");
        assert_eq!(delay_words(120), "Starts 2 minutes after login");
        assert_eq!(delay_choice(0), "Right away");
        assert_eq!(delay_choice(30), "30 seconds later");
        assert_eq!(delay_choice(60), "1 minute later");
        assert!(GNOME_DISABLED_NOTE.contains("starts anyway"));
    }
}
