// SPDX-License-Identifier: GPL-3.0-or-later
//! Gimbal Manager: Gimbal OS's settings and app manager (gimbal-manager-
//! prompts/SCOPE.md): the Settings, Store and Library tabs.

mod about_page;
mod accessibility_page;
mod agents_page;
mod app_icons;
mod app_page;
mod appearance_page;
mod apps_page;
mod bluetooth_page;
mod defaults_page;
mod displays_page;
mod drives_page;
mod export_page;
mod firewall_page;
mod flatpak_ui;
mod graphics_page;
mod history_page;
mod keyboard_page;
mod library_page;
mod network_page;
mod pointer_page;
mod power_page;
mod printers_page;
mod privacy_page;
mod sandbox_ui;
mod search_ui;
mod sharing_page;
mod shortcuts_page;
mod sound_page;
mod startup_page;
mod storage_page;
mod time_page;
mod users_page;
mod weekly;
mod welcome;
mod wifi_page;
mod window;
mod windows_group;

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
    if args.first().is_some_and(|a| a == "--notify-updates") {
        return weekly::notify(&args);
    }
    // M6b SK4: shortcuts.conf from Gimbal's defaults and the user's changes
    // (home-manager runs it after each switch). No window, no display.
    if args.first().is_some_and(|a| a == "--apply-shortcuts") {
        let config = glib::user_config_dir();
        let mango = config.join("mango");
        return match gm_system::keyboard::apply_shortcuts(
            &mango.join(gm_core::shortcuts::DEFAULTS_NAME),
            &config.join("gimbal").join(gm_core::shortcuts::CHANGES_NAME),
            &mango.join(gm_core::shortcuts::CONF_NAME),
        ) {
            Ok(()) => glib::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                glib::ExitCode::FAILURE
            }
        };
    }
    // M25 TH5: the person's Flatpak override as the Appearance switch says
    // (home-manager runs it after each switch, so at every boot too).
    if args.first().is_some_and(|a| a == "--apply-theming") {
        return match gm_system::theming::apply_theming(
            &gm_system::theming::settings_path(),
            &gm_system::theming::override_path(),
        ) {
            Ok(_) => glib::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                glib::ExitCode::FAILURE
            }
        };
    }
    // H4: once per boot, if it was started on an older system.
    if args.first().is_some_and(|a| a == "--check-boot") {
        return history_page::check_boot(&apps_source_from_env());
    }
    // `--library` (the weekly notification's "Open Library", P5e S6) opens
    // the window on the Library tab. `--updates` is the brief's old name.
    let library = args.iter().any(|a| a == "--library" || a == "--updates");
    // `--store`: the Store tab (the welcome's tour screenshots, M29).
    let store = args.iter().any(|a| a == "--store");
    // `--displays`: Settings → Displays (the app menu's Displays entry and
    // the bar's tile, M2).
    let displays = args.iter().any(|a| a == "--displays");
    // `--history`: Settings → History (H4's notification, H7).
    let history = args.iter().any(|a| a == "--history");
    // `--drives`: Settings → Drives (M3).
    let drives = args.iter().any(|a| a == "--drives");
    // `--sound`: Settings → Sound (M4).
    let sound = args.iter().any(|a| a == "--sound");
    // `--bluetooth`: Settings → Bluetooth (M5).
    let bluetooth = args.iter().any(|a| a == "--bluetooth");
    // `--keyboard`: Settings → Keyboard (M6).
    let keyboard = args.iter().any(|a| a == "--keyboard");
    // `--mouse`: Settings → Mouse & touchpad (M8).
    let mouse = args.iter().any(|a| a == "--mouse");
    // `--power`: Settings → Power (M9).
    let power = args.iter().any(|a| a == "--power");
    // `--network`: Settings → Network (M10).
    let network = args.iter().any(|a| a == "--network");
    // `--users`: Settings → Users (M11).
    let users = args.iter().any(|a| a == "--users");
    // `--time`: Settings → Time & language (M12).
    let time = args.iter().any(|a| a == "--time");
    // `--printers`: Settings → Printers (M13).
    let printers = args.iter().any(|a| a == "--printers");
    // `--default-apps`: Settings → Default apps (M14).
    let default_apps = args.iter().any(|a| a == "--default-apps");
    // `--startup`: Settings → Startup apps (M19).
    let startup = args.iter().any(|a| a == "--startup");
    // `--export`: Settings → Export & restore (M24; the report after a
    // restore's restart opens it).
    let export = args.iter().any(|a| a == "--export");
    // `--appearance`: Settings → Appearance (M20).
    let appearance = args.iter().any(|a| a == "--appearance");
    // `--sharing`: Settings → Sharing (M21).
    let sharing = args.iter().any(|a| a == "--sharing");
    // `--firewall`: Settings → Firewall (M26).
    let firewall = args.iter().any(|a| a == "--firewall");
    // `--graphics`: Settings → Graphics & gaming (M28).
    let graphics = args.iter().any(|a| a == "--graphics");
    // `--welcome`: the welcome (M29). `--welcome-at-login` is the login's:
    // it opens only while the welcome's "Show at every login" is on.
    let at_login = args.iter().any(|a| a == "--welcome-at-login");
    if at_login
        && !welcome::read_file(&welcome::file_path_for(&apps_source_from_env())).show_at_login
    {
        return glib::ExitCode::SUCCESS;
    }
    let welcome = at_login || args.iter().any(|a| a == "--welcome");
    // `--windows`: Settings → Appearance, scrolled to its Windows group
    // (Handoff 14: the bar's Gimbal Layouts tile opens it).
    let windows = args.iter().any(|a| a == "--windows");
    // `--privacy`: Settings → Privacy (M18).
    let privacy = args.iter().any(|a| a == "--privacy");
    // `--accessibility`: Settings → Accessibility (M17).
    let accessibility = args.iter().any(|a| a == "--accessibility");
    // `--storage`: Settings → Storage (M16).
    let storage = args.iter().any(|a| a == "--storage");
    // `--about`: Settings → About (M15).
    let about = args.iter().any(|a| a == "--about");
    // `--shortcuts`: Settings → Keyboard → Keyboard shortcuts (M6b, Super+/).
    let shortcuts = args.iter().any(|a| a == "--shortcuts");
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_activate(move |app| {
        let ui = ui(app);
        if library {
            ui.tabs.set_visible_child_name("library");
        }
        if store {
            ui.tabs.set_visible_child_name("store");
        }
        if displays {
            window::show_displays(&ui);
        }
        if history {
            window::show_history(&ui);
        }
        if drives {
            window::show_drives(&ui);
        }
        if sound {
            window::show_sound(&ui);
        }
        if bluetooth {
            window::show_bluetooth(&ui);
        }
        if keyboard {
            window::show_keyboard(&ui);
        }
        if shortcuts {
            window::show_shortcuts(&ui);
        }
        if mouse {
            window::show_mouse(&ui);
        }
        if power {
            window::show_power(&ui);
        }
        if network {
            window::show_network(&ui);
        }
        if users {
            window::show_users(&ui);
        }
        if time {
            window::show_time(&ui);
        }
        if printers {
            window::show_printers(&ui);
        }
        if default_apps {
            window::show_defaults(&ui);
        }
        if about {
            window::show_about(&ui);
        }
        if storage {
            window::show_storage(&ui);
        }
        if accessibility {
            window::show_accessibility(&ui);
        }
        if privacy {
            window::show_privacy(&ui);
        }
        if startup {
            window::show_startup(&ui);
        }
        if export {
            window::show_export(&ui);
        }
        if appearance {
            window::show_appearance(&ui);
        }
        if sharing {
            window::show_sharing(&ui);
        }
        if firewall {
            window::show_firewall(&ui);
        }
        if graphics {
            window::show_graphics(&ui);
        }
        if windows {
            window::show_windows(&ui);
        }
        if welcome {
            welcome::open(app, &ui);
            return;
        }
        ui.window.present();
    });
    let show_shortcuts = gio::SimpleAction::new("shortcuts", None);
    let weak = app.downgrade();
    show_shortcuts.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_shortcuts(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_shortcuts);
    let show_keyboard = gio::SimpleAction::new("keyboard", None);
    let weak = app.downgrade();
    show_keyboard.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_keyboard(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_keyboard);
    let show_users = gio::SimpleAction::new("users", None);
    let weak = app.downgrade();
    show_users.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_users(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_users);
    let show_time = gio::SimpleAction::new("time", None);
    let weak = app.downgrade();
    show_time.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_time(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_time);
    let show_printers = gio::SimpleAction::new("printers", None);
    let weak = app.downgrade();
    show_printers.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_printers(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_printers);
    let show_default_apps = gio::SimpleAction::new("default-apps", None);
    let weak = app.downgrade();
    show_default_apps.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_defaults(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_default_apps);
    let show_about = gio::SimpleAction::new("about", None);
    let weak = app.downgrade();
    show_about.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_about(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_about);
    let show_storage = gio::SimpleAction::new("storage", None);
    let weak = app.downgrade();
    show_storage.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_storage(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_storage);
    let show_accessibility = gio::SimpleAction::new("accessibility", None);
    let weak = app.downgrade();
    show_accessibility.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_accessibility(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_accessibility);
    let show_privacy = gio::SimpleAction::new("privacy", None);
    let weak = app.downgrade();
    show_privacy.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_privacy(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_privacy);
    let show_startup = gio::SimpleAction::new("startup", None);
    let weak = app.downgrade();
    show_startup.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_startup(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_startup);
    let show_export = gio::SimpleAction::new("export", None);
    let weak = app.downgrade();
    show_export.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_export(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_export);
    let show_appearance = gio::SimpleAction::new("appearance", None);
    let weak = app.downgrade();
    show_appearance.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_appearance(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_appearance);
    let show_sharing = gio::SimpleAction::new("sharing", None);
    let weak = app.downgrade();
    show_sharing.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_sharing(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_sharing);
    let show_firewall = gio::SimpleAction::new("firewall", None);
    let weak = app.downgrade();
    show_firewall.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_firewall(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_firewall);
    let show_graphics = gio::SimpleAction::new("graphics", None);
    let weak = app.downgrade();
    show_graphics.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_graphics(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_graphics);
    let show_welcome = gio::SimpleAction::new("welcome", None);
    let weak = app.downgrade();
    show_welcome.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            welcome::open(&app, &ui);
        }
    });
    app.add_action(&show_welcome);
    // The welcome at its apps, from the Store (0.39.2): "" for the list,
    // an app's id to tick it.
    let welcome_apps = gio::SimpleAction::new("welcome-apps", Some(glib::VariantTy::STRING));
    let weak = app.downgrade();
    welcome_apps.connect_activate(move |_, parameter| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            let id = parameter
                .and_then(|p| p.get::<String>())
                .unwrap_or_default();
            welcome::open_apps(&app, &ui, (!id.is_empty()).then_some(id.as_str()));
        }
    });
    app.add_action(&welcome_apps);
    let show_windows = gio::SimpleAction::new("windows", None);
    let weak = app.downgrade();
    show_windows.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_windows(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_windows);
    let show_network = gio::SimpleAction::new("network", None);
    let weak = app.downgrade();
    show_network.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_network(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_network);
    let show_power = gio::SimpleAction::new("power", None);
    let weak = app.downgrade();
    show_power.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_power(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_power);
    let show_mouse = gio::SimpleAction::new("mouse", None);
    let weak = app.downgrade();
    show_mouse.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_mouse(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_mouse);
    let show_bluetooth = gio::SimpleAction::new("bluetooth", None);
    let weak = app.downgrade();
    show_bluetooth.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_bluetooth(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_bluetooth);
    let show_sound = gio::SimpleAction::new("sound", None);
    let weak = app.downgrade();
    show_sound.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_sound(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_sound);
    let show_drives = gio::SimpleAction::new("drives", None);
    let weak = app.downgrade();
    show_drives.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_drives(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_drives);
    // `app.history`: the same in a Gimbal Manager that's already open.
    let show_history = gio::SimpleAction::new("history", None);
    let weak = app.downgrade();
    show_history.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_history(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_history);
    // `app.displays`: the same in a Gimbal Manager that's already open.
    let show_displays = gio::SimpleAction::new("displays", None);
    let weak = app.downgrade();
    show_displays.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_displays(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_displays);
    // `app.library`: the Library tab, also in a Gimbal Manager that's
    // already open (the notification's "Open Library" while it is).
    let show_library = gio::SimpleAction::new("library", None);
    let weak = app.downgrade();
    show_library.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            ui.tabs.set_visible_child_name("library");
            ui.window.present();
        }
    });
    app.add_action(&show_library);
    if library && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("library", None);
        return glib::ExitCode::SUCCESS;
    }
    if displays && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("displays", None);
        return glib::ExitCode::SUCCESS;
    }
    if history && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("history", None);
        return glib::ExitCode::SUCCESS;
    }
    if drives && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("drives", None);
        return glib::ExitCode::SUCCESS;
    }
    if sound && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("sound", None);
        return glib::ExitCode::SUCCESS;
    }
    if bluetooth && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("bluetooth", None);
        return glib::ExitCode::SUCCESS;
    }
    if shortcuts && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("shortcuts", None);
        return glib::ExitCode::SUCCESS;
    }
    if keyboard && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("keyboard", None);
        return glib::ExitCode::SUCCESS;
    }
    if mouse && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("mouse", None);
        return glib::ExitCode::SUCCESS;
    }
    if power && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("power", None);
        return glib::ExitCode::SUCCESS;
    }
    if network && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("network", None);
        return glib::ExitCode::SUCCESS;
    }
    if users && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("users", None);
        return glib::ExitCode::SUCCESS;
    }
    if time && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("time", None);
        return glib::ExitCode::SUCCESS;
    }
    if printers && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("printers", None);
        return glib::ExitCode::SUCCESS;
    }
    if default_apps && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("default-apps", None);
        return glib::ExitCode::SUCCESS;
    }
    if about && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("about", None);
        return glib::ExitCode::SUCCESS;
    }
    if storage && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("storage", None);
        return glib::ExitCode::SUCCESS;
    }
    if accessibility && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("accessibility", None);
        return glib::ExitCode::SUCCESS;
    }
    if privacy && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("privacy", None);
        return glib::ExitCode::SUCCESS;
    }
    if startup && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("startup", None);
        return glib::ExitCode::SUCCESS;
    }
    if export && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("export", None);
        return glib::ExitCode::SUCCESS;
    }
    if appearance && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("appearance", None);
        return glib::ExitCode::SUCCESS;
    }
    if sharing && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("sharing", None);
        return glib::ExitCode::SUCCESS;
    }
    if firewall && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("firewall", None);
        return glib::ExitCode::SUCCESS;
    }
    if graphics && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("graphics", None);
        return glib::ExitCode::SUCCESS;
    }
    if welcome && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("welcome", None);
        return glib::ExitCode::SUCCESS;
    }
    if windows && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("windows", None);
        return glib::ExitCode::SUCCESS;
    }
    // Opening a .deb or an AppImage (double-click in Gimbal Files, or
    // `gimbal-manager FILE`): the Apps tab with its preview (P4, P5a B8).
    app.connect_open(|app, files, _| {
        let ui = ui(app);
        ui.window.present();
        ui.tabs.set_visible_child_name("store");
        for file in files {
            if let Some(path) = file.path() {
                apps_page::open_file(&ui.apps, &path);
            }
        }
    });
    // GApplication would refuse the flag as an unknown option.
    let rest: Vec<String> = std::env::args()
        .filter(|a| {
            a != "--library"
                && a != "--store"
                && a != "--updates"
                && a != "--displays"
                && a != "--history"
                && a != "--drives"
                && a != "--sound"
                && a != "--bluetooth"
                && a != "--keyboard"
                && a != "--shortcuts"
                && a != "--mouse"
                && a != "--power"
                && a != "--network"
                && a != "--users"
                && a != "--time"
                && a != "--printers"
                && a != "--default-apps"
                && a != "--about"
                && a != "--storage"
                && a != "--accessibility"
                && a != "--privacy"
                && a != "--startup"
                && a != "--export"
                && a != "--appearance"
                && a != "--sharing"
                && a != "--firewall"
                && a != "--graphics"
                && a != "--windows"
                && a != "--welcome"
                && a != "--welcome-at-login"
        })
        .collect();
    app.run_with_args(&rest)
}

#[cfg(test)]
mod tests;
