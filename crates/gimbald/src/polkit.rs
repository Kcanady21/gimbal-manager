// SPDX-License-Identifier: GPL-3.0-or-later
//! Asking polkit whether the caller may do something (architecture section
//! 4, D7). The caller is identified by its unique bus name, which polkit
//! maps to its process and session itself; nothing the caller sends is
//! trusted for this.
//!
//! API: polkit's org.freedesktop.PolicyKit1.Authority.CheckAuthorization
//! (polkit(8), "Authority" D-Bus interface).

use std::collections::HashMap;
use std::time::Duration;

use gio::prelude::*;

/// Manage imported apps (install, update, remove).
pub const MANAGE_APPS: &str = "io.github.kcanady21.gimbal.manage-apps";
/// Rebuild the system from its current configuration.
pub const APPLY: &str = "io.github.kcanady21.gimbal.apply";
/// Update Gimbal OS, or prepare its next update (P5e).
pub const UPDATE: &str = "io.github.kcanady21.gimbal.update";
/// Go back to an earlier system (H1, H3).
pub const GO_BACK: &str = "io.github.kcanady21.gimbal.go-back";
/// Mount a drive at start, or stop (M3).
pub const DRIVES: &str = "io.github.kcanady21.gimbal.drives";
/// Change the main keyboard layout (M6).
pub const KEYBOARD: &str = "io.github.kcanady21.gimbal.keyboard";
/// Change what the lid, the power button and a long sleep do (M9).
pub const POWER: &str = "io.github.kcanady21.gimbal.power";
/// Add, change or remove people; your name; automatic login (M11).
pub const USERS: &str = "io.github.kcanady21.gimbal.users";
/// The automatic time zone, the language and formats, the computer's name (M12).
pub const COMPUTER: &str = "io.github.kcanady21.gimbal.computer";
/// Remote login, shared folders, remote desktop and the sharing password (M21).
pub const SHARING: &str = "io.github.kcanady21.gimbal.sharing";
/// GameMode, the Steam overlay, GE-Proton, Gamescope (M28).
pub const GAMING: &str = "io.github.kcanady21.gimbal.gaming";
/// The person's firewall openings (M26).
pub const FIREWALL: &str = "io.github.kcanady21.gimbal.firewall";
/// AI8: let tools open pages on this computer and the home network. Its
/// policy is `auth_admin`, not `_keep`: the password is asked every time.
pub const AI_LOCAL_PAGES: &str = "io.github.kcanady21.gimbal.ai-local-pages";
/// AI8b: run one added tool without the sandbox, for that exact pin. Its
/// policy is `auth_admin`, the password every time.
pub const AI_UNSANDBOXED_TOOL: &str = "io.github.kcanady21.gimbal.ai-unsandboxed-tool";
/// Bring Gimbal's settings and imported apps over from an export (M24).
pub const RESTORE: &str = "io.github.kcanady21.gimbal.restore";
/// Turn the history on or off, or delete it (H1, H8).
pub const HISTORY: &str = "io.github.kcanady21.gimbal.history";
/// Free space: earlier systems, unused store paths, home snapshots (M16).
pub const CLEANUP: &str = "io.github.kcanady21.gimbal.cleanup";

/// Hand the weekly run's app updates over for the next Gimbal OS update
/// (M40 Part C). Nothing installs; gimbald's module lets admins do it with
/// no password, since the weekly run has no one to ask.
pub const STAGE_UPDATES: &str = "io.github.kcanady21.gimbal.stage-updates";
/// Pin or unpin a Library app, or mask/unmask a system Flatpak, for it
/// (M45). Writes `apps-pinned.json` or the Flatpak installation's masks:
/// no rebuild and no download. The module's rule lets wheel members do it
/// without a password; anyone else gets the usual password.
pub const PIN_APPS: &str = "io.github.kcanady21.gimbal.pin-apps";
/// Mark a system as known good, or take the mark off (M55). Nothing is
/// installed or rebuilt, so the module's rule lets wheel members do it
/// without a password; anyone else gets the usual password.
pub const KNOWN_GOOD: &str = "io.github.kcanady21.gimbal.known-good";
/// Change an app's room (M51). Always a password: a room app can call
/// gimbald too.
pub const SET_ROOMS: &str = "io.github.kcanady21.gimbal.set-rooms";

/// `AllowUserInteraction`: polkit may show the password prompt.
const ALLOW_USER_INTERACTION: u32 = 1;
/// Long enough to type a password.
const TIMEOUT: Duration = Duration::from_secs(300);

/// Whether `sender` (a unique bus name) may do `action`. An error means
/// polkit couldn't be asked.
pub async fn check(
    system: &gio::DBusConnection,
    sender: &str,
    action: &str,
) -> Result<bool, String> {
    let mut subject_details = HashMap::new();
    subject_details.insert("name".to_string(), sender.to_variant());
    let subject = ("system-bus-name", subject_details).to_variant();
    let details: HashMap<String, String> = HashMap::new();
    let args = glib::Variant::tuple_from_iter([
        subject,
        action.to_variant(),
        details.to_variant(),
        ALLOW_USER_INTERACTION.to_variant(),
        "".to_variant(),
    ]);
    let reply = system
        .call_future(
            Some("org.freedesktop.PolicyKit1"),
            "/org/freedesktop/PolicyKit1/Authority",
            "org.freedesktop.PolicyKit1.Authority",
            "CheckAuthorization",
            Some(&args),
            Some(glib::VariantTy::new("((bba{ss}))").expect("reply type")),
            gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
            TIMEOUT.as_millis() as i32,
        )
        .await
        .map_err(|e| format!("couldn't ask polkit: {e}"))?;
    Ok(reply
        .child_value(0)
        .child_value(0)
        .get::<bool>()
        .unwrap_or(false))
}
