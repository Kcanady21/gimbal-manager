// SPDX-License-Identifier: GPL-3.0-or-later
//! Apps running in the background (gimbal-manager-prompts/M23-background-portal.md):
//! what `gimbal-portal` tells xdg-desktop-portal's Background portal, in
//! plain data.
//!
//! - **App states** (`GetAppState`) from Mango's client list: an app with a
//!   window is running (1), the focused one active (2); apps not listed are
//!   in the background (0). A window counts under its Wayland app id and,
//!   when its process is a Flatpak app's, under that app's Flatpak id too:
//!   the portal asks by Flatpak id, and the two can differ (gedit's window
//!   says `gedit`, its Flatpak id is `org.gnome.gedit`; seen in M25).
//! - **The question** (`NotifyBackground`) as a notification, and the
//!   person's answer as the portal's `result`: 0 forbid, 1 allow, 2 this
//!   time only.
//! - **Autostart files the portal wrote** carry `X-Flatpak` (Startup apps
//!   says "Added by the app").

/// The portal's answers (`NotifyBackground`'s `result`).
pub const FORBID: u32 = 0;
pub const ALLOW: u32 = 1;
pub const ALLOW_ONCE: u32 = 2;

/// The notification's actions (key, label).
pub const ACTIONS: [(&str, &str); 2] = [("allow", "Let it run"), ("stop", "Stop it")];

/// App states (`GetAppState`'s values).
pub const BACKGROUND: u32 = 0;
pub const RUNNING: u32 = 1;
pub const ACTIVE: u32 = 2;

/// Each app with a window and its state, from `mmsg get all-clients`. The
/// same app with several windows is active if any of them is focused.
pub fn app_states(all_clients_json: &str) -> Vec<(String, u32)> {
    app_states_with(all_clients_json, |_| None)
}

/// As `app_states`, with `flatpak_id(pid)` naming the Flatpak app a
/// window's process belongs to. Such a window counts under both ids.
pub fn app_states_with(
    all_clients_json: &str,
    flatpak_id: impl Fn(u32) -> Option<String>,
) -> Vec<(String, u32)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(all_clients_json) else {
        return Vec::new();
    };
    let mut out: Vec<(String, u32)> = Vec::new();
    for c in v
        .get("clients")
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default()
    {
        let state = if c.get("is_focused").and_then(|x| x.as_bool()) == Some(true) {
            ACTIVE
        } else {
            RUNNING
        };
        let window_id = c.get("appid").and_then(|x| x.as_str()).unwrap_or("").trim();
        let sandbox_id = c
            .get("pid")
            .and_then(|x| x.as_u64())
            .and_then(|p| u32::try_from(p).ok())
            .filter(|&p| p > 0)
            .and_then(&flatpak_id);
        for id in [Some(window_id.to_string()), sandbox_id]
            .into_iter()
            .flatten()
        {
            if id.is_empty() {
                continue;
            }
            match out.iter_mut().find(|(a, _)| *a == id) {
                Some((_, s)) => *s = (*s).max(state),
                None => out.push((id, state)),
            }
        }
    }
    out.sort();
    out
}

/// The Flatpak app a process belongs to, from its `/proc/<pid>/cgroup`:
/// Flatpak runs each instance in a systemd scope
/// `app-flatpak-<app id>-<number>.scope`.
pub fn flatpak_id_from_cgroup(cgroup: &str) -> Option<String> {
    cgroup.lines().find_map(|line| {
        let unit = line.rsplit('/').next()?.trim();
        let rest = unit.strip_prefix("app-flatpak-")?.strip_suffix(".scope")?;
        let (id, n) = rest.rsplit_once('-')?;
        (!id.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .then(|| id.to_string())
    })
}

/// The Flatpak app a process belongs to, from the `/.flatpak-info` its
/// sandbox has (`[Application] name=`), when no scope says it.
pub fn flatpak_id_from_info(info: &str) -> Option<String> {
    let mut in_app = false;
    for line in info.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_app = l == "[Application]";
        } else if in_app && let Some(v) = l.strip_prefix("name=") {
            let v = v.trim();
            return (!v.is_empty()).then(|| v.to_string());
        }
    }
    None
}

/// The notification for an app left running with no window.
pub fn notification(name: &str, app_id: &str) -> (String, String) {
    let shown = if name.trim().is_empty() {
        app_id
    } else {
        name.trim()
    };
    (
        format!("{shown} is running in the background"),
        "It has no open window. Let it keep running?".to_string(),
    )
}

/// The person's answer as the portal's `result`: an action's key, or none
/// (the notification was dismissed or expired: this time only).
pub fn result(action: Option<&str>) -> u32 {
    match action {
        Some("allow") => ALLOW,
        Some("stop") => FORBID,
        _ => ALLOW_ONCE,
    }
}

/// What the person sees after answering.
pub fn answer_words(result: u32, name: &str) -> String {
    match result {
        ALLOW => format!("{name} may keep running in the background."),
        FORBID => format!("{name} was stopped and won't run in the background."),
        _ => format!("{name} may run this time."),
    }
}

/// Whether an autostart file was written by the Background portal for an
/// app (it has `X-Flatpak=<app id>`).
pub fn added_by_app(desktop_text: &str) -> bool {
    desktop_text.lines().any(|l| {
        l.trim()
            .strip_prefix("X-Flatpak=")
            .is_some_and(|v| !v.trim().is_empty())
    })
}

/// The note on a Startup apps row the portal wrote.
pub const ADDED_BY_APP: &str = "Added by the app";

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped as `mmsg get all-clients` answers (M22's VM log), trimmed.
    const CLIENTS: &str = r#"{"clients":[
        {"id":4,"title":"Gimbal Manager","appid":"io.github.kcanady21.GimbalManager","is_focused":true,"is_minimized":false},
        {"id":3,"title":"~","appid":"com.mitchellh.ghostty","is_focused":false},
        {"id":2,"title":"~","appid":"com.mitchellh.ghostty","is_focused":false},
        {"id":5,"title":"Moonlight","appid":"com.moonlight_stream.Moonlight","is_focused":false,"is_minimized":true},
        {"id":6,"title":"","appid":"","is_focused":false}
    ]}"#;

    #[test]
    fn states_from_mango() {
        assert_eq!(
            app_states(CLIENTS),
            vec![
                ("com.mitchellh.ghostty".to_string(), RUNNING),
                ("com.moonlight_stream.Moonlight".to_string(), RUNNING),
                ("io.github.kcanady21.GimbalManager".to_string(), ACTIVE),
            ]
        );
        // One focused window among several makes the app active.
        let two =
            r#"{"clients":[{"appid":"a","is_focused":false},{"appid":"a","is_focused":true}]}"#;
        assert_eq!(app_states(two), vec![("a".to_string(), ACTIVE)]);
        assert!(app_states("").is_empty());
        assert!(app_states("{\"clients\":[]}").is_empty());
    }

    #[test]
    fn a_flatpak_window_counts_under_both_ids() {
        let json = r#"{"clients":[
            {"appid":"gedit","pid":4601,"is_focused":false},
            {"appid":"com.github.tchx84.Flatseal","pid":4922,"is_focused":true},
            {"appid":"","pid":7000,"is_focused":false},
            {"appid":"io.github.kcanady21.GimbalManager","pid":4168,"is_focused":false}
        ]}"#;
        let ids = |pid: u32| match pid {
            4601 => Some("org.gnome.gedit".to_string()),
            4922 => Some("com.github.tchx84.Flatseal".to_string()),
            7000 => Some("org.example.NoTitle".to_string()),
            _ => None,
        };
        assert_eq!(
            app_states_with(json, ids),
            vec![
                ("com.github.tchx84.Flatseal".to_string(), ACTIVE),
                ("gedit".to_string(), RUNNING),
                ("io.github.kcanady21.GimbalManager".to_string(), RUNNING),
                ("org.example.NoTitle".to_string(), RUNNING),
                ("org.gnome.gedit".to_string(), RUNNING),
            ]
        );
        // Without a lookup, only the windows' own ids.
        assert!(!app_states(json).iter().any(|(a, _)| a == "org.gnome.gedit"));
    }

    #[test]
    fn flatpak_ids_from_proc() {
        let cg = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.gnome.gedit-4588.scope\n";
        assert_eq!(
            flatpak_id_from_cgroup(cg).as_deref(),
            Some("org.gnome.gedit")
        );
        let dashed = "0::/user.slice/app-flatpak-io.github.some_one.App-Name-12.scope";
        assert_eq!(
            flatpak_id_from_cgroup(dashed).as_deref(),
            Some("io.github.some_one.App-Name")
        );
        assert_eq!(
            flatpak_id_from_cgroup("0::/user.slice/app-mango-gedit-1.scope"),
            None
        );
        assert_eq!(flatpak_id_from_cgroup("0::/app-flatpak-x-abc.scope"), None);
        assert_eq!(flatpak_id_from_cgroup(""), None);
        let info = "[Application]\nname=org.gnome.gedit\nruntime=runtime/org.gnome.Platform/x86_64/51\n\n[Instance]\ninstance-id=1\n";
        assert_eq!(
            flatpak_id_from_info(info).as_deref(),
            Some("org.gnome.gedit")
        );
        assert_eq!(flatpak_id_from_info("[Instance]\nname=x\n"), None);
    }

    #[test]
    fn question_and_answers() {
        assert_eq!(
            notification("Moonlight", "com.moonlight_stream.Moonlight"),
            (
                "Moonlight is running in the background".to_string(),
                "It has no open window. Let it keep running?".to_string()
            )
        );
        assert_eq!(
            notification(" ", "org.x.App").0,
            "org.x.App is running in the background"
        );
        assert_eq!(result(Some("allow")), ALLOW);
        assert_eq!(result(Some("stop")), FORBID);
        assert_eq!(result(None), ALLOW_ONCE);
        assert_eq!(result(Some("default")), ALLOW_ONCE);
        assert_eq!(
            answer_words(FORBID, "Moonlight"),
            "Moonlight was stopped and won't run in the background."
        );
        assert_eq!(ACTIONS[0], ("allow", "Let it run"));
    }

    #[test]
    fn portal_autostart_files() {
        // As xdg-desktop-portal writes them (flatpak run …, X-Flatpak).
        let portal = "[Desktop Entry]\nType=Application\nName=com.github.tchx84.Flatseal\nExec=flatpak run --command=flatseal com.github.tchx84.Flatseal\nX-Flatpak=com.github.tchx84.Flatseal\n";
        assert!(added_by_app(portal));
        assert!(!added_by_app(
            "[Desktop Entry]\nName=Gimbal Text\nExec=gimbal-text\n"
        ));
        assert!(!added_by_app("X-Flatpak=\n"));
    }
}
