// SPDX-License-Identifier: GPL-3.0-or-later
//! Gimbal Manager: Gimbal OS's settings and app manager (gimbal-manager-
//! prompts/SCOPE.md). M1 has the Settings tab with the Wi-Fi page.

mod app_page;
mod apps_page;
mod assistant_page;
mod flatpak_ui;
mod sandbox_ui;
mod search_ui;
mod weekly;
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

/// `GIMBAL_MANAGER_FAKE_APPS=<folder>` runs the Apps tab against a stand-in
/// for gimbald (apps_page's `Source::Fake`).
pub fn apps_source_from_env() -> apps_page::Source {
    match std::env::var_os("GIMBAL_MANAGER_FAKE_APPS") {
        Some(dir) => apps_page::Source::Fake(dir.into()),
        None => apps_page::Source::System,
    }
}

thread_local! {
    static UI: std::cell::RefCell<Option<std::rc::Rc<window::Ui>>> =
        const { std::cell::RefCell::new(None) };
}

/// The window, made on first use.
fn ui(app: &adw::Application) -> std::rc::Rc<window::Ui> {
    UI.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| window::build(app, source_from_env(), apps_source_from_env()))
            .clone()
    })
}

fn main() -> glib::ExitCode {
    // The weekly update check (P5d, U6): no window, no display needed.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--check-updates") {
        return weekly::run(&args);
    }
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_activate(|app| ui(app).window.present());
    // Opening a .deb or an AppImage (double-click in Gimbal Files, or
    // `gimbal-manager FILE`): the Apps tab with its preview (P4, P5a B8).
    app.connect_open(|app, files, _| {
        let ui = ui(app);
        ui.window.present();
        ui.tabs.set_visible_child_name("apps");
        for file in files {
            if let Some(path) = file.path() {
                apps_page::open_file(&ui.apps, &path);
            }
        }
    });
    app.run()
}

#[cfg(test)]
mod tests;
