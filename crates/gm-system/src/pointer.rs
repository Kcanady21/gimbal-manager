// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Mouse & touchpad's links (gimbal-manager-prompts/M8-mouse-and-touchpad.md):
//! - the devices Mango sees (`mmsg get all-devices`), read again while the
//!   page is shown so its sections follow plugging and unplugging (MT7);
//! - `pointer.conf` written whole for Mango, which reloads and re-applies
//!   the settings to connected devices (MT2).

use std::path::Path;

/// Mango's device list as `mmsg` prints it. `None` when `mmsg` can't run
/// (another compositor) or says nothing.
pub async fn devices() -> Option<String> {
    let p = crate::keyboard::mmsg(
        &["get", "all-devices"],
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )?;
    let (out, _) = p.communicate_utf8_future(None).await.ok()?;
    let out = out?.to_string();
    if !p.is_successful() || out.trim().is_empty() {
        return None;
    }
    Some(out)
}

/// Writes `pointer.conf` beside Mango's config.
pub fn write_conf(path: &Path, text: &str) -> Result<(), String> {
    crate::keyboard::write_whole(path, text, "the mouse and touchpad settings")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_whole() {
        let dir = std::env::temp_dir().join(format!("gm-pt-{}", std::process::id()));
        let p = dir.join("mango/pointer.conf");
        write_conf(&p, "tap_to_click=1\n").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "tap_to_click=1\n");
        assert!(!p.with_extension("conf.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
