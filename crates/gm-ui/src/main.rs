// SPDX-License-Identifier: GPL-3.0-or-later
//! Gimbal Manager: Gimbal OS's settings and app manager (gimbal-manager-
//! prompts/SCOPE.md): the Settings, Store, Library and AI tabs.

mod about_page;
mod accessibility_page;
mod agents_page;
mod ai_tab;
mod ai_tools;
mod app_icons;
mod app_page;
mod appearance_page;
mod apps_page;
mod apps_watch;
mod ask_page;
mod bluetooth_page;
mod defaults_page;
mod displays_page;
mod drives_page;
mod exit_node_cmd;
mod export_page;
mod firewall_page;
mod flake_ui;
mod flatpak_ui;
mod graphics_page;
mod history_page;
mod indicator;
mod keyboard_page;
mod known_good;
mod library_page;
mod local_ai_calib;
mod local_ai_director;
mod local_ai_install;
mod local_ai_page;
mod local_ai_speech;
mod maya_setup_ui;
mod network_page;
mod other_devices;
mod pinned_ui;
mod place_ui;
mod pointer_page;
mod power_page;
mod printers_page;
mod privacy_page;
mod r_setup_ui;
mod remote_signin;
mod room_ui;
mod sandbox_ui;
mod screen_ui;
mod search_ui;
mod sharing_page;
mod shortcuts_page;
mod sound_page;
mod startup_page;
mod storage_page;
mod tar_ui;
mod time_page;
mod users_page;
mod versions_ui;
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

/// The command line's flags, handed to the first activation only (M33
/// CL3).
struct Launch(std::cell::RefCell<Option<Vec<String>>>);

impl Launch {
    fn new(args: Vec<String>) -> Self {
        Self(std::cell::RefCell::new(Some(args)))
    }

    /// This process's flags the first time, none after.
    fn args(&self) -> Vec<String> {
        self.0.take().unwrap_or_default()
    }
}

/// Opens a Settings page.
type ShowPage = fn(&window::Ui);

/// The Settings pages a flag opens, in the order they are applied.
const PAGES: &[(&str, ShowPage)] = &[
    ("--displays", window::show_displays),
    ("--history", window::show_history),
    ("--drives", window::show_drives),
    ("--sound", window::show_sound),
    ("--bluetooth", window::show_bluetooth),
    ("--keyboard", window::show_keyboard),
    ("--shortcuts", window::show_shortcuts),
    ("--mouse", window::show_mouse),
    ("--power", window::show_power),
    ("--network", window::show_network),
    ("--exit-nodes", window::show_exit_nodes),
    ("--users", window::show_users),
    ("--time", window::show_time),
    ("--printers", window::show_printers),
    ("--default-apps", window::show_defaults),
    ("--about", window::show_about),
    ("--storage", window::show_storage),
    ("--accessibility", window::show_accessibility),
    ("--privacy", window::show_privacy),
    ("--startup", window::show_startup),
    ("--export", window::show_export),
    ("--appearance", window::show_appearance),
    ("--sharing", window::show_sharing),
    ("--firewall", window::show_firewall),
    ("--graphics", window::show_graphics),
    ("--windows", window::show_windows),
];

/// Gimbal Manager's own flags, which GApplication would refuse as unknown
/// options, taken out of the arguments, with the value after
/// `--install-command` and `--welcome-app` (M44 found `gimbal install
/// URL` opening nothing when the Manager was closed: "Unknown option
/// --install-command").
fn own_flags_removed(args: Vec<String>) -> Vec<String> {
    const FLAGS: &[&str] = &[
        "--library",
        "--store",
        "--ai",
        "--ai-tools",
        "--updates",
        "--displays",
        "--history",
        "--drives",
        "--sound",
        "--bluetooth",
        "--keyboard",
        "--shortcuts",
        "--mouse",
        "--power",
        "--network",
        "--exit-nodes",
        "--users",
        "--time",
        "--printers",
        "--default-apps",
        "--about",
        "--storage",
        "--accessibility",
        "--privacy",
        "--startup",
        "--export",
        "--appearance",
        "--sharing",
        "--firewall",
        "--graphics",
        "--windows",
        "--welcome",
        "--welcome-at-login",
    ];
    const WITH_VALUE: &[&str] = &[
        "--install-command",
        "--install-folder",
        "--room",
        "--welcome-app",
    ];
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
            continue;
        }
        if WITH_VALUE.contains(&a.as_str()) {
            skip = true;
            continue;
        }
        if !FLAGS.contains(&a.as_str()) {
            out.push(a);
        }
    }
    out
}

/// The value after a flag (`--install-command TEXT`).
fn value_of(args: &[String], flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    args.get(i + 1).cloned()
}

/// The Store's "Install from a command" with a command already in it: the
/// install script `gimbal install` was given (M39). It runs in the sandbox
/// from there, never in the terminal.
fn install_command(ui: &window::Ui, text: &str) {
    ui.tabs.set_visible_child_name("store");
    ui.window.present();
    apps_page::check_command(&ui.apps, text);
}

/// Shows the Store and checks a project folder (`gimbal install FOLDER`,
/// Gimbal Files).
fn install_folder(ui: &window::Ui, folder: &str) {
    ui.tabs.set_visible_child_name("store");
    ui.window.present();
    sandbox_ui::open_folder(&ui.apps, std::path::Path::new(folder));
}

/// Shows the Library and an app's room (`--room APP`, a room notice's
/// button, M51).
fn show_room(ui: &window::Ui, app: &str) {
    ui.tabs.set_visible_child_name("library");
    ui.window.present();
    room_ui::open_by_id(&ui.apps, app);
}

/// Opens what `args` ask for: a tab, a Settings page, the welcome, or just
/// the main window.
fn activate(app: &adw::Application, ui: &std::rc::Rc<window::Ui>, args: &[String]) {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if let Some(text) = value_of(args, "--install-command") {
        install_command(ui, &text);
        return;
    }
    // M50 G: a project folder cloned by hand.
    if let Some(folder) = value_of(args, "--install-folder") {
        install_folder(ui, &folder);
        return;
    }
    if let Some(id) = value_of(args, "--room") {
        show_room(ui, &id);
        return;
    }
    if let Some(id) = value_of(args, "--welcome-app") {
        let _ = welcome::open_apps(app, ui, Some(&id));
        return;
    }
    if has("--library") || has("--updates") {
        ui.tabs.set_visible_child_name("library");
    }
    if has("--store") {
        ui.tabs.set_visible_child_name("store");
    }
    if has("--ai") {
        window::show_ai(ui);
    }
    // The AI tab's Tools section (AI8; used by the live checks' screenshots).
    if has("--ai-tools") {
        window::show_ai(ui);
        ai_tab::show_tools(&ui.ai);
        // The live checks' screenshot of Choose tools… (with a fake source).
        if std::env::var_os("GIMBAL_MANAGER_FAKE_APPS").is_some()
            && std::env::var("GIMBAL_MANAGER_TOOLS_DIALOG").is_ok_and(|v| v == "choose")
        {
            let t = ui.ai.tools.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || {
                ai_tools::show_choices(&t, "opencode", "OpenCode");
            });
        }
    }
    for (flag, show) in PAGES {
        if has(flag) {
            show(ui);
        }
    }
    if has("--welcome") || has("--welcome-at-login") {
        welcome::open(app, ui);
        return;
    }
    ui.window.present();
}

/// `app.ai`: the AI tab in a Gimbal Manager that's already open (AI1).
/// `ui` finds the window (the tests give their own).
fn add_ai_action(
    app: &adw::Application,
    ui: impl Fn(&adw::Application) -> std::rc::Rc<window::Ui> + 'static,
) {
    let show_ai = gio::SimpleAction::new("ai", None);
    let weak = app.downgrade();
    show_ai.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            window::show_ai(&ui);
            ui.window.present();
        }
    });
    app.add_action(&show_ai);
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
    // M38: the update icon in the bar's tray. No window.
    if args.first().is_some_and(|a| a == "--update-indicator") {
        return indicator::run(&args);
    }
    // M39: `gimbal install|remove|search|list|try` (gimbal-nix's `gimbal`
    // command hands them here). No window, no display.
    if args.first().is_some_and(|a| a == "--apps") {
        let env = gm_system::terminal::Env::system();
        let io = gm_system::terminal::Io::stdio();
        let code =
            glib::MainContext::default().block_on(gm_system::terminal::run(&args[1..], &env, &io));
        return glib::ExitCode::from(code);
    }
    // M35 EN5: the bar's exit-node tile. No window, no display.
    if args.first().is_some_and(|a| a == "--exit-node") {
        return exit_node_cmd::run(&args[1..]);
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
    // `--ai`: the AI tab (AI1).
    let ai = args.iter().any(|a| a == "--ai");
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
    // `--exit-nodes`: Settings → Network with the Exit node list open (the
    // bar's exit-node tile, M35).
    let exit_nodes = args.iter().any(|a| a == "--exit-nodes");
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
    // The flags are this process's own: they decide its first opening only.
    // Later launches reach this one through D-Bus. With a page flag they
    // activate that page's action (below); with none they activate the app
    // again, which then shows the main window (M33 CL3: it used to rerun
    // the first launch's flags, so with the login's copy running every
    // launch brought the welcome back).
    let launch = Launch::new(args.clone());
    app.connect_activate(move |app| activate(app, &ui(app), &launch.args()));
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
    // `app.install-folder` (M50 G): the same for a project folder.
    let folder = gio::SimpleAction::new("install-folder", Some(glib::VariantTy::STRING));
    let weak = app.downgrade();
    folder.connect_activate(move |_, parameter| {
        if let Some(app) = weak.upgrade()
            && let Some(path) = parameter.and_then(|p| p.get::<String>())
        {
            install_folder(&ui(&app), &path);
        }
    });
    app.add_action(&folder);
    // `app.room` (M51): an app's room.
    let room = gio::SimpleAction::new("room", Some(glib::VariantTy::STRING));
    let weak = app.downgrade();
    room.connect_activate(move |_, parameter| {
        if let Some(app) = weak.upgrade()
            && let Some(id) = parameter.and_then(|p| p.get::<String>())
        {
            show_room(&ui(&app), &id);
        }
    });
    app.add_action(&room);
    // `app.install-command`: the Store's Install from a command, filled in
    // (M39: `gimbal install https://…/install.sh`).
    let install = gio::SimpleAction::new("install-command", Some(glib::VariantTy::STRING));
    let weak = app.downgrade();
    install.connect_activate(move |_, parameter| {
        if let Some(app) = weak.upgrade()
            && let Some(text) = parameter.and_then(|p| p.get::<String>())
        {
            install_command(&ui(&app), &text);
        }
    });
    app.add_action(&install);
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
    let show_exit_nodes = gio::SimpleAction::new("exit-nodes", None);
    let weak = app.downgrade();
    show_exit_nodes.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            ui.window.present();
            window::show_exit_nodes(&ui);
        }
    });
    app.add_action(&show_exit_nodes);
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
    // `app.store`: the Store tab in a Gimbal Manager that's already open
    // (M33 CL3).
    let show_store = gio::SimpleAction::new("store", None);
    let weak = app.downgrade();
    show_store.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            let ui = ui(&app);
            ui.tabs.set_visible_child_name("store");
            ui.window.present();
        }
    });
    app.add_action(&show_store);
    add_ai_action(&app, ui);
    if library && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("library", None);
        return glib::ExitCode::SUCCESS;
    }
    // M39: what `gimbal install` hands to the window, in a Gimbal Manager
    // that's already open.
    if let Some(path) = value_of(&args, "--install-folder")
        && app.register(gio::Cancellable::NONE).is_ok()
        && app.is_remote()
    {
        app.activate_action("install-folder", Some(&path.to_variant()));
        return glib::ExitCode::SUCCESS;
    }
    if let Some(id) = value_of(&args, "--room")
        && app.register(gio::Cancellable::NONE).is_ok()
        && app.is_remote()
    {
        app.activate_action("room", Some(&id.to_variant()));
        return glib::ExitCode::SUCCESS;
    }
    if let Some(text) = value_of(&args, "--install-command")
        && app.register(gio::Cancellable::NONE).is_ok()
        && app.is_remote()
    {
        app.activate_action("install-command", Some(&text.to_variant()));
        return glib::ExitCode::SUCCESS;
    }
    if let Some(id) = value_of(&args, "--welcome-app")
        && app.register(gio::Cancellable::NONE).is_ok()
        && app.is_remote()
    {
        app.activate_action("welcome-apps", Some(&id.to_variant()));
        return glib::ExitCode::SUCCESS;
    }
    if store && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("store", None);
        return glib::ExitCode::SUCCESS;
    }
    if ai && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("ai", None);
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
    if exit_nodes && app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
        app.activate_action("exit-nodes", None);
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
    // GApplication would refuse the flags as unknown options.
    let rest = own_flags_removed(std::env::args().collect());
    app.run_with_args(&rest)
}

#[cfg(test)]
mod tests;
