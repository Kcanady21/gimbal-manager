// SPDX-License-Identifier: GPL-3.0-or-later
//! The main window: a tab switcher in the header (Settings, Store and
//! Library, P5e) and, in Settings, a sidebar of pages (Wi-Fi, Displays, M2,
//! Sound, M4, Bluetooth, M5, Keyboard, M6, Default apps, M14, Drives, M3, History, H1, AI
//! & Agents, D16).

use std::rc::Rc;

use adw::prelude::*;
use gm_network::Source;

use crate::about_page::{self, AboutPage};
use crate::accessibility_page::{self, AccessibilityPage};
use crate::agents_page::{self, AgentsPage};
use crate::appearance_page::{self, AppearancePage};
use crate::apps_page::{self, AppsPage};
use crate::bluetooth_page::{self, BluetoothPage};
use crate::defaults_page::{self, DefaultsPage};
use crate::displays_page::{self, DisplaysPage};
use crate::drives_page::{self, DrivesPage};
use crate::export_page::{self, ExportPage};
use crate::firewall_page::{self, FirewallPage};
use crate::graphics_page::{self, GraphicsPage};
use crate::history_page::{self, HistoryPage};
use crate::keyboard_page::{self, KeyboardPage};
use crate::network_page::{self, NetworkPage};
use crate::pointer_page::{self, PointerPage};
use crate::power_page::{self, PowerPage};
use crate::printers_page::{self, PrintersPage};
use crate::privacy_page::{self, PrivacyPage};
use crate::sharing_page::{self, SharingPage};
use crate::sound_page::{self, SoundPage};
use crate::startup_page::{self, StartupPage};
use crate::storage_page::{self, StoragePage};
use crate::time_page::{self, TimePage};
use crate::users_page::{self, UsersPage};
use crate::wifi_page::{self, WifiPage};

/// The see-through window that Mango blurs, as in Gimbal Files, Gimbal Text
/// and the installer, and a little more room in the rows.
const STYLE: &str = "
window.gimbal-manager.background { background-color: alpha(@window_bg_color, 0.85); }
window.gimbal-manager headerbar { background: transparent; box-shadow: none; }
window.gimbal-manager .navigation-sidebar { background: transparent; }
window.gimbal-manager .boxed-list { background-color: alpha(@card_bg_color, 0.7); }
window.gimbal-manager row.network { min-height: 56px; }
";

// `tabs` and `wifi` are read by the tests; the app itself only shows the window.
#[cfg_attr(not(test), allow(dead_code))]
pub struct Ui {
    pub window: adw::ApplicationWindow,
    pub tabs: adw::ViewStack,
    pub wifi: Rc<WifiPage>,
    pub apps: Rc<AppsPage>,
    pub agents: Rc<AgentsPage>,
    pub displays: Rc<DisplaysPage>,
    pub pages: gtk::ListBox,
    pub displays_row: gtk::ListBoxRow,
    pub history: Rc<HistoryPage>,
    pub history_row: gtk::ListBoxRow,
    pub drives: Rc<DrivesPage>,
    pub drives_row: gtk::ListBoxRow,
    pub sound: Rc<SoundPage>,
    pub sound_row: gtk::ListBoxRow,
    pub bluetooth: Rc<BluetoothPage>,
    pub bluetooth_row: gtk::ListBoxRow,
    pub printers: Rc<PrintersPage>,
    pub printers_row: gtk::ListBoxRow,
    pub keyboard: Rc<KeyboardPage>,
    pub keyboard_row: gtk::ListBoxRow,
    pub mouse: Rc<PointerPage>,
    pub mouse_row: gtk::ListBoxRow,
    pub power: Rc<PowerPage>,
    pub power_row: gtk::ListBoxRow,
    pub network: Rc<NetworkPage>,
    pub network_row: gtk::ListBoxRow,
    pub users: Rc<UsersPage>,
    pub users_row: gtk::ListBoxRow,
    pub time: Rc<TimePage>,
    pub time_row: gtk::ListBoxRow,
    pub defaults: Rc<DefaultsPage>,
    pub defaults_row: gtk::ListBoxRow,
    pub about: Rc<AboutPage>,
    pub about_row: gtk::ListBoxRow,
    pub storage: Rc<StoragePage>,
    pub storage_row: gtk::ListBoxRow,
    pub accessibility: Rc<AccessibilityPage>,
    pub accessibility_row: gtk::ListBoxRow,
    pub privacy: Rc<PrivacyPage>,
    pub privacy_row: gtk::ListBoxRow,
    pub startup: Rc<StartupPage>,
    pub startup_row: gtk::ListBoxRow,
    pub export: Rc<ExportPage>,
    pub agents_row: gtk::ListBoxRow,
    pub export_row: gtk::ListBoxRow,
    pub appearance: Rc<AppearancePage>,
    pub appearance_row: gtk::ListBoxRow,
    pub sharing: Rc<SharingPage>,
    pub sharing_row: gtk::ListBoxRow,
    pub firewall: Rc<FirewallPage>,
    pub firewall_row: gtk::ListBoxRow,
    pub graphics: Rc<GraphicsPage>,
    pub graphics_row: gtk::ListBoxRow,
}

/// Settings → Keyboard → Keyboard shortcuts (`gimbal-manager --shortcuts`,
/// Super+/, M6b).
pub fn show_shortcuts(ui: &Ui) {
    show_keyboard(ui);
    keyboard_page::show_shortcuts(&ui.keyboard);
}

/// Settings → Keyboard (`gimbal-manager --keyboard`, M6).
pub fn show_keyboard(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.keyboard_row));
}

/// Settings → Mouse & touchpad (`gimbal-manager --mouse`, M8).
pub fn show_mouse(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.mouse_row));
}

/// Settings → Printers (`gimbal-manager --printers`, M13).
pub fn show_printers(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.printers_row));
}

/// Settings → Users (`gimbal-manager --users`, M11).
pub fn show_users(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.users_row));
}

/// Settings → Default apps (`gimbal-manager --default-apps`, M14).
pub fn show_defaults(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.defaults_row));
}

/// Settings → Sharing (`gimbal-manager --sharing`, M21).
pub fn show_sharing(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.sharing_row));
}

/// Settings → Graphics & gaming (`gimbal-manager --graphics`, M28).
pub fn show_graphics(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.graphics_row));
}

/// Settings → Firewall (`gimbal-manager --firewall`, M26).
pub fn show_firewall(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.firewall_row));
}

/// Settings → Appearance (`gimbal-manager --appearance`, M20).
pub fn show_appearance(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.appearance_row));
}

/// Settings → Appearance, scrolled to its Windows group (`gimbal-manager
/// --windows`, Handoff 14: the bar's Gimbal Layouts tile). The page may not
/// be laid out yet when it's first shown, so the scroll waits a moment.
pub fn show_windows(ui: &Ui) {
    show_appearance(ui);
    let group = ui.appearance.windows.group.clone();
    scroll_into_view(&group);
    gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
        scroll_into_view(&group);
    });
}

/// Scrolls the nearest scrolled window around `widget` so that `widget`'s
/// top is just below the top edge. Does nothing before it's laid out.
pub fn scroll_into_view(widget: &impl IsA<gtk::Widget>) {
    let Some(scrolled) = widget
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_then(|w| w.downcast::<gtk::ScrolledWindow>().ok())
    else {
        return;
    };
    let Some(child) = scrolled.child() else {
        return;
    };
    let Some(point) = widget.compute_point(&child, &gtk::graphene::Point::new(0.0, 0.0)) else {
        return;
    };
    let adjustment = scrolled.vadjustment();
    adjustment.set_value(adjustment.value() + f64::from(point.y()) - 12.0);
}

/// Settings → AI & Agents (D16; the welcome opens it after AI is turned on,
/// M29).
pub fn show_agents(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.agents_row));
}

/// Settings → Export & restore (`gimbal-manager --export`, M24).
pub fn show_export(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.export_row));
}

/// Settings → Startup apps (`gimbal-manager --startup`, M19).
pub fn show_startup(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.startup_row));
}

/// Settings → Privacy (`gimbal-manager --privacy`, M18).
pub fn show_privacy(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.privacy_row));
}

/// Settings → Accessibility (`gimbal-manager --accessibility`, M17).
pub fn show_accessibility(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.accessibility_row));
}

/// Settings → Storage (`gimbal-manager --storage`, M16).
pub fn show_storage(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.storage_row));
}

/// Settings → About (`gimbal-manager --about`, M15).
pub fn show_about(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.about_row));
}

/// Settings → Time & language (`gimbal-manager --time`, M12).
pub fn show_time(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.time_row));
}

/// Settings → Network (`gimbal-manager --network`, M10).
pub fn show_network(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.network_row));
}

/// Settings → Power (`gimbal-manager --power`, M9).
pub fn show_power(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.power_row));
}

/// Settings → Bluetooth (`gimbal-manager --bluetooth`, M5).
pub fn show_bluetooth(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.bluetooth_row));
}

/// Settings → Sound (`gimbal-manager --sound`, M4).
pub fn show_sound(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.sound_row));
}

/// Settings → Drives (`gimbal-manager --drives`, M3).
pub fn show_drives(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.drives_row));
}

/// Settings → History (`gimbal-manager --history`, H1).
pub fn show_history(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.history_row));
}

/// Settings → Displays (`gimbal-manager --displays`).
pub fn show_displays(ui: &Ui) {
    ui.tabs.set_visible_child_name("settings");
    ui.pages.select_row(Some(&ui.displays_row));
}

fn add_style() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(STYLE);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// One row of the Settings sidebar.
fn sidebar_row(icon: &str, title: &str) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.set_margin_top(10);
    line.set_margin_bottom(10);
    line.set_margin_start(6);
    line.append(&gtk::Image::from_icon_name(icon));
    line.append(&gtk::Label::new(Some(title)));
    gtk::ListBoxRow::builder().child(&line).build()
}

pub fn build(app: &adw::Application, source: Source, apps_source: apps_page::Source) -> Rc<Ui> {
    add_style();
    let wifi = wifi_page::build(source);
    let agents = agents_page::build(apps_source.clone());
    // The Apps tab's stand-in brings a stand-in for the screens too.
    let displays = displays_page::build(match &apps_source {
        apps_page::Source::Fake(dir) => displays_page::Source::Fake(
            gm_system::displays::Displays::fake(displays_page::fake_screens()),
            gm_system::displays::Paths::under(&dir.join("displays-config")),
        ),
        apps_page::Source::System => displays_page::Source::Desktop,
    });
    let apps = apps_page::build(apps_source);
    let history = history_page::build(apps.clone());
    let drives = drives_page::build(apps.clone());
    let keyboard = keyboard_page::build(apps.clone());
    let mouse = pointer_page::build(&apps.source);
    let power = power_page::build(apps.clone());
    let network = network_page::build(&apps.source);
    let users = users_page::build(apps.clone());
    let time = time_page::build(apps.clone());
    let printers = printers_page::build(apps.clone());
    let defaults = defaults_page::build(apps.clone());
    let about = about_page::build(apps.clone());
    let storage = storage_page::build(apps.clone());
    let accessibility = accessibility_page::build(apps.clone());
    let privacy = privacy_page::build(apps.clone());
    let startup = startup_page::build(apps.clone());
    let export = export_page::build(apps.clone());
    let appearance = appearance_page::build(apps.clone());
    let sharing = sharing_page::build(apps.clone());
    let firewall = firewall_page::build(apps.clone());
    let graphics = graphics_page::build(apps.clone());
    // The Apps tab's stand-in brings a stand-in for the sound system too.
    // The real sound system is connected only while the page is shown.
    let sound = match &apps.source {
        apps_page::Source::Fake(_) => sound_page::build(
            Some(gm_system::sound::Sound::fake(
                gm_core::sound::testing::state(),
            )),
            false,
            sound_page::settings_path(&apps.source),
        ),
        apps_page::Source::System => {
            sound_page::build(None, true, sound_page::settings_path(&apps.source))
        }
    };
    // The same for Bluetooth: a stand-in, or BlueZ while the page is shown.
    let bluetooth = match &apps.source {
        apps_page::Source::Fake(_) => bluetooth_page::build(
            Some(gm_system::bluetooth::Bluetooth::fake(
                gm_core::bluetooth::testing::state(),
            )),
            false,
        ),
        apps_page::Source::System => bluetooth_page::build(None, true),
    };

    let pages = gtk::ListBox::new();
    pages.add_css_class("navigation-sidebar");
    let wifi_row = sidebar_row("network-wireless-symbolic", "Wi-Fi");
    pages.append(&wifi_row);
    let network_row = sidebar_row("network-workgroup-symbolic", "Network");
    pages.append(&network_row);
    let sharing_row = sidebar_row("folder-remote-symbolic", "Sharing");
    pages.append(&sharing_row);
    let firewall_row = sidebar_row("security-high-symbolic", "Firewall");
    pages.append(&firewall_row);
    let displays_row = sidebar_row("video-display-symbolic", "Displays");
    pages.append(&displays_row);
    let graphics_row = sidebar_row("applications-games-symbolic", "Graphics & gaming");
    pages.append(&graphics_row);
    let appearance_row = sidebar_row("applications-graphics-symbolic", "Appearance");
    pages.append(&appearance_row);
    let sound_row = sidebar_row("audio-volume-high-symbolic", "Sound");
    pages.append(&sound_row);
    let bluetooth_row = sidebar_row("bluetooth-symbolic", "Bluetooth");
    pages.append(&bluetooth_row);
    let printers_row = sidebar_row("printer-symbolic", "Printers");
    pages.append(&printers_row);
    let keyboard_row = sidebar_row("input-keyboard-symbolic", "Keyboard");
    pages.append(&keyboard_row);
    let mouse_row = sidebar_row("input-mouse-symbolic", "Mouse & touchpad");
    pages.append(&mouse_row);
    // M17: text and pointer size, contrast, shake to find, animation.
    let accessibility_row = sidebar_row(
        "preferences-desktop-accessibility-symbolic",
        "Accessibility",
    );
    pages.append(&accessibility_row);
    // M18: sandboxed apps' permissions, history, the Trash cleanup, location.
    let privacy_row = sidebar_row("preferences-system-privacy-symbolic", "Privacy");
    pages.append(&privacy_row);
    let power_row = sidebar_row("system-shutdown-symbolic", "Power");
    pages.append(&power_row);
    let users_row = sidebar_row("system-users-symbolic", "Users");
    pages.append(&users_row);
    let time_row = sidebar_row("preferences-system-time-symbolic", "Time & language");
    pages.append(&time_row);
    let defaults_row = sidebar_row("applications-system-symbolic", "Default apps");
    pages.append(&defaults_row);
    // M19: what starts at login.
    let startup_row = sidebar_row("system-run-symbolic", "Startup apps");
    pages.append(&startup_row);
    let drives_row = sidebar_row("drive-harddisk-symbolic", "Drives");
    pages.append(&drives_row);
    // M16: what fills the system drive, and freeing space.
    let storage_row = sidebar_row("drive-harddisk-system-symbolic", "Storage");
    pages.append(&storage_row);
    // M24: your files and settings to another drive, and back.
    let export_row = sidebar_row("document-send-symbolic", "Export & restore");
    pages.append(&export_row);
    // H1: going back and the history, away from the Library (Kyle).
    let history_row = sidebar_row("document-open-recent-symbolic", "History");
    pages.append(&history_row);
    // D16: everything agentic, in one place.
    let agents_row = sidebar_row("dialog-information-symbolic", "AI & Agents");
    pages.append(&agents_row);
    // M15: what this computer is, and its firmware; last.
    let about_row = sidebar_row("help-about-symbolic", "About");
    pages.append(&about_row);
    pages.select_row(Some(&wifi_row));

    let sidebar = adw::NavigationPage::builder()
        .title("Settings")
        .child(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&pages)
                .build(),
        )
        .build();
    let content = adw::NavigationPage::builder()
        .title("Wi-Fi")
        .tag("wifi")
        .child(&wifi.root)
        .build();
    let split = adw::NavigationSplitView::builder()
        .sidebar(&sidebar)
        .content(&content)
        .min_sidebar_width(200.0)
        .max_sidebar_width(260.0)
        .build();
    let agents_content = adw::NavigationPage::builder()
        .title("AI & Agents")
        .tag("agents")
        .child(&agents.root)
        .build();
    let displays_content = adw::NavigationPage::builder()
        .title("Displays")
        .tag("displays")
        .child(&displays.root)
        .build();
    let sound_content = adw::NavigationPage::builder()
        .title("Sound")
        .tag("sound")
        .child(&sound.root)
        .build();
    let printers_content = adw::NavigationPage::builder()
        .title("Printers")
        .tag("printers")
        .child(&printers.root)
        .build();
    let bluetooth_content = adw::NavigationPage::builder()
        .title("Bluetooth")
        .tag("bluetooth")
        .child(&bluetooth.root)
        .build();
    let keyboard_content = adw::NavigationPage::builder()
        .title("Keyboard")
        .tag("keyboard")
        .child(&keyboard.root)
        .build();
    let mouse_content = adw::NavigationPage::builder()
        .title("Mouse & touchpad")
        .tag("mouse")
        .child(&mouse.root)
        .build();
    let users_content = adw::NavigationPage::builder()
        .title("Users")
        .tag("users")
        .child(&users.root)
        .build();
    let time_content = adw::NavigationPage::builder()
        .title("Time & language")
        .tag("time")
        .child(&time.root)
        .build();
    let defaults_content = adw::NavigationPage::builder()
        .title("Default apps")
        .tag("default-apps")
        .child(&defaults.root)
        .build();
    let sharing_content = adw::NavigationPage::builder()
        .title("Sharing")
        .tag("sharing")
        .child(&sharing.root)
        .build();
    let graphics_content = adw::NavigationPage::builder()
        .title("Graphics & gaming")
        .tag("graphics")
        .child(&graphics.root)
        .build();
    let firewall_content = adw::NavigationPage::builder()
        .title("Firewall")
        .tag("firewall")
        .child(&firewall.root)
        .build();
    let appearance_content = adw::NavigationPage::builder()
        .title("Appearance")
        .tag("appearance")
        .child(&appearance.root)
        .build();
    let export_content = adw::NavigationPage::builder()
        .title("Export & restore")
        .tag("export")
        .child(&export.root)
        .build();
    let startup_content = adw::NavigationPage::builder()
        .title("Startup apps")
        .tag("startup")
        .child(&startup.root)
        .build();
    let privacy_content = adw::NavigationPage::builder()
        .title("Privacy")
        .tag("privacy")
        .child(&privacy.root)
        .build();
    let accessibility_content = adw::NavigationPage::builder()
        .title("Accessibility")
        .tag("accessibility")
        .child(&accessibility.root)
        .build();
    let storage_content = adw::NavigationPage::builder()
        .title("Storage")
        .tag("storage")
        .child(&storage.root)
        .build();
    let about_content = adw::NavigationPage::builder()
        .title("About")
        .tag("about")
        .child(&about.root)
        .build();
    let network_content = adw::NavigationPage::builder()
        .title("Network")
        .tag("network")
        .child(&network.root)
        .build();
    let power_content = adw::NavigationPage::builder()
        .title("Power")
        .tag("power")
        .child(&power.root)
        .build();
    let drives_content = adw::NavigationPage::builder()
        .title("Drives")
        .tag("drives")
        .child(&drives.root)
        .build();
    let history_content = adw::NavigationPage::builder()
        .title("History")
        .tag("history")
        .child(&history.root)
        .build();
    {
        let split = split.clone();
        let (wifi_row, content) = (wifi_row.clone(), content.clone());
        let d_row = displays_row.clone();
        let h_row = history_row.clone();
        let dr_row = drives_row.clone();
        let so_row = sound_row.clone();
        let bt_row = bluetooth_row.clone();
        let pr_row = printers_row.clone();
        let kb_row = keyboard_row.clone();
        let m_row = mouse_row.clone();
        let pw_row = power_row.clone();
        let n_row = network_row.clone();
        let u_row = users_row.clone();
        let t_row = time_row.clone();
        let da_row = defaults_row.clone();
        let ab_row = about_row.clone();
        let st_row = storage_row.clone();
        let ax_row = accessibility_row.clone();
        let pv_row = privacy_row.clone();
        let su_row = startup_row.clone();
        let ex_row = export_row.clone();
        let ap_row = appearance_row.clone();
        let sh_row = sharing_row.clone();
        let fw_row = firewall_row.clone();
        let gr_row = graphics_row.clone();
        pages.connect_row_selected(move |_, row| {
            let page = if row == Some(&wifi_row) {
                &content
            } else if row == Some(&d_row) {
                &displays_content
            } else if row == Some(&so_row) {
                &sound_content
            } else if row == Some(&bt_row) {
                &bluetooth_content
            } else if row == Some(&pr_row) {
                &printers_content
            } else if row == Some(&kb_row) {
                &keyboard_content
            } else if row == Some(&m_row) {
                &mouse_content
            } else if row == Some(&pw_row) {
                &power_content
            } else if row == Some(&n_row) {
                &network_content
            } else if row == Some(&u_row) {
                &users_content
            } else if row == Some(&t_row) {
                &time_content
            } else if row == Some(&da_row) {
                &defaults_content
            } else if row == Some(&ab_row) {
                &about_content
            } else if row == Some(&st_row) {
                &storage_content
            } else if row == Some(&ax_row) {
                &accessibility_content
            } else if row == Some(&pv_row) {
                &privacy_content
            } else if row == Some(&su_row) {
                &startup_content
            } else if row == Some(&ex_row) {
                &export_content
            } else if row == Some(&ap_row) {
                &appearance_content
            } else if row == Some(&sh_row) {
                &sharing_content
            } else if row == Some(&fw_row) {
                &firewall_content
            } else if row == Some(&gr_row) {
                &graphics_content
            } else if row == Some(&dr_row) {
                &drives_content
            } else if row == Some(&h_row) {
                &history_content
            } else {
                &agents_content
            };
            split.set_content(Some(page));
            split.set_show_content(true);
        });
    }

    let tabs = adw::ViewStack::new();
    tabs.add_titled_with_icon(
        &split,
        Some("settings"),
        "Settings",
        "preferences-system-symbolic",
    );
    tabs.add_titled_with_icon(&apps.nav, Some("store"), "Store", "view-app-grid-symbolic");
    let library = tabs.add_titled_with_icon(
        &apps.library_nav,
        Some("library"),
        "Library",
        "folder-download-symbolic",
    );
    apps.library_tab.replace(Some(library));
    crate::apps_page::draw_badge(&apps);
    // The toasts show over every tab.
    apps.toasts.set_child(Some(&tabs));
    let switcher = adw::ViewSwitcher::builder()
        .stack(&tabs)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    let header = adw::HeaderBar::builder().title_widget(&switcher).build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&apps.toasts));

    // A headset's "Sound settings…" opens Settings → Sound (BT6).
    {
        let (tabs, pages, row) = (tabs.clone(), pages.clone(), sound_row.clone());
        bluetooth.on_sound.replace(Some(Box::new(move || {
            tabs.set_visible_child_name("settings");
            pages.select_row(Some(&row));
        })));
    }

    // About's "Change…" by the name opens Time & language, where it's set.
    {
        let (tabs, pages, row) = (tabs.clone(), pages.clone(), time_row.clone());
        about.on_name.replace(Some(Box::new(move || {
            tabs.set_visible_child_name("settings");
            pages.select_row(Some(&row));
        })));
    }
    // Storage's other drives open Settings → Drives.
    {
        let (tabs, pages, row) = (tabs.clone(), pages.clone(), drives_row.clone());
        storage.on_drives.replace(Some(Box::new(move || {
            tabs.set_visible_child_name("settings");
            pages.select_row(Some(&row));
        })));
    }
    // The Library's firmware line opens Settings → About (AF4).
    {
        let (tabs, pages, row) = (tabs.clone(), pages.clone(), about_row.clone());
        apps.system.on_firmware.replace(Some(Box::new(move || {
            tabs.set_visible_child_name("settings");
            pages.select_row(Some(&row));
        })));
    }

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Gimbal Manager")
        .default_width(960)
        .default_height(700)
        .width_request(720)
        .height_request(480)
        .content(&view)
        .build();
    window.add_css_class("gimbal-manager");

    // The page refreshes on a timer only while the window is shown.
    let w = wifi.clone();
    window.connect_map(move |_| wifi_page::start(&w));
    let w = wifi.clone();
    window.connect_unmap(move |_| wifi_page::stop(&w));

    Rc::new(Ui {
        window,
        tabs,
        wifi,
        apps,
        agents,
        displays,
        pages,
        displays_row,
        history,
        history_row,
        drives,
        drives_row,
        sound,
        sound_row,
        bluetooth,
        bluetooth_row,
        printers,
        printers_row,
        keyboard,
        keyboard_row,
        mouse,
        mouse_row,
        power,
        power_row,
        network,
        network_row,
        users,
        users_row,
        time,
        time_row,
        defaults,
        defaults_row,
        about,
        about_row,
        storage,
        storage_row,
        accessibility,
        accessibility_row,
        privacy,
        privacy_row,
        startup,
        startup_row,
        export,
        export_row,
        agents_row: agents_row.clone(),
        appearance,
        appearance_row,
        sharing,
        sharing_row,
        firewall,
        firewall_row,
        graphics,
        graphics_row,
    })
}
