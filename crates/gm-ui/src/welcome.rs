// SPDX-License-Identifier: GPL-3.0-or-later
//! The welcome (gimbal-manager-prompts/M29-welcome.md): its own window from
//! Gimbal Manager, CachyOS-style. It opens at every login while its "Show at
//! every login" switch is on (WL1). The first time it walks through Welcome,
//! Internet, Coming from another computer?, A few choices, Apps, the tour
//! and Done; after that it opens on a home page with a button for each part
//! (WL2). The starter apps install together (WL5), the tour has real
//! screenshots (WL6), and What's new reads Gimbal OS's changelog (WL7).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gm_core::starter_apps::{self as sa, Source as From, StarterApp};
use gm_core::welcome::{self as wc, WelcomeFile};

use crate::apps_page::{self, Job, Source};
use crate::remote_signin::{self as rs, Choice, Kind, SignInDialog, Sun};
use crate::window::{self, Ui};

/// Where an app is in the welcome's install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppState {
    Waiting,
    Downloading,
    Installing,
    /// R's own setup after its recipe (HANDOFF-16).
    SettingUp,
    Done,
    /// Installed; Maya's own setup is open in a terminal (HANDOFF-17).
    SetupOpen,
    /// Installed, and it asks its own questions when first opened (Hermes,
    /// whose setup the sandbox skips, M36): what to do next.
    DoneOpenIt(&'static str),
    /// Installed, but R's setup stopped: counted as installed.
    SetupFailed(String),
    Failed(String),
}

impl AppState {
    pub(crate) fn words(&self) -> String {
        match self {
            AppState::Waiting => "Waiting".into(),
            AppState::Downloading => "Downloading".into(),
            AppState::Installing => "Installing".into(),
            AppState::SettingUp => "Setting up".into(),
            AppState::Done => "Installed".into(),
            AppState::SetupOpen => "Installed · its setup is open in a terminal window".into(),
            AppState::DoneOpenIt(next) => format!("Installed · {next}"),
            AppState::SetupFailed(why) => format!("Installed, but its setup stopped: {why}"),
            AppState::Failed(why) => format!("Didn't install: {why}"),
        }
    }
}

/// One app's row on the apps page.
pub struct AppRow {
    pub app: &'static StarterApp,
    pub row: adw::ActionRow,
    pub check: gtk::CheckButton,
    pub installed: bool,
    /// How to install it, for an app with ways to choose from (Hermes:
    /// Desktop app or Terminal only, M36).
    pub variant: Option<gtk::DropDown>,
}

pub struct Welcome {
    pub window: adw::Window,
    pub nav: adw::NavigationView,
    pub show_at_login: adw::SwitchRow,
    ui: Rc<Ui>,
    file_path: PathBuf,
    changelog_path: PathBuf,
    pub file: RefCell<WelcomeFile>,
    /// The walk-through is running (else the home page's parts).
    pub walking: Cell<bool>,
    pub online: Cell<bool>,
    // Internet
    pub online_line: gtk::Label,
    pub wifi_box: gtk::Box,
    // A few choices
    pub history: adw::SwitchRow,
    pub ai: adw::SwitchRow,
    pub choice_status: gtk::Label,
    filling: Cell<bool>,
    // Apps
    pub search: gtk::SearchEntry,
    pub rows: RefCell<Vec<AppRow>>,
    pub groups: RefCell<Vec<(sa::Group, adw::PreferencesGroup)>>,
    pub install: gtk::Button,
    pub offline_note: gtk::Box,
    // Tour
    pub carousel: adw::Carousel,
    // Done
    pub done_line: gtk::Label,
    pub done_list: gtk::ListBox,
    pub states: RefCell<Vec<(&'static str, AppState, gtk::Label)>>,
    pub installing: Cell<bool>,
    pub open_library: gtk::Button,
    // Home
    pub whats_new_badge: gtk::Label,
    /// What the fake source recorded (tests): calls the welcome made.
    fake: Option<PathBuf>,
    /// Remote desktop's own sign-in (M34 SI2): asked before the installs,
    /// made once Sunshine runs.
    pub sign_in_dialog: RefCell<Option<Rc<SignInDialog>>>,
    pending_sign_in: RefCell<Option<Choice>>,
    sun: Sun,
    /// R's projects folder (HANDOFF-16), asked before the installs and
    /// given to `gimbal-r setup` after them.
    pub r_projects: RefCell<Option<PathBuf>>,
    pub r_question: RefCell<Option<Rc<crate::r_setup_ui::Question>>>,
    /// Where Maya's models go (HANDOFF-17), asked before the installs and
    /// given to `gimbal-maya setup` after them.
    pub maya_models: RefCell<Option<PathBuf>>,
    pub maya_question: RefCell<Option<Rc<crate::maya_setup_ui::Question>>>,
    /// Keeps a needed app ticked without its own handler running again.
    syncing: Cell<bool>,
}

fn fake_dir(ui: &Ui) -> Option<PathBuf> {
    match &ui.apps.source {
        Source::System => None,
        Source::Fake(dir) => Some(dir.clone()),
    }
}

/// The welcome's file for this source.
pub fn file_path_for(source: &Source) -> PathBuf {
    match source {
        Source::Fake(dir) => dir.join("welcome.json"),
        Source::System => glib::user_config_dir().join(wc::FILE_NAME),
    }
}

/// The changelog for this source.
pub fn changelog_path_for(source: &Source) -> PathBuf {
    match source {
        Source::Fake(dir) => dir.join("CHANGELOG.md"),
        Source::System => PathBuf::from(wc::CHANGELOG),
    }
}

fn file_path(ui: &Ui) -> PathBuf {
    file_path_for(&ui.apps.source)
}

fn changelog_path(ui: &Ui) -> PathBuf {
    changelog_path_for(&ui.apps.source)
}

pub fn read_file(path: &Path) -> WelcomeFile {
    WelcomeFile::parse(std::fs::read_to_string(path).ok().as_deref())
}

fn save(w: &Welcome) {
    let text = w.file.borrow().to_json();
    if let Some(dir) = w.file_path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = w.file_path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &w.file_path);
    }
}

fn record(w: &Welcome, line: &str) {
    if let Some(dir) = &w.fake {
        let _ = apps_page::append_line(&dir.join("welcome-calls"), line);
    }
}

fn title(text: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    l.add_css_class("title-1");
    l
}

fn para(text: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    l.add_css_class("body");
    l
}

fn dim(text: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .xalign(0.0)
        .build();
    l.add_css_class("dim-label");
    l
}

/// A walk-through page: the content in a clamp, and the buttons under it
/// (Skip on the left, the main button on the right).
fn page(
    tag: &str,
    heading: &str,
    content: &impl IsA<gtk::Widget>,
    main: &gtk::Button,
    skip: Option<&gtk::Button>,
) -> adw::NavigationPage {
    // A steady width: the apps list doesn't narrow when a search leaves
    // only short rows (seen in the build VM).
    let clamp = adw::Clamp::builder()
        .maximum_size(640)
        .tightening_threshold(640)
        .child(content)
        .build();
    content.as_ref().set_hexpand(true);
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build();
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_margin_start(18);
    buttons.set_margin_end(18);
    buttons.set_margin_top(6);
    buttons.set_margin_bottom(6);
    if let Some(s) = skip {
        buttons.append(s);
    }
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    buttons.append(&spacer);
    main.add_css_class("suggested-action");
    main.add_css_class("pill");
    buttons.append(main);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&scroller));
    view.add_bottom_bar(&buttons);
    adw::NavigationPage::builder()
        .tag(tag)
        .title(heading)
        .child(&view)
        .build()
}

fn column() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 18);
    b.set_margin_top(24);
    b.set_margin_bottom(24);
    b.set_margin_start(12);
    b.set_margin_end(12);
    b
}

/// A switch row whose words are plain text (they hold "&").
fn plain_switch(title: &str, subtitle: &str) -> adw::SwitchRow {
    let row = adw::SwitchRow::new();
    row.set_use_markup(false);
    row.set_title(title);
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    row
}

fn button(label: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.set_widget_name(name);
    b
}

/// The walk-through's pages, in order.
pub const WALK: [&str; 7] = [
    "welcome", "internet", "restore", "choices", "apps", "tour", "done",
];

/// The tour's cards: picture, heading, words (with the person's keys
/// filled in), and what Show me opens.
struct Card {
    /// The card's screenshot (WL6). None until the tour's screenshots are
    /// taken with Gimbal OS's proper background (Kyle, Dec 8): then
    /// `scripts/welcome-screens.sh` writes crates/gm-ui/data/welcome/*.jpg
    /// and each card gets `Some(include_bytes!("../data/welcome/NAME.jpg"))`.
    picture: Option<&'static [u8]>,
    heading: &'static str,
    words: String,
    show: Option<&'static str>,
}

fn cards(keys: &Keys) -> Vec<Card> {
    vec![
        Card {
            picture: None,
            heading: "The bar",
            words: "Workspaces on the left, the clock in the middle, and on the right the Control Center: Wi-Fi, sound, power and the look. A click on any empty part of the bar opens it.".into(),
            show: Some("bar"),
        },
        Card {
            picture: None,
            heading: "Finding apps",
            words: match &keys.launcher {
                Some(k) => format!("Press {k} and start typing an app's name. The dock at the bottom holds your favourites."),
                None => "Open the launcher from the bar and start typing an app's name. The dock at the bottom holds your favourites.".into(),
            },
            show: Some("launcher"),
        },
        Card {
            picture: None,
            heading: "Windows and layouts",
            words: "Windows arrange themselves. The layouts button on the bar changes how this workspace arranges them; the default for every workspace is in Settings → Appearance → Windows.".into(),
            show: Some("windows"),
        },
        Card {
            picture: None,
            heading: "Gimbal Manager",
            words: "Settings for the whole computer, the Store for apps and the Library for what you have and its updates. It also installs .deb files, AppImages and install commands from websites.".into(),
            show: Some("manager"),
        },
        Card {
            picture: None,
            heading: "Gimbal Files",
            words: "Your files, your drives and the desktop. Drives you plug in show up on the left.".into(),
            show: Some("files"),
        },
        Card {
            picture: None,
            heading: "Updates and going back",
            words: format!(
                "Gimbal gets updates ready at night and asks on Saturdays. Settings → History goes back to any earlier system, and the boot menu lists them too.{}",
                match &keys.shortcuts {
                    Some(k) => format!(" {k} shows every shortcut."),
                    None => String::new(),
                }
            ),
            show: Some("updates"),
        },
    ]
}

/// The person's own keys for the tour (M6b's files).
pub struct Keys {
    pub launcher: Option<String>,
    pub shortcuts: Option<String>,
}

fn keys(ui: &Ui) -> Keys {
    let paths = crate::shortcuts_page::Paths::of(&ui.apps.source);
    let defaults = std::fs::read_to_string(&paths.defaults).unwrap_or_default();
    let changes =
        gm_core::shortcuts::Changes::parse(std::fs::read_to_string(&paths.changes).ok().as_deref());
    Keys {
        launcher: wc::keys_for(&defaults, &changes, "panel-toggle launcher"),
        shortcuts: wc::keys_for(&defaults, &changes, "gimbal-manager --shortcuts"),
    }
}

fn online_now() -> bool {
    gio::NetworkMonitor::default().connectivity() == gio::NetworkConnectivity::Full
}

/// Opens the welcome (or brings an open one to the front).
pub fn open(app: &adw::Application, ui: &Rc<Ui>) -> Rc<Welcome> {
    thread_local! {
        static OPEN: RefCell<Option<Rc<Welcome>>> = const { RefCell::new(None) };
    }
    if let Some(w) = OPEN.with(|o| o.borrow().clone())
        && w.window.is_visible()
    {
        w.window.present();
        return w;
    }
    let w = build(app, ui);
    OPEN.with(|o| o.replace(Some(w.clone())));
    w.window.present();
    w
}

/// Opens the welcome straight at its apps (the Store's "Starter apps" and
/// its search, 0.39.2), with `select` ticked and searched for when given.
pub fn open_apps(app: &adw::Application, ui: &Rc<Ui>, select: Option<&str>) -> Rc<Welcome> {
    let w = open(app, ui);
    open_part(&w, "apps");
    if let Some(id) = select
        && let Some(starter) = sa::by_id(id)
    {
        for r in w.rows.borrow().iter() {
            if r.app.id == id && !r.installed {
                r.check.set_active(true);
            }
        }
        w.search.set_text(starter.name);
    }
    w
}

pub fn build(app: &adw::Application, ui: &Rc<Ui>) -> Rc<Welcome> {
    let fake = fake_dir(ui);
    let file_path = file_path(ui);
    let file = read_file(&file_path);
    let online = match &fake {
        Some(dir) => !dir.join("offline").exists(),
        None => online_now(),
    };

    let window = adw::Window::builder()
        .application(app)
        .title("Welcome to Gimbal OS")
        .default_width(760)
        .default_height(800)
        .build();
    window.set_widget_name("welcome");
    let nav = adw::NavigationView::new();
    let show_at_login = plain_switch("Show at every login", "");
    show_at_login.set_active(file.show_at_login);
    show_at_login.set_widget_name("wl-show-at-login");
    let footer_list = gtk::ListBox::new();
    footer_list.add_css_class("boxed-list");
    footer_list.set_selection_mode(gtk::SelectionMode::None);
    footer_list.append(&show_at_login);
    footer_list.set_margin_start(18);
    footer_list.set_margin_end(18);
    footer_list.set_margin_bottom(12);
    footer_list.set_margin_top(6);
    let outer = adw::ToolbarView::new();
    outer.set_content(Some(&nav));
    outer.add_bottom_bar(&footer_list);
    window.set_content(Some(&outer));

    let online_line = gtk::Label::builder().wrap(true).build();
    online_line.set_widget_name("wl-online");
    let wifi_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let history = plain_switch(
        "Keep a history of system changes",
        "Every change to the system is saved, so you can see what changed and when. Settings → History.",
    );
    history.set_active(ui.history.switch.is_active());
    history.set_widget_name("wl-history");
    let ai = plain_switch(
        "AI features",
        "Gimbal's own AI helpers, such as reading install instructions for you. Off means none of them appear anywhere. The AI tab in Gimbal Manager.",
    );
    ai.set_active(ui.agents.enabled.is_active());
    ai.set_widget_name("wl-ai");
    let choice_status = dim("");
    choice_status.set_visible(false);
    choice_status.set_widget_name("wl-choice-status");
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search apps")
        .build();
    search.set_widget_name("wl-search");
    let install = button("Skip", "wl-install");
    let offline_note = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let carousel = adw::Carousel::builder().vexpand(true).build();
    carousel.set_widget_name("wl-tour");
    let done_line = gtk::Label::builder().wrap(true).build();
    done_line.set_widget_name("wl-done-line");
    let done_list = gtk::ListBox::new();
    done_list.add_css_class("boxed-list");
    done_list.set_selection_mode(gtk::SelectionMode::None);
    let open_library = button("Open the Library", "wl-open-library");
    let whats_new_badge = gtk::Label::new(Some("New"));
    whats_new_badge.add_css_class("accent");
    whats_new_badge.set_widget_name("wl-whats-new-badge");

    let w = Rc::new(Welcome {
        window,
        nav,
        show_at_login,
        ui: ui.clone(),
        file_path,
        changelog_path: changelog_path(ui),
        file: RefCell::new(file),
        walking: Cell::new(false),
        online: Cell::new(online),
        online_line,
        wifi_box,
        history,
        ai,
        choice_status,
        filling: Cell::new(false),
        search,
        rows: RefCell::new(Vec::new()),
        groups: RefCell::new(Vec::new()),
        install,
        offline_note,
        carousel,
        done_line,
        done_list,
        states: RefCell::new(Vec::new()),
        installing: Cell::new(false),
        open_library,
        whats_new_badge,
        sun: Sun {
            fake: fake.clone(),
            calls: "welcome-calls",
        },
        fake,
        sign_in_dialog: RefCell::default(),
        pending_sign_in: RefCell::default(),
        r_projects: RefCell::default(),
        r_question: RefCell::default(),
        maya_models: RefCell::default(),
        maya_question: RefCell::default(),
        syncing: Cell::new(false),
    });

    // The switch is saved at once (WL1).
    let p = w.clone();
    w.show_at_login.connect_active_notify(move |s| {
        p.file.borrow_mut().show_at_login = s.is_active();
        save(&p);
        record(&p, &format!("show-at-login {}", s.is_active()));
    });
    // Closing marks the walk-through done; installs keep going (the app is
    // held, and counted in `staying`, while they run).
    let p = w.clone();
    w.window.connect_close_request(move |_| {
        if !p.file.borrow().walked {
            p.file.borrow_mut().walked = true;
            save(&p);
        }
        let q = p.clone();
        glib::idle_add_local_once(move || window::quit_when_idle(&q.ui));
        glib::Propagation::Proceed
    });

    for page in [
        welcome_page(&w),
        internet_page(&w),
        restore_page(&w),
        choices_page(&w),
        apps_page_(&w),
        tour_page(&w),
        done_page(&w),
        home_page(&w),
    ] {
        w.nav.add(&page);
    }
    start(&w);
    w
}

/// While Gimbal Manager's own window does something the welcome sent it to
/// (a restore, Settings, Show me), the welcome steps aside: it floats above
/// tiled windows and would cover them (build VM). It comes back once `done`
/// says so. Until then it keeps the app running (M33 CL2: closing
/// Gimbal Manager's window brings the welcome back rather than quitting).
fn step_aside(w: &Rc<Welcome>, done: fn(&Ui) -> bool) {
    if w.fake.is_some() {
        return;
    }
    w.window.set_visible(false);
    stay(&w.ui);
    let p = w.clone();
    glib::spawn_future_local(async move {
        // Give the other window a moment to show what it opened.
        glib::timeout_future(std::time::Duration::from_secs(1)).await;
        while !done(&p.ui) {
            glib::timeout_future(std::time::Duration::from_millis(500)).await;
        }
        p.window.present();
        leave(&p.ui);
    });
}

/// Counts something that keeps the app running with nothing on screen
/// (`Ui::staying`, M33 CL2); `leave` ends it.
pub fn stay(ui: &Ui) {
    ui.staying.set(ui.staying.get() + 1);
}

pub fn leave(ui: &Ui) {
    ui.staying.set(ui.staying.get().saturating_sub(1));
}

fn restore_done(ui: &Ui) -> bool {
    ui.window.visible_dialog().is_none()
}

fn manager_closed(ui: &Ui) -> bool {
    !ui.window.is_visible()
}

/// Shows the walk-through or the home page, by the file.
pub fn start(w: &Rc<Welcome>) {
    let walked = w.file.borrow().opens_home();
    w.walking.set(!walked);
    let root = if walked { "home" } else { "welcome" };
    if let Some(page) = w.nav.find_page(root) {
        w.nav.replace(&[page]);
    }
    refresh_home(w);
}

/// The main button: the next page in the walk-through, or back to the home
/// page.
fn next(w: &Rc<Welcome>, from: &str) {
    if !w.walking.get() {
        w.nav.pop_to_tag("home");
        return;
    }
    let i = WALK.iter().position(|t| *t == from).unwrap_or(0);
    match WALK.get(i + 1) {
        Some(tag) => {
            enter(w, tag);
            w.nav.push_by_tag(tag);
        }
        None => finish_walk(w),
    }
}

/// Opens a part from the home page.
pub fn open_part(w: &Rc<Welcome>, tag: &str) {
    if w.nav.visible_page().and_then(|p| p.tag()).as_deref() == Some(tag) {
        return;
    }
    enter(w, tag);
    w.nav.push_by_tag(tag);
}

/// What a page reads again as it's shown.
fn enter(w: &Rc<Welcome>, tag: &str) {
    match tag {
        "internet" => refresh_internet(w),
        "choices" => refresh_choices(w),
        "apps" => refresh_apps(w),
        _ => {}
    }
}

/// The end of the walk-through: done is saved, the window closes, and AI
/// turned on opens AI & Agents' setup (WL2 page 4).
fn finish_walk(w: &Rc<Welcome>) {
    {
        let mut f = w.file.borrow_mut();
        f.walked = true;
    }
    save(w);
    w.walking.set(false);
    if w.ai.is_active() && !w.ui.agents.enabled.is_active() {
        w.ui.agents.enabled.set_active(true);
    }
    if w.ai.is_active() {
        window::show_ai(&w.ui);
        w.ui.window.present();
    }
    w.window.close();
}

fn skip_button(w: &Rc<Welcome>, from: &'static str) -> gtk::Button {
    let b = button("Skip", &format!("wl-skip-{from}"));
    b.add_css_class("flat");
    let p = w.clone();
    b.connect_clicked(move |_| next(&p, from));
    b
}

fn main_button(w: &Rc<Welcome>, from: &'static str, label: &str) -> gtk::Button {
    let b = button(label, &format!("wl-next-{from}"));
    let p = w.clone();
    b.connect_clicked(move |_| next(&p, from));
    b
}

fn welcome_page(w: &Rc<Welcome>) -> adw::NavigationPage {
    let c = column();
    c.set_valign(gtk::Align::Center);
    c.append(&title("Welcome to Gimbal OS"));
    c.append(&para(
        "Gimbal OS is a desktop built on NixOS: every change to the system can be undone, and updates never leave it half-done.",
    ));
    c.append(&para(
        "This welcome gets you online, brings your files over if you have them, and helps you pick some apps. Everything here can be changed later in Gimbal Manager.",
    ));
    page(
        "welcome",
        "Welcome",
        &c,
        &main_button(w, "welcome", "Get started"),
        None,
    )
}

fn internet_page(w: &Rc<Welcome>) -> adw::NavigationPage {
    let c = column();
    c.append(&title("Internet"));
    c.append(&w.online_line);
    w.wifi_box.set_vexpand(true);
    c.append(&w.wifi_box);
    page(
        "internet",
        "Internet",
        &c,
        &main_button(w, "internet", "Next"),
        Some(&skip_button(w, "internet")),
    )
}

fn refresh_internet(w: &Rc<Welcome>) {
    if w.fake.is_none() {
        w.online.set(online_now());
    }
    while let Some(child) = w.wifi_box.first_child() {
        w.wifi_box.remove(&child);
    }
    if w.online.get() {
        w.online_line
            .set_label("You're connected to the internet. Nothing to do here.");
    } else {
        w.online_line.set_label(
            "You're not connected. Pick a Wi-Fi network, or plug in a network cable. Apps need this.",
        );
        let wifi = crate::wifi_page::build(crate::source_from_env());
        wifi.root.set_vexpand(true);
        wifi.root.set_size_request(-1, 360);
        w.wifi_box.append(&wifi.root);
    }
}

fn restore_page(w: &Rc<Welcome>) -> adw::NavigationPage {
    let c = column();
    c.append(&title("Coming from another computer?"));
    c.append(&para(
        "Bring your files and settings from an export, or from another drive with your old home folder on it.",
    ));
    let restore = button("Restore…", "wl-restore");
    restore.add_css_class("pill");
    restore.set_halign(gtk::Align::Center);
    let p = w.clone();
    restore.connect_clicked(move |_| {
        record(&p, "restore");
        window::show_export(&p.ui);
        p.ui.window.present();
        crate::export_page::open_restore(&p.ui.export);
        step_aside(&p, restore_done);
    });
    c.append(&restore);
    c.append(&dim(
        "The restore opens in Gimbal Manager. Come back here when it's done; a restore that waits for the restart carries on by itself.",
    ));
    page(
        "restore",
        "Restore",
        &c,
        &main_button(w, "restore", "Start fresh"),
        Some(&skip_button(w, "restore")),
    )
}

fn choices_page(w: &Rc<Welcome>) -> adw::NavigationPage {
    let c = column();
    c.append(&title("A few choices"));
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.append(&w.history);
    list.append(&w.ai);
    c.append(&list);
    c.append(&w.choice_status);
    c.append(&dim(
        "Change the look (light or dark, colours, wallpaper) from the bar's Control Center.",
    ));
    let p = w.clone();
    w.history.connect_active_notify(move |s| {
        if p.filling.get() {
            return;
        }
        set_history(&p, s.is_active());
    });
    let p = w.clone();
    w.ai.connect_active_notify(move |s| {
        if p.filling.get() {
            return;
        }
        record(&p, &format!("ai {}", s.is_active()));
        // Off is a first-class choice (D16); on is finished in AI & Agents
        // after the welcome.
        if !s.is_active() {
            p.ui.agents.enabled.set_active(false);
        }
    });
    page(
        "choices",
        "A few choices",
        &c,
        &main_button(w, "choices", "Next"),
        Some(&skip_button(w, "choices")),
    )
}

fn refresh_choices(w: &Rc<Welcome>) {
    w.filling.set(true);
    w.history.set_active(w.ui.history.switch.is_active());
    w.ai.set_active(w.ui.agents.enabled.is_active() || w.ai.is_active());
    w.filling.set(false);
}

fn set_history(w: &Rc<Welcome>, on: bool) {
    w.history.set_sensitive(false);
    w.choice_status.set_visible(true);
    w.choice_status.set_label(if on {
        "Turning history on…"
    } else {
        "Turning history off…"
    });
    let p = w.clone();
    glib::spawn_future_local(async move {
        let outcome = apps_page::run_quiet(&p.ui.apps, &Job::SetHistory(on), |_| {}).await;
        p.history.set_sensitive(true);
        crate::history_page::refresh(&p.ui.history);
        if outcome.ok {
            p.choice_status.set_visible(false);
        } else {
            p.choice_status.set_label(&outcome.message);
            p.filling.set(true);
            p.history.set_active(!on);
            p.filling.set(false);
        }
    });
}

/// The app's own icon from Flathub's cached catalog, else its group's.
fn icon_for(w: &Welcome, app: &StarterApp) -> gtk::Image {
    let image = if app.icon.is_empty() {
        None
    } else {
        let dirs: Vec<PathBuf> = match &w.fake {
            Some(dir) => vec![dir.join("icons")],
            None => ["128x128", "64x64"]
                .iter()
                .map(|s| {
                    PathBuf::from("/var/lib/flatpak/appstream/flathub/x86_64/active/icons").join(s)
                })
                .collect(),
        };
        dirs.iter()
            .map(|d| d.join(format!("{}.png", app.icon)))
            .find(|f| f.is_file())
            .map(gtk::Image::from_file)
    };
    let image = image.unwrap_or_else(|| gtk::Image::from_icon_name(app.group.icon()));
    image.set_pixel_size(32);
    image
}

fn apps_page_(w: &Rc<Welcome>) -> adw::NavigationPage {
    let c = column();
    c.append(&title("Apps"));
    c.append(&para(
        "Tick the apps you'd like. They install together, while you carry on.",
    ));
    w.offline_note.set_visible(false);
    let off = dim("Connect to the internet to install apps.");
    off.set_halign(gtk::Align::Center);
    let connect = button("Connect to the internet", "wl-connect");
    connect.set_halign(gtk::Align::Center);
    let p = w.clone();
    connect.connect_clicked(move |_| {
        enter(&p, "internet");
        p.nav.push_by_tag("internet");
    });
    w.offline_note.append(&off);
    w.offline_note.append(&connect);
    c.append(&w.offline_note);
    c.append(&w.search);
    for g in sa::Group::ALL {
        let group = adw::PreferencesGroup::builder()
            .title(glib::markup_escape_text(g.title()))
            .build();
        if g == sa::Group::Games {
            let note = gtk::LinkButton::with_label(
                "gimbal:graphics",
                "GameMode, MangoHud, GE-Proton and Gamescope are in Settings → Graphics & gaming.",
            );
            note.set_halign(gtk::Align::Start);
            note.set_widget_name("wl-gaming-link");
            let p = w.clone();
            note.connect_activate_link(move |_| {
                window::show_graphics(&p.ui);
                p.ui.window.present();
                glib::Propagation::Stop
            });
            group.set_header_suffix(None::<&gtk::Widget>);
            group.set_description(None);
            let wrap = gtk::Box::new(gtk::Orientation::Vertical, 0);
            wrap.append(&note);
            group.add(&wrap);
        }
        for app in sa::LIST.iter().filter(|a| a.group == g) {
            let check = gtk::CheckButton::new();
            check.set_widget_name(&format!("wl-app-{}", app.id));
            check.set_valign(gtk::Align::Center);
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(app.name);
            row.set_subtitle(app.line);
            row.set_activatable_widget(Some(&check));
            row.add_prefix(&icon_for(w, app));
            let label = gtk::Label::new(Some(app.source.label()));
            label.add_css_class("dim-label");
            label.add_css_class("caption");
            row.add_suffix(&label);
            // Its ways to install, the first chosen (M36: Hermes's desktop
            // app, since Gimbal is GUI-first).
            let variant = (!app.variants.is_empty()).then(|| {
                let labels: Vec<&str> = app.variants.iter().map(|v| v.label).collect();
                let d = gtk::DropDown::from_strings(&labels);
                d.set_widget_name(&format!("wl-variant-{}", app.id));
                d.set_valign(gtk::Align::Center);
                d.set_tooltip_text(Some("How to install it"));
                row.add_suffix(&d);
                d
            });
            row.add_suffix(&check);
            let p = w.clone();
            check.connect_toggled(move |_| count(&p));
            group.add(&row);
            w.rows.borrow_mut().push(AppRow {
                app,
                row,
                check,
                installed: false,
                variant,
            });
        }
        c.append(&group);
        w.groups.borrow_mut().push((g, group));
    }
    let p = w.clone();
    w.search
        .connect_search_changed(move |s| filter(&p, &s.text()));
    let p = w.clone();
    w.install.connect_clicked(move |_| {
        let ids = ticked(&p);
        if ids.is_empty() {
            next(&p, "apps");
            return;
        }
        start_installs(&p, &ids);
        next(&p, "apps");
    });
    page("apps", "Apps", &c, &w.install, None)
}

/// The way chosen for an app with variants (0, the default, otherwise).
pub fn picked_variant(w: &Welcome, id: &str) -> usize {
    w.rows
        .borrow()
        .iter()
        .find(|r| r.app.id == id)
        .and_then(|r| r.variant.as_ref())
        .map_or(0, |d| d.selected() as usize)
}

/// The ticked apps that aren't installed already.
pub fn ticked(w: &Welcome) -> Vec<&'static str> {
    w.rows
        .borrow()
        .iter()
        .filter(|r| !r.installed && r.check.is_active())
        .map(|r| r.app.id)
        .collect()
}

fn count(w: &Rc<Welcome>) {
    sync_needs(w);
    w.install.set_label(&sa::button_label(ticked(w).len()));
}

/// An app another ticked app needs stays ticked and can't be unticked
/// (RStudio needs R, HANDOFF-16), and says why.
fn sync_needs(w: &Rc<Welcome>) {
    if w.syncing.replace(true) {
        return;
    }
    // The widgets first, then the changes: ticking runs `count` again.
    let rows: Vec<(&'static StarterApp, adw::ActionRow, gtk::CheckButton, bool)> = w
        .rows
        .borrow()
        .iter()
        .map(|r| (r.app, r.row.clone(), r.check.clone(), r.installed))
        .collect();
    let active = |id: &str| {
        rows.iter()
            .any(|(a, _, c, installed)| a.id == id && !installed && c.is_active())
    };
    let free = w.online.get() && !w.installing.get();
    for (app, row, check, installed) in &rows {
        if *installed || sa::needed_by(app.id).is_empty() {
            continue;
        }
        let by: Vec<&str> = sa::needed_by(app.id)
            .into_iter()
            .filter(|n| active(n))
            .collect();
        if by.is_empty() {
            check.set_sensitive(free);
            row.set_subtitle(app.line);
        } else {
            check.set_active(true);
            check.set_sensitive(false);
            let names: Vec<&str> = by
                .iter()
                .filter_map(|n| sa::by_id(n).map(|a| a.name))
                .collect();
            row.set_subtitle(&format!("{} · {} needs it", app.line, names.join(" and ")));
        }
    }
    w.syncing.set(false);
}

fn filter(w: &Rc<Welcome>, text: &str) {
    for r in w.rows.borrow().iter() {
        r.row.set_visible(sa::matches(r.app, text));
    }
    for (g, group) in w.groups.borrow().iter() {
        let any = w
            .rows
            .borrow()
            .iter()
            // The row's own switch: is_visible() also needs the group shown.
            .any(|r| r.app.group == *g && r.row.get_visible());
        group.set_visible(any);
    }
}

fn programs_installed(name: &str) -> bool {
    let home_bin = glib::home_dir().join(".local/bin").join(name);
    home_bin.exists()
        || std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(name).exists()))
}

/// Reads what's installed again, and the network.
pub fn refresh_apps(w: &Rc<Welcome>) {
    let dir = w.ui.apps.source.config_dir();
    let apps = gm_core::apps::Apps::parse(
        std::fs::read_to_string(dir.join(gm_core::apps::FILE_NAME))
            .ok()
            .as_deref(),
    )
    .unwrap_or_default();
    let flatpaks: Vec<String> =
        w.ui.apps
            .flatpaks
            .borrow()
            .iter()
            .map(|f| f.id.clone())
            .collect();
    let sharing = gm_core::sharing::SharingFile::parse(
        &std::fs::read_to_string(dir.join(gm_core::sharing::FILE_NAME)).unwrap_or_default(),
    )
    .unwrap_or_default();
    let fake = w.fake.clone();
    let programs = move |name: &str| match &fake {
        Some(d) => d.join("programs").join(name).exists(),
        None => programs_installed(name),
    };
    let user = match &w.fake {
        Some(_) => "kyle".to_string(),
        None => gm_system::users::me(),
    };
    let have = sa::Installed {
        apps: &apps,
        flatpaks: &flatpaks,
        remote_desktop: sharing.remote_desktop == Some(true),
        programs: &programs,
        user: &user,
    };
    if w.fake.is_none() {
        w.online.set(online_now());
    }
    let online = w.online.get();
    let installing: Vec<&str> = w.states.borrow().iter().map(|(id, _, _)| *id).collect();
    // The flags first, then the widgets: ticking a box runs its handler,
    // which reads the rows (a borrow held across it crashed, build VM).
    for r in w.rows.borrow_mut().iter_mut() {
        r.installed = r.app.is_installed(&have);
    }
    let rows: Vec<(&'static StarterApp, adw::ActionRow, gtk::CheckButton, bool)> = w
        .rows
        .borrow()
        .iter()
        .map(|r| (r.app, r.row.clone(), r.check.clone(), r.installed))
        .collect();
    for (app, row, check, installed) in rows {
        if installed {
            check.set_active(true);
            row.set_subtitle(&format!("{} · Installed", app.line));
        } else if installing.contains(&app.id) && w.installing.get() {
            row.set_subtitle(&format!("{} · Installing", app.line));
        }
        check.set_sensitive(online && !installed && !w.installing.get());
    }
    w.offline_note.set_visible(!online);
    count(w);
}

fn tour_page(w: &Rc<Welcome>) -> adw::NavigationPage {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 12);
    c.set_margin_top(12);
    c.set_margin_bottom(12);
    let keys = keys(&w.ui);
    for (i, card) in cards(&keys).into_iter().enumerate() {
        let b = gtk::Box::new(gtk::Orientation::Vertical, 12);
        b.set_margin_start(24);
        b.set_margin_end(24);
        b.set_widget_name(&format!("wl-card-{i}"));
        if let Some(bytes) = card.picture {
            let texture = gtk::gdk::Texture::from_bytes(&glib::Bytes::from_static(bytes)).ok();
            let picture = gtk::Picture::builder()
                .can_shrink(true)
                .content_fit(gtk::ContentFit::Contain)
                .vexpand(true)
                .build();
            picture.set_paintable(texture.as_ref());
            picture.add_css_class("card");
            b.append(&picture);
        } else {
            b.set_valign(gtk::Align::Center);
        }
        let h = gtk::Label::new(Some(card.heading));
        h.add_css_class("title-2");
        b.append(&h);
        let words = para(&card.words);
        words.set_widget_name(&format!("wl-card-words-{i}"));
        b.append(&words);
        if let Some(what) = card.show {
            let show = button("Show me", &format!("wl-show-{what}"));
            show.add_css_class("pill");
            show.set_halign(gtk::Align::Center);
            let p = w.clone();
            show.connect_clicked(move |_| show_me(&p, what));
            b.append(&show);
        }
        w.carousel.append(&b);
    }
    let dots = adw::CarouselIndicatorDots::builder()
        .carousel(&w.carousel)
        .build();
    c.append(&w.carousel);
    c.append(&dots);
    page(
        "tour",
        "Tour",
        &c,
        &main_button(w, "tour", "Next"),
        Some(&skip_button(w, "tour")),
    )
}

/// Show me: the real thing (Noctalia is only read and asked, never written,
/// D17).
fn show_me(w: &Rc<Welcome>, what: &str) {
    record(w, &format!("show {what}"));
    let spawn = |cmd: &[&str]| {
        let argv: Vec<&std::ffi::OsStr> = cmd.iter().map(std::ffi::OsStr::new).collect();
        let _ = gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE);
    };
    let fake = w.fake.is_some();
    match what {
        "bar" if !fake => spawn(&["noctalia", "msg", "panel-toggle", "control-center"]),
        "launcher" if !fake => spawn(&["noctalia", "msg", "panel-toggle", "launcher"]),
        "windows" => {
            window::show_windows(&w.ui);
            w.ui.window.present();
            step_aside(w, manager_closed);
        }
        "manager" => {
            w.ui.window.present();
            step_aside(w, manager_closed);
        }
        "files" if !fake => {
            if let Some(app) = gio::AppInfo::all()
                .into_iter()
                .find(|a| a.id().as_deref() == Some("io.github.kcanady21.GimbalFiles.desktop"))
            {
                let _ = app.launch(&[], gio::AppLaunchContext::NONE);
            }
        }
        "updates" => {
            window::show_history(&w.ui);
            w.ui.window.present();
            step_aside(w, manager_closed);
        }
        _ => {}
    }
}

fn done_page(w: &Rc<Welcome>) -> adw::NavigationPage {
    let c = column();
    c.append(&title("You're all set"));
    c.append(&w.done_line);
    c.append(&w.done_list);
    w.done_list.set_visible(false);
    w.open_library.set_halign(gtk::Align::Center);
    w.open_library.set_visible(false);
    let p = w.clone();
    w.open_library.connect_clicked(move |_| {
        p.ui.tabs.set_visible_child_name("library");
        p.ui.window.present();
    });
    c.append(&w.open_library);
    c.append(&dim(
        "Gimbal Manager has the rest: Settings, the Store and the Library. Open this welcome again from Settings → About.",
    ));
    let finish = button("Finish", "wl-finish");
    let p = w.clone();
    finish.connect_clicked(move |_| {
        if p.walking.get() {
            finish_walk(&p);
        } else {
            p.nav.pop_to_tag("home");
        }
    });
    page("done", "Done", &c, &finish, None)
}

fn home_page(w: &Rc<Welcome>) -> adw::NavigationPage {
    let c = column();
    c.append(&title("Welcome to Gimbal OS"));
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(2)
        .max_children_per_line(3)
        .column_spacing(12)
        .row_spacing(12)
        .homogeneous(true)
        .build();
    let parts: [(&str, &str, &str); 6] = [
        ("apps", "Install apps", "system-software-install-symbolic"),
        ("tour", "Take the tour", "help-browser-symbolic"),
        ("whats-new", "What's new", "document-open-recent-symbolic"),
        (
            "restore",
            "Bring files from another computer",
            "document-send-symbolic",
        ),
        ("choices", "A few choices", "emblem-system-symbolic"),
        ("settings", "Settings", "preferences-system-symbolic"),
    ];
    for (tag, label, icon) in parts {
        let inner = gtk::Box::new(gtk::Orientation::Vertical, 8);
        inner.set_margin_top(12);
        inner.set_margin_bottom(12);
        let image = gtk::Image::from_icon_name(icon);
        image.set_pixel_size(32);
        inner.append(&image);
        let l = gtk::Label::builder()
            .label(label)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        inner.append(&l);
        if tag == "whats-new" {
            inner.append(&w.whats_new_badge);
        }
        let b = gtk::Button::builder().child(&inner).build();
        b.set_widget_name(&format!("wl-home-{tag}"));
        b.add_css_class("card");
        let p = w.clone();
        b.connect_clicked(move |_| match tag {
            "whats-new" => {
                whats_new(&p.window, &p.changelog_path, &p.file_path);
                p.file.replace(read_file(&p.file_path));
                refresh_home(&p);
            }
            "settings" => {
                p.ui.window.present();
                step_aside(&p, manager_closed);
            }
            t => open_part(&p, t),
        });
        grid.append(&b);
    }
    c.append(&grid);
    let close = button("Close", "wl-close");
    let p = w.clone();
    close.connect_clicked(move |_| p.window.close());
    page("home", "Welcome", &c, &close, None)
}

fn refresh_home(w: &Rc<Welcome>) {
    let releases =
        wc::parse_changelog(&std::fs::read_to_string(&w.changelog_path).unwrap_or_default());
    w.whats_new_badge
        .set_visible(wc::has_new(&w.file.borrow(), &releases));
}

/// What's new (WL7): the changelog, newest release open, older ones
/// folded. Opening it marks the newest release seen.
pub fn whats_new(
    parent: &impl IsA<gtk::Widget>,
    changelog: &Path,
    file_path: &Path,
) -> adw::Dialog {
    let releases = wc::parse_changelog(&std::fs::read_to_string(changelog).unwrap_or_default());
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(12);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    if releases.is_empty() {
        content.append(&dim("There are no release notes on this system yet."));
    }
    for (i, r) in releases.iter().enumerate() {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
        body.set_margin_start(6);
        body.set_margin_top(6);
        for line in &r.lines {
            let (text, indent, css) = match line {
                wc::Line::Heading(h) => (format!("<b>{}</b>", wc::markup(h)), 0, None),
                wc::Line::Bullet(d, t) => (format!("•  {}", wc::markup(t)), *d, None),
                wc::Line::Text(t) => (wc::markup(t), 0, Some("dim-label")),
            };
            let l = gtk::Label::builder()
                .use_markup(true)
                .label(&text)
                .wrap(true)
                .xalign(0.0)
                .margin_start(12 * indent as i32)
                .build();
            if let Some(c) = css {
                l.add_css_class(c);
            }
            body.append(&l);
        }
        let exp = gtk::Expander::builder()
            .expanded(i == 0)
            .child(&body)
            .build();
        let head = gtk::Label::new(Some(&r.title));
        head.add_css_class("heading");
        exp.set_label_widget(Some(&head));
        exp.set_widget_name(&format!("wl-release-{i}"));
        content.append(&exp);
    }
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(560)
        .child(&content)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&scroller));
    let dialog = adw::Dialog::builder()
        .title("What's new")
        .content_width(520)
        .child(&view)
        .build();
    dialog.set_widget_name("whats-new");
    if let Some(newest) = releases.first() {
        let mut f = read_file(file_path);
        f.seen_release = newest.title.clone();
        if let Some(dir) = file_path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file_path, f.to_json());
    }
    dialog.present(Some(parent));
    dialog
}

// ---------------------------------------------------------------- installs

fn set_state(w: &Rc<Welcome>, id: &str, state: AppState) {
    for (i, s, label) in w.states.borrow_mut().iter_mut() {
        if *i == id {
            label.set_label(&state.words());
            *s = state.clone();
        }
    }
    // The Library shows the same while it runs (0.39.2): finished apps
    // leave its Installing group, failures stay with their reason.
    let key = format!("welcome-{id}");
    match &state {
        AppState::Done | AppState::SetupOpen | AppState::DoneOpenIt(_) => {
            apps_page::installing_clear(&w.ui.apps, &key)
        }
        _ => {
            let name = sa::by_id(id).map(|a| a.name).unwrap_or(id);
            apps_page::installing_set(&w.ui.apps, &key, name, &state.words());
        }
    }
}

/// Starts the ticked apps' installs (WL5) and fills the Done page.
pub fn start_installs(w: &Rc<Welcome>, ids: &[&'static str]) {
    // RStudio brings R (HANDOFF-16), unless R is there already.
    let installed: Vec<&'static str> = w
        .rows
        .borrow()
        .iter()
        .filter(|r| r.installed)
        .map(|r| r.app.id)
        .collect();
    let ids = sa::with_needs(ids, &|id| installed.contains(&id));
    let ids = ids.as_slice();
    // R asks where its projects go first, so its setup never waits on it.
    // Cancel leaves R, and what needs it, out.
    if ids.contains(&gm_core::r_setup::RECIPE) && w.r_projects.borrow().is_none() {
        let q = crate::r_setup_ui::question(gm_core::r_setup::QUESTION, "Leave R out");
        w.r_question.replace(Some(q.clone()));
        let all: Vec<&'static str> = ids.to_vec();
        let p = w.clone();
        crate::r_setup_ui::ask(Some(w.window.upcast_ref()), &q, move |answer| {
            p.r_question.replace(None);
            match answer {
                Some(dir) => {
                    p.r_projects.replace(Some(dir));
                    start_installs(&p, &all);
                }
                None => {
                    let out: Vec<&str> = std::iter::once(gm_core::r_setup::RECIPE)
                        .chain(sa::needed_by(gm_core::r_setup::RECIPE))
                        .collect();
                    let rows: Vec<(&str, gtk::CheckButton)> = p
                        .rows
                        .borrow()
                        .iter()
                        .map(|r| (r.app.id, r.check.clone()))
                        .collect();
                    // RStudio first, so R can be unticked.
                    for id in out.iter().rev() {
                        if let Some((_, c)) = rows.iter().find(|(i, _)| i == id) {
                            c.set_active(false);
                        }
                    }
                    let rest: Vec<&'static str> =
                        all.iter().copied().filter(|i| !out.contains(i)).collect();
                    if !rest.is_empty() {
                        start_installs(&p, &rest);
                    }
                }
            }
        });
        return;
    }
    // Maya asks where its models go first (HANDOFF-17), so its setup never
    // waits on it. Cancel leaves Maya out.
    if ids.contains(&gm_core::maya_setup::RECIPE) && w.maya_models.borrow().is_none() {
        let all: Vec<&'static str> = ids.to_vec();
        let p = w.clone();
        glib::spawn_future_local(async move {
            let drives = crate::maya_setup_ui::load_drives(p.fake.as_deref()).await;
            let saved = crate::maya_setup_ui::saved(p.fake.as_deref());
            let q = crate::maya_setup_ui::question(
                gm_core::maya_setup::QUESTION,
                "Leave Maya out",
                "Use this folder",
                drives,
                saved.as_deref(),
                p.fake.as_deref(),
            );
            p.maya_question.replace(Some(q.clone()));
            let pp = p.clone();
            crate::maya_setup_ui::ask(Some(p.window.upcast_ref()), &q, move |answer| {
                pp.maya_question.replace(None);
                match answer {
                    Some(dir) => {
                        pp.maya_models.replace(Some(dir));
                        start_installs(&pp, &all);
                    }
                    None => {
                        if let Some(r) = pp
                            .rows
                            .borrow()
                            .iter()
                            .find(|r| r.app.id == gm_core::maya_setup::RECIPE)
                        {
                            r.check.set_active(false);
                        }
                        let rest: Vec<&'static str> = all
                            .iter()
                            .copied()
                            .filter(|i| *i != gm_core::maya_setup::RECIPE)
                            .collect();
                        if !rest.is_empty() {
                            start_installs(&pp, &rest);
                        }
                    }
                }
            });
        });
        return;
    }
    // SI2: remote desktop asks for its own sign-in first, so the installs
    // never run into it. Cancel leaves Sunshine out.
    if ids.contains(&"sunshine") && w.sun.user().is_none() && w.pending_sign_in.borrow().is_none() {
        let d = rs::new_dialog(Kind::Create);
        w.sign_in_dialog.replace(Some(d.clone()));
        let ids: Vec<&'static str> = ids.to_vec();
        let (p, dd, all) = (w.clone(), d.clone(), ids.clone());
        d.ok.connect_clicked(move |_| match rs::choice(&dd) {
            Ok(c) => {
                p.pending_sign_in.replace(Some(c));
                rs::clear_fields(&dd);
                dd.done.set(true);
                dd.dialog.close();
                start_installs_now(&p, &all);
            }
            Err(e) => rs::show_error(&dd, &e),
        });
        let (p, dd) = (w.clone(), d.clone());
        d.dialog.connect_closed(move |_| {
            p.sign_in_dialog.replace(None);
            if dd.done.get() {
                return;
            }
            if let Some(r) = p.rows.borrow().iter().find(|r| r.app.id == "sunshine") {
                r.check.set_active(false);
            }
            let rest: Vec<&'static str> =
                ids.iter().copied().filter(|i| *i != "sunshine").collect();
            if !rest.is_empty() {
                start_installs_now(&p, &rest);
            }
        });
        d.dialog.present(Some(&w.window));
        return;
    }
    start_installs_now(w, ids);
}

fn start_installs_now(w: &Rc<Welcome>, ids: &[&'static str]) {
    let plan = sa::plan_picked(ids, |id| picked_variant(w, id));
    if plan.is_empty() {
        return;
    }
    while let Some(child) = w.done_list.first_child() {
        w.done_list.remove(&child);
    }
    let mut states = Vec::new();
    for id in &plan.order {
        let Some(app) = sa::by_id(id) else { continue };
        let label = gtk::Label::new(Some(&AppState::Waiting.words()));
        label.add_css_class("dim-label");
        label.set_wrap(true);
        label.set_widget_name(&format!("wl-state-{id}"));
        let row = adw::ActionRow::new();
        row.set_use_markup(false);
        row.set_title(app.name);
        row.add_suffix(&label);
        w.done_list.append(&row);
        states.push((*id, AppState::Waiting, label));
        apps_page::installing_set(
            &w.ui.apps,
            &format!("welcome-{id}"),
            app.name,
            &AppState::Waiting.words(),
        );
    }
    w.states.replace(states);
    w.done_list.set_visible(true);
    w.open_library.set_visible(true);
    w.done_line
        .set_label(&sa::installing_line(plan.order.len()));
    w.installing.set(true);
    stay(&w.ui);
    record(w, &format!("install {}", plan.order.join(" ")));
    let hold = w.window.application().map(|a| a.hold());
    let p = w.clone();
    glib::spawn_future_local(async move {
        run_plan(&p, &plan).await;
        drop(hold);
    });
}

async fn run_plan(w: &Rc<Welcome>, plan: &sa::Plan) {
    // 1. Downloads, then one gimbald call with everything that changes the
    // system (one password, one rebuild).
    let mut files: Vec<(PathBuf, String, String)> = Vec::new();
    for id in &plan.downloads {
        set_state(w, id, AppState::Downloading);
        match download(w, id).await {
            Ok(f) => files.push(f),
            Err(e) => set_state(w, id, AppState::Failed(e)),
        }
    }
    let system: Vec<&str> = plan
        .order
        .iter()
        .copied()
        .filter(|id| {
            sa::by_id(id).is_some_and(|a| a.source.stage() == sa::Stage::System)
                && !w
                    .states
                    .borrow()
                    .iter()
                    .any(|(i, s, _)| i == id && matches!(s, AppState::Failed(_)))
        })
        .collect();
    if plan.needs_rebuild() && !system.is_empty() {
        for id in &system {
            set_state(w, id, AppState::Installing);
        }
        // M41: the starter apps get the person's default without asking.
        let settings = match &w.fake {
            Some(dir) => dir.join(gm_core::versions::FILE_NAME),
            None => gm_system::versions::path(),
        };
        let channel = gm_system::versions::default(&settings);
        let packages: Vec<(String, String, String)> = plan
            .packages
            .iter()
            .map(|(k, i)| (k.clone(), i.clone(), channel.as_str().to_string()))
            .collect();
        let outcome = match &w.fake {
            Some(dir) => fake_install_many(dir, &packages, &files, &system),
            None => match gm_system::Client::system().await {
                Ok(c) => c
                    .install_many(&packages, &files, "", |_| {})
                    .await
                    .unwrap_or_else(|message| gm_system::Outcome { ok: false, message }),
                Err(message) => gm_system::Outcome { ok: false, message },
            },
        };
        for (f, _, _) in &files {
            let _ = std::fs::remove_file(f);
        }
        apps_page::refresh(&w.ui.apps);
        // What went in is what's in apps.json now.
        refresh_apps(w);
        for id in &system {
            let installed = w
                .rows
                .borrow()
                .iter()
                .any(|r| r.app.id == *id && r.installed);
            set_state(
                w,
                id,
                if installed {
                    AppState::Done
                } else {
                    AppState::Failed(first_sentence(&outcome.message))
                },
            );
        }
    }
    // R's setup, as the person, once its recipe is in (HANDOFF-16).
    let r_in = w
        .states
        .borrow()
        .iter()
        .any(|(i, s, _)| *i == gm_core::r_setup::RECIPE && *s == AppState::Done);
    let r_dir = w.r_projects.borrow().clone();
    if r_in && let Some(dir) = r_dir {
        set_state(w, gm_core::r_setup::RECIPE, AppState::SettingUp);
        let state = match crate::r_setup_ui::run_setup(w.fake.as_deref(), &dir).await {
            Ok(()) => AppState::Done,
            Err(why) => AppState::SetupFailed(format!(
                "{why} To try again, run gimbal-r setup in a terminal."
            )),
        };
        set_state(w, gm_core::r_setup::RECIPE, state);
    }
    // Maya's own setup, in a terminal, once its recipe is in (HANDOFF-17).
    let maya_in = w
        .states
        .borrow()
        .iter()
        .any(|(i, s, _)| *i == gm_core::maya_setup::RECIPE && *s == AppState::Done);
    let maya_dir = w.maya_models.borrow().clone();
    if maya_in && let Some(dir) = maya_dir {
        set_state(w, gm_core::maya_setup::RECIPE, AppState::SettingUp);
        let state = match crate::maya_setup_ui::run_setup(w.fake.as_deref(), &dir).await {
            Ok(()) => AppState::SetupOpen,
            Err(why) => AppState::SetupFailed(format!(
                "{why} To try again, run gimbal-maya setup in a terminal."
            )),
        };
        set_state(w, gm_core::maya_setup::RECIPE, state);
    }
    // 2. Settings (Sunshine is Sharing's remote desktop).
    for s in &plan.settings {
        let id = plan
            .order
            .iter()
            .copied()
            .find(|i| sa::by_id(i).is_some_and(|a| a.source == From::Setting(*s)))
            .unwrap_or("");
        set_state(w, id, AppState::Installing);
        let dir = w.ui.apps.source.config_dir();
        let mut file = gm_core::sharing::SharingFile::parse(
            &std::fs::read_to_string(dir.join(gm_core::sharing::FILE_NAME))
                .unwrap_or_else(|_| "{}".into()),
        )
        .unwrap_or_default();
        file.remote_desktop = Some(true);
        let outcome = apps_page::run_quiet(&w.ui.apps, &Job::SetSharing(file), |_| {}).await;
        // As Settings → Sharing does after its switch: the switch installs
        // Sunshine's user service but doesn't start it (M21).
        let mut failed = (!outcome.ok).then(|| first_sentence(&outcome.message));
        if outcome.ok {
            w.sun.run(true).await;
            // The sign-in the person chose before the installs (SI2).
            let pending = w.pending_sign_in.take();
            if let Some(c) = pending
                && let Err(e) = w.sun.create_and_remember(&c, false).await
            {
                failed = Some(first_sentence(&e.words()));
            }
        }
        set_state(
            w,
            id,
            match failed {
                None => AppState::Done,
                Some(e) => AppState::Failed(e),
            },
        );
    }
    // 3. Flatpaks.
    for fid in &plan.flatpaks {
        let app = sa::LIST
            .iter()
            .find(|a| matches!(a.source, From::Flathub(x) if x == fid));
        let Some(app) = app else { continue };
        set_state(w, app.id, AppState::Installing);
        let job = Job::InstallFlatpak {
            id: fid.clone(),
            name: app.name.into(),
            branch: "stable".into(),
        };
        let outcome = match &w.fake {
            // The tests' Flatpak: recorded, as gimbald's stand-in is.
            Some(dir) => {
                let _ =
                    apps_page::append_line(&dir.join("welcome-calls"), &format!("flatpak {fid}"));
                gm_system::Outcome {
                    ok: !dir.join(format!("welcome-fail-{}", app.id)).exists(),
                    message: format!("{} couldn't be installed.", app.name),
                }
            }
            None => apps_page::run_quiet(&w.ui.apps, &job, |_| {}).await,
        };
        set_state(
            w,
            app.id,
            if outcome.ok {
                AppState::Done
            } else {
                AppState::Failed(first_sentence(&outcome.message))
            },
        );
    }
    apps_page::refresh(&w.ui.apps);
    // 4. Install commands, one at a time, in Gimbal Manager's sandbox run
    // (they may ask questions).
    for cmd in &plan.commands {
        let Some(app) = sa::LIST.iter().find(|a| a.runs(cmd)) else {
            continue;
        };
        set_state(w, app.id, AppState::Installing);
        record(w, &format!("command {}", app.id));
        w.ui.tabs.set_visible_child_name("store");
        w.ui.window.present();
        w.ui.apps.last_sandbox_log.replace(None);
        w.ui.apps.last_sandbox_ending.set(None);
        apps_page::check_command_named(&w.ui.apps, cmd, app.name);
        // Wait for that run's dialogs to close, and Install's copy to end,
        // before the next one.
        while w.ui.window.visible_dialog().is_some() || w.ui.apps.busy.get() {
            glib::timeout_future(std::time::Duration::from_millis(500)).await;
        }
        refresh_apps(w);
        set_state(
            w,
            app.id,
            if w.rows
                .borrow()
                .iter()
                .any(|r| r.app.id == app.id && r.installed)
            {
                match app.variant_of(cmd) {
                    Some(way) => AppState::DoneOpenIt(way.next),
                    None => AppState::Done,
                }
            } else {
                AppState::Failed(command_failure(
                    w.ui.apps.last_sandbox_ending.get(),
                    w.ui.apps.last_sandbox_log.borrow().as_deref(),
                ))
            },
        );
    }
    w.installing.set(false);
    leave(&w.ui);
    let states = w.states.borrow();
    let name = |id: &'static str| sa::by_id(id).map(|a| a.name).unwrap_or(id);
    let done: Vec<&str> = states
        .iter()
        .filter(|(_, s, _)| {
            matches!(
                s,
                AppState::Done
                    | AppState::SetupOpen
                    | AppState::DoneOpenIt(_)
                    | AppState::SetupFailed(_)
            )
        })
        .map(|(id, _, _)| name(id))
        .collect();
    let failed: Vec<&str> = states
        .iter()
        .filter(|(_, s, _)| matches!(s, AppState::Failed(_)))
        .map(|(id, _, _)| name(id))
        .collect();
    let line = sa::finished_line(&done, &failed);
    w.done_line.set_label(&format!("{line}."));
    record(w, &format!("finished {line}"));
    drop(states);
    refresh_apps(w);
    if w.fake.is_none()
        && let Some(app) = w.ui.window.application()
    {
        let n = gio::Notification::new("Gimbal OS");
        n.set_body(Some(&line));
        app.send_notification(Some("welcome-installs"), &n);
    }
    // A moment for the notification to go out first.
    let p = w.clone();
    glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || {
        window::quit_when_idle(&p.ui)
    });
}

/// Why a welcome app installed by command didn't install, after "Didn't
/// install: " (M36): how its sandbox run ended, and that nothing changed.
pub(crate) fn command_failure(
    ending: Option<gm_core::sandbox::Ending>,
    log: Option<&std::path::Path>,
) -> String {
    use gm_core::sandbox::Ending;
    let saved = log
        .map(|p| format!(" Its output is in {}.", p.display()))
        .unwrap_or_default();
    match ending {
        None => "its installer didn't run.".to_string(),
        Some(Ending::Finished) => "you chose not to install it.".to_string(),
        Some(Ending::Stopped) => {
            "you stopped its installer. Nothing changed; try again from the Store.".to_string()
        }
        Some(_) => format!("its installer didn't finish. Nothing changed.{saved}"),
    }
}

fn first_sentence(message: &str) -> String {
    let m = message.trim();
    match m.find(". ") {
        Some(i) => m[..=i].to_string(),
        None => m.to_string(),
    }
}

/// Downloads a `.deb` (or AppImage) the way an update would: the newest
/// release from its source, checked against the published sum.
async fn download(w: &Rc<Welcome>, id: &str) -> Result<(PathBuf, String, String), String> {
    let app = sa::by_id(id).ok_or("unknown app")?;
    if let Some(dir) = &w.fake {
        if dir.join(format!("download-fails-{id}")).exists() {
            return Err("the download failed".into());
        }
        let f = dir.join(format!("{id}.deb"));
        let _ = std::fs::write(&f, b"fake");
        return Ok((f, "deb".into(), format!("https://example.com/{id}.deb")));
    }
    let Some(source) = app.source.deb_source() else {
        return Err("Gimbal can't download this one".into());
    };
    let package = app.deb_package.to_string();
    let found = gio::spawn_blocking(move || {
        gm_system::deb_update::check_source(
            &source,
            &package,
            &gm_system::appimage_update::fetch,
            &gm_system::deb_update::redirect,
        )
    })
    .await
    .map_err(|_| "the check stopped".to_string())??;
    let dir = glib::user_cache_dir().join("gimbal").join("welcome");
    let file = gm_system::appimage_update::download(&found, &dir, |_| {}).await?;
    Ok((file, "deb".into(), found.url.clone()))
}

/// The tests' gimbald: what InstallMany would do to apps.json, with
/// `welcome-fail-<id>` files making an app fail.
fn fake_install_many(
    dir: &Path,
    packages: &[(String, String, String)],
    files: &[(PathBuf, String, String)],
    ids: &[&str],
) -> gm_system::Outcome {
    let channel = packages
        .first()
        .and_then(|(_, _, c)| gm_core::apps::Channel::parse(c));
    let data = crate::versions_ui::fake_data(dir);
    let path = dir.join(gm_core::apps::FILE_NAME);
    let mut apps = gm_core::apps::Apps::parse(std::fs::read_to_string(&path).ok().as_deref())
        .unwrap_or_default();
    let _ = apps_page::append_line(
        &dir.join("welcome-calls"),
        &format!(
            "install-many {} files {}",
            packages
                .iter()
                .map(|(k, i, c)| format!("{k}:{i}:{c}"))
                .collect::<Vec<_>>()
                .join(","),
            files.len()
        ),
    );
    let mut failed = Vec::new();
    for id in ids {
        let Some(app) = sa::by_id(id) else { continue };
        if dir.join(format!("welcome-fail-{id}")).exists() {
            failed.push(format!("{} couldn't be installed.", app.name));
            continue;
        }
        match app.source {
            From::Nixpkgs(attr) => {
                let _ = apps.upsert_nix(gm_core::apps::NixApp {
                    attr: attr.into(),
                    name: app.name.into(),
                    version: "1".into(),
                    channel: channel.filter(|_| attr != "R"),
                    ..Default::default()
                });
            }
            From::Recipe(r) => {
                let new = apps.recipe(r).is_none();
                apps.add_recipe_user(r, app.name, "kyle", "");
                if new
                    && let Some(c) = channel
                    && data
                        .index
                        .recipes
                        .get(r)
                        .is_some_and(|x| !x.package.is_empty())
                {
                    apps.set_channel(r, c);
                }
            }
            From::DebApt(..) | From::DebGitHub(..) | From::DebLatest(_) => {
                let _ = apps.upsert(gm_core::apps::DebApp {
                    id: app.deb_package.into(),
                    version: "1".into(),
                    maintainer: String::new(),
                    summary: app.name.into(),
                    file: format!("{}.deb", app.deb_package),
                    sha256: "00".repeat(32),
                    size: 4,
                    url: None,
                    depends: Vec::new(),
                    mode: gm_core::apps::Mode::Patch,
                    mode_chosen: false,
                    updated_by: None,
                });
            }
            _ => {}
        }
    }
    let _ = std::fs::write(&path, apps.to_json());
    gm_system::Outcome {
        ok: failed.len() < ids.len(),
        message: failed.join(" "),
    }
}
