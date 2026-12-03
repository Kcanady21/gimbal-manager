// SPDX-License-Identifier: GPL-3.0-or-later
//! Gimbal Manager: Gimbal OS's settings and app manager (gimbal-manager-
//! prompts/SCOPE.md). M1 has the Settings tab with the Wi-Fi page.

mod wifi_page;
mod window;

use adw::prelude::*;
use gm_network::Source;

pub const APP_ID: &str = "io.github.kcanady21.GimbalManager";

/// `GIMBAL_MANAGER_FAKE_WIFI=<file>` runs the Wi-Fi page against a fake
/// NetworkManager (gm-network's `fake`), to try the page safely.
pub fn source_from_env() -> Source {
    match std::env::var_os("GIMBAL_MANAGER_FAKE_WIFI") {
        Some(path) => Source::Fake(path.into()),
        None => Source::NetworkManager,
    }
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let ui = window::build(app, source_from_env());
        ui.window.present();
    });
    app.run()
}

#[cfg(test)]
mod tests;
