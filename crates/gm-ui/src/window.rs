// SPDX-License-Identifier: GPL-3.0-or-later
//! The main window: a tab switcher in the header (Settings, Store and
//! Library, P5e, and AI, AI1) and, in Settings, a sidebar of pages (Wi-Fi,
//! Displays, M2, Sound, M4, Bluetooth, M5, Keyboard, M6, Default apps, M14,
//! Drives, M3, History, H1), with a search above it that finds pages and the
//! settings on them (gm-core's settings_search; Ctrl+F). AI & Agents (D16)
//! is the AI tab's (`ai_tab`).

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::settings_search::{self, Hit, Setting};
use gm_network::Source;

use crate::about_page::{self, AboutPage};
use crate::accessibility_page::{self, AccessibilityPage};
use crate::agents_page::AgentsPage;
use crate::ai_tab::{self, AiTab};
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
window.gimbal-manager .search-found { background-color: alpha(@accent_bg_color, 0.25); }
";

// `tabs` and `wifi` are read by the tests; the app itself only shows the window.
#[cfg_attr(not(test), allow(dead_code))]
pub struct Ui {
    pub window: adw::ApplicationWindow,
    pub tabs: adw::ViewStack,
    pub wifi: Rc<WifiPage>,
    pub apps: Rc<AppsPage>,
    /// The AI & Agents page, the AI tab's Assistant section.
    pub agents: Rc<AgentsPage>,
    /// The AI tab (AI1).
    pub ai: Rc<AiTab>,
    pub displays: Rc<DisplaysPage>,
    pub pages: gtk::ListBox,
    /// The search above the sidebar, and its results in the sidebar's place.
    pub search: gtk::SearchEntry,
    pub results: gtk::ListBox,
    /// Each sidebar row with its page, in the sidebar's order.
    pub settings_pages: Pages,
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
    pub export_row: gtk::ListBoxRow,
    pub appearance: Rc<AppearancePage>,
    pub appearance_row: gtk::ListBoxRow,
    pub sharing: Rc<SharingPage>,
    pub sharing_row: gtk::ListBoxRow,
    pub firewall: Rc<FirewallPage>,
    pub firewall_row: gtk::ListBoxRow,
    pub graphics: Rc<GraphicsPage>,
    pub graphics_row: gtk::ListBoxRow,
    /// The application the window belongs to (M33: the quit check uses it).
    pub app: adw::Application,
    /// Things that keep Gimbal Manager running with no window on screen:
    /// the welcome while it has stepped aside for this window, and its
    /// installs (M33 CL2).
    pub staying: std::cell::Cell<u32>,
}

/// Nothing is on screen and nothing is running that needs the app: no
/// visible window of its own and nothing counted in `staying` (M33 CL2).
pub fn idle(ui: &Ui) -> bool {
    ui.staying.get() == 0 && !ui.app.windows().iter().any(|w| w.is_visible())
}

/// A test drops its `Ui` without closing the window. The application keeps
/// its windows, so without this every test's pages, file monitors and timers
/// stayed alive and later tests' idle callbacks were starved (M53 r1 check).
#[cfg(test)]
impl Drop for Ui {
    fn drop(&mut self) {
        for window in self.app.windows() {
            window.destroy();
        }
        self.window.destroy();
    }
}

/// Quits once nothing is left (M33 CL2). The main window only hides when
/// closed (CL1), so it no longer ends the app by going away: this does.
/// The login's welcome also builds the window without showing it, so its
/// close runs this too. Never with the tests' stand-ins.
pub fn quit_when_idle(ui: &Ui) {
    if idle(ui) && matches!(ui.apps.source, apps_page::Source::System) {
        ui.app.quit();
    }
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
    let origin = gtk::graphene::Point::new(0.0, 0.0);
    let adjustment = scrolled.vadjustment();
    // Measured from the top of what scrolls when there's a viewport, so it
    // doesn't depend on where it's scrolled now: a second call before the
    // next layout would otherwise scroll past it.
    if let Some(content) = child
        .downcast_ref::<gtk::Viewport>()
        .and_then(gtk::Viewport::child)
    {
        let Some(point) = widget.compute_point(&content, &origin) else {
            return;
        };
        adjustment.set_value(f64::from(point.y()) - 12.0);
    } else {
        let Some(point) = widget.compute_point(&child, &origin) else {
            return;
        };
        adjustment.set_value(adjustment.value() + f64::from(point.y()) - 12.0);
    }
}

/// The AI tab (AI1; `gimbal-manager --ai`, and the welcome after AI is
/// turned on, M29).
pub fn show_ai(ui: &Ui) {
    ui.tabs.set_visible_child_name(ai_tab::NAME);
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

/// Settings → Network with the Exit node list open (`gimbal-manager
/// --exit-nodes`, the bar's exit-node tile, M35). The list opens once
/// Tailscale has been read.
pub fn show_exit_nodes(ui: &Ui) {
    show_network(ui);
    crate::network_page::open_exits(&ui.network);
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

/// Each sidebar row with its page, in the sidebar's order.
pub type Pages = Rc<Vec<(gtk::ListBoxRow, adw::NavigationPage)>>;

/// The sidebar row and page with this tag.
fn page_for<'a>(pages: &'a Pages, tag: &str) -> Option<&'a (gtk::ListBoxRow, adw::NavigationPage)> {
    pages.iter().find(|(_, p)| p.tag().as_deref() == Some(tag))
}

/// A sidebar row's icon (see `sidebar_row`).
fn row_icon(row: &gtk::ListBoxRow) -> Option<gtk::glib::GString> {
    row.child()?
        .first_child()?
        .downcast::<gtk::Image>()
        .ok()?
        .icon_name()
}

/// A group's or row's title as shown: they take markup, so "&" is "&amp;".
fn plain(title: &str) -> String {
    title.replace("&amp;", "&")
}

fn descendants(widget: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
    let mut child = widget.first_child();
    while let Some(c) = child {
        out.push(c.clone());
        descendants(&c, out);
        child = c.next_sibling();
    }
}

/// Whether `widget` is shown when `page` is: it and everything between them
/// is visible.
fn shown_in(widget: &gtk::Widget, page: &gtk::Widget) -> bool {
    let mut cur = Some(widget.clone());
    while let Some(c) = cur {
        if c == *page {
            return true;
        }
        if !c.is_visible() {
            return false;
        }
        cur = c.parent();
    }
    true
}

/// A setting's group or row on its page: the first one shown, or else the
/// first one there.
pub fn find_setting(page: &adw::NavigationPage, setting: &Setting) -> Option<gtk::Widget> {
    let root: &gtk::Widget = page.upcast_ref();
    let mut all = Vec::new();
    descendants(root, &mut all);
    let titled = |w: &gtk::Widget, title: &str| -> bool {
        if let Some(g) = w.downcast_ref::<adw::PreferencesGroup>() {
            plain(&g.title()) == title
        } else {
            false
        }
    };
    let row_titled = |w: &gtk::Widget, title: &str| -> bool {
        w.downcast_ref::<adw::PreferencesRow>()
            .is_some_and(|r| plain(&r.title()) == title)
    };
    let found: Vec<gtk::Widget> = if setting.row.is_empty() {
        all.into_iter()
            .filter(|w| titled(w, setting.group))
            .collect()
    } else if setting.group.is_empty() {
        all.into_iter()
            .filter(|w| row_titled(w, setting.row))
            .collect()
    } else {
        let groups: Vec<gtk::Widget> = all
            .iter()
            .filter(|w| titled(w, setting.group))
            .cloned()
            .collect();
        all.into_iter()
            .filter(|w| row_titled(w, setting.row) && groups.iter().any(|g| w.is_ancestor(g)))
            .collect()
    };
    found
        .iter()
        .find(|w| shown_in(w, root))
        .or(found.first())
        .cloned()
}

/// One search result: the page's icon, the setting and, under it, its page.
fn result_row(hit: &Hit, icon: &str) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.set_margin_top(8);
    line.set_margin_bottom(8);
    line.set_margin_start(6);
    let image = gtk::Image::from_icon_name(icon);
    image.set_valign(gtk::Align::Center);
    line.append(&image);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    words.set_valign(gtk::Align::Center);
    let title = gtk::Label::builder()
        .label(hit.title())
        .xalign(0.0)
        .wrap(true)
        .build();
    words.append(&title);
    if hit.setting.is_some() {
        let page = gtk::Label::builder()
            .label(hit.page.title)
            .xalign(0.0)
            .build();
        page.add_css_class("caption");
        page.add_css_class("dim-label");
        words.append(&page);
    }
    line.append(&words);
    gtk::ListBoxRow::builder().child(&line).build()
}

/// Fills the results for `text`. A setting this computer doesn't show (no
/// battery, Tailscale not set up) isn't offered.
fn show_hits(
    results: &gtk::ListBox,
    hits: &RefCell<Vec<Hit>>,
    pages: &Pages,
    tabs: Option<&adw::ViewStack>,
    ai_on: bool,
    text: &str,
) {
    // Row by row: remove_all() takes the placeholder too.
    while let Some(row) = results.row_at_index(0) {
        results.remove(&row);
    }
    let found: Vec<Hit> = settings_search::query(text)
        .into_iter()
        .filter(|h| {
            // Another tab, found by name (M40's Library); Local AI only
            // while AI is on (D16).
            if settings_search::is_tab(h.page.tag) {
                return ai_on || !settings_search::needs_ai(h.page.tag);
            }
            let Some((_, page)) = page_for(pages, h.page.tag) else {
                return false;
            };
            let Some(setting) = h.setting else {
                return true;
            };
            find_setting(page, &setting).is_none_or(|w| shown_in(&w, page.upcast_ref()))
        })
        .collect();
    for hit in &found {
        let icon = if settings_search::is_tab(hit.page.tag) {
            // The tab's own icon in the header (the Library's, the AI tab's).
            tabs.and_then(|t| t.child_by_name(settings_search::tab_of(hit.page.tag)))
                .and_then(|child| tabs.map(|t| t.page(&child)))
                .and_then(|p| p.icon_name())
                .unwrap_or_default()
        } else {
            page_for(pages, hit.page.tag)
                .and_then(|(row, _)| row_icon(row))
                .unwrap_or_default()
        };
        results.append(&result_row(hit, &icon));
    }
    hits.replace(found);
}

/// Opens a result's page and, for a setting, scrolls to it and marks it for
/// a moment.
fn open_hit(
    hit: &Hit,
    sidebar: &gtk::ListBox,
    split: &adw::NavigationSplitView,
    pages: &Pages,
    keyboard: &Rc<KeyboardPage>,
) {
    let Some((row, page)) = page_for(pages, hit.page.tag) else {
        return;
    };
    sidebar.select_row(Some(row));
    split.set_show_content(true);
    let Some(setting) = hit.setting else {
        return;
    };
    // Keyboard shortcuts is a page of its own, reached from this row.
    if setting.page == "keyboard" && setting.row == "Keyboard shortcuts" {
        keyboard_page::show_shortcuts(keyboard);
        return;
    }
    let Some(widget) = find_setting(page, &setting) else {
        return;
    };
    reveal(&widget);
}

/// Brings `widget` into view: back out of any page pushed over it, open the
/// rows it's folded in, scroll to it, and mark it for a moment.
fn reveal(widget: &gtk::Widget) {
    let mut cur = widget.parent();
    while let Some(c) = cur {
        if let Some(expander) = c.downcast_ref::<adw::ExpanderRow>() {
            expander.set_expanded(true);
        }
        if let Some(page) = c.downcast_ref::<adw::NavigationPage>()
            && let Some(view) = c.parent().and_downcast::<adw::NavigationView>()
        {
            view.pop_to_page(page);
        }
        cur = c.parent();
    }
    // Only the newest reveal acts: one opened a moment earlier (Wallpaper,
    // then Corner roundness on the same page) must not pull the page back
    // to its own setting when the page is laid out again.
    let turn = REVEAL_TURN.with(|t| {
        t.set(t.get() + 1);
        t.get()
    });
    if let Some(old) = REVEALED.with(|r| r.replace(Some(widget.clone()))) {
        old.remove_css_class("search-found");
    }
    let newest = move || REVEAL_TURN.with(std::cell::Cell::get) == turn;
    scroll_into_view(widget);
    // Marked, not focused: the viewport scrolls to its focus child from a
    // place that may be out of date, past the setting.
    widget.add_css_class("search-found");
    // A page shown for the first time may not be laid out yet: scroll again
    // each time it grows, while the setting is marked, once the rows in it
    // have their places (after this layout, not during it).
    let adjustment = widget
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
        .map(|s| s.vadjustment());
    let grown = adjustment.as_ref().map(|a| {
        let w = widget.clone();
        a.connect_changed(move |_| {
            let w = w.clone();
            gtk::glib::idle_add_local_once(move || {
                if newest() {
                    scroll_into_view(&w);
                }
            });
        })
    });
    let w = widget.clone();
    gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(1600), move || {
        if newest() {
            w.remove_css_class("search-found");
            REVEALED.with(|r| r.replace(None));
        }
        if let (Some(a), Some(id)) = (adjustment, grown) {
            a.disconnect(id);
        }
    });
}

thread_local! {
    /// Counts reveals, so an older one's late scrolls know they're stale.
    static REVEAL_TURN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The setting marked now, unmarked when another is revealed.
    static REVEALED: RefCell<Option<gtk::Widget>> = const { RefCell::new(None) };
}

pub fn build(app: &adw::Application, source: Source, apps_source: apps_page::Source) -> Rc<Ui> {
    // GTK selects a selectable label's whole text whenever it gets the focus,
    // so a failure's reason could open highlighted. Text is selected by the
    // person only (dragging, or Ctrl+A).
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_label_select_on_focus(false);
    }
    add_style();
    let wifi = wifi_page::build(source);
    let ai = ai_tab::build(apps_source.clone());
    let agents = ai.agents.clone();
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
    // M15: what this computer is, and its firmware; last.
    let about_row = sidebar_row("help-about-symbolic", "About");
    pages.append(&about_row);
    pages.select_row(Some(&wifi_row));

    // The search: results take the sidebar's place while there's text.
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search settings")
        .margin_start(8)
        .margin_end(8)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    search.set_widget_name("settings-search");
    search.set_key_capture_widget(Some(&pages));
    let results = gtk::ListBox::new();
    results.add_css_class("navigation-sidebar");
    let nothing = gtk::Label::builder()
        .label("No settings match")
        .wrap(true)
        .margin_top(24)
        .margin_start(12)
        .margin_end(12)
        .build();
    nothing.add_css_class("dim-label");
    results.set_placeholder(Some(&nothing));
    let side = gtk::Stack::new();
    side.set_vexpand(true);
    side.add_named(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&pages)
            .build(),
        Some("pages"),
    );
    side.add_named(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&results)
            .build(),
        Some("results"),
    );
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&search);
    column.append(&side);
    let sidebar = adw::NavigationPage::builder()
        .title("Settings")
        .child(&column)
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
    let by_page: Pages = Rc::new(vec![
        (wifi_row.clone(), content.clone()),
        (network_row.clone(), network_content),
        (sharing_row.clone(), sharing_content),
        (firewall_row.clone(), firewall_content),
        (displays_row.clone(), displays_content),
        (graphics_row.clone(), graphics_content),
        (appearance_row.clone(), appearance_content),
        (sound_row.clone(), sound_content),
        (bluetooth_row.clone(), bluetooth_content),
        (printers_row.clone(), printers_content),
        (keyboard_row.clone(), keyboard_content),
        (mouse_row.clone(), mouse_content),
        (accessibility_row.clone(), accessibility_content),
        (privacy_row.clone(), privacy_content),
        (power_row.clone(), power_content),
        (users_row.clone(), users_content),
        (time_row.clone(), time_content),
        (defaults_row.clone(), defaults_content),
        (startup_row.clone(), startup_content),
        (drives_row.clone(), drives_content),
        (storage_row.clone(), storage_content),
        (export_row.clone(), export_content),
        (history_row.clone(), history_content),
        (about_row.clone(), about_content),
    ]);
    {
        let (split, by_page) = (split.clone(), by_page.clone());
        pages.connect_row_selected(move |_, row| {
            // No row (the selection cleared): the page stays.
            let Some((_, page)) = by_page.iter().find(|(r, _)| Some(r) == row) else {
                return;
            };
            split.set_content(Some(page));
            split.set_show_content(true);
        });
    }
    let hits: Rc<RefCell<Vec<Hit>>> = Rc::default();
    // The tabs, once they're built: a hit on the Library opens its tab.
    let tab_stack: Rc<RefCell<Option<adw::ViewStack>>> = Rc::default();
    let open_tab = {
        let (tab_stack, ai) = (tab_stack.clone(), ai.clone());
        move |hit: &Hit| -> bool {
            if !settings_search::is_tab(hit.page.tag) {
                return false;
            }
            if let Some(t) = tab_stack.borrow().as_ref() {
                t.set_visible_child_name(settings_search::tab_of(hit.page.tag));
            }
            if hit.page.tag == "local-ai" {
                ai_tab::show_local(&ai);
            }
            true
        }
    };
    {
        let (results, hits, by_page) = (results.clone(), hits.clone(), by_page.clone());
        let tab_stack = tab_stack.clone();
        let agents = agents.clone();
        search.connect_search_changed(move |entry| {
            let text = entry.text();
            let ai_on = agents.enabled.is_active();
            show_hits(
                &results,
                &hits,
                &by_page,
                tab_stack.borrow().as_ref(),
                ai_on,
                &text,
            );
            side.set_visible_child_name(if text.trim().is_empty() {
                "pages"
            } else {
                "results"
            });
        });
    }
    search.connect_stop_search(|entry| entry.set_text(""));
    {
        let (pages, split, by_page, hits) =
            (pages.clone(), split.clone(), by_page.clone(), hits.clone());
        let keyboard = keyboard.clone();
        let open_tab = open_tab.clone();
        results.connect_row_activated(move |_, row| {
            let hit = usize::try_from(row.index())
                .ok()
                .and_then(|i| hits.borrow().get(i).copied());
            if let Some(hit) = hit
                && !open_tab(&hit)
            {
                open_hit(&hit, &pages, &split, &by_page, &keyboard);
            }
        });
    }
    {
        let (pages, split, by_page, hits) =
            (pages.clone(), split.clone(), by_page.clone(), hits.clone());
        let keyboard = keyboard.clone();
        // Enter opens the first result.
        search.connect_activate(move |_| {
            let hit = hits.borrow().first().copied();
            if let Some(hit) = hit
                && !open_tab(&hit)
            {
                open_hit(&hit, &pages, &split, &by_page, &keyboard);
            }
        });
    }

    let tabs = adw::ViewStack::new();
    tab_stack.replace(Some(tabs.clone()));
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
    tabs.add_titled_with_icon(&ai.root, Some(ai_tab::NAME), ai_tab::TITLE, ai_tab::ICON);
    // Local AI's Install opens the Store's pages (AI3).
    ai.local.apps.replace(Some(apps.clone()));
    ai.tools.apps.replace(Some(apps.clone()));
    ai.local.tabs.replace(Some(tabs.clone()));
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
    // Storage's known good systems open History's list, where the marks are
    // (M55).
    {
        let (tabs, pages, row) = (tabs.clone(), pages.clone(), history_row.clone());
        let history = history.clone();
        storage.on_history.replace(Some(Box::new(move || {
            tabs.set_visible_child_name("settings");
            pages.select_row(Some(&row));
            crate::history_page::refresh(&history);
            history.nav.pop_to_tag("history-main");
            crate::history_page::show_earlier(&history);
        })));
    }
    // The Library's "Free up space…" opens Settings → Storage at its Free
    // up space group (earlier systems, unused system files), as a search
    // result would (M37).
    {
        let (tabs, pages, split, by_page) =
            (tabs.clone(), pages.clone(), split.clone(), by_page.clone());
        let keyboard = keyboard.clone();
        apps.system.on_free_space.replace(Some(Box::new(move || {
            let Some(page) = settings_search::PAGES.iter().find(|p| p.tag == "storage") else {
                return;
            };
            let hit = Hit {
                page: *page,
                setting: Some(Setting {
                    page: "storage",
                    group: "Free up space",
                    row: "",
                    label: "",
                    words: "",
                }),
            };
            tabs.set_visible_child_name("settings");
            open_hit(&hit, &pages, &split, &by_page, &keyboard);
        })));
    }
    // Coming back to the Library redraws its Gimbal OS group (no network),
    // so space freed meanwhile, in Storage or anywhere else, takes the
    // space row away at once (M37). HANDOFF-24: the publishing job's row is
    // read again too, while it runs.
    {
        let apps = apps.clone();
        tabs.connect_visible_child_name_notify(move |t| {
            if t.visible_child_name().as_deref() == Some("library") {
                crate::library_page::os_job_refresh(&apps);
            }
        });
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
        // M33 CL1: the window is made once and shown again each time the
        // app is opened, so closing it hides it. Destroyed, it would come
        // back without its application and its ✕ would do nothing (GTK
        // ignores a second destroy).
        .hide_on_close(true)
        .build();
    window.add_css_class("gimbal-manager");

    // Ctrl+F on the Settings tab goes to its search.
    {
        let (tabs, search, w) = (tabs.clone(), search.clone(), window.downgrade());
        let keys = gtk::ShortcutController::new();
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<Control>f"),
            Some(gtk::CallbackAction::new(move |_, _| {
                let dialog_open = w.upgrade().is_some_and(|w| w.visible_dialog().is_some());
                if dialog_open || tabs.visible_child_name().as_deref() != Some("settings") {
                    return gtk::glib::Propagation::Proceed;
                }
                search.grab_focus();
                gtk::glib::Propagation::Stop
            })),
        ));
        window.add_controller(keys);
    }

    // The page refreshes on a timer only while the window is shown.
    let w = wifi.clone();
    window.connect_map(move |_| wifi_page::start(&w));
    let w = wifi.clone();
    window.connect_unmap(move |_| wifi_page::stop(&w));

    let ui = Rc::new(Ui {
        app: app.clone(),
        staying: std::cell::Cell::new(0),
        window,
        tabs,
        wifi,
        apps,
        agents,
        ai,
        displays,
        pages,
        search,
        results,
        settings_pages: by_page,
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
        appearance,
        appearance_row,
        sharing,
        sharing_row,
        firewall,
        firewall_row,
        graphics,
        graphics_row,
    });
    // Closed (hidden, CL1): quit if nothing else is left (CL2). On idle, so
    // the window is hidden by then.
    let weak = Rc::downgrade(&ui);
    ui.window.connect_close_request(move |_| {
        let weak = weak.clone();
        glib::idle_add_local_once(move || {
            if let Some(ui) = weak.upgrade() {
                quit_when_idle(&ui);
            }
        });
        glib::Propagation::Proceed
    });
    ui
}
