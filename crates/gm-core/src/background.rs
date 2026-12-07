// SPDX-License-Identifier: GPL-3.0-or-later
//! Apps running in the background (gimbal-manager-prompts/M23-background-portal.md):
//! what `gimbal-portal` tells xdg-desktop-portal's Background portal, in
//! plain data.
//!
//! - **App states** (`GetAppState`) from Mango's client list: an app with a
//!   window is running (1), the focused one active (2); apps not listed are
//!   in the background (0).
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
        let id = c.get("appid").and_then(|x| x.as_str()).unwrap_or("").trim();
        if id.is_empty() {
            continue;
        }
        let state = if c.get("is_focused").and_then(|x| x.as_bool()) == Some(true) {
            ACTIVE
        } else {
            RUNNING
        };
        match out.iter_mut().find(|(a, _)| a == id) {
            Some((_, s)) => *s = (*s).max(state),
            None => out.push((id.to_string(), state)),
        }
    }
    out.sort();
    out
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
