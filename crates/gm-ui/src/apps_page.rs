// SPDX-License-Identifier: GPL-3.0-or-later
//! The Apps tab (gimbal-manager-prompts/SCOPE-APPS.md, P3): the apps you
//! installed, "Install a .deb…" and "Install an AppImage…" (P5a), the
//! previews with the NixOS-version choice (A10, B7), progress with the build
//! log under Details, and Remove. Every
//! change goes through gimbald (gm-system); this page never needs root.
//!
//! `Source::Fake` stands in for gimbald in the UI tests: a folder with
//! `apps.json` and `nixpkgs-apps.json`, changed in-process. A package (or
//! AppImage id) named `broken` fails to install. "Run once" and starting an
//! installed AppImage are recorded in `ran.log` and `launched.log` there.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gm_core::apps::{AppImageApp, Apps, DebApp, NixApp, RecipeApp, TranslatedApp};
use gm_core::nixindex::{self, Index};
use gm_system::opened::Opened;
use gm_system::{AppImagePreview, Event, Outcome, Preview};

/// M45 F2/F3: Flatpak masks per installation, read with `flatpak mask`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlatpakMasks {
    pub system: std::collections::BTreeSet<String>,
    pub user: std::collections::BTreeSet<String>,
}

impl FlatpakMasks {
    pub fn has(&self, installation: gm_core::flatpak::Installation, id: &str) -> bool {
        match installation {
            gm_core::flatpak::Installation::System => self.system.contains(id),
            gm_core::flatpak::Installation::User => self.user.contains(id),
        }
    }

    pub fn set(&mut self, installation: gm_core::flatpak::Installation, id: &str, masked: bool) {
        let set = match installation {
            gm_core::flatpak::Installation::System => &mut self.system,
            gm_core::flatpak::Installation::User => &mut self.user,
        };
        if masked {
            set.insert(id.to_string());
        } else {
            set.remove(id);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// gimbald on the system bus; apps.json in /etc/nixos.
    System,
    /// The tests' stand-in (see the module comment).
    Fake(PathBuf),
}

impl Source {
    pub(crate) fn config_dir(&self) -> PathBuf {
        match self {
            Source::System => PathBuf::from("/etc/nixos"),
            Source::Fake(dir) => dir.clone(),
        }
    }

    /// Where a file that's opened is copied before it's read
    /// (gm-system `opened`).
    pub(crate) fn opened(&self) -> PathBuf {
        match self {
            Source::System => glib::user_cache_dir().join("gimbal-manager"),
            Source::Fake(dir) => dir.clone(),
        }
        .join(gm_system::opened::FOLDER)
    }

    /// Sources the user set for `.deb` updates (P5d, U3).
    pub(crate) fn deb_sources(&self) -> PathBuf {
        match self {
            Source::System => gm_system::deb_update::sources_path(),
            Source::Fake(dir) => dir.join("deb-sources.json"),
        }
    }

    /// Where the installed `.deb` apps' own updaters look (M54). The tests'
    /// stand-in for the installed system is `sw` in their folder.
    pub(crate) fn own_updaters(
        &self,
        debs: &[DebApp],
    ) -> std::collections::BTreeMap<String, gm_core::deb_update::SourceEntry> {
        let sw = match self {
            Source::System => PathBuf::from(gm_system::deb_update::SYSTEM),
            Source::Fake(dir) => dir.join("sw"),
        };
        gm_system::deb_update::own_updaters(&sw, debs)
    }

    /// `gimbal-maya`, when Maya's recipe is installed and Maya is set up
    /// (HANDOFF-20). The tests' stand-in is `gimbal-maya` in their folder.
    pub(crate) fn maya_program(&self) -> Option<PathBuf> {
        match self {
            Source::System => {
                let program = PathBuf::from(gm_core::maya_setup::GIMBAL_MAYA);
                gm_system::maya::set_up(&program, &gm_system::maya::data_home()).then_some(program)
            }
            Source::Fake(dir) => Some(dir.join("gimbal-maya")).filter(|p| p.exists()),
        }
    }

    /// The weekly run's record of Maya's updates.
    pub(crate) fn maya_record(&self) -> PathBuf {
        match self {
            Source::System => gm_system::maya::record_path(),
            Source::Fake(dir) => dir.join("maya-update.json"),
        }
    }

    /// The automatic-update switches (M40): `~/.config/gimbal-manager/
    /// auto-update.json`.
    pub(crate) fn auto_update_path(&self) -> PathBuf {
        match self {
            Source::System => gm_system::auto_update::path(),
            Source::Fake(dir) => dir.join(gm_core::auto_update::FILE_NAME),
        }
    }

    /// M45: gimbald's pinned apps, beside `apps.json`.
    pub(crate) fn pinned_path(&self) -> PathBuf {
        self.config_dir().join(gm_core::pinned::FILE_NAME)
    }

    /// The weekly window's record of what it updated and what failed.
    pub(crate) fn week_path(&self) -> PathBuf {
        match self {
            Source::System => gm_system::auto_update::week_path(),
            Source::Fake(dir) => dir.join(gm_core::auto_update::WEEK_FILE),
        }
    }

    /// Maya's clone exists (D2's carry-over).
    pub(crate) fn maya_cloned(&self) -> bool {
        match self {
            Source::System => gm_system::auto_update::maya_cloned(&gm_system::maya::data_home()),
            Source::Fake(dir) => gm_system::auto_update::maya_cloned(&dir.join("data")),
        }
    }

    /// The person's switches, after D2's carry-over.
    pub(crate) fn auto_choices(&self) -> gm_core::auto_update::Choices {
        gm_system::auto_update::load(&self.auto_update_path(), self.maya_cloned())
    }

    /// The `.deb` checks' cache.
    pub(crate) fn deb_cache(&self) -> PathBuf {
        match self {
            Source::System => gm_system::deb_update::cache_path(),
            Source::Fake(dir) => dir.join("deb-updates.json"),
        }
    }

    /// M41: the person's "When you install an app" (`settings.json`).
    pub(crate) fn settings_path(&self) -> PathBuf {
        match self {
            Source::System => gm_system::versions::path(),
            Source::Fake(dir) => dir.join(gm_core::versions::FILE_NAME),
        }
    }

    /// M41: gimbald's held apps, beside apps.json.
    pub(crate) fn held_path(&self) -> PathBuf {
        self.config_dir().join(gm_core::versions::HELD_FILE)
    }

    pub(crate) fn index(&self) -> Index {
        let path = match self {
            Source::System => PathBuf::from(nixindex::PATH),
            Source::Fake(dir) => dir.join("nixpkgs-apps.json"),
        };
        Index::parse(std::fs::read_to_string(path).ok().as_deref())
    }
}

/// The open preview, for the handlers and the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub struct PreviewForm {
    pub dialog: adw::AlertDialog,
    pub preview: Preview,
    /// Gimbal's copy of the file, until the preview closes.
    pub file: RefCell<Option<Opened>>,
    /// Set when the index has this package: the NixOS-version choice.
    pub nix: Option<nixindex::Entry>,
    pub use_nix: Option<gtk::CheckButton>,
    pub use_deb: Option<gtk::CheckButton>,
    pub comparison: Option<gtk::Label>,
    /// P5f: a recipe that provides this package (F2), its choice, and
    /// whether the file only adds an apt source (F1).
    pub recipe: Option<(String, nixindex::Recipe)>,
    pub use_recipe: Option<gtk::CheckButton>,
    pub apt_only: bool,
    /// M50: where the screener's result goes, the result once it's in,
    /// and the check's build, stopped when the preview closes.
    pub screen_box: gtk::Box,
    pub screen: RefCell<Option<crate::screen_ui::Outcome>>,
    pub screen_cancel: gio::Cancellable,
}

/// The open AppImage preview (P5a, B6-B8).
#[cfg_attr(not(test), allow(dead_code))]
pub struct AppImageForm {
    pub dialog: adw::AlertDialog,
    pub preview: AppImagePreview,
    /// The person's own file, for Run once.
    pub path: PathBuf,
    /// Gimbal's copy of it, until the preview closes.
    pub file: RefCell<Option<Opened>>,
    /// Set when the index has this app: the NixOS-version choice (B7).
    pub nix: Option<nixindex::Entry>,
    pub use_nix: Option<gtk::CheckButton>,
    /// M50: as `PreviewForm`'s.
    pub screen_box: gtk::Box,
    pub screen: RefCell<Option<crate::screen_ui::Outcome>>,
    pub screen_cancel: gio::Cancellable,
}

/// The open progress dialog.
pub struct ProgressForm {
    pub dialog: adw::AlertDialog,
    pub bar: gtk::ProgressBar,
    pub stage: gtk::Label,
    pub log: gtk::TextBuffer,
    pub details: gtk::Expander,
    pub outcome: RefCell<Option<Outcome>>,
}

/// The open "Install from a command…" dialogs, for the handlers and tests.
#[cfg_attr(not(test), allow(dead_code))]
pub struct CommandForm {
    pub dialog: adw::AlertDialog,
    pub entry: adw::EntryRow,
}

/// A known installer's choice screen (P6a).
#[cfg_attr(not(test), allow(dead_code))]
pub struct CommandChoice {
    pub dialog: adw::AlertDialog,
    pub key: String,
    pub app: nixindex::Entry,
    pub command: String,
    pub use_nix: gtk::CheckButton,
    pub use_vendor: gtk::CheckButton,
    pub vendor_row: adw::ActionRow,
}

pub struct AppsPage {
    pub root: adw::PreferencesPage,
    /// Wraps both tabs (the window puts its tabs in it), where a finished
    /// change says so.
    pub toasts: adw::ToastOverlay,
    /// The last thing a toast said, for the tests.
    pub last_toast: RefCell<String>,
    pub list: gtk::ListBox,
    pub empty: gtk::Label,
    pub install: gtk::Button,
    pub install_appimage: gtk::Button,
    pub install_tar: gtk::Button,
    /// "Check for updates" (P5a part 2), shown when AppImages are installed.
    pub check_updates: gtk::Button,
    /// The AppImages' last update checks, by id.
    pub updates:
        RefCell<std::collections::BTreeMap<String, gm_system::appimage_update::UpdateCheck>>,
    /// The imported `.deb`s' last update checks, by id (P5d).
    pub deb_checks: RefCell<std::collections::BTreeMap<String, gm_system::deb_update::DebCheck>>,
    /// The imported tar apps' last GitHub release checks, by id (M52 / F8).
    pub tar_checks: RefCell<std::collections::BTreeMap<String, gm_system::deb_update::TarCheck>>,
    /// M52: the open tar "Reading the file…" and preview dialogs, for tests.
    pub tar_reading: RefCell<Option<adw::AlertDialog>>,
    pub tar_form: RefCell<Option<Rc<crate::tar_ui::TarForm>>>,
    /// Project Maya's last `gimbal-maya status --json` (HANDOFF-20), when
    /// its recipe is installed and set up, and when it was asked.
    pub maya: RefCell<Option<gm_core::maya_update::Status>>,
    pub maya_checked: std::cell::Cell<Option<std::time::Instant>>,
    /// The automatic-update switches (M40; off means pinned in M45), as
    /// last read or set.
    pub auto: RefCell<gm_core::auto_update::Choices>,
    /// M45: `apps-pinned.json`, and each pinned row's last check result.
    pub pinned: RefCell<gm_core::pinned::Pinned>,
    pub pinned_checks: RefCell<std::collections::BTreeMap<String, crate::pinned_ui::PinnedResult>>,
    /// M49: the flake dialogs while open (choice, build, review, branch).
    pub flake_choice: RefCell<Option<adw::AlertDialog>>,
    pub flake_build: RefCell<Option<Rc<crate::flake_ui::BuildForm>>>,
    pub flake_review: RefCell<Option<Rc<crate::flake_ui::ReviewForm>>>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub flake_branch: RefCell<Option<adw::AlertDialog>>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub flake_failed: RefCell<Option<adw::AlertDialog>>,
    /// M45 F2/F3: Flatpak masks, pins being written, failed pins' reasons,
    /// and checks in progress.
    pub flatpak_masks: RefCell<FlatpakMasks>,
    pub pins_in_flight: RefCell<std::collections::BTreeSet<String>>,
    pub pin_errors: RefCell<std::collections::BTreeMap<String, String>>,
    pub pinned_checking: RefCell<std::collections::BTreeSet<String>>,
    /// R8's confirmation before turning every app's switch off.
    pub auto_confirm: RefCell<Option<adw::AlertDialog>>,
    /// R6: old "off" Flatpaks have been masked once in this session.
    pub flatpak_masks_synced: std::cell::Cell<bool>,
    /// M41: the person's default and the card's "Not now", the held apps,
    /// and the index and package list both versions come from (read with
    /// search's index).
    pub versions: RefCell<gm_core::versions::Settings>,
    pub held: RefCell<gm_core::versions::Held>,
    pub versions_data: RefCell<Option<Rc<crate::versions_ui::Data>>>,
    /// The Library's "When you install an app" row, and the card for apps
    /// installed before M41.
    pub versions_row: adw::ComboRow,
    #[cfg_attr(not(test), allow(dead_code))]
    pub versions_list: gtk::ListBox,
    pub versions_card: gtk::ListBox,
    /// M50 B7: "Try the app before installing it", in the same list.
    pub try_row: adw::SwitchRow,
    /// M50 G: the folder an unpublished project's installer runs from (a
    /// copy goes in the sandbox), and that run's command.
    pub from_folder: RefCell<Option<(std::path::PathBuf, String)>>,
    pub checking: std::cell::Cell<bool>,
    pub from_command: gtk::Button,
    pub command: RefCell<Option<Rc<CommandForm>>>,
    pub command_choice: RefCell<Option<Rc<CommandChoice>>>,
    /// The "not known yet" dialog for an unknown installer.
    pub unknown: RefCell<Option<adw::AlertDialog>>,
    /// A verified recipe's offer (P6c1).
    pub recipe_choice: RefCell<Option<adw::AlertDialog>>,
    pub note: gtk::Label,
    pub source: Source,
    pub apps: RefCell<Apps>,
    pub preview: RefCell<Option<Rc<PreviewForm>>>,
    pub appimage_preview: RefCell<Option<Rc<AppImageForm>>>,
    pub progress: RefCell<Option<Rc<ProgressForm>>>,
    /// How the last change ended (the dialog of one that worked has closed).
    pub last_outcome: RefCell<Option<Outcome>>,
    /// Install commands run in the sandbox (P6b): the run, its review, and
    /// the apps they installed.
    pub run: RefCell<Option<Rc<crate::sandbox_ui::RunForm>>>,
    /// The app an install command is for, when Gimbal knows it (the
    /// welcome's Hermes): its name goes in the sandbox's questions.
    pub command_app: RefCell<Option<String>>,
    /// Where the last sandbox run's output was saved, for failure messages.
    pub last_sandbox_log: RefCell<Option<std::path::PathBuf>>,
    /// The last sandbox run's record (M48: its round and added packages).
    pub last_work: RefCell<Option<gm_system::sandbox::Work>>,
    /// How the last sandbox run ended (`None`: none ran), for the
    /// welcome's words (M36).
    pub last_sandbox_ending: std::cell::Cell<Option<gm_core::sandbox::Ending>>,
    /// A run that didn't finish: the installer's own logs Gimbal kept, the
    /// line that failed and the log around it (M42 Part B).
    pub last_failed: RefCell<Option<crate::sandbox_ui::FailedRun>>,
    pub review: RefCell<Option<Rc<crate::sandbox_ui::ReviewForm>>>,
    /// A run that didn't finish: Don't install or Try again (M36).
    pub unfinished: RefCell<Option<adw::AlertDialog>>,
    /// Its assistant part, when the assistant is allowed (M42 C).
    pub failure_form: RefCell<Option<Rc<crate::sandbox_ui::FailureForm>>>,
    /// A sandbox run is between dialogs: its files are being read for the
    /// review after it ended, or Install is copying them (no dialog is open
    /// meanwhile, and Hermes's home is 3–5 GB, M36). The welcome waits.
    pub busy: std::cell::Cell<bool>,
    pub home_group: adw::PreferencesGroup,
    pub home_list: gtk::ListBox,
    pub found_group: adw::PreferencesGroup,
    pub found_list: gtk::ListBox,
    pub remove_home: RefCell<Option<adw::AlertDialog>>,
    /// An app's room, open (M51).
    pub room: RefCell<Option<Rc<crate::room_ui::RoomDialog>>>,
    /// The Rename dialog for a command install, and its name row (M47).
    pub rename_home: RefCell<Option<(adw::AlertDialog, adw::EntryRow)>>,
    /// Saved choices (P6c3c): the Choose… dialog of an open review, and
    /// the Library's list of saved choices.
    pub choose: RefCell<Option<Rc<crate::sandbox_ui::ChooseForm>>>,
    pub choices_dialog: RefCell<Option<adw::AlertDialog>>,
    /// Flatpak (P5b): the command, what it says is installed, the updates
    /// waiting, Flathub's catalog, and the monitors that keep the list current.
    pub flatpak: gm_system::flatpak::Flatpak,
    pub flatpaks: RefCell<Vec<gm_core::flatpak::Installed>>,
    pub flatpak_updates: RefCell<Vec<gm_core::flatpak::Update>>,
    pub catalog: RefCell<Rc<Vec<gm_core::catalog::CatalogApp>>>,
    pub monitors: RefCell<Vec<gio::FileMonitor>>,
    pub flatpak_pending: std::cell::Cell<bool>,
    /// M46: follows apps.json and its neighbours when something else
    /// changes them (`gimbal install` in a terminal).
    pub watch: crate::apps_watch::Watch,
    /// How many times the Flatpak list was read (for the tests).
    pub flatpak_reads: std::cell::Cell<u32>,
    /// "Update all" (F6, then every kind in P5e), shown with two or more
    /// updates.
    pub update_all: gtk::Button,
    /// "Update apps automatically" over the Library's list (M40): sets
    /// every app's switch.
    pub auto_all: gtk::Switch,
    pub auto_all_list: gtk::ListBox,
    /// Set while the list draws it, so its handler leaves the apps alone.
    pub auto_drawing: std::cell::Cell<bool>,
    pub flatpak_preview: RefCell<Option<Rc<crate::flatpak_ui::FlatpakForm>>>,
    pub flatpak_remove: RefCell<Option<Rc<crate::flatpak_ui::RemoveForm>>>,
    /// One search across NixOS and Flathub (P5b part 3): the box, the
    /// groups it swaps in for the lists, and the index it searches.
    pub search: crate::search_ui::SearchUi,
    #[cfg_attr(not(test), allow(dead_code))]
    pub installed_group: adw::PreferencesGroup,
    /// 0.39.2: what's being installed right now, at the top of the Library
    /// (the welcome's apps and the Store's jobs): key, name, state.
    pub installing: RefCell<Vec<(String, String, String)>>,
    /// The installed apps' icons (0.39.2), read again with the list.
    icons: RefCell<Rc<crate::app_icons::Icons>>,
    job_keys: std::cell::Cell<u64>,
    pub installing_group: adw::PreferencesGroup,
    installing_list: gtk::ListBox,
    /// P5c: the tab's pages (G2), browsing (G13), and the open app or
    /// category page.
    pub nav: adw::NavigationView,
    pub browse_group: adw::PreferencesGroup,
    pub browse_list: gtk::ListBox,
    /// 0.39.2: the way back to the welcome's apps from the Store.
    pub starter_group: adw::PreferencesGroup,
    pub app_page: RefCell<Option<Rc<crate::app_page::AppPage>>>,
    pub category_page: RefCell<Option<Rc<crate::app_page::CategoryPage>>>,
    /// The open "Switch to …?" (G8), for the tests.
    pub switch_dialog: RefCell<Option<adw::AlertDialog>>,
    /// R's projects-folder question after the R recipe installs
    /// (HANDOFF-16), kept for the tests.
    pub r_question: RefCell<Option<Rc<crate::r_setup_ui::Question>>>,
    /// Maya's drive question after its recipe installs or from the app
    /// page's "Move models…" (HANDOFF-17), kept for the tests.
    pub maya_question: RefCell<Option<Rc<crate::maya_setup_ui::Question>>>,
    /// Strata's drive-then-folder question after its install (AI-D12).
    pub strata_question: RefCell<Option<Rc<crate::place_ui::Question>>>,
    /// P5d: the open "Where does … publish updates?" and the web question.
    pub source_form: RefCell<Option<Rc<crate::app_page::SourceForm>>>,
    pub web_dialog: RefCell<Option<adw::AlertDialog>>,
    /// The open "Update Gimbal OS?" (M55), for the tests.
    pub update_question: RefCell<Option<Rc<crate::known_good::UpdateQuestion>>>,
    /// P5e (S4): the Library tab: its own pages, its list page, its tab
    /// (for the badge), and the Gimbal OS group. `root` is the Store's.
    pub library_nav: adw::NavigationView,
    #[cfg_attr(not(test), allow(dead_code))]
    pub library_root: adw::PreferencesPage,
    pub library_tab: RefCell<Option<adw::ViewStackPage>>,
    pub system: crate::library_page::SystemUi,
    /// "Your installed apps and updates are in Library."
    #[cfg_attr(not(test), allow(dead_code))]
    pub pointer: gtk::Label,
}

pub fn build(source: Source) -> Rc<AppsPage> {
    let install = gtk::Button::builder()
        .label("Install a .deb…")
        .valign(gtk::Align::Center)
        .build();
    install.add_css_class("suggested-action");
    let install_appimage = gtk::Button::builder()
        .label("Install an AppImage…")
        .valign(gtk::Align::Center)
        .build();
    let install_tar = gtk::Button::builder()
        .label("Install a tar file…")
        .valign(gtk::Align::Center)
        .build();
    let check_updates = gtk::Button::builder()
        .label("Check for updates")
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    let update_all = gtk::Button::builder()
        .label("Update all")
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    update_all.set_widget_name("update-all");
    // M40: every app's switch at once, over the list, its switch in line
    // with the rows' switches.
    let auto_all = gtk::Switch::builder()
        .valign(gtk::Align::Center)
        .tooltip_text("Update every app automatically")
        .build();
    auto_all.set_widget_name("auto-update-all");
    let auto_all_row = adw::ActionRow::builder()
        .title("Update apps automatically")
        .subtitle("Once a week, from early Saturday, while the computer is plugged in and not in use. Each app's switch is on its row. .deb files and AppImages install with your next Gimbal OS update.")
        .subtitle_lines(0)
        .use_markup(false)
        .activatable_widget(&auto_all)
        .build();
    auto_all_row.add_suffix(&auto_all);
    let (versions_row, versions_list, versions_card) = crate::versions_ui::widgets();
    let try_row = crate::screen_ui::try_row(&versions_list);
    let auto_all_list = gtk::ListBox::new();
    auto_all_list.add_css_class("boxed-list");
    auto_all_list.set_selection_mode(gtk::SelectionMode::None);
    auto_all_list.set_margin_bottom(12);
    auto_all_list.set_visible(false);
    auto_all_list.append(&auto_all_row);
    let from_command = gtk::Button::builder()
        .label("Install from a command…")
        .valign(gtk::Align::Center)
        .build();
    // Their own row under the heading: three buttons in the header would
    // squeeze its title and description into a narrow column.
    let buttons = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::End)
        .margin_bottom(6)
        .build();
    buttons.append(&update_all);
    buttons.append(&check_updates);
    // The Store's install buttons (S4), on their own line too.
    let install_buttons = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::End)
        .build();
    install_buttons.append(&from_command);
    install_buttons.append(&install_tar);
    install_buttons.append(&install_appimage);
    install_buttons.append(&install);
    let pointer = gtk::Label::builder()
        .label("Your installed apps and updates are in Library.")
        .wrap(true)
        .xalign(0.0)
        .build();
    pointer.add_css_class("dim-label");
    let install_group = adw::PreferencesGroup::builder()
        .title("Install from a file or a command")
        .build();
    install_group.add(&install_buttons);
    // Selectable: people copy an error to search for it or report it.
    let note = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .selectable(true)
        .visible(false)
        .margin_bottom(6)
        .build();
    let empty = gtk::Label::builder()
        .label(
            "Apps you install from .deb files, AppImages and Flathub, their NixOS versions, and Gimbal recipes show here.",
        )
        .wrap(true)
        .xalign(0.0)
        .build();
    empty.add_css_class("dim-label");
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let group = adw::PreferencesGroup::builder()
        .title("Installed apps")
        .description("Gimbal OS's own apps update with the system and aren't listed here.")
        .build();
    group.add(&buttons);
    group.add(&note);
    group.add(&empty);
    group.add(&versions_list);
    group.add(&versions_card);
    group.add(&auto_all_list);
    group.add(&list);
    let root = adw::PreferencesPage::new();
    let search = crate::search_ui::SearchUi::new();
    let browse_list = gtk::ListBox::new();
    browse_list.add_css_class("boxed-list");
    browse_list.set_selection_mode(gtk::SelectionMode::None);
    let browse_group = adw::PreferencesGroup::builder()
        .title("Browse")
        .visible(false)
        .build();
    browse_group.add(&browse_list);
    root.add(&search.entry_group);
    root.add(&search.results_group);
    root.add(&search.more_group);
    // The welcome's list, any time (Kyle's laptop, Dec 9: there was no way
    // back to it from the Store).
    let starter_group = adw::PreferencesGroup::builder()
        .title("Starter apps")
        .build();
    let starter_row = adw::ActionRow::builder()
        .title("Pick apps to install")
        .subtitle("The welcome's list: browsers, office, creative tools, games and more, each from the best place to get it.")
        .subtitle_lines(0)
        .use_markup(false)
        .activatable(true)
        .build();
    starter_row.set_widget_name("store-starter-apps");
    starter_row.add_prefix(&gtk::Image::from_icon_name("view-grid-symbolic"));
    starter_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    starter_row.connect_activated(|row| {
        let _ = row.activate_action("app.welcome-apps", Some(&"".to_variant()));
    });
    starter_group.add(&starter_row);
    root.add(&starter_group);
    root.add(&browse_group);
    root.add(&install_group);
    let pointer_group = adw::PreferencesGroup::new();
    pointer_group.add(&pointer);
    root.add(&pointer_group);
    let library_root = adw::PreferencesPage::new();
    let system = crate::library_page::SystemUi::new();
    library_root.add(&system.group);
    let installing_list = gtk::ListBox::new();
    installing_list.add_css_class("boxed-list");
    installing_list.set_selection_mode(gtk::SelectionMode::None);
    let installing_group = adw::PreferencesGroup::builder()
        .title("Installing")
        .visible(false)
        .build();
    installing_group.set_widget_name("library-installing");
    installing_group.add(&installing_list);
    library_root.add(&installing_group);
    library_root.add(&group);
    let home_list = gtk::ListBox::new();
    home_list.add_css_class("boxed-list");
    home_list.set_selection_mode(gtk::SelectionMode::None);
    let home_group = adw::PreferencesGroup::builder()
        .title("Installed by command")
        .description("Installed from an install command, each in a folder of its own or copied into your home folder. Remove deletes that folder, or exactly the files Gimbal copied in.")
        .visible(false)
        .build();
    home_group.add(&home_list);
    library_root.add(&home_group);
    let found_list = gtk::ListBox::new();
    found_list.add_css_class("boxed-list");
    found_list.set_selection_mode(gtk::SelectionMode::None);
    let found_group = adw::PreferencesGroup::builder()
        .title("Found in your home folder")
        .description("Menu entries Gimbal didn't install, for example from an installer run in a terminal. Gimbal doesn't know their files, so it can't remove them.")
        .visible(false)
        .build();
    found_group.add(&found_list);
    library_root.add(&found_group);

    // Each tab's own pages (G2, S4): its list, app and category pages
    // pushed on top. The window puts the toasts around both tabs.
    let nav = adw::NavigationView::new();
    nav.add(
        &adw::NavigationPage::builder()
            .title("Store")
            .tag("store")
            .child(&root)
            .build(),
    );
    let library_nav = adw::NavigationView::new();
    library_nav.add(
        &adw::NavigationPage::builder()
            .title("Library")
            .tag("library")
            .child(&library_root)
            .build(),
    );
    let toasts = adw::ToastOverlay::new();
    let flatpak = crate::flatpak_ui::flatpak_for(&source);
    let page = Rc::new(AppsPage {
        root,
        toasts,
        last_toast: RefCell::default(),
        list,
        empty,
        install,
        install_appimage,
        install_tar,
        check_updates,
        updates: RefCell::default(),
        deb_checks: RefCell::default(),
        tar_checks: RefCell::default(),
        tar_reading: RefCell::default(),
        tar_form: RefCell::default(),
        maya: RefCell::default(),
        maya_checked: std::cell::Cell::new(None),
        auto: RefCell::new(source.auto_choices()),
        pinned: RefCell::new(gm_core::pinned::Pinned::new()),
        pinned_checks: RefCell::new(std::collections::BTreeMap::new()),
        flake_choice: RefCell::default(),
        flake_build: RefCell::default(),
        flake_review: RefCell::default(),
        flake_branch: RefCell::default(),
        flake_failed: RefCell::default(),
        flatpak_masks: RefCell::new(FlatpakMasks::default()),
        pins_in_flight: RefCell::new(std::collections::BTreeSet::new()),
        pin_errors: RefCell::new(std::collections::BTreeMap::new()),
        pinned_checking: RefCell::new(std::collections::BTreeSet::new()),
        auto_confirm: RefCell::new(None),
        flatpak_masks_synced: std::cell::Cell::new(false),
        versions: RefCell::new(crate::versions_ui::read_settings(&source)),
        held: RefCell::new(gm_system::versions::held(&source.held_path())),
        versions_data: RefCell::default(),
        versions_row,
        versions_list,
        versions_card,
        try_row,
        from_folder: RefCell::new(None),
        checking: std::cell::Cell::new(false),
        from_command,
        command: RefCell::default(),
        command_choice: RefCell::default(),
        unknown: RefCell::default(),
        recipe_choice: RefCell::default(),
        note,
        source,
        apps: RefCell::default(),
        preview: RefCell::default(),
        appimage_preview: RefCell::default(),
        progress: RefCell::default(),
        last_outcome: RefCell::default(),
        run: RefCell::default(),
        command_app: RefCell::default(),
        last_sandbox_log: RefCell::default(),
        last_work: RefCell::default(),
        last_sandbox_ending: std::cell::Cell::default(),
        last_failed: RefCell::default(),
        failure_form: RefCell::default(),
        review: RefCell::default(),
        unfinished: RefCell::default(),
        busy: std::cell::Cell::default(),
        home_group,
        home_list,
        found_group,
        found_list,
        remove_home: RefCell::default(),
        room: RefCell::default(),
        rename_home: RefCell::default(),
        choose: RefCell::default(),
        choices_dialog: RefCell::default(),
        flatpak,
        flatpaks: RefCell::default(),
        flatpak_updates: RefCell::default(),
        catalog: RefCell::default(),
        monitors: RefCell::default(),
        flatpak_pending: std::cell::Cell::new(false),
        watch: Default::default(),
        flatpak_reads: std::cell::Cell::new(0),
        update_all,
        auto_all,
        auto_all_list,
        auto_drawing: std::cell::Cell::new(false),
        flatpak_preview: RefCell::default(),
        flatpak_remove: RefCell::default(),
        search,
        installed_group: group,
        installing: RefCell::default(),
        icons: RefCell::default(),
        job_keys: std::cell::Cell::new(0),
        installing_group,
        installing_list,
        nav,
        browse_group,
        browse_list,
        starter_group,
        app_page: RefCell::default(),
        category_page: RefCell::default(),
        switch_dialog: RefCell::default(),
        r_question: RefCell::default(),
        maya_question: RefCell::default(),
        strata_question: RefCell::default(),
        source_form: RefCell::default(),
        web_dialog: RefCell::default(),
        update_question: RefCell::default(),
        library_nav,
        library_root,
        library_tab: RefCell::default(),
        system,
        pointer,
    });
    for nav in [&page.nav, &page.library_nav] {
        let weak = Rc::downgrade(&page);
        nav.connect_popped(move |_, popped| {
            if let Some(p) = weak.upgrade() {
                crate::app_page::popped(&p, popped);
            }
        });
    }
    crate::library_page::connect(&page);
    crate::app_page::fill_browse(&page);
    let p = page.clone();
    page.install
        .connect_clicked(move |b| choose_file(&p, b, Kind::Deb));
    let p = page.clone();
    page.install_appimage
        .connect_clicked(move |b| choose_file(&p, b, Kind::AppImage));
    let p = page.clone();
    page.install_tar
        .connect_clicked(move |b| choose_file(&p, b, Kind::Tar));
    let p = page.clone();
    page.from_command.connect_clicked(move |_| open_command(&p));
    let p = page.clone();
    page.check_updates.connect_clicked(move |_| {
        // HANDOFF-24 T1: on a computer with the publishing job installed,
        // the click starts the job at that moment too.
        crate::library_page::os_job_click(&p);
        self::check_updates(&p, true);
    });
    let p = page.clone();
    page.update_all
        .connect_clicked(move |_| self::update_all(&p));
    let p = page.clone();
    page.auto_all.connect_active_notify(move |s| {
        if p.auto_drawing.get() {
            return;
        }
        let on = s.is_active();
        if on {
            set_all_auto(&p, true);
        } else {
            confirm_all_off(&p);
        }
    });
    crate::versions_ui::connect(&page);
    crate::flatpak_ui::start(&page);
    crate::apps_watch::start(&page);
    crate::search_ui::connect(&page);
    refresh(&page);
    page
}

pub(crate) fn set_note(page: &AppsPage, text: &str, error: bool) {
    page.note.set_label(text);
    page.note.set_visible(!text.is_empty());
    if error {
        page.note.add_css_class("error");
    } else {
        page.note.remove_css_class("error");
    }
}

/// Reads apps.json again and redraws the list, then checks the AppImages
/// for updates when their last check is older than a day.
pub fn refresh(page: &Rc<AppsPage>) {
    if matches!(page.source, Source::System) {
        page.icons.replace(Rc::new(crate::app_icons::Icons::load()));
    }
    let dir = page.source.config_dir();
    crate::apps_watch::read(page);
    // M46: another window's "Update automatically" choices, saved before
    // its pins; the pins below are synced against them, so a stale copy
    // would undo that window's pin.
    page.auto.replace(page.source.auto_choices());
    match gm_system::installed(&dir) {
        Ok(apps) => *page.apps.borrow_mut() = apps,
        Err(e) => set_note(page, &e, true),
    }
    page.held
        .replace(gm_system::versions::held(&page.source.held_path()));
    crate::pinned_ui::refresh(page);
    crate::pinned_ui::sync_choices(page);
    draw(page);
    crate::flatpak_ui::refresh_flatpaks(page);
    crate::library_page::refresh(page);
    check_updates(page, false);
}

/// Shows (or updates) an app being installed in the Library's Installing
/// group: the welcome's apps and the Store's jobs (Kyle's laptop, Dec 9: the
/// Library showed nothing while the welcome installed).
pub fn installing_set(page: &Rc<AppsPage>, key: &str, name: &str, state: &str) {
    {
        let mut list = page.installing.borrow_mut();
        match list.iter_mut().find(|(k, _, _)| k == key) {
            Some(entry) => {
                entry.1 = name.to_string();
                entry.2 = state.to_string();
            }
            None => list.push((key.to_string(), name.to_string(), state.to_string())),
        }
    }
    draw_installing(page);
}

/// The app is in (or the job is over): its row goes.
pub fn installing_clear(page: &Rc<AppsPage>, key: &str) {
    page.installing.borrow_mut().retain(|(k, _, _)| k != key);
    draw_installing(page);
}

fn draw_installing(page: &Rc<AppsPage>) {
    while let Some(child) = page.installing_list.first_child() {
        page.installing_list.remove(&child);
    }
    let list = page.installing.borrow();
    page.installing_group.set_visible(!list.is_empty());
    for (key, name, state) in list.iter() {
        let row = adw::ActionRow::builder()
            .title(name)
            .subtitle(state)
            .subtitle_lines(0)
            .subtitle_selectable(true)
            .use_markup(false)
            .build();
        row.set_widget_name(&format!("installing-{key}"));
        if state.starts_with("Didn't") {
            row.add_prefix(&gtk::Image::from_icon_name("dialog-error-symbolic"));
        } else {
            let spinner = gtk::Spinner::new();
            spinner.set_spinning(state != "Waiting");
            row.add_prefix(&spinner);
        }
        page.installing_list.append(&row);
    }
}

/// Checks the installed AppImages and Flatpaks for updates, off the main
/// thread, then redraws their rows. `force` ("Check for updates") ignores
/// the day-old caches. The tests' stand-in reads `updates.json` (id ->
/// available) in its folder for AppImages; Flatpaks always ask the
/// `flatpak` command (a stand-in in the tests).
pub fn check_updates(page: &Rc<AppsPage>, force: bool) {
    use gm_core::auto_update::Switch;
    use gm_system::appimage_update as u;
    let auto = page.auto.borrow().clone();
    let all_appimages = page.apps.borrow().appimages.clone();
    let all_debs = page.apps.borrow().debs.clone();
    for a in all_appimages
        .iter()
        .filter(|a| !auto.is_on(Switch::AppImage, &a.id))
    {
        println!("{}: pinned; skipped", a.id);
    }
    for d in all_debs.iter().filter(|d| !auto.is_on(Switch::Deb, &d.id)) {
        println!("{}: pinned; skipped", d.id);
    }
    for f in page
        .flatpaks
        .borrow()
        .iter()
        .filter(|f| !auto.is_on(Switch::Flatpak, &f.id))
    {
        println!("{}: pinned; skipped", f.id);
    }
    {
        let apps = page.apps.borrow();
        for n in &apps.nixpkgs {
            if !auto.is_on(Switch::Nix, &n.attr) {
                println!("{}: pinned; skipped", n.attr);
            }
        }
        for r in &apps.recipes {
            let kind = if r.id == gm_core::maya_setup::RECIPE {
                Switch::Maya
            } else {
                Switch::Recipe
            };
            if !auto.is_on(kind, &r.id) && kind != Switch::Maya {
                println!("{}: pinned; skipped", r.id);
            }
        }
        for t in &apps.translated {
            if !auto.is_on(Switch::Translated, &t.id) {
                println!("{}: pinned; skipped", t.id);
            }
        }
    }
    let apps: Vec<AppImageApp> = all_appimages
        .into_iter()
        .filter(|a| auto.is_on(Switch::AppImage, &a.id))
        .collect();
    let debs: Vec<DebApp> = all_debs
        .into_iter()
        .filter(|d| auto.is_on(Switch::Deb, &d.id))
        .collect();
    let tars: Vec<gm_core::apps::TarApp> = page.apps.borrow().tars.clone();
    let tar_saved = gm_system::deb_update::read_sources(&page.source.deb_sources());
    let any_tar_github = tars
        .iter()
        .any(|t| gm_system::deb_update::tar_github_repo(t, &tar_saved).is_some());
    let any_flatpak = page
        .flatpaks
        .borrow()
        .iter()
        .any(|f| auto.is_on(Switch::Flatpak, &f.id));
    // Project Maya (HANDOFF-20): its recipe is installed and Maya is set up.
    let maya_installed = page
        .apps
        .borrow()
        .recipe(gm_core::maya_setup::RECIPE)
        .is_some();
    let maya_pinned = !auto.is_on(Switch::Maya, gm_core::maya_setup::RECIPE);
    if maya_installed && maya_pinned {
        println!("{}: pinned; skipped", gm_core::maya_setup::RECIPE);
    }
    let maya_program = maya_installed
        .then(|| page.source.maya_program())
        .flatten()
        .filter(|_| !maya_pinned);
    let has_maya = maya_program.is_some();
    if !maya_installed {
        page.maya.replace(None);
    }
    // It asks GitHub: once an hour unless asked to check.
    let ask_maya = maya_program.filter(|_| {
        force
            || page
                .maya_checked
                .get()
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(3600))
    });
    let maya_record = page.source.maya_record();
    page.check_updates.set_visible(
        !apps.is_empty()
            || any_flatpak
            || !debs.is_empty()
            || any_tar_github
            || has_maya
            || page
                .apps
                .borrow()
                .nixpkgs
                .iter()
                .any(|n| auto.is_on(gm_core::auto_update::Switch::Nix, &n.attr))
            || page
                .apps
                .borrow()
                .recipes
                .iter()
                .any(|r| auto.is_on(gm_core::auto_update::Switch::Recipe, &r.id)),
    );
    if force {
        crate::library_page::refresh(page);
    }
    if (apps.is_empty() && !any_flatpak && debs.is_empty() && !any_tar_github && ask_maya.is_none())
        || page.checking.get()
    {
        return;
    }
    page.checking.set(true);
    page.check_updates.set_sensitive(false);
    let source = page.source.clone();
    let flatpak = page.flatpak.clone();
    let hand_list = page.source.index().deb_updates;
    let p = page.clone();
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            let checks = match &source {
                Source::Fake(dir) => fake_checks(dir, &apps),
                Source::System if apps.is_empty() => Checks::new(),
                Source::System => {
                    let path = u::cache_path();
                    let checks = u::check_all(
                        &apps,
                        &u::read_cache(&path),
                        force,
                        Path::new("/nix/var/nix/gcroots/gimbal"),
                    );
                    u::write_cache(&path, &checks);
                    checks
                }
            };
            let deb_checks = check_debs(&source, &debs, &hand_list, force);
            let tar_checks = check_tars(&source, &tars, &tar_saved);
            let flatpaks = if any_flatpak {
                crate::flatpak_ui::read_updates(&flatpak, force)
            } else {
                Some(Vec::new())
            };
            let maya = ask_maya.map(|program| match gm_system::maya::status(&program) {
                Ok(s) => {
                    // The weekly notification counts from the same record.
                    let mut record = gm_system::maya::read_record(&maya_record);
                    record.status = Some(s.clone());
                    gm_system::maya::write_record(&maya_record, &record);
                    Some(s)
                }
                Err(e) => {
                    eprintln!("gimbal-manager: Project Maya's update check: {e}");
                    None
                }
            });
            (checks, deb_checks, tar_checks, flatpaks, maya)
        })
        .await
        .unwrap_or_default();
        let (checks, deb_checks, tar_checks, flatpaks, maya) = result;
        p.checking.set(false);
        p.check_updates.set_sensitive(true);
        if let Some(f) = flatpaks {
            p.flatpak_updates.replace(f);
        }
        if let Some(m) = maya {
            if let Some(s) = &m
                && let Some(e) = &s.error
            {
                eprintln!("gimbal-manager: Project Maya's latest release: {e}");
            }
            p.maya.replace(m);
            p.maya_checked.set(Some(std::time::Instant::now()));
        }
        if force {
            let n = checks
                .iter()
                .filter(|(id, c)| {
                    c.available.is_some()
                        && p.auto
                            .borrow()
                            .is_on(gm_core::auto_update::Switch::AppImage, id)
                })
                .count()
                + deb_checks
                    .iter()
                    .filter(|(id, c)| {
                        c.available.is_some()
                            && p.auto.borrow().is_on(gm_core::auto_update::Switch::Deb, id)
                    })
                    .count()
                + tar_checks
                    .values()
                    .filter(|c| c.newer_version.is_some())
                    .count()
                + crate::flatpak_ui::pending_updates(&p).len()
                + usize::from(
                    maya_waiting(&p).is_some()
                        && p.auto.borrow().is_on(
                            gm_core::auto_update::Switch::Maya,
                            gm_core::maya_setup::RECIPE,
                        ),
                );
            let text = note_text(&p, n, &checks, &deb_checks, &tar_checks);
            set_note(&p, &text, false);
        }
        p.updates.replace(checks);
        p.deb_checks.replace(deb_checks);
        p.tar_checks.replace(tar_checks);
        draw(&p);
    });
}

/// What "Check for updates" says (M54 C): what waits, then the apps that
/// weren't checked, by the names the Library shows.
fn note_text(
    page: &AppsPage,
    updates: usize,
    images: &Checks,
    debs: &DebChecks,
    tars: &TarChecks,
) -> String {
    use gm_core::auto_update::Switch;
    use gm_core::search::Thing;
    let apps = page.apps.borrow();
    let auto = page.auto.borrow();
    let flatpaks = page.flatpaks.borrow();
    let have = gm_core::search::Have {
        apps: &apps,
        flatpaks: &flatpaks,
    };
    let index = page.search.index.borrow().clone();
    let name = |thing: Thing, plain: &str| {
        index
            .as_ref()
            .and_then(|i| i.installed_app(&thing, &have))
            .map(|i| i.app.name)
            .unwrap_or_else(|| plain.to_string())
    };
    let (mut unknown, mut failed) = (Vec::new(), Vec::new());
    let mut checked = flatpaks.len();
    let mut sort = |known: bool, error: bool, name: String| match (known, error) {
        (false, _) => unknown.push(name),
        (true, true) => failed.push(name),
        (true, false) => checked += 1,
    };
    for d in &apps.debs {
        // Pinned apps aren't checked here (M45).
        if let Some(c) = debs.get(&d.id)
            && auto.is_on(Switch::Deb, &d.id)
        {
            let plain = if d.summary.is_empty() {
                &d.id
            } else {
                &d.summary
            };
            sort(
                !c.source.is_empty() || d.updated_by.is_some(),
                c.error.is_some(),
                name(Thing::Deb(d.id.clone()), plain),
            );
        }
    }
    for a in &apps.appimages {
        if let Some(c) = images.get(&a.id)
            && auto.is_on(Switch::AppImage, &a.id)
        {
            sort(
                !c.unsupported,
                c.error.is_some(),
                name(Thing::AppImage(a.id.clone()), &a.name),
            );
        }
    }
    for t in &apps.tars {
        let c = tars.get(&t.id);
        sort(
            c.is_some(),
            c.is_some_and(|c| c.error.is_some()),
            name(Thing::Tar(t.id.clone()), &t.name),
        );
    }
    gm_core::page::checked_note(updates, checked, &unknown, &failed)
}

type DebChecks = std::collections::BTreeMap<String, gm_system::deb_update::DebCheck>;
type TarChecks = std::collections::BTreeMap<String, gm_system::deb_update::TarCheck>;

/// Checks GitHub-linked tar apps without downloading or staging anything (M52 / F8).
pub(crate) fn check_tars(
    source: &Source,
    tars: &[gm_core::apps::TarApp],
    saved: &std::collections::BTreeMap<String, gm_core::deb_update::SourceEntry>,
) -> TarChecks {
    let mut out = TarChecks::new();
    for t in tars {
        let Some(repo) = gm_system::deb_update::tar_github_repo(t, saved) else {
            continue;
        };
        let check = match source {
            Source::System => gm_system::deb_update::check_tar_github(
                t,
                &repo,
                &gm_system::appimage_update::fetch,
            ),
            Source::Fake(dir) => {
                let (fetch, _) = fake_web(dir);
                gm_system::deb_update::check_tar_github(t, &repo, &fetch)
            }
        };
        out.insert(t.id.clone(), check);
    }
    out
}

/// The `.deb` checks (P5d), blocking. The tests' stand-in answers from
/// `web.json` (URL -> body) and `redirects.json` (URL -> final URL) in its
/// folder, through the same code.
pub(crate) fn check_debs(
    source: &Source,
    debs: &[DebApp],
    hand_list: &std::collections::BTreeMap<String, gm_core::deb_update::SourceEntry>,
    force: bool,
) -> DebChecks {
    use gm_system::deb_update as d;
    if debs.is_empty() {
        return DebChecks::new();
    }
    let path = source.deb_cache();
    let saved = d::read_sources(&source.deb_sources());
    let cached = d::read_cache(&path);
    let own = source.own_updaters(debs);
    let known = gm_core::deb_update::Known {
        hand_list,
        saved: &saved,
        own: &own,
    };
    let checks = match source {
        Source::System => d::check_all(
            debs,
            known,
            &cached,
            force,
            &gm_system::appimage_update::fetch,
            &d::redirect,
        ),
        Source::Fake(dir) => {
            let (fetch, redirect) = fake_web(dir);
            d::check_all(debs, known, &cached, force, &fetch, &redirect)
        }
    };
    d::write_cache(&path, &checks);
    checks
}

/// The tests' web: `web.json` (URL -> body) and `redirects.json` (URL ->
/// where it ends).
#[allow(clippy::type_complexity)]
pub(crate) fn fake_web(
    dir: &Path,
) -> (
    impl Fn(&str, Option<&str>) -> Result<String, String> + use<>,
    impl Fn(&str) -> Result<String, String> + use<>,
) {
    let read = |name: &str| -> std::collections::BTreeMap<String, String> {
        std::fs::read_to_string(dir.join(name))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    };
    let web = read("web.json");
    let redirects = read("redirects.json");
    (
        move |url: &str, _: Option<&str>| {
            web.get(url)
                .cloned()
                .ok_or_else(|| "The update source wasn't found.".to_string())
        },
        move |url: &str| {
            Ok(redirects
                .get(url)
                .cloned()
                .unwrap_or_else(|| url.to_string()))
        },
    )
}

type Checks = std::collections::BTreeMap<String, gm_system::appimage_update::UpdateCheck>;

/// The tests' stand-in: `updates.json` maps an id to what's available.
pub(crate) fn fake_checks(dir: &Path, apps: &[AppImageApp]) -> Checks {
    let found: std::collections::BTreeMap<String, gm_core::appimage_update::Available> =
        std::fs::read_to_string(dir.join("updates.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
    apps.iter()
        .map(|a| {
            let available = found.get(&a.id).filter(|f| f.version != a.version).cloned();
            (
                a.id.clone(),
                gm_system::appimage_update::UpdateCheck {
                    checked: 0,
                    installed: a.version.clone(),
                    available,
                    error: None,
                    unsupported: false,
                },
            )
        })
        .collect()
}

fn pinned_extra_for(
    page: &Rc<AppsPage>,
    apps: &Apps,
    thing: &gm_core::search::Thing,
    name: &str,
) -> Option<gtk::Widget> {
    use gm_core::auto_update::Switch;
    use gm_core::search::Thing;
    let (kind, id) = match thing {
        Thing::Deb(id) => (Switch::Deb, id.clone()),
        Thing::AppImage(id) => (Switch::AppImage, id.clone()),
        Thing::Tar(_) => return None,
        Thing::Nix(id) => (Switch::Nix, id.clone()),
        Thing::Translated(id) => (Switch::Translated, id.clone()),
        Thing::Flake(id) => (Switch::Flake, id.clone()),
        Thing::Recipe(id) if id == gm_core::auto_update::MAYA => (Switch::Maya, id.clone()),
        Thing::Recipe(id) => (Switch::Recipe, id.clone()),
        Thing::Flatpak(id) => (Switch::Flatpak, id.clone()),
    };
    let fallback = if kind == Switch::Deb {
        apps.deb(&id).map(|d| d.summary.clone()).unwrap_or_default()
    } else {
        String::new()
    };
    let name = if name.is_empty() {
        if fallback.is_empty() { &id } else { &fallback }
    } else {
        name
    };
    crate::pinned_ui::extra_line(page, kind, &id, name)
}

/// Redraws the list from what was read last: one row per app once the
/// search index is ready (G12), one per installed thing until then.
pub(crate) fn draw(page: &Rc<AppsPage>) {
    while let Some(child) = page.list.first_child() {
        page.list.remove(&child);
    }
    let apps = page.apps.borrow().clone();
    let index = page.search.index.borrow().clone();
    match &index {
        Some(index) => {
            let flatpaks = page.flatpaks.borrow().clone();
            let mut items = index.installed_apps(&gm_core::search::Have {
                apps: &apps,
                flatpaks: &flatpaks,
            });
            // S4: apps with an update waiting first, then the rest A–Z (the
            // sort keeps the index's order within each).
            let waiting = waiting_things(page);
            items.sort_by_key(|item| !item.things.iter().any(|t| waiting.contains(t)));
            for item in items {
                page.list
                    .append(&installed_row(page, &apps, &flatpaks, &item));
                if let [thing] = item.things.as_slice()
                    && let Some(extra) = pinned_extra_for(page, &apps, thing, &item.app.name)
                {
                    page.list.append(&extra);
                }
            }
        }
        None => {
            use gm_core::search::Thing;
            let mut rows: Vec<(Thing, adw::ActionRow, String)> = Vec::new();
            for d in &apps.debs {
                let title = if d.summary.is_empty() {
                    d.id.clone()
                } else {
                    d.summary.clone()
                };
                rows.push((Thing::Deb(d.id.clone()), deb_row(page, d), title));
            }
            for n in &apps.nixpkgs {
                rows.push((Thing::Nix(n.attr.clone()), nix_row(page, n), n.name.clone()));
            }
            for r in &apps.recipes {
                rows.push((
                    Thing::Recipe(r.id.clone()),
                    recipe_row(page, r),
                    r.name.clone(),
                ));
            }
            for t in &apps.translated {
                let title = format!("Packages for {}", t.name);
                rows.push((
                    Thing::Translated(t.id.clone()),
                    translated_row(page, t),
                    title,
                ));
            }
            for a in &apps.appimages {
                rows.push((
                    Thing::AppImage(a.id.clone()),
                    appimage_row(page, a),
                    a.name.clone(),
                ));
            }
            for t in &apps.tars {
                rows.push((
                    Thing::Tar(t.id.clone()),
                    crate::tar_ui::tar_row(page, t),
                    t.name.clone(),
                ));
            }
            for f in page.flatpaks.borrow().clone().iter() {
                rows.push((
                    Thing::Flatpak(f.id.clone()),
                    crate::flatpak_ui::row(page, f),
                    f.display_name().to_string(),
                ));
            }
            // Updates first here too (S4).
            let waiting = waiting_things(page);
            rows.sort_by_key(|(thing, _, _)| !waiting.contains(thing));
            for (thing, row, name) in rows {
                if let Some(id) = crate::room_ui::room_of(&thing) {
                    crate::room_ui::add_mark(page, &row, id, &name);
                }
                page.list.append(&row);
                if let Some(extra) = pinned_extra_for(page, &apps, &thing, &name) {
                    page.list.append(&extra);
                }
            }
        }
    }
    page.update_all.set_visible(apps_waiting(page) >= 2);
    crate::versions_ui::draw(page);
    draw_auto_all(page);
    draw_badge(page);
    let any = !apps.debs.is_empty()
        || !page.flatpaks.borrow().is_empty()
        || !apps.appimages.is_empty()
        || !apps.tars.is_empty()
        || !apps.nixpkgs.is_empty()
        || !apps.recipes.is_empty()
        || !apps.translated.is_empty();
    page.list.set_visible(any);
    page.empty.set_visible(!any);
    crate::sandbox_ui::refresh_home(page);
    // Open results follow what's installed (found in the build VM: a
    // result stayed without "Installed" after its install).
    if !page.search.entry.text().trim().is_empty() {
        crate::search_ui::show(page);
    } else {
        crate::search_ui::show_browse(page);
    }
    crate::app_page::redraw(page);
}

/// The installed things with an update waiting (S4's order).
fn waiting_things(page: &AppsPage) -> Vec<gm_core::search::Thing> {
    use gm_core::auto_update::Switch;
    use gm_core::search::Thing;
    let apps = page.apps.borrow();
    let auto = page.auto.borrow();
    let mut out: Vec<Thing> = Vec::new();
    for a in &apps.appimages {
        if auto.is_on(Switch::AppImage, &a.id)
            && page
                .updates
                .borrow()
                .get(&a.id)
                .is_some_and(|c| c.available.is_some())
        {
            out.push(Thing::AppImage(a.id.clone()));
        }
    }
    for d in &apps.debs {
        if auto.is_on(Switch::Deb, &d.id) && deb_available(page, d).is_some() {
            out.push(Thing::Deb(d.id.clone()));
        }
    }
    for u in crate::flatpak_ui::pending_updates(page) {
        out.push(Thing::Flatpak(u.id));
    }
    if maya_waiting(page).is_some() {
        out.push(Thing::Recipe(gm_core::maya_setup::RECIPE.into()));
    }
    out
}

/// Project Maya's update, when one waits (HANDOFF-20): the job its Update
/// button and "Update all" run. A pinned Maya is skipped (M45).
fn maya_waiting(page: &AppsPage) -> Option<Job> {
    use gm_core::auto_update::Switch;
    if !page
        .auto
        .borrow()
        .is_on(Switch::Maya, gm_core::maya_setup::RECIPE)
    {
        return None;
    }
    page.apps.borrow().recipe(gm_core::maya_setup::RECIPE)?;
    let maya = page.maya.borrow();
    let s = maya.as_ref()?;
    let (from, to) = s.waiting()?;
    Some(Job::UpdateMaya {
        from: from.to_string(),
        to: to.to_string(),
        running: s.running,
    })
}

/// An imported `.deb`'s newer version, when the last check found one.
fn deb_available(page: &AppsPage, d: &DebApp) -> Option<gm_core::appimage_update::Available> {
    page.deb_checks
        .borrow()
        .get(&d.id)
        .and_then(|c| c.available.clone())
        .filter(|a| gm_core::debver::is_newer(&a.version, &d.version))
}

/// What a Library row's subtitle adds for M40 (D3, D4): for a waiting `.deb`
/// or AppImage update built into the next Gimbal OS,
/// "Ready: installs with the next Gimbal OS update"; and why this week's
/// automatic update didn't work, while the update still waits.
pub(crate) fn auto_suffix(
    page: &AppsPage,
    kind: gm_core::auto_update::Switch,
    id: &str,
    available: Option<&str>,
) -> String {
    use gm_core::auto_update as au;
    let mut out = String::new();
    let on = page.auto.borrow().is_on(kind, id);
    let Some(version) = available else {
        return out;
    };
    let prepared = crate::library_page::prepared(&page.source);
    let ready = prepared
        .as_ref()
        .filter(|p| p.ok)
        .is_some_and(|p| p.apps.iter().any(|a| a.id == id && a.version == version));
    if on && ready {
        out.push_str(" · ");
        out.push_str(au::READY_TEXT);
        return out;
    }
    let week = gm_system::auto_update::read_week(&page.source.week_path());
    let left_out = prepared.as_ref().and_then(|p| {
        p.left_out
            .iter()
            .find(|l| l.id == id && l.version == version)
            .map(|l| l.reason.clone())
    });
    if let Some(reason) = week.failure(id).map(str::to_string).or(left_out)
        && on
    {
        out.push_str(" · ");
        out.push_str(&au::failed_text(&reason));
    }
    out
}

/// Every installed Library app and its switch (M45, R1): Flatpaks,
/// `.deb`s, AppImages, NixOS apps, recipes (Maya included) and install
/// commands' packages.
pub(crate) fn switchable(page: &AppsPage) -> Vec<(gm_core::auto_update::Switch, String)> {
    use gm_core::auto_update::Switch;
    let apps = page.apps.borrow();
    let mut out: Vec<(Switch, String)> = Vec::new();
    for d in &apps.debs {
        out.push((Switch::Deb, d.id.clone()));
    }
    for a in &apps.appimages {
        out.push((Switch::AppImage, a.id.clone()));
    }
    for r in &apps.recipes {
        let kind = if r.id == gm_core::auto_update::MAYA {
            Switch::Maya
        } else {
            Switch::Recipe
        };
        out.push((kind, r.id.clone()));
    }
    for f in page.flatpaks.borrow().iter() {
        out.push((Switch::Flatpak, f.id.clone()));
    }
    for n in &apps.nixpkgs {
        out.push((Switch::Nix, n.attr.clone()));
    }
    for t in &apps.translated {
        out.push((Switch::Translated, t.id.clone()));
    }
    out
}

/// Sets one app's switch, saves `auto-update.json` and applies the pin or
/// unpin (gimbald for system apps, Flatpak's mask for Flatpaks).
pub(crate) fn set_auto(
    page: &Rc<AppsPage>,
    kind: gm_core::auto_update::Switch,
    id: &str,
    on: bool,
) {
    if page.auto.borrow().is_on(kind, id) == on {
        return;
    }
    {
        let mut auto = page.auto.borrow_mut();
        auto.set(id, on);
        let path = page.source.auto_update_path();
        if let Err(e) = gm_system::auto_update::write_whole(&path, &auto.to_json()) {
            set_note(page, &e, true);
        }
    }
    page.pin_errors.borrow_mut().remove(id);
    crate::pinned_ui::set_pin_side_effect(page, kind, id, !on);
    let p = page.clone();
    glib::idle_add_local_once(move || draw(&p));
}

/// The switch at the end of an app's Library row (Kyle, Dec 12: visible
/// straight away, next to each app). Saved at once; the rows follow.
pub(crate) fn auto_toggle(
    page: &Rc<AppsPage>,
    kind: gm_core::auto_update::Switch,
    id: &str,
    name: &str,
) -> gtk::Switch {
    let words = format!("Update {name} automatically");
    let switch = gtk::Switch::builder()
        .active(page.auto.borrow().is_on(kind, id))
        .sensitive(!crate::pinned_ui::is_in_flight(page, id))
        .valign(gtk::Align::Center)
        .tooltip_text(&words)
        .build();
    switch.update_property(&[gtk::accessible::Property::Label(&words)]);
    switch.set_widget_name(&format!("auto-update-{id}"));
    let (p, id) = (page.clone(), id.to_string());
    switch.connect_active_notify(move |s| {
        let on = s.is_active();
        set_auto(&p, kind, &id, on);
    });
    switch
}

/// "Update apps automatically": on when every app's switch is on; turning
/// it on or off sets them all.
fn draw_auto_all(page: &AppsPage) {
    let things = switchable(page);
    let all_on = {
        let auto = page.auto.borrow();
        !things.is_empty() && things.iter().all(|(k, id)| auto.is_on(*k, id))
    };
    page.auto_drawing.set(true);
    page.auto_all.set_active(all_on);
    page.auto_drawing.set(false);
    page.auto_all_list.set_visible(!things.is_empty());
}

fn set_all_auto(page: &Rc<AppsPage>, on: bool) {
    if page.auto_drawing.get() {
        return;
    }
    let things = switchable(page);
    {
        let mut auto = page.auto.borrow_mut();
        for (_, id) in &things {
            auto.set(id, on);
        }
        let path = page.source.auto_update_path();
        if let Err(e) = gm_system::auto_update::write_whole(&path, &auto.to_json()) {
            set_note(page, &e, true);
        }
    }
    // R8: turning it off pins every Library app; on unpins them.
    let mut system: Vec<(String, bool)> = Vec::new();
    for (kind, id) in &things {
        match kind {
            gm_core::auto_update::Switch::Flatpak => {
                crate::pinned_ui::set_pin_side_effect(page, *kind, id, !on);
            }
            _ => system.push((id.clone(), !on)),
        }
    }
    crate::pinned_ui::set_system_pins(page, &system);
    let p = page.clone();
    glib::idle_add_local_once(move || draw(&p));
}

/// R8: turning "Update apps automatically" off pins every Library app;
/// ask once before doing that.
fn confirm_all_off(page: &Rc<AppsPage>) {
    let dialog = adw::AlertDialog::builder()
        .heading("Turn off automatic updates for every app?")
        .body("Every Library app will be pinned at its current version. It won't get updates, including security fixes, until you update it yourself.")
        .default_response("cancel")
        .close_response("cancel")
        .build();
    dialog.set_widget_name("auto-update-all-confirm");
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("off", "Turn off and pin all");
    dialog.set_response_appearance("off", adw::ResponseAppearance::Destructive);
    let p = page.clone();
    let d = dialog.clone();
    dialog.connect_response(None, move |_, response| {
        p.auto_confirm.replace(None);
        if response == "off" {
            set_all_auto(&p, false);
        } else {
            draw_auto_all(&p);
            let p2 = p.clone();
            glib::idle_add_local_once(move || draw(&p2));
        }
        let _ = &d;
    });
    page.auto_confirm.replace(Some(dialog.clone()));
    present(page, &dialog);
}

/// Every app update waiting, as jobs: "Update all" runs them in turn (all
/// the Flatpaks are one job, as Flatpak does them together).
fn update_jobs(page: &AppsPage) -> Vec<Job> {
    use gm_core::auto_update::Switch;
    let apps = page.apps.borrow().clone();
    let auto = page.auto.borrow().clone();
    let mut jobs = Vec::new();
    for a in &apps.appimages {
        if !auto.is_on(Switch::AppImage, &a.id) {
            continue;
        }
        let available = page
            .updates
            .borrow()
            .get(&a.id)
            .and_then(|c| c.available.clone());
        if let Some(available) = available {
            jobs.push(Job::UpdateAppImage {
                id: a.id.clone(),
                name: a.name.clone(),
                available,
            });
        }
    }
    for d in &apps.debs {
        if !auto.is_on(Switch::Deb, &d.id) {
            continue;
        }
        if let Some(a) = deb_available(page, d) {
            let name = if d.summary.is_empty() {
                &d.id
            } else {
                &d.summary
            };
            jobs.push(update_deb_job(page, &d.id, name, a));
        }
    }
    if let Some(job) = maya_waiting(page) {
        jobs.push(job);
    }
    let flatpaks = crate::flatpak_ui::pending_updates(page);
    match flatpaks.as_slice() {
        [] => {}
        [one] => {
            let installed = page
                .flatpaks
                .borrow()
                .iter()
                .find(|f| f.id == one.id)
                .cloned();
            let name = installed
                .as_ref()
                .map(|f| f.name.clone())
                .unwrap_or_else(|| one.id.clone());
            jobs.push(Job::UpdateFlatpak {
                app: installed,
                name,
                version: one.version.clone(),
                pinned: false,
            });
        }
        _ => jobs.push(Job::UpdateFlatpak {
            app: None,
            name: "your Flatpaks".into(),
            version: String::new(),
            pinned: false,
        }),
    }
    jobs
}

/// How many apps have an update waiting.
fn apps_waiting(page: &AppsPage) -> usize {
    waiting_things(page).len()
}

/// The Library tab's badge (S4): apps waiting, and Gimbal OS.
pub(crate) fn draw_badge(page: &AppsPage) {
    let n = apps_waiting(page) as u32 + crate::library_page::waiting(page);
    if let Some(tab) = page.library_tab.borrow().as_ref() {
        tab.set_badge_number(n);
        tab.set_needs_attention(n > 0);
    }
}

/// "Update all" (S4): every app update, one after another, stopping at
/// the first that fails (its dialog stays open with the log).
fn update_all(page: &Rc<AppsPage>) {
    let mut jobs = update_jobs(page);
    if jobs.len() == 1 {
        // One job (all the Flatpaks together): its own toast says it.
        return run(page, jobs.remove(0));
    }
    update_next(page, jobs);
}

fn update_next(page: &Rc<AppsPage>, mut jobs: Vec<Job>) {
    if jobs.is_empty() {
        return;
    }
    let job = jobs.remove(0);
    run_then(
        page,
        job,
        Some(Box::new(move |p, ok| {
            if !ok {
                return;
            }
            if jobs.is_empty() {
                confirm(p, "Your apps are updated.");
            } else {
                update_next(p, jobs);
            }
        })),
    );
}

/// "NixOS and Flatpak", in D13's order.
fn kinds_line(things: &[gm_core::search::Thing]) -> String {
    use gm_core::search::Thing;
    let mut names: Vec<(u8, &str)> = Vec::new();
    for t in things {
        let name = match t {
            Thing::Nix(_) | Thing::Recipe(_) => (0, "NixOS"),
            Thing::Deb(_) => (1, ".deb"),
            Thing::AppImage(_) => (2, "AppImage"),
            Thing::Tar(_) => (2, "Tar archive"),
            Thing::Flatpak(_) => (3, "Flatpak"),
            Thing::Translated(_) => (4, "install command"),
            Thing::Flake(_) => (0, "its project's own recipe"),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.sort();
    let names: Vec<&str> = names.into_iter().map(|(_, n)| n).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// One installed app (G12): its kind's own row when it's installed one way,
/// else one row naming the kinds. Either opens the app's page.
fn installed_row(
    page: &Rc<AppsPage>,
    apps: &Apps,
    flatpaks: &[gm_core::flatpak::Installed],
    item: &gm_core::search::InstalledApp,
) -> adw::ActionRow {
    use gm_core::search::Thing;
    let row = match item.things.as_slice() {
        [Thing::Deb(id)] => apps.deb(id).map(|d| deb_row(page, d)),
        [Thing::Nix(attr)] => apps.nix(attr).map(|n| nix_row(page, n)),
        [Thing::Recipe(id)] => apps.recipe(id).map(|r| recipe_row(page, r)),
        [Thing::Translated(id)] => apps.translated(id).map(|t| translated_row(page, t)),
        [Thing::AppImage(id)] => apps.appimage(id).map(|a| appimage_row(page, a)),
        [Thing::Tar(id)] => apps.tar(id).map(|t| crate::tar_ui::tar_row(page, t)),
        [Thing::Flatpak(id)] => flatpaks
            .iter()
            .find(|f| f.id == *id)
            .map(|f| crate::flatpak_ui::row(page, f)),
        _ => None,
    };
    let row = row.unwrap_or_else(|| {
        let row = adw::ActionRow::builder()
            .title(&item.app.name)
            .subtitle(kinds_line(&item.things))
            .use_markup(false)
            .build();
        row.add_prefix(&crate::flatpak_ui::icon(page, item.app.flatpak.as_ref()));
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        // Installed more than one way: the switch when only one of them
        // updates on its own.
        let switches: Vec<(gm_core::auto_update::Switch, String)> = item
            .things
            .iter()
            .filter_map(|t| {
                let (kind, id) = match t {
                    Thing::Deb(id) => (gm_core::page::Kind::Deb, id),
                    Thing::AppImage(id) => (gm_core::page::Kind::AppImage, id),
                    Thing::Tar(id) => (gm_core::page::Kind::Tar, id),
                    Thing::Flatpak(id) => (gm_core::page::Kind::Flatpak, id),
                    Thing::Recipe(id) => (gm_core::page::Kind::Recipe, id),
                    Thing::Nix(id) => (gm_core::page::Kind::Nix, id),
                    Thing::Translated(id) => (gm_core::page::Kind::Translated, id),
                    Thing::Flake(id) => (gm_core::page::Kind::Flake, id),
                };
                gm_core::auto_update::switch_for(kind, id).map(|s| (s, id.clone()))
            })
            .collect();
        if let [(kind, id)] = switches.as_slice() {
            row.add_suffix(&auto_toggle(page, *kind, id, &item.app.name));
        }
        row
    });
    // M51 F1: a room that isn't simply on.
    for id in item.things.iter().filter_map(crate::room_ui::room_of) {
        crate::room_ui::add_mark(page, &row, id, &item.app.name);
    }
    row.set_activatable(true);
    let p = page.clone();
    let app = item.app.clone();
    row.connect_activated(move |_| crate::app_page::open_in(&p, app.clone(), &p.library_nav));
    row
}

/// "Anthropic PBC <support@anthropic.com>" -> "Anthropic PBC".
pub fn publisher(maintainer: &str) -> String {
    gm_core::apps::publisher(maintainer)
}

pub(crate) fn remove_button(page: &Rc<AppsPage>, id: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .label("Remove")
        .valign(gtk::Align::Center)
        .build();
    button.set_widget_name(&format!("remove-{id}"));
    let p = page.clone();
    let id = id.to_string();
    let label = label.to_string();
    button.connect_clicked(move |_| confirm_remove(&p, &id, &label));
    button
}

fn deb_row(page: &Rc<AppsPage>, d: &DebApp) -> adw::ActionRow {
    use gm_core::auto_update::Switch;
    let title = if d.summary.is_empty() {
        &d.id
    } else {
        &d.summary
    };
    let mode = match d.mode {
        gm_core::apps::Mode::Patch => "",
        gm_core::apps::Mode::Fhs => " · compatibility mode",
    };
    let available = deb_available(page, d);
    let pinned = crate::pinned_ui::is_pinned(page, Switch::Deb, &d.id);
    let mut subtitle = format!(
        "{} · from {} · .deb{mode}",
        d.version,
        publisher(&d.maintainer)
    );
    // Installed and updated through the apt bridge (M30): Gimbal's Update
    // stays as a fallback.
    if let Some(by) = &d.updated_by {
        let name = page
            .source
            .index()
            .apt_bridge
            .get(by)
            .map(|b| b.name.clone())
            .unwrap_or_else(|| by.clone());
        subtitle.push_str(&format!(" · Updated by {name}"));
    } else if !pinned && let Some(c) = page.deb_checks.borrow().get(&d.id) {
        // M54 C: never quietly up to date.
        if c.source.is_empty() {
            subtitle.push_str(" · Can't be checked for updates");
        } else if c.error.is_some() {
            subtitle.push_str(" · Couldn't check for updates");
        }
    }
    if let Some(a) = &available
        && !pinned
    {
        subtitle.push_str(&format!(" · Update available: version {}", a.version));
    }
    subtitle.push_str(&auto_suffix(
        page,
        Switch::Deb,
        &d.id,
        available.as_ref().map(|a| a.version.as_str()),
    ));
    subtitle.push_str(&crate::pinned_ui::suffix(
        page,
        Switch::Deb,
        &d.id,
        &d.version,
    ));
    subtitle.push_str(&crate::pinned_ui::result_suffix(page, Switch::Deb, &d.id));
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    row.add_prefix(&crate::app_icons::image(
        &page.icons.borrow(),
        &[&d.id],
        title,
        "package-x-generic-symbolic",
    ));
    if let Some(a) = available
        && !pinned
    {
        let button = gtk::Button::builder()
            .label("Update")
            .valign(gtk::Align::Center)
            .build();
        button.add_css_class("suggested-action");
        button.set_widget_name(&format!("update-{}", d.id));
        let p = page.clone();
        let job = update_deb_job(page, &d.id, title, a);
        button.connect_clicked(move |_| run(&p, job.clone()));
        row.add_suffix(&button);
    }
    row.add_suffix(&remove_button(page, &d.id, title));
    row.add_suffix(&auto_toggle(page, Switch::Deb, &d.id, title));
    row
}

/// The job that updates an imported `.deb` (P5d), with the weekly run's
/// download when it has one.
pub(crate) fn update_deb_job(
    page: &AppsPage,
    id: &str,
    name: &str,
    available: gm_core::appimage_update::Available,
) -> Job {
    let downloaded = page
        .deb_checks
        .borrow()
        .get(id)
        .and_then(|c| c.downloaded.clone())
        .filter(|p| p.is_file());
    let installed = page
        .apps
        .borrow()
        .deb(id)
        .map(|d| d.version.clone())
        .unwrap_or_default();
    Job::UpdateDeb {
        id: id.to_string(),
        name: name.to_string(),
        installed,
        available,
        downloaded,
    }
}

fn nix_row(page: &Rc<AppsPage>, n: &NixApp) -> adw::ActionRow {
    use gm_core::auto_update::Switch;
    let mut subtitle = String::from("NixOS version");
    // M41: its track when it isn't the person's default, or its hold.
    subtitle.push_str(&crate::versions_ui::row_note(page, &n.attr, n.channel));
    subtitle.push_str(&crate::pinned_ui::suffix(
        page,
        Switch::Nix,
        &n.attr,
        &n.version,
    ));
    subtitle.push_str(&crate::pinned_ui::result_suffix(page, Switch::Nix, &n.attr));
    let row = adw::ActionRow::builder()
        .title(&n.name)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    row.add_prefix(&crate::app_icons::image(
        &page.icons.borrow(),
        &[&n.attr],
        &n.name,
        "system-software-install-symbolic",
    ));
    row.add_suffix(&remove_button(page, &n.attr, &n.name));
    if let Some(b) = crate::versions_ui::details_button(page, &n.attr, &n.name) {
        row.add_suffix(&b);
    }
    row.add_suffix(&auto_toggle(page, Switch::Nix, &n.attr, &n.name));
    row
}

fn recipe_row(page: &Rc<AppsPage>, r: &RecipeApp) -> adw::ActionRow {
    use gm_core::auto_update::Switch;
    let is_maya = r.id == gm_core::auto_update::MAYA;
    let switch_kind = if is_maya {
        Switch::Maya
    } else {
        Switch::Recipe
    };
    let mut subtitle = format!("Gimbal recipe · set up for {}", r.users.join(", "));
    // Project Maya follows its own releases (HANDOFF-20): its update shows
    // here, "1.2.11 → 1.2.14", with Update.
    let maya = (r.id == gm_core::maya_setup::RECIPE)
        .then(|| maya_waiting(page))
        .flatten();
    if let Some(line) = maya.as_ref().and_then(|_| {
        page.maya
            .borrow()
            .as_ref()
            .and_then(gm_core::maya_update::row_subtitle)
    }) {
        subtitle = line;
    }
    // Maya updates on its own, with the switch (M40).
    if is_maya && page.source.maya_program().is_some() {
        let waiting = maya.as_ref().map(|_| "");
        subtitle.push_str(&auto_suffix(page, Switch::Maya, &r.id, waiting));
    }
    if crate::versions_ui::offers(page, &r.id, true) {
        subtitle.push_str(&crate::versions_ui::row_note(page, &r.id, r.channel));
    }
    let known = page.maya.borrow().as_ref().and_then(|s| {
        s.installed
            .as_deref()
            .map(gm_core::maya_update::plain)
            .map(str::to_string)
    });
    subtitle.push_str(&crate::pinned_ui::suffix(
        page,
        switch_kind,
        &r.id,
        known.as_deref().unwrap_or(""),
    ));
    subtitle.push_str(&crate::pinned_ui::result_suffix(page, switch_kind, &r.id));
    let row = adw::ActionRow::builder()
        .title(&r.name)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    row.add_prefix(&crate::app_icons::image(
        &page.icons.borrow(),
        &[&r.id],
        &r.name,
        "emblem-system-symbolic",
    ));
    if let Some(job) = maya {
        row.set_widget_name("maya-update");
        let button = gtk::Button::builder()
            .label("Update")
            .valign(gtk::Align::Center)
            .build();
        button.add_css_class("suggested-action");
        button.set_widget_name("update-maya");
        let p = page.clone();
        button.connect_clicked(move |_| run(&p, job.clone()));
        row.add_suffix(&button);
    }
    row.add_suffix(&remove_button(page, &r.id, &r.name));
    if let Some(b) = crate::versions_ui::details_button(page, &r.id, &r.name) {
        row.add_suffix(&b);
    }
    row.add_suffix(&auto_toggle(page, switch_kind, &r.id, &r.name));
    row
}

fn translated_row(page: &Rc<AppsPage>, t: &TranslatedApp) -> adw::ActionRow {
    use gm_core::auto_update::Switch;
    let title = format!("Packages for {}", t.name);
    let mut subtitle = format!("From an install command · {}", t.debs.join(", "));
    subtitle.push_str(&crate::pinned_ui::suffix(
        page,
        Switch::Translated,
        &t.id,
        "",
    ));
    subtitle.push_str(&crate::pinned_ui::result_suffix(
        page,
        Switch::Translated,
        &t.id,
    ));
    let row = adw::ActionRow::builder()
        .title(&title)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    row.add_prefix(&gtk::Image::from_icon_name(
        "system-software-install-symbolic",
    ));
    row.add_suffix(&remove_button(page, &t.id, &title));
    row.add_suffix(&auto_toggle(page, Switch::Translated, &t.id, &title));
    row
}

fn appimage_row(page: &Rc<AppsPage>, a: &AppImageApp) -> adw::ActionRow {
    use gm_core::auto_update::Switch;
    let available = page
        .updates
        .borrow()
        .get(&a.id)
        .and_then(|c| c.available.clone());
    let pinned = crate::pinned_ui::is_pinned(page, Switch::AppImage, &a.id);
    let mut subtitle = format!("AppImage · version {} · from {}", a.version, a.publisher);
    if let Some(new) = &available
        && !pinned
    {
        subtitle.push_str(&format!(" · Update available: version {}", new.version));
    }
    subtitle.push_str(&auto_suffix(
        page,
        Switch::AppImage,
        &a.id,
        available.as_ref().map(|n| n.version.as_str()),
    ));
    subtitle.push_str(&crate::pinned_ui::suffix(
        page,
        Switch::AppImage,
        &a.id,
        &a.version,
    ));
    subtitle.push_str(&crate::pinned_ui::result_suffix(
        page,
        Switch::AppImage,
        &a.id,
    ));
    let row = adw::ActionRow::builder()
        .title(&a.name)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    row.add_prefix(&crate::app_icons::image(
        &page.icons.borrow(),
        &[&a.id],
        &a.name,
        "application-x-executable-symbolic",
    ));
    if let Some(new) = available
        && !pinned
    {
        let button = gtk::Button::builder()
            .label("Update")
            .valign(gtk::Align::Center)
            .build();
        button.add_css_class("suggested-action");
        button.set_widget_name(&format!("update-{}", a.id));
        let p = page.clone();
        let (id, name) = (a.id.clone(), a.name.clone());
        button.connect_clicked(move |_| {
            run(
                &p,
                Job::UpdateAppImage {
                    id: id.clone(),
                    name: name.clone(),
                    available: new.clone(),
                },
            )
        });
        row.add_suffix(&button);
    }
    row.add_suffix(&remove_button(page, &a.id, &a.name));
    row.add_suffix(&auto_toggle(page, Switch::AppImage, &a.id, &a.name));
    row
}

/// Which file chooser.
#[derive(Clone, Copy)]
enum Kind {
    Deb,
    AppImage,
    Tar,
}

fn choose_file(page: &Rc<AppsPage>, button: &gtk::Button, kind: Kind) {
    let filter = gtk::FileFilter::new();
    let title = match kind {
        Kind::Deb => {
            filter.set_name(Some(".deb packages"));
            filter.add_pattern("*.deb");
            filter.add_mime_type("application/vnd.debian.binary-package");
            "Choose a .deb package"
        }
        Kind::AppImage => {
            filter.set_name(Some("AppImages"));
            filter.add_pattern("*.AppImage");
            filter.add_pattern("*.appimage");
            filter.add_mime_type("application/vnd.appimage");
            filter.add_mime_type("application/x-iso9660-appimage");
            "Choose an AppImage"
        }
        Kind::Tar => {
            filter.set_name(Some("Tar archives"));
            for pat in [
                "*.tar.gz",
                "*.tgz",
                "*.tar.xz",
                "*.txz",
                "*.tar.bz2",
                "*.tbz2",
                "*.tbz",
                "*.tar.zst",
                "*.tzst",
                "*.tar",
            ] {
                filter.add_pattern(pat);
            }
            "Choose a tar archive"
        }
    };
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let chooser = gtk::FileDialog::builder()
        .title(title)
        .filters(&filters)
        .build();
    let parent = button.root().and_downcast::<gtk::Window>();
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Ok(file) = chooser.open_future(parent.as_ref()).await
            && let Some(path) = file.path()
        {
            open_file(&p, &path);
        }
    });
}

/// Opens a file for its preview, by what it is rather than its name: an
/// AppImage or a `.deb`. The double-click entry point (P4, B8).
pub fn open_file(page: &Rc<AppsPage>, path: &Path) {
    if gm_system::is_appimage(path) {
        open_appimage(page, path);
    } else if gm_system::is_tar(path) {
        crate::tar_ui::open_tar(page, path);
    } else if let Some(text) = crate::flatpak_ui::flatpakref_text(path) {
        crate::flatpak_ui::open_flatpakref(page, &text);
    } else {
        open_deb(page, path);
    }
}

/// Reads an AppImage (off the main thread) and shows its preview.
pub fn open_appimage(page: &Rc<AppsPage>, path: &Path) {
    set_note(page, "", false);
    let p = page.clone();
    let path = path.to_path_buf();
    glib::spawn_future_local(async move {
        let (file, opened) = (path.clone(), p.source.opened());
        let result = gio::spawn_blocking(move || {
            let file = Opened::copy(&opened, &file)?;
            gm_system::inspect_appimage(&file, "unsquashfs").map(|preview| (file, preview))
        })
        .await
        .unwrap_or_else(|_| Err("Reading the AppImage failed.".into()));
        match result {
            Ok((file, preview)) => show_appimage_preview(&p, path, file, preview),
            Err(e) => set_note(&p, &e, true),
        }
    });
}

/// Reads a `.deb` (off the main thread) and shows the preview. Also the
/// double-click entry point (P4).
pub fn open_deb(page: &Rc<AppsPage>, path: &Path) {
    set_note(page, "", false);
    let p = page.clone();
    let path = path.to_path_buf();
    glib::spawn_future_local(async move {
        let opened = p.source.opened();
        let result = gio::spawn_blocking(move || {
            let file = Opened::copy(&opened, &path)?;
            gm_system::inspect_deb(&file, "dpkg-deb").map(|preview| (file, preview))
        })
        .await
        .unwrap_or_else(|_| Err("Reading the package failed.".into()));
        match result {
            Ok((file, preview)) => show_preview(&p, file, preview),
            Err(e) => set_note(&p, &e, true),
        }
    });
}

fn human_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else if mb >= 1.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{} KB", bytes.div_ceil(1000))
    }
}

pub(crate) fn detail_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(value)
        .use_markup(false)
        .build();
    row.add_css_class("property");
    row
}

pub(crate) fn small(text: &str, css: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .xalign(0.0)
        .build();
    label.add_css_class(css);
    label.add_css_class("caption");
    label
}

/// The preview: what the package is, the trust note, and, when nixpkgs has
/// the same app, the choice between the NixOS version and the `.deb`.
fn show_preview(page: &Rc<AppsPage>, file: Opened, preview: Preview) {
    let c = &preview.control;
    let index = page.source.index();
    let nix = index.for_deb(&c.package).cloned();
    // P5f: a recipe that provides this package (F2), and a file that only
    // adds an apt source (F1).
    let recipe = index
        .recipe_for_deb(&c.package)
        .map(|(id, r)| (id.to_string(), r.clone()));
    let apt_only = gm_core::deb::only_apt_source(&preview.files);
    let title = if c.summary.is_empty() {
        c.package.clone()
    } else {
        c.summary.clone()
    };
    let heading = match (&nix, &recipe, apt_only) {
        (Some(n), _, _) => format!("“{}” is also available from NixOS", n.name),
        (None, Some((_, r)), true) => format!("Set up “{}” instead?", r.name),
        (None, Some((_, r)), false) => format!("“{}” needs setup a .deb can't do", r.name),
        (None, None, true) => "This file has no app in it".to_string(),
        (None, None, false) => format!("Install “{title}”?"),
    };
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .default_response("install")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);

    if apt_only {
        content.append(&small(
            &format!(
                "This file doesn't contain an app: it only adds {}'s download source to Ubuntu, which Gimbal OS doesn't use.",
                publisher(&c.maintainer)
            ),
            "warning",
        ));
    }

    // With a NixOS match the choices already name the versions and the
    // publisher; the details keep only what they don't.
    let details = gtk::ListBox::new();
    details.add_css_class("boxed-list");
    details.set_selection_mode(gtk::SelectionMode::None);
    details.append(&detail_row("App", &title));
    if nix.is_none() {
        details.append(&detail_row("Version", &c.version));
        details.append(&detail_row("Publisher", &publisher(&c.maintainer)));
    }
    details.append(&detail_row(".deb size", &human_size(preview.size)));
    content.append(&details);

    // The choices, in Kyle's order (P5f, F2): the NixOS version, then the
    // recipe, then the .deb; the first is chosen.
    let (mut use_nix, mut use_recipe, mut use_deb, mut comparison) = (None, None, None, None);
    if nix.is_some() || recipe.is_some() {
        let choice = gtk::ListBox::new();
        choice.add_css_class("boxed-list");
        choice.set_selection_mode(gtk::SelectionMode::None);
        let mut first: Option<gtk::CheckButton> = None;
        let mut add = |title: String, subtitle: String| {
            let check = gtk::CheckButton::new();
            match &first {
                Some(f) => check.set_group(Some(f)),
                None => {
                    check.set_active(true);
                    first = Some(check.clone());
                }
            }
            let row = adw::ActionRow::builder()
                .title(title)
                .subtitle(subtitle)
                .subtitle_lines(0)
                .use_markup(false)
                .activatable_widget(&check)
                .build();
            row.add_prefix(&check);
            choice.append(&row);
            check
        };
        if let Some(n) = &nix {
            use_nix = Some(add(
                format!("NixOS version — {} · Recommended", n.version),
                "Comes from NixOS, uses the system's own libraries, and is packaged and tested by NixOS. Usually the better choice.".into(),
            ));
        }
        if let Some((_, r)) = &recipe {
            let recommended = if nix.is_none() { " · Recommended" } else { "" };
            let mut subtitle = r.summary.clone();
            if !r.changes.is_empty() {
                // Only each change's first letter: names keep theirs
                // ("Install the Proton VPN app", seen in the build VM).
                let changes: Vec<String> = r
                    .changes
                    .iter()
                    .map(|c| {
                        let mut chars = c.chars();
                        chars
                            .next()
                            .map(|f| f.to_lowercase().chain(chars).collect())
                            .unwrap_or_default()
                    })
                    .collect();
                subtitle.push_str(&format!(" It will: {}.", changes.join("; ")));
            }
            use_recipe = Some(add(
                format!("Set up by Gimbal — {}{recommended}", r.name),
                subtitle,
            ));
        }
        if !apt_only {
            let subtitle = match &recipe {
                Some((_, r)) if !r.deb_note.is_empty() => r.deb_note.clone(),
                _ => "Comes straight from the vendor, so it can be newer. Choose it if you need this exact version or something the NixOS version doesn't have yet. Gimbal Manager can't check this vendor for updates, so it only updates when you install a newer .deb.".into(),
            };
            use_deb = Some(add(
                format!(
                    "This .deb — {}, from {}",
                    c.version,
                    publisher(&c.maintainer)
                ),
                subtitle,
            ));
        }
        content.append(&choice);
        if let Some(n) = &nix {
            let line = small(
                nixindex::comparison_line(&c.version, &n.version),
                "dim-label",
            );
            content.append(&line);
            comparison = Some(line);
        }
    }

    // M50: the screener's check of the .deb itself, at the top.
    let screen_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let checks_deb = !apt_only && preview.problem.is_none();
    if checks_deb {
        screen_box.append(&crate::screen_ui::checking_row(
            if crate::screen_ui::trying(page) {
                "Gimbal builds it as you, then runs it for a minute on a hidden screen to see what it connects to."
            } else {
                "Gimbal reads its setup scripts and files."
            },
        ));
        content.prepend(&screen_box);
    }
    if !apt_only {
        let trust = small(
            "The .deb doesn't come from Gimbal OS. It will run with your account's access to your files, so only install apps from publishers you trust.",
            "warning",
        );
        content.append(&trust);
    }
    if !preview.scripts.is_empty() && !apt_only {
        content.append(&small(
            &format!(
                "This package has setup scripts ({}). Gimbal doesn't run them; most apps work without them.",
                preview.scripts.join(", ")
            ),
            "dim-label",
        ));
    }
    if let Some(problem) = &preview.problem {
        content.append(&small(problem, "error"));
    }
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    // Nothing to install and nothing known instead: look for the app.
    let search_only = apt_only && nix.is_none() && recipe.is_none();
    if search_only {
        dialog.add_response("search", "Search the Store");
        dialog.set_default_response(Some("search"));
        dialog.set_response_appearance("search", adw::ResponseAppearance::Suggested);
    } else {
        dialog.add_response(
            "install",
            if use_recipe.as_ref().is_some_and(|b| b.is_active()) {
                "Set up"
            } else {
                "Install"
            },
        );
        dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    }
    let form = Rc::new(PreviewForm {
        dialog: dialog.clone(),
        preview,
        file: RefCell::new(Some(file.clone())),
        nix,
        use_nix,
        use_deb,
        comparison,
        recipe,
        use_recipe,
        apt_only,
        screen_box,
        screen: RefCell::new(None),
        screen_cancel: gio::Cancellable::new(),
    });
    // A .deb that can't be installed may still have a NixOS version or a
    // recipe; an apt-source file installs only through them. The .deb
    // itself waits for its check (M50).
    let can_install = |f: &PreviewForm| {
        let other = f.use_nix.as_ref().is_some_and(|b| b.is_active())
            || f.use_recipe.as_ref().is_some_and(|b| b.is_active());
        other || (f.preview.problem.is_none() && !f.apt_only && f.screen.borrow().is_some())
    };
    if !search_only {
        dialog.set_response_enabled("install", can_install(&form));
    }
    for b in [&form.use_nix, &form.use_recipe, &form.use_deb]
        .into_iter()
        .flatten()
    {
        let f = Rc::downgrade(&form);
        b.connect_toggled(move |_| {
            if let Some(f) = f.upgrade() {
                f.dialog.set_response_enabled("install", can_install(&f));
                let recipe = f.use_recipe.as_ref().is_some_and(|b| b.is_active());
                f.dialog
                    .set_response_label("install", if recipe { "Set up" } else { "Install" });
            }
        });
    }
    if checks_deb {
        let p = page.clone();
        let f = Rc::downgrade(&form);
        let (path, preview) = (file, form.preview.clone());
        let cancel = form.screen_cancel.clone();
        glib::spawn_future_local(async move {
            let c = &preview.control;
            let from = gm_system::appimage::origin_url(&path);
            let mut input = gm_core::screen::Input::from_deb(
                &c.package,
                from.as_deref(),
                &preview.files,
                &preview.setgid,
                &preview.setuid,
                &preview.script_text,
            );
            input.published = crate::screen_ui::published(from, &path).await;
            let built = if crate::screen_ui::trying(&p) {
                let entry = serde_json::json!({
                    "id": c.package,
                    "version": c.version,
                    "depends": c.depends,
                    "mode": "patch",
                });
                crate::screen_ui::build_for_trial(
                    &p,
                    "deb",
                    &path,
                    &gm_core::deb::store_file_name(c),
                    entry,
                    &cancel,
                )
                .await
            } else {
                Err(String::new())
            };
            if cancel.is_cancelled() {
                return;
            }
            let built = match built {
                Err(e) if e.is_empty() => {
                    let o = crate::screen_ui::judge(
                        &p,
                        input,
                        crate::screen_ui::Tried::Off,
                        None,
                        vec![],
                    )
                    .await;
                    return finish_deb_check(&p, &f, o);
                }
                b => b,
            };
            let o = crate::screen_ui::screen_built(&p, input, built, &c.package).await;
            finish_deb_check(&p, &f, o);
        });
    }
    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.preview.replace(None);
        f.screen_cancel.cancel();
        let file = f.file.take();
        if response == "search" {
            search_store(&p, &store_words(&f.preview.control));
            return;
        }
        if response != "install" {
            return;
        }
        let nix_chosen = f.use_nix.as_ref().is_some_and(|b| b.is_active());
        let recipe_chosen = f.use_recipe.as_ref().is_some_and(|b| b.is_active());
        match (&f.nix, &f.recipe) {
            (Some(n), _) if nix_chosen => run(
                &p,
                Job::Nix {
                    attr: n.attr.clone(),
                    name: n.name.clone(),
                    version: n.version.clone(),
                    instead_of: f.preview.control.package.clone(),
                    channel: crate::versions_ui::default_channel(&p),
                },
            ),
            (_, Some((id, r))) if recipe_chosen => run(
                &p,
                Job::Recipe {
                    id: id.clone(),
                    name: r.name.clone(),
                    instead_of: f.preview.control.package.clone(),
                    channel: crate::versions_ui::default_channel(&p),
                },
            ),
            _ => {
                let Some(file) = file else { return };
                // M50 E4, F1: warning signs ask again; the result is kept.
                let screen = f.screen.borrow().clone();
                let screened = screen.as_ref().map(|o| o.screened.clone());
                let (p2, f2) = (p.clone(), f.clone());
                crate::screen_ui::confirm_install(
                    &p,
                    screened.as_ref(),
                    &f.preview.control.package,
                    move || {
                        if let Some(o) = &screen {
                            let c = &f2.preview.control;
                            crate::screen_ui::keep(
                                &p2,
                                gm_core::screen::Kind::Deb,
                                &c.package,
                                o,
                                &c.version,
                            );
                        }
                        run(&p2, Job::Deb(file.clone(), f2.preview.clone()))
                    },
                    || {},
                );
            }
        }
    });
    page.preview.replace(Some(form));
    present(page, &dialog);
}

/// The .deb's check is in (M50): its result at the top, and Install on.
fn finish_deb_check(
    page: &Rc<AppsPage>,
    form: &std::rc::Weak<PreviewForm>,
    o: crate::screen_ui::Outcome,
) {
    let Some(f) = form.upgrade() else {
        return;
    };
    crate::screen_ui::fill(page, &f.screen_box, &o);
    f.screen.replace(Some(o));
    let other = f.use_nix.as_ref().is_some_and(|b| b.is_active())
        || f.use_recipe.as_ref().is_some_and(|b| b.is_active());
    f.dialog.set_response_enabled(
        "install",
        other || (f.preview.problem.is_none() && !f.apt_only),
    );
}

/// What to search the Store for, from an apt-source `.deb` (F1): its
/// summary without the release words ("Proton VPN stable release" ->
/// "Proton VPN"), else its package name.
pub(crate) fn store_words(c: &gm_core::deb::Control) -> String {
    let base = if c.summary.is_empty() {
        &c.package
    } else {
        &c.summary
    };
    let skip = [
        "stable",
        "beta",
        "release",
        "repository",
        "repo",
        "package",
        "apt",
        "source",
        "sources",
        "archive",
        "keyring",
        "for",
        "the",
        "debian",
        "ubuntu",
        "-",
    ];
    let words: Vec<&str> = base
        .split_whitespace()
        .filter(|w| !skip.contains(&w.to_lowercase().as_str()))
        .collect();
    if words.is_empty() {
        c.package.clone()
    } else {
        words.join(" ")
    }
}

/// The Store tab, searching for `text`.
pub(crate) fn search_store(page: &Rc<AppsPage>, text: &str) {
    if let Some(stack) = page
        .nav
        .ancestor(adw::ViewStack::static_type())
        .and_downcast::<adw::ViewStack>()
    {
        stack.set_visible_child_name("store");
    }
    page.nav.pop_to_tag("store");
    page.search.entry.set_text(text);
}

/// The AppImage preview (B6-B8): what it is, the trust note, the NixOS
/// choice when nixpkgs has it, and "Run once" (the default: nothing is
/// installed) or "Add to apps and run".
fn show_appimage_preview(
    page: &Rc<AppsPage>,
    path: PathBuf,
    file: Opened,
    preview: AppImagePreview,
) {
    let m = &preview.meta;
    let index = page.source.index();
    let nix = if preview.problem.is_none() {
        index.for_appimage(&m.id, &m.name).cloned()
    } else {
        None
    };
    let heading = match &nix {
        Some(n) => format!("“{}” is also available from NixOS", n.name),
        None => format!("Run or add “{}”?", m.name),
    };
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .default_response("run")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let details = gtk::ListBox::new();
    details.add_css_class("boxed-list");
    details.set_selection_mode(gtk::SelectionMode::None);
    details.append(&detail_row("App", &m.name));
    if !m.summary.is_empty() {
        details.append(&detail_row("What it is", &m.summary));
    }
    if nix.is_none() {
        details.append(&detail_row("Version", &m.version));
        details.append(&detail_row("Publisher", &m.publisher));
    }
    details.append(&detail_row("AppImage size", &human_size(preview.size)));
    if let Some(url) = &preview.url {
        details.append(&detail_row("Downloaded from", url));
    }
    content.append(&details);

    let mut use_nix = None;
    if let Some(n) = &nix {
        let choice = gtk::ListBox::new();
        choice.add_css_class("boxed-list");
        choice.set_selection_mode(gtk::SelectionMode::None);
        let nix_check = gtk::CheckButton::new();
        let app_check = gtk::CheckButton::new();
        app_check.set_group(Some(&nix_check));
        nix_check.set_active(true);
        let nix_row = adw::ActionRow::builder()
            .title(format!("NixOS version — {} · Recommended", n.version))
            .subtitle("Comes from NixOS, uses the system's own libraries, and is packaged and tested by NixOS. Usually the better choice.")
            .subtitle_lines(0)
            .use_markup(false)
            .activatable_widget(&nix_check)
            .build();
        nix_row.add_prefix(&nix_check);
        let app_row = adw::ActionRow::builder()
            .title(format!("This AppImage — {}, from {}", m.version, m.publisher))
            .subtitle("Comes straight from the publisher, so it can be newer. Choose it if you need this exact version or something the NixOS version doesn't have yet.")
            .subtitle_lines(0)
            .use_markup(false)
            .activatable_widget(&app_check)
            .build();
        app_row.add_prefix(&app_check);
        choice.append(&nix_row);
        choice.append(&app_row);
        content.append(&choice);
        content.append(&small(
            nixindex::appimage_comparison_line(&m.version, &n.version),
            "dim-label",
        ));
        use_nix = Some(nix_check);
    }
    // M50: the screener's check, at the top; Add waits for it.
    let screen_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let checks = preview.problem.is_none();
    if checks {
        screen_box.append(&crate::screen_ui::checking_row(
            if crate::screen_ui::trying(page) {
                "Gimbal builds it as you, then runs it for a minute on a hidden screen to see what it connects to."
            } else {
                "Gimbal checks where it came from."
            },
        ));
        content.prepend(&screen_box);
    }
    content.append(&small(
        "The AppImage doesn't come from Gimbal OS. It runs with your account's access to your files, so only run apps from publishers you trust. Run once starts it without installing anything; Add to apps installs it so it's in your apps and comes back on a new computer.",
        "warning",
    ));
    if let Some(problem) = &preview.problem {
        content.append(&small(problem, "error"));
    }
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("add", "Add to apps and run");
    dialog.add_response("run", "Run once");
    dialog.set_response_appearance("run", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("add", false);
    let form = Rc::new(AppImageForm {
        dialog: dialog.clone(),
        preview,
        path,
        file: RefCell::new(Some(file.clone())),
        nix,
        use_nix,
        screen_box,
        screen: RefCell::new(None),
        screen_cancel: gio::Cancellable::new(),
    });
    if checks {
        let p = page.clone();
        let f = Rc::downgrade(&form);
        let (path, preview) = (file, form.preview.clone());
        let cancel = form.screen_cancel.clone();
        glib::spawn_future_local(async move {
            let m = &preview.meta;
            let mut input = gm_core::screen::Input::from_link(
                gm_core::screen::Kind::AppImage,
                &m.name,
                preview.url.as_deref(),
            );
            input.published = crate::screen_ui::published(preview.url.clone(), &path).await;
            let o = if crate::screen_ui::trying(&p) {
                let entry = serde_json::json!({
                    "id": m.id,
                    "name": m.name,
                    "version": m.version,
                    "publisher": m.publisher,
                    "summary": m.summary,
                });
                let built = crate::screen_ui::build_for_trial(
                    &p,
                    "appimage",
                    &path,
                    &gm_core::appimage::store_file_name(&m.id, &m.version),
                    entry,
                    &cancel,
                )
                .await;
                if cancel.is_cancelled() {
                    return;
                }
                crate::screen_ui::screen_built(&p, input, built, &m.name).await
            } else {
                crate::screen_ui::judge(&p, input, crate::screen_ui::Tried::Off, None, vec![]).await
            };
            if let Some(f) = f.upgrade() {
                crate::screen_ui::fill(&p, &f.screen_box, &o);
                f.screen.replace(Some(o));
                f.dialog
                    .set_response_enabled("add", f.preview.problem.is_none());
            }
        });
    }
    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.appimage_preview.replace(None);
        f.screen_cancel.cancel();
        let file = f.file.take();
        match response {
            "run" => match run_once(&p, &f.path) {
                Ok(()) => set_note(&p, &format!("Starting {}…", f.preview.meta.name), false),
                Err(e) => set_note(&p, &e, true),
            },
            "add" => {
                let nix_chosen = f.use_nix.as_ref().is_some_and(|b| b.is_active());
                match (&f.nix, nix_chosen) {
                    (Some(n), true) => run(
                        &p,
                        Job::Nix {
                            attr: n.attr.clone(),
                            name: n.name.clone(),
                            version: n.version.clone(),
                            instead_of: f.preview.meta.id.clone(),
                            channel: crate::versions_ui::default_channel(&p),
                        },
                    ),
                    _ => {
                        let Some(file) = file else { return };
                        // M50 E4, F1.
                        let screen = f.screen.borrow().clone();
                        let screened = screen.as_ref().map(|o| o.screened.clone());
                        let (p2, f2) = (p.clone(), f.clone());
                        crate::screen_ui::confirm_install(
                            &p,
                            screened.as_ref(),
                            &f.preview.meta.name,
                            move || {
                                if let Some(o) = &screen {
                                    let m = &f2.preview.meta;
                                    crate::screen_ui::keep(
                                        &p2,
                                        gm_core::screen::Kind::AppImage,
                                        &m.id,
                                        o,
                                        &m.version,
                                    );
                                }
                                add_appimage_and_run(&p2, file.clone(), f2.preview.clone())
                            },
                            || {},
                        );
                    }
                }
            }
            _ => {}
        }
    });
    page.appimage_preview.replace(Some(form));
    present(page, &dialog);
}

/// "Run once": the system's `appimage-run`, as the user, nothing installed.
fn run_once(page: &AppsPage, path: &Path) -> Result<(), String> {
    match &page.source {
        Source::System => gm_system::appimage::run_once(path, "appimage-run"),
        Source::Fake(dir) => append_line(&dir.join("ran.log"), &path.to_string_lossy()),
    }
}

pub(crate) fn append_line(file: &Path, line: &str) -> Result<(), String> {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .and_then(|mut f| writeln!(f, "{line}"))
        .map_err(|e| e.to_string())
}

/// "Add to apps and run": install through gimbald, then start the installed
/// app (never the downloaded file). A failed install starts nothing.
fn add_appimage_and_run(page: &Rc<AppsPage>, file: Opened, preview: AppImagePreview) {
    let id = preview.meta.id.clone();
    let name = preview.meta.name.clone();
    let job = Job::AppImage(file, preview);
    run_then(
        page,
        job,
        Some(Box::new(move |p: &Rc<AppsPage>, ok: bool| {
            if !ok {
                return;
            }
            let text = match launch_installed(p, &id) {
                Ok(()) => {
                    format!("{name} is installed and starting. Next time, find it in your apps.")
                }
                Err(_) => format!("{name} is installed. Find it in your apps."),
            };
            set_note(p, &text, false);
            confirm(p, &text);
        })),
    );
}

/// Starts an installed AppImage by its desktop file (the Nix package keeps
/// the AppImage's own name, `<id>.desktop`), else its program.
pub(crate) fn launch_installed(page: &AppsPage, id: &str) -> Result<(), String> {
    match &page.source {
        Source::Fake(dir) => append_line(&dir.join("launched.log"), id),
        Source::System => {
            use gio::prelude::AppInfoExt;
            let wanted = format!("{id}.desktop");
            if let Some(info) = gio::AppInfo::all()
                .into_iter()
                .find(|i| i.id().as_deref() == Some(wanted.as_str()))
            {
                return info
                    .launch(&[], gio::AppLaunchContext::NONE)
                    .map_err(|e| e.to_string());
            }
            let program = format!(
                "/run/current-system/sw/bin/{}",
                gm_core::appimage::program_name(id)
            );
            gio::Subprocess::newv(
                &[std::ffi::OsStr::new(&program)],
                gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
            )
            .map(|child| child.wait_async(gio::Cancellable::NONE, |_| {}))
            .map_err(|e| e.to_string())
        }
    }
}

/// Presents a dialog over the window, once the window is on screen: a
/// double-clicked .deb can start Gimbal Manager, and a dialog presented
/// before its window maps never shows (seen on first launch).
pub(crate) fn present(page: &AppsPage, dialog: &adw::AlertDialog) {
    let Some(window) = page.root.root().and_downcast::<gtk::Window>() else {
        dialog.present(None::<&gtk::Widget>);
        return;
    };
    if window.is_mapped() {
        dialog.present(Some(&window));
        return;
    }
    let d = dialog.clone();
    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let h = handler.clone();
    let id = window.connect_map(move |w| {
        if let Some(id) = h.borrow_mut().take() {
            w.disconnect(id);
        }
        let d = d.clone();
        let w = w.clone();
        // One turn later, so the window has its size.
        glib::idle_add_local_once(move || d.present(Some(&w)));
    });
    handler.replace(Some(id));
}

pub(crate) fn confirm_remove(page: &Rc<AppsPage>, id: &str, label: &str) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Remove “{label}”?"))
        .body("It's taken out of the system at the next rebuild, which starts now. Your own files and settings for it stay.")
        .default_response("cancel")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("remove", "Remove");
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let p = page.clone();
    let id = id.to_string();
    dialog.connect_response(None, move |_, response| {
        if response == "remove" {
            run(&p, Job::Remove(id.clone()));
        }
    });
    present(page, &dialog);
}

/// A password that never shows in a debug print or a log (M3 DR9).
#[derive(Clone, Default)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "(none)"
        } else {
            "(hidden)"
        })
    }
}

/// A change for gimbald.
#[derive(Debug, Clone)]
pub enum Job {
    Deb(Opened, Preview),
    /// An AppImage (P5a), with where the browser saved it from.
    AppImage(Opened, AppImagePreview),
    /// A newer version of an installed AppImage (P5a part 2): downloaded
    /// as the user, then installed like a new file.
    UpdateAppImage {
        id: String,
        name: String,
        available: gm_core::appimage_update::Available,
    },
    Nix {
        attr: String,
        name: String,
        version: String,
        instead_of: String,
        /// M41: most up to date or stable.
        channel: gm_core::apps::Channel,
    },
    /// A verified recipe (P6c1), for the calling account.
    Recipe {
        id: String,
        name: String,
        instead_of: String,
        /// M41: for recipes with a package, when first set up.
        channel: gm_core::apps::Channel,
    },
    /// M41: installed apps' versions; `apply` rebuilds now, otherwise the
    /// next Gimbal OS update installs them (the Library's card). `name`
    /// says what for the progress.
    SetChannels {
        apps: Vec<(String, gm_core::apps::Channel)>,
        apply: bool,
        name: String,
    },
    /// An install command's translated packages: Debian names (P6c2) and
    /// the assistant's checked nixpkgs picks (P6c3).
    Translated(TranslatedApp),
    /// M49: an app from a project's own flake, built as the user first; or
    /// a newer commit of one (the same id).
    Flake(gm_core::apps::FlakeApp),
    Tar {
        path: Opened,
        url: String,
        name: String,
        version: String,
        id: String,
        publisher: String,
        summary: String,
        size: u64,
        format: String,
        program: String,
        add_menu: bool,
        fields: String,
        /// The file Gimbal downloaded for an update, deleted after.
        downloaded: Option<PathBuf>,
    },
    Remove(String),
    /// A Flatpak from Flathub, through Flatpak itself (P5b, F7).
    InstallFlatpak {
        id: String,
        name: String,
        branch: String,
    },
    /// One Flatpak, or all of them (`app: None`), F6. `pinned` (M45):
    /// unmask, update, mask again (R4).
    UpdateFlatpak {
        app: Option<gm_core::flatpak::Installed>,
        name: String,
        version: String,
        pinned: bool,
    },
    /// M45 (R4/B5): a pinned NixOS app, recipe or install command to a
    /// newer package set, still pinned.
    UpdatePinned {
        id: String,
        name: String,
        rev: String,
        nar_hash: String,
        version: String,
    },
    /// F5: keeps the app's files unless `delete_data`.
    RemoveFlatpak {
        app: gm_core::flatpak::Installed,
        name: String,
        delete_data: bool,
    },
    /// A newer version of an imported `.deb` (P5d): downloaded as the user
    /// (or the weekly run's download), checked, then installed like a new
    /// file. The download is deleted after, never trashed.
    UpdateDeb {
        id: String,
        name: String,
        installed: String,
        available: gm_core::appimage_update::Available,
        downloaded: Option<PathBuf>,
    },
    /// Project Maya to its latest release (HANDOFF-20): `gimbal-maya
    /// update` as the person. A running Maya updates itself after the
    /// answer it's writing; it's never stopped for it.
    UpdateMaya {
        from: String,
        to: String,
        running: bool,
    },
    /// An imported `.deb` to compatibility mode, or back to normal mode
    /// (P5f, F4).
    SetDebMode {
        id: String,
        name: String,
        fhs: bool,
    },
    /// Gimbal OS to the newest commit of the branch it follows (P5e, S1),
    /// keeping the running kernel when asked (S3). `mark` (M55 KG3): the
    /// system to mark as known good first, and the mark that gives way.
    SystemUpdate {
        keep_kernel: bool,
        mark: Option<(u32, Option<u32>)>,
    },
    /// A rebuild with no data change, for hand edits (S4's "Advanced").
    Apply,
    /// Settings → History (H1): back to an earlier system generation;
    /// `date` is how the page names it.
    GoBack {
        generation: u32,
        date: String,
    },
    /// Settings → History (M55): a system marked as known good, or its mark
    /// removed; `instead` is the mark that gives way to a fourth.
    KnownGood {
        generation: u32,
        date: String,
        good: bool,
        instead: Option<u32>,
    },
    /// D2's history on or off (H8).
    SetHistory(bool),
    /// Deletes the history (H8).
    DeleteHistory,
    /// Settings → Storage (M16): earlier systems removed, keeping the
    /// newest `keep`.
    RemoveSystems {
        keep: u32,
    },
    /// Settings → Storage: unused store paths deleted.
    CollectGarbage,
    /// Settings → Storage: the home snapshots keeping `folder`'s old files.
    FreeSnapshots {
        folder: String,
    },
    /// Settings → Drives (M3): mount a drive at start. `fs_type` and
    /// `encrypted` are for the stand-in; gimbald reads the drive itself.
    AddDrive {
        uuid: String,
        label: String,
        mount_point: String,
        read_only: bool,
        password: Secret,
        fs_type: String,
        encrypted: bool,
    },
    RemoveDrive {
        uuid: String,
        label: String,
    },
    /// Settings → Keyboard (M6): the main layout, for the disk password at
    /// start, the login screen and the desktop. `name` is its words.
    SetKeyboard {
        layout: String,
        variant: String,
        name: String,
    },
    /// Settings → Power (M9 PW2): what the lid, the power button and a long
    /// sleep do, as `power.json`.
    SetPower(gm_core::power::PowerFile),
    /// Settings → Time & language (M12 LT2): the automatic time zone, the
    /// language, the formats, the name, as `computer.json`.
    SetComputer(gm_core::computer::ComputerFile),
    /// Settings → Sharing (M21 SR3): remote login, shared folders, remote
    /// desktop, as `sharing.json`.
    SetSharing(gm_core::sharing::SharingFile),
    /// Settings → Firewall (M26 FW3): the person's openings, as
    /// `firewall.json`.
    SetFirewall(gm_core::firewall::FirewallFile),
    /// Settings → Graphics & gaming (M28 GG4): the gaming switches, as
    /// `gaming.json`.
    SetGaming(gm_core::graphics::GamingFile),
    /// Settings → Sharing (M21 SR5): your sharing password (never shown).
    SetSharingPassword(gm_core::users::Secret),
    /// Settings → Export & restore (M24 ER8): an export's choice files
    /// (name, file) and imported apps' files, through gimbald.
    RestoreChoices {
        choices: Vec<(String, PathBuf)>,
        apps: Vec<PathBuf>,
    },
    /// Settings → Users (M11 UA2): people, your name, automatic login;
    /// passwords as `username:password` lines (never shown).
    SetUsers {
        file: gm_core::users::UsersFile,
        passwords: gm_core::users::Secret,
        delete_homes: Vec<String>,
        expire: Vec<String>,
    },
    /// "Check now" for a `.deb` whose link never names its version (U6):
    /// download, read, install only if newer.
    CheckDebNow {
        id: String,
        name: String,
        installed: String,
        url: String,
    },
}

impl Job {
    fn title(&self) -> String {
        match self {
            Job::Deb(_, p) if !p.control.summary.is_empty() => {
                format!("Installing {}", p.control.summary)
            }
            Job::Deb(_, p) => format!("Installing {}", p.control.package),
            Job::AppImage(_, p) => format!("Installing {}", p.meta.name),
            Job::Tar { name, .. } => format!("Installing {name}"),
            Job::UpdateAppImage {
                name, available, ..
            } => format!("Updating {name} to version {}", available.version),
            Job::Nix { name, .. } => format!("Installing {name}"),
            Job::Recipe { name, .. } => format!("Setting up {name}"),
            Job::SetChannels { name, .. } => format!("Changing {name}"),
            Job::Translated(t) => format!("Installing the packages {} needs", t.name),
            Job::Flake(f) => format!("Installing {}", f.name),
            Job::Remove(id) => format!("Removing {id}"),
            Job::InstallFlatpak { name, .. } => format!("Installing {name}"),
            Job::UpdateFlatpak { app: None, .. } => "Updating your Flatpaks".into(),
            Job::UpdateFlatpak { name, .. } => format!("Updating {name}"),
            Job::UpdatePinned { name, version, .. } => {
                if version.is_empty() {
                    format!("Updating pinned {name}")
                } else {
                    format!("Updating pinned {name} to version {version}")
                }
            }
            Job::RemoveFlatpak { name, .. } => format!("Removing {name}"),
            Job::UpdateDeb {
                name, available, ..
            } => format!("Updating {name} to version {}", available.version),
            Job::CheckDebNow { name, .. } => format!("Getting the latest {name}"),
            Job::UpdateMaya { from, to, .. } => format!(
                "Updating {} from {} to version {}",
                gm_core::maya_update::NAME,
                gm_core::maya_update::plain(from),
                gm_core::maya_update::plain(to)
            ),
            Job::SetDebMode {
                name, fhs: true, ..
            } => {
                format!("Switching {name} to compatibility mode")
            }
            Job::SetDebMode { name, .. } => format!("Switching {name} back to normal mode"),
            Job::SystemUpdate { .. } => "Updating Gimbal OS".into(),
            Job::Apply => "Applying your changes".into(),
            Job::GoBack { date, .. } => format!("Going back to the system from {date}"),
            Job::KnownGood {
                date, good: true, ..
            } => format!("Marking the system from {date} as known good"),
            Job::KnownGood { date, .. } => {
                format!("Removing the mark from the system from {date}")
            }
            Job::SetHistory(true) => "Turning history on".into(),
            Job::SetHistory(false) => "Turning history off".into(),
            Job::DeleteHistory => "Deleting the history".into(),
            Job::RemoveSystems { .. } => "Removing earlier systems".into(),
            Job::CollectGarbage => "Deleting unused system files".into(),
            Job::FreeSnapshots { folder } => format!("Deleting the snapshots that keep {folder}"),
            Job::AddDrive { label, .. } => format!("Setting up {label}"),
            Job::RemoveDrive { label, .. } => format!("Changing {label}"),
            Job::SetKeyboard { name, .. } => format!("Changing the keyboard layout to {name}"),
            Job::SetPower(_) => "Changing what the lid and the power button do".into(),
            Job::SetComputer(_) => "Changing the time and language settings".into(),
            Job::SetSharing(_) => "Changing what this computer shares".into(),
            Job::SetFirewall(_) => "Changing the firewall".into(),
            Job::SetGaming(_) => "Changing the gaming settings".into(),
            Job::RestoreChoices { .. } => "Bringing your settings and apps over".into(),
            Job::SetSharingPassword(_) => "Setting your sharing password".into(),
            Job::SetUsers { .. } => "Changing the people on this computer".into(),
        }
    }

    /// The progress dialog's line under the heading.
    fn body(&self) -> &'static str {
        match self {
            _ if self.is_flatpak() => {
                "Flatpak downloads and sets up the change. Your password may be asked for first."
            }
            Job::UpdateMaya { running: true, .. } => {
                "Maya updates after the answer it's writing, then starts again on the new release. Rebuilding its engine can take a few minutes."
            }
            Job::UpdateMaya { .. } => {
                "Maya's files move to the new release. Its engine is rebuilt the next time it starts, which can take a few minutes."
            }
            Job::UpdatePinned { .. } => {
                "Gimbal rebuilds the system with this app's newer version and switches to it. The app stays pinned, so it won't update again until you ask. Your password is asked for first."
            }
            Job::SystemUpdate { .. } => {
                "Gimbal downloads and builds the new version, then switches to it. You can keep working meanwhile. Your password is asked for first."
            }
            Job::GoBack { .. } => {
                "Gimbal switches to the earlier system and puts back its settings. Your password is asked for first."
            }
            Job::KnownGood { .. } => {
                "Gimbal changes the mark and writes the boot menu again. Your password may be asked for first."
            }
            Job::SetHistory(_) | Job::DeleteHistory => "Your password may be asked for first.",
            Job::RemoveSystems { .. } => {
                "Gimbal removes them, updates the boot menu and frees their space. Your password may be asked for first."
            }
            Job::CollectGarbage => {
                "Gimbal deletes system files that nothing uses any more. Your password may be asked for first."
            }
            Job::FreeSnapshots { .. } => "Your password may be asked for first.",
            Job::AddDrive { .. } | Job::RemoveDrive { .. } => {
                "Gimbal tries the drive, then rebuilds the system with it. Your password may be asked for first."
            }
            Job::SetKeyboard { .. } => {
                "Gimbal rebuilds the system with the new layout, so the disk password at start and the login screen use it too. Your password may be asked for first."
            }
            Job::SetPower(_) => {
                "Gimbal rebuilds the system with the change, so it works on the login screen too. Your password may be asked for first."
            }
            Job::SetUsers { .. } => {
                "Gimbal saves the change and rebuilds the system if it needs to. An administrator's password is asked first."
            }
            Job::SetSharingPassword(_) => {
                "Gimbal saves your sharing password. An administrator's password is asked first."
            }
            Job::RestoreChoices { .. } => {
                "Gimbal adds your imported apps and settings, then rebuilds the system once. An administrator's password is asked first."
            }
            Job::SetComputer(_) => {
                "Gimbal rebuilds the system with the change. A new language or formats restart some of the computer's services, so the network may drop for a moment. An administrator's password is asked first."
            }
            _ => {
                "Gimbal rebuilds the system with the change. Your password may be asked for first."
            }
        }
    }

    /// Done by Flatpak itself, not gimbald (P5b).
    pub(crate) fn is_flatpak(&self) -> bool {
        matches!(
            self,
            Job::InstallFlatpak { .. } | Job::UpdateFlatpak { .. } | Job::RemoveFlatpak { .. }
        )
    }

    /// What a finished change says, in plain words, once its dialog has
    /// closed; `app_name` is a `.deb`'s name from its desktop files. `None`
    /// when gimbald's own message is the best there is.
    pub(crate) fn done(&self, app_name: Option<&str>) -> Option<String> {
        match self {
            Job::Deb(..) => Some(format!(
                "{} is installed. Find it in your apps.",
                app_name.map_or_else(|| deb_name(self), |n| Some(n.to_string()))?
            )),
            Job::AppImage(_, p) => Some(format!(
                "{} is installed. Find it in your apps.",
                p.meta.name
            )),
            Job::Tar {
                name,
                add_menu,
                program,
                id,
                ..
            } => Some(if *add_menu {
                format!("{name} is installed. Find it in your apps.")
            } else {
                format!(
                    "{name} is installed. Run {} from a terminal.",
                    gm_core::tarapp::bin_name(program, id)
                )
            }),
            Job::UpdateAppImage {
                name, available, ..
            } => Some(format!(
                "{name} is updated to version {}.",
                available.version
            )),
            Job::Nix { name, .. } => Some(format!("{name} is installed.")),
            // R's own setup comes next (r_setup_ui::after_install).
            Job::Recipe { id, name, .. } if id == gm_core::r_setup::RECIPE => {
                Some(format!("{name} is installed."))
            }
            // So is Maya's (maya_setup_ui::after_install).
            Job::Recipe { id, name, .. } if id == gm_core::maya_setup::RECIPE => {
                Some(format!("{name} is installed."))
            }
            Job::Recipe { name, .. } => Some(format!("{name} is set up.")),
            // gimbald says which apps and when.
            Job::SetChannels { .. } => None,
            Job::Translated(t) => Some(format!("The packages {} needs are installed.", t.name)),
            Job::Flake(f) => Some(format!("{} is installed.", f.name)),
            Job::Remove(_) => None,
            Job::InstallFlatpak { name, .. } => Some(format!("{name} is installed.")),
            Job::UpdateFlatpak { app: None, .. } => Some("Your Flatpaks are updated.".into()),
            Job::UpdateFlatpak { name, version, .. } if version.is_empty() => {
                Some(format!("{name} is updated."))
            }
            Job::UpdateFlatpak { name, version, .. } => {
                Some(format!("{name} is updated to version {version}."))
            }
            Job::UpdatePinned { .. } => None,
            Job::RemoveFlatpak { name, .. } => Some(format!("{name} is removed.")),
            Job::UpdateDeb {
                name, available, ..
            } => Some(format!(
                "{name} is updated to version {}.",
                available.version
            )),
            // Updated, or already the latest: the outcome says which.
            Job::CheckDebNow { .. } => None,
            Job::UpdateMaya { to, running, .. } => {
                Some(gm_core::maya_update::done_text(to, *running))
            }
            // gimbald says which versions, or that it was already the latest.
            Job::SystemUpdate { .. } => None,
            Job::Apply => Some("Your changes are applied.".into()),
            Job::SetDebMode {
                name, fhs: true, ..
            } => Some(format!(
                "{name} now runs in compatibility mode. Updates keep it that way."
            )),
            Job::SetDebMode { name, .. } => Some(format!("{name} runs in normal mode again.")),
            // gimbald's own words say what happened.
            Job::GoBack { .. }
            | Job::KnownGood { .. }
            | Job::SetHistory(_)
            | Job::DeleteHistory => None,
            Job::RemoveSystems { .. } | Job::CollectGarbage | Job::FreeSnapshots { .. } => None,
            Job::AddDrive { .. }
            | Job::RemoveDrive { .. }
            | Job::SetKeyboard { .. }
            | Job::SetPower(_)
            | Job::SetComputer(_)
            | Job::SetSharing(_)
            | Job::SetFirewall(_)
            | Job::SetGaming(_)
            | Job::RestoreChoices { .. }
            | Job::SetSharingPassword(_)
            | Job::SetUsers { .. } => None,
        }
    }
}

/// A .deb's name on the screen: its summary, as in the list, else its
/// package name.
fn deb_name(job: &Job) -> Option<String> {
    let Job::Deb(_, p) = job else { return None };
    Some(if p.control.summary.is_empty() {
        p.control.package.clone()
    } else {
        p.control.summary.clone()
    })
}

/// Says a change worked: a toast on the Apps tab and, when the window isn't
/// the one in front (a rebuild takes minutes, people switch away), a
/// desktop notification. The tests' stand-in never notifies.
pub(crate) fn confirm(page: &AppsPage, text: &str) {
    confirm_toast(
        page,
        adw::Toast::builder().title(text).timeout(6).build(),
        text,
    );
}

/// `confirm` with a toast of the caller's own (one with a button).
pub(crate) fn confirm_toast(page: &AppsPage, toast: adw::Toast, text: &str) {
    page.toasts.add_toast(toast);
    page.last_toast.replace(text.to_string());
    if page.source != Source::System {
        return;
    }
    let Some(window) = page.root.root().and_downcast::<gtk::Window>() else {
        return;
    };
    if window.is_active() {
        return;
    }
    if let Some(app) = window.application() {
        let n = gio::Notification::new("Gimbal Manager");
        n.set_body(Some(text));
        app.send_notification(Some("apps-done"), &n);
    }
}

fn progress_dialog(page: &Rc<AppsPage>, job: &Job) -> Rc<ProgressForm> {
    let dialog = adw::AlertDialog::builder()
        .heading(job.title())
        .body(job.body())
        .close_response("close")
        .build();
    let bar = gtk::ProgressBar::new();
    let stage = gtk::Label::builder().xalign(0.0).wrap(true).build();
    stage.add_css_class("dim-label");
    let log = gtk::TextBuffer::new(None);
    let view = gtk::TextView::builder()
        .buffer(&log)
        .editable(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&view)
        .min_content_height(180)
        .build();
    let details = gtk::Expander::builder()
        .label("Details")
        .child(&scroller)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(&bar);
    content.append(&stage);
    content.append(&details);
    dialog.set_extra_child(Some(&content));
    dialog.add_response("close", "Close");
    dialog.set_response_enabled("close", false);
    let form = Rc::new(ProgressForm {
        dialog: dialog.clone(),
        bar,
        stage,
        log,
        details,
        outcome: RefCell::default(),
    });
    let p = page.clone();
    dialog.connect_response(None, move |d, _| {
        // Only this dialog's own slot: in a chain the next job's dialog
        // may already be there when this one finishes closing.
        let mine = p.progress.borrow().as_ref().is_some_and(|f| f.dialog == *d);
        if mine {
            p.progress.replace(None);
        }
    });
    present(page, &dialog);
    form
}

fn show_event(form: &ProgressForm, event: Event) {
    match event {
        // Flatpak says what it's doing but not how far along it is.
        Event::Progress(f, stage) if f < 0.0 => {
            form.bar.pulse();
            form.stage.set_label(&stage);
        }
        Event::Progress(f, stage) => {
            form.bar.set_fraction(f.clamp(0.0, 1.0));
            form.stage.set_label(&stage);
        }
        Event::Log(line) => {
            let mut end = form.log.end_iter();
            form.log.insert(&mut end, &line);
            form.log.insert(&mut end, "\n");
        }
    }
}

/// Runs a change with the progress dialog, then refreshes the list.
pub fn run(page: &Rc<AppsPage>, job: Job) {
    run_then(page, job, None);
}

/// What to do after a change (the next recipe, or copying a sandbox run's
/// files); told whether the change worked.
pub type Then = Box<dyn FnOnce(&Rc<AppsPage>, bool)>;

/// `run`, then `then` with whether the change worked.
pub fn run_then(page: &Rc<AppsPage>, job: Job, then: Option<Then>) {
    let form = start_progress(page, &job);
    // Installs and updates also show in the Library while they run.
    let title = job.title();
    let shown = ["Installing ", "Setting up ", "Updating "]
        .iter()
        .any(|start| title.starts_with(start));
    let key = format!("job-{}", next_job_key(page));
    if shown {
        installing_set(page, &key, &title, "In progress");
    }
    crate::apps_watch::own_started(page);
    // A .deb's launcher name, read while the job runs.
    let app_name = match &job {
        Job::Deb(path, _) => {
            let path = path.clone();
            Some(gio::spawn_blocking(move || {
                gm_system::deb_app_name(&path, "dpkg-deb")
            }))
        }
        _ => None,
    };
    let p = page.clone();
    glib::spawn_future_local(async move {
        let outcome = perform(&p, &job, &form).await;
        let text = if outcome.ok {
            let name = match app_name {
                Some(task) => task.await.ok().flatten(),
                None => None,
            };
            let done = job
                .done(name.as_deref())
                .unwrap_or_else(|| outcome.message.clone());
            // M54: an app that's open stays the version it was started as.
            let open = match (&p.source, &job) {
                (Source::System, Job::Deb(_, d)) => Some(d.control.package.as_str()),
                (Source::System, Job::UpdateDeb { id, .. }) => Some(id.as_str()),
                _ => None,
            }
            .is_some_and(|id| gm_system::room::is_running(&gm_system::room::Dirs::user(), id));
            if open {
                format!("{done} Close it and open it again to use the new version.")
            } else {
                done
            }
        } else {
            outcome.message.clone()
        };
        finish_progress(&p, &form, &outcome, &text);
        if shown {
            installing_clear(&p, &key);
        }
        if let Job::SystemUpdate { .. }
        | Job::Apply
        | Job::GoBack { .. }
        | Job::KnownGood { .. }
        | Job::SetHistory(_)
        | Job::DeleteHistory
        | Job::RemoveSystems { .. }
        | Job::CollectGarbage
        | Job::FreeSnapshots { .. }
        | Job::AddDrive { .. }
        | Job::RemoveDrive { .. }
        | Job::SetKeyboard { .. }
        | Job::SetPower(_)
        | Job::SetComputer(_)
        | Job::SetSharing(_)
        | Job::SetFirewall(_)
        | Job::SetGaming(_)
        | Job::RestoreChoices { .. }
        | Job::SetSharingPassword(_)
        | Job::SetUsers { .. } = &job
        {
            // The Gimbal OS rows, Settings → History and the toast say it;
            // the note belongs to the apps list (seen in the build VM).
            set_note(&p, "", false);
        }
        if let Job::SystemUpdate { .. } = &job {
            crate::library_page::after_update(&p, outcome.ok, &outcome.message);
        }
        if outcome.ok {
            if let Job::InstallFlatpak { id, .. } = &job {
                crate::flatpak_ui::confirm_with_open(&p, &text, id);
            } else if then.is_none() {
                confirm(&p, &text);
            }
        }
        crate::apps_watch::own_ended(&p);
        refresh(&p);
        if outcome.ok && is_r_recipe(&job) {
            crate::r_setup_ui::after_install(&p);
        }
        if outcome.ok && is_maya_recipe(&job) {
            crate::maya_setup_ui::after_install(&p);
        }
        if outcome.ok && is_strata(&job) {
            crate::place_ui::strata_after_install(&p);
        }
        if let Some(then) = then {
            then(&p, outcome.ok);
        }
    });
}

/// The R recipe (HANDOFF-16): its folder question and setup follow it.
fn is_r_recipe(job: &Job) -> bool {
    matches!(job, Job::Recipe { id, .. } if id == gm_core::r_setup::RECIPE)
}

/// The Maya recipe (HANDOFF-17): its drive question and setup follow it.
fn is_maya_recipe(job: &Job) -> bool {
    matches!(job, Job::Recipe { id, .. } if id == gm_core::maya_setup::RECIPE)
}

/// Strata's AppImage (Local AI's Engines row installs it; AI-D12's question
/// follows).
fn is_strata(job: &Job) -> bool {
    matches!(job, Job::AppImage(_, p) if p.meta.id.eq_ignore_ascii_case("strata"))
}

/// Switching kinds (P5c, G8): installs, then removes the other kinds, in
/// one progress dialog. Nothing is removed unless the install worked.
/// `done` is the toast; `kept` is said when the install fails.
pub fn run_switch(
    page: &Rc<AppsPage>,
    install: Job,
    removes: Vec<Job>,
    done: String,
    kept: String,
) {
    let form = start_progress(page, &install);
    crate::apps_watch::own_started(page);
    let p = page.clone();
    glib::spawn_future_local(async move {
        let mut outcome = perform(&p, &install, &form).await;
        if !outcome.ok {
            outcome.message = format!("{} {kept}", outcome.message);
        } else {
            for job in &removes {
                form.dialog.set_heading(Some(&job.title()));
                form.bar.set_fraction(0.0);
                let removed = perform(&p, job, &form).await;
                if !removed.ok {
                    outcome = Outcome {
                        ok: false,
                        message: format!(
                            "The new version is installed, but removing the old one didn't work: {}",
                            removed.message
                        ),
                    };
                    break;
                }
            }
        }
        let text = if outcome.ok {
            done.clone()
        } else {
            outcome.message.clone()
        };
        finish_progress(&p, &form, &outcome, &text);
        if outcome.ok {
            confirm(&p, &text);
        }
        crate::apps_watch::own_ended(&p);
        refresh(&p);
        if outcome.ok && is_r_recipe(&install) {
            crate::r_setup_ui::after_install(&p);
        }
        if outcome.ok && is_maya_recipe(&install) {
            crate::maya_setup_ui::after_install(&p);
        }
    });
}

fn next_job_key(page: &Rc<AppsPage>) -> u64 {
    let n = page.job_keys.get() + 1;
    page.job_keys.set(n);
    n
}

fn start_progress(page: &Rc<AppsPage>, job: &Job) -> Rc<ProgressForm> {
    let form = progress_dialog(page, job);
    page.progress.replace(Some(form.clone()));
    page.last_outcome.replace(None);
    page.install.set_sensitive(false);
    form
}

/// Runs one job, its events going to the dialog.
/// A change without the progress dialog: the welcome runs its own (M29).
pub(crate) async fn run_quiet(p: &Rc<AppsPage>, job: &Job, on: impl FnMut(Event)) -> Outcome {
    let result = match &p.source {
        _ if job.is_flatpak() => crate::flatpak_ui::run_job(&p.flatpak, &p.source, job, on).await,
        _ if matches!(job, Job::UpdateMaya { .. }) => run_maya_update(p, job, on).await,
        Source::System => run_system(job, on).await,
        Source::Fake(dir) => run_fake(dir, job, on).await,
    };
    result.unwrap_or_else(|message| Outcome { ok: false, message })
}

async fn perform(p: &Rc<AppsPage>, job: &Job, form: &Rc<ProgressForm>) -> Outcome {
    let f = form.clone();
    let on = move |e: Event| show_event(&f, e);
    let result = match &p.source {
        _ if job.is_flatpak() => crate::flatpak_ui::run_job(&p.flatpak, &p.source, job, on).await,
        _ if matches!(job, Job::UpdateMaya { .. }) => run_maya_update(p, job, on).await,
        Source::System => run_system(job, on).await,
        Source::Fake(dir) => run_fake(dir, job, on).await,
    };
    result.unwrap_or_else(|message| Outcome { ok: false, message })
}

/// A change that worked needs nothing more from the dialog: it closes, and
/// the page says so. A failure keeps it open with the log.
fn finish_progress(p: &Rc<AppsPage>, form: &Rc<ProgressForm>, outcome: &Outcome, text: &str) {
    form.stage.set_label(&outcome.message);
    form.dialog.set_response_enabled("close", true);
    form.outcome.replace(Some(outcome.clone()));
    p.last_outcome.replace(Some(outcome.clone()));
    if outcome.ok {
        form.bar.set_fraction(1.0);
        form.dialog.force_close();
        set_note(p, text, false);
    } else {
        form.stage.remove_css_class("dim-label");
        form.stage.add_css_class("error");
        // The reason can be copied. Only now: while the job runs the line
        // keeps changing, and it would take the dialog's focus.
        form.stage.set_selectable(true);
        form.details.set_expanded(true);
        set_note(p, &outcome.message, true);
    }
    p.install.set_sensitive(true);
}

/// Project Maya's update (HANDOFF-20): `gimbal-maya update` as the person,
/// its lines in the dialog. The same for the tests, with their stand-in.
async fn run_maya_update(
    p: &Rc<AppsPage>,
    job: &Job,
    mut on: impl FnMut(Event),
) -> Result<Outcome, String> {
    let program = p
        .source
        .maya_program()
        .ok_or("Project Maya isn't set up on this computer.")?;
    on(Event::Progress(-1.0, "Updating Project Maya…".into()));
    let (code, last) = gm_system::maya::update(&program, |l| {
        if !l.is_empty() {
            on(Event::Log(l.to_string()));
        }
    })
    .await?;
    // Asked again when the list is redrawn.
    p.maya.replace(None);
    p.maya_checked.set(None);
    Ok(if code == 0 {
        Outcome {
            ok: true,
            message: job.done(None).unwrap_or_default(),
        }
    } else {
        let why = last.strip_prefix("gimbal-maya: ").unwrap_or(&last);
        Outcome {
            ok: false,
            message: if why.is_empty() {
                "Maya wasn't updated. Its lines are under Details.".into()
            } else {
                why.to_string()
            },
        }
    })
}

async fn run_system(job: &Job, on: impl FnMut(Event)) -> Result<Outcome, String> {
    let client = gm_system::Client::system().await?;
    match job {
        Job::Deb(path, _) => client.install_deb(path, "", on).await,
        Job::AppImage(path, p) => {
            client
                .install_appimage(path, p.url.as_deref().unwrap_or(""), on)
                .await
        }
        Job::Tar {
            path,
            url,
            fields,
            downloaded,
            ..
        } => {
            let result = client.install_tar(path, url, fields, on).await;
            // Gimbal's own cache file: deleted, not trashed.
            if let Some(file) = downloaded {
                let _ = std::fs::remove_file(file);
            }
            result
        }
        Job::UpdateAppImage {
            id,
            name,
            available,
        } => update_appimage(&client, id, name, available, on).await,
        Job::Nix {
            attr,
            instead_of,
            channel,
            ..
        } => client.install_nixpkgs(attr, instead_of, *channel, on).await,
        Job::Recipe {
            id,
            instead_of,
            channel,
            ..
        } => client.install_recipe(id, instead_of, *channel, on).await,
        Job::SetChannels { apps, apply, .. } => client.set_channels(apps, *apply, on).await,
        Job::UpdatePinned {
            id,
            rev,
            nar_hash,
            version,
            ..
        } => client.update_pinned(id, rev, nar_hash, version, on).await,
        Job::Translated(t) => client.install_translated(t, on).await,
        Job::Flake(f) => client.install_flake(f, on).await,
        Job::Remove(id) => client.remove(id, on).await,
        Job::InstallFlatpak { .. } | Job::UpdateFlatpak { .. } | Job::RemoveFlatpak { .. } => {
            Err("Flatpak changes don't go through gimbald.".into())
        }
        Job::UpdateMaya { .. } => Err("Maya's updates don't go through gimbald.".into()),
        Job::UpdateDeb {
            id,
            name,
            installed,
            available,
            downloaded,
        } => {
            update_deb(
                &client,
                id,
                name,
                installed,
                available,
                downloaded.as_deref(),
                on,
            )
            .await
        }
        Job::CheckDebNow {
            id,
            name,
            installed,
            url,
        } => check_deb_now(&client, id, name, installed, url, on).await,
        Job::SystemUpdate { keep_kernel, mark } => {
            let mut on = on;
            if let Some((n, instead)) = mark {
                let marked = client.set_known_good(*n, true, *instead, &mut on).await?;
                if !marked.ok {
                    return Ok(not_updated(marked));
                }
            }
            client.update(*keep_kernel, on).await
        }
        Job::Apply => client.apply(on).await,
        Job::SetDebMode { id, fhs, .. } => {
            client
                .set_deb_mode(id, if *fhs { "fhs" } else { "patch" }, on)
                .await
        }
        Job::GoBack { generation, .. } => client.go_back(*generation, on).await,
        Job::KnownGood {
            generation,
            good,
            instead,
            ..
        } => {
            client
                .set_known_good(*generation, *good, *instead, on)
                .await
        }
        Job::SetHistory(on_off) => client.set_history(*on_off, on).await,
        Job::DeleteHistory => client.delete_history(on).await,
        Job::RemoveSystems { keep } => client.remove_systems(*keep, on).await,
        Job::CollectGarbage => client.collect_garbage(on).await,
        Job::FreeSnapshots { folder } => client.free_snapshots(folder, on).await,
        Job::AddDrive {
            uuid,
            mount_point,
            read_only,
            password,
            ..
        } => {
            client
                .add_drive(uuid, mount_point, *read_only, &password.0, on)
                .await
        }
        Job::RemoveDrive { uuid, .. } => client.remove_drive(uuid, on).await,
        Job::SetKeyboard {
            layout, variant, ..
        } => client.set_keyboard(layout, variant, on).await,
        Job::SetPower(f) => client.set_power(&f.to_json(), on).await,
        Job::SetComputer(f) => client.set_computer(&f.to_json(), on).await,
        Job::SetSharing(f) => client.set_sharing(&f.to_json(), on).await,
        Job::SetFirewall(f) => client.set_firewall(&f.to_json(), on).await,
        Job::SetGaming(f) => client.set_gaming(&f.to_json(), on).await,
        Job::SetSharingPassword(pw) => client.set_sharing_password(&pw.0, on).await,
        Job::RestoreChoices { choices, apps } => {
            let mut c = Vec::new();
            for (name, path) in choices {
                let f =
                    std::fs::File::open(path).map_err(|e| format!("Couldn't read {name}: {e}"))?;
                c.push((name.clone(), f));
            }
            let mut a = Vec::new();
            for path in apps {
                a.push(
                    std::fs::File::open(path)
                        .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?,
                );
            }
            client.restore_choices(&c, &a, on).await
        }
        Job::SetUsers {
            file,
            passwords,
            delete_homes,
            expire,
        } => {
            client
                .set_users(&file.to_json(), &passwords.0, delete_homes, expire, on)
                .await
        }
    }
}

/// The downloads folder (as the user).
pub(crate) fn downloads_dir() -> PathBuf {
    glib::user_cache_dir()
        .join("gimbal-manager")
        .join("downloads")
}

/// Checks a downloaded `.deb` is the update it should be (U7): this
/// package, for amd64, newer than what's installed. Blocking.
pub(crate) fn check_download(file: &Path, id: &str, installed: &str) -> Result<String, String> {
    let preview = gm_system::inspect_deb(file, "dpkg-deb")?;
    let c = &preview.control;
    if c.package != id {
        return Err(format!(
            "The download wasn't what Gimbal expected (it's {}, not {id}), so nothing was installed.",
            c.package
        ));
    }
    if !matches!(c.architecture.as_str(), "amd64" | "all") {
        return Err(format!(
            "The download wasn't what Gimbal expected (it's for {}), so nothing was installed.",
            c.architecture
        ));
    }
    if !gm_core::debver::is_newer(&c.version, installed) {
        return Err(format!(
            "The download wasn't what Gimbal expected (version {} isn't newer than {installed}), so nothing was installed.",
            c.version
        ));
    }
    Ok(c.version.clone())
}

/// P5d, U1/U7: download (unless the weekly run did), check, install through
/// gimbald, delete the file.
async fn update_deb(
    client: &gm_system::Client,
    id: &str,
    name: &str,
    installed: &str,
    available: &gm_core::appimage_update::Available,
    downloaded: Option<&Path>,
    mut on: impl FnMut(Event),
) -> Result<Outcome, String> {
    let file = match downloaded.filter(|p| p.is_file()) {
        Some(f) => {
            on(Event::Log(format!(
                "Using the file downloaded earlier: {}",
                f.display()
            )));
            f.to_path_buf()
        }
        None => {
            let stage = format!("Downloading {name} {}", available.version);
            on(Event::Progress(0.0, stage.clone()));
            on(Event::Log(format!("Downloading {}", available.url)));
            gm_system::appimage_update::download(available, &downloads_dir(), |f| {
                on(Event::Progress(f * 0.5, stage.clone()))
            })
            .await?
        }
    };
    let checked = {
        let (f, id, installed) = (file.clone(), id.to_string(), installed.to_string());
        gio::spawn_blocking(move || check_download(&f, &id, &installed))
            .await
            .unwrap_or_else(|_| Err("Reading the download failed.".into()))
    };
    let result = match checked {
        Err(e) => Err(e),
        Ok(version) => {
            on(Event::Log(format!("Downloaded {id} {version} (checked)")));
            client
                .install_deb(&file, &available.url, on)
                .await
                .map(|o| Outcome {
                    message: if o.ok {
                        format!("{name} is updated to version {version}.")
                    } else {
                        o.message
                    },
                    ..o
                })
        }
    };
    // Gimbal's own cache file: deleted, not trashed.
    let _ = std::fs::remove_file(&file);
    result
}

/// U6's "Check now": download, read the version, install only if newer.
async fn check_deb_now(
    client: &gm_system::Client,
    id: &str,
    name: &str,
    installed: &str,
    url: &str,
    mut on: impl FnMut(Event),
) -> Result<Outcome, String> {
    let app = DebApp {
        id: id.to_string(),
        version: installed.to_string(),
        ..DebApp::default()
    };
    let stage = format!("Downloading the latest {name}");
    on(Event::Progress(0.0, stage.clone()));
    on(Event::Log(format!("Downloading {url}")));
    let (found, file) =
        gm_system::deb_update::download_check(&app, url, &downloads_dir(), "dpkg-deb", |f| {
            on(Event::Progress(f * 0.5, stage.clone()))
        })
        .await?;
    let Some(file) = file else {
        return Ok(Outcome {
            ok: true,
            message: format!(
                "You already have the latest version of {name} ({}).",
                found.version
            ),
        });
    };
    let result = client.install_deb(&file, url, on).await.map(|o| Outcome {
        message: if o.ok {
            format!("{name} is updated to version {}.", found.version)
        } else {
            o.message
        },
        ..o
    });
    let _ = std::fs::remove_file(&file);
    result
}

/// Downloads an update (as the user, into the cache), checks it's the same
/// app, and installs it through gimbald. The download is deleted after,
/// whether it worked or not.
async fn update_appimage(
    client: &gm_system::Client,
    id: &str,
    name: &str,
    available: &gm_core::appimage_update::Available,
    mut on: impl FnMut(Event),
) -> Result<Outcome, String> {
    let dir = glib::user_cache_dir()
        .join("gimbal-manager")
        .join("downloads");
    let stage = format!("Downloading {name} {}", available.version);
    on(Event::Progress(0.0, stage.clone()));
    on(Event::Log(format!("Downloading {}", available.url)));
    let file = gm_system::appimage_update::download(available, &dir, |f| {
        on(Event::Progress(f * 0.5, stage.clone()))
    })
    .await?;
    let checked = {
        let path = file.clone();
        gio::spawn_blocking(move || gm_system::inspect_appimage(&path, "unsquashfs"))
            .await
            .unwrap_or_else(|_| Err("Reading the download failed.".into()))
    };
    let result = match checked {
        Err(e) => Err(e),
        Ok(p) if p.meta.id != id => {
            Err("The download is a different app, so it wasn't installed.".to_string())
        }
        Ok(p) => {
            on(Event::Log(format!(
                "Downloaded {} {} (checked)",
                p.meta.name, p.meta.version
            )));
            client.install_appimage(&file, &available.url, on).await
        }
    };
    let _ = std::fs::remove_file(&file);
    result
}

/// The tests' gimbald: changes apps.json directly, with a few events.
/// The stand-in for H1's jobs: a go-back is logged to `went-back.log` (and
/// fails while `go-back-fails` exists); history on and off is the
/// `history-on` file; deleting removes `history.git`.
fn fake_history(dir: &Path, job: &Job) -> Option<Outcome> {
    let ok = |message: &str| Outcome {
        ok: true,
        message: message.into(),
    };
    Some(match job {
        Job::GoBack { generation, date } => {
            if dir.join("go-back-fails").exists() {
                return Some(Outcome {
                    ok: false,
                    message: "Going back didn't finish: the earlier system couldn't be started."
                        .into(),
                });
            }
            let _ = append_line(&dir.join("went-back.log"), &generation.to_string());
            ok(&format!("Went back to the system from {date}."))
        }
        Job::KnownGood {
            generation,
            date,
            good,
            instead,
        } => crate::known_good::fake_mark(dir, *generation, date, *good, *instead),
        Job::SetHistory(true) => {
            let _ = std::fs::write(dir.join("history-on"), "");
            ok("History is on. Every change to your system's settings is saved from now on.")
        }
        Job::SetHistory(false) => {
            let _ = std::fs::remove_file(dir.join("history-on"));
            ok("History is off. What was saved is kept.")
        }
        Job::DeleteHistory => {
            let _ = std::fs::remove_dir_all(dir.join("history.git"));
            ok("The history was deleted.")
        }
        Job::RemoveSystems { .. } | Job::CollectGarbage | Job::FreeSnapshots { .. } => {
            crate::storage_page::fake_job(dir, job)
        }
        Job::AddDrive {
            uuid,
            label,
            mount_point,
            read_only,
            password,
            fs_type,
            encrypted,
        } => {
            if *encrypted && password.0 != "right password" {
                return Some(Outcome {
                    ok: false,
                    message: "That password didn't unlock the drive, so nothing was changed."
                        .into(),
                });
            }
            if let Ok(text) = std::fs::read_to_string(dir.join("drive-fails")) {
                return Some(Outcome {
                    ok: false,
                    message: text.trim().to_string(),
                });
            }
            let path = dir.join(gm_core::drives::FILE_NAME);
            let mut f =
                gm_core::drives::DrivesFile::parse(std::fs::read_to_string(&path).ok().as_deref())
                    .unwrap_or_default();
            f.upsert(gm_core::drives::Drive {
                uuid: uuid.clone(),
                fs_type: fs_type.clone(),
                mount_point: mount_point.clone(),
                label: label.clone(),
                read_only: *read_only,
                uid: 1000,
                gid: 100,
                encrypted: *encrypted,
            });
            let _ = std::fs::write(&path, f.to_json());
            ok(&format!(
                "{label} is at {mount_point}, now and every time the computer starts."
            ))
        }
        Job::RemoveDrive { uuid, label } => {
            let path = dir.join(gm_core::drives::FILE_NAME);
            let mut f =
                gm_core::drives::DrivesFile::parse(std::fs::read_to_string(&path).ok().as_deref())
                    .unwrap_or_default();
            f.remove(uuid);
            let _ = std::fs::write(&path, f.to_json());
            ok(&format!(
                "{label} is no longer mounted at start. Nothing on it was changed; it opens in Files when you click it."
            ))
        }
        Job::SetKeyboard {
            layout,
            variant,
            name,
        } => {
            if let Ok(text) = std::fs::read_to_string(dir.join("keyboard-fails")) {
                return Some(Outcome {
                    ok: false,
                    message: text.trim().to_string(),
                });
            }
            let f = gm_core::keyboard::KeyboardFile::new(layout, variant);
            let _ = std::fs::write(dir.join(gm_core::keyboard::FILE_NAME), f.to_json());
            ok(&format!(
                "Keyboard layout: {name}. The disk password at start, the login screen and the desktop use it."
            ))
        }
        // As gimbald: power.json, then logind follows (the stand-in's
        // power-state.json).
        Job::SetPower(f) => {
            if let Ok(text) = std::fs::read_to_string(dir.join("power-fails")) {
                return Some(Outcome {
                    ok: false,
                    message: text.trim().to_string(),
                });
            }
            let _ = std::fs::write(dir.join(gm_core::power::FILE_NAME), f.to_json());
            let state = dir.join("power-state.json");
            if let Some(mut st) = std::fs::read_to_string(&state)
                .ok()
                .and_then(|t| serde_json::from_str::<gm_core::power::PowerState>(&t).ok())
            {
                st.lid = f.lid.logind().into();
                st.lid_plugged_in = f.lid_plugged_in.logind().into();
                st.power_key = f.power_key.logind().into();
                let _ = std::fs::write(&state, serde_json::to_string(&st).unwrap_or_default());
            }
            let mut w = f.words();
            if let Some(first) = w.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            ok(&format!("Power: {w}."))
        }
        // As gimbald: computer.json; then the stand-in's hostname,
        // time-state.json and locale.conf follow, as a rebuild would.
        Job::SetComputer(f) => {
            if let Ok(text) = std::fs::read_to_string(dir.join("computer-fails")) {
                return Some(Outcome {
                    ok: false,
                    message: text.trim().to_string(),
                });
            }
            let path = dir.join(gm_core::computer::FILE_NAME);
            let old = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| gm_core::computer::ComputerFile::parse(&t).ok())
                .unwrap_or(gm_core::computer::ComputerFile {
                    version: 1,
                    ..Default::default()
                });
            let _ = std::fs::write(&path, f.to_json());
            if let Some(n) = &f.name {
                let _ = std::fs::write(dir.join("hostname"), n);
            }
            let state = dir.join("time-state.json");
            if let (Some(a), Some(mut st)) = (
                f.automatic_time_zone,
                std::fs::read_to_string(&state)
                    .ok()
                    .and_then(|t| serde_json::from_str::<gm_core::computer::TimeState>(&t).ok()),
            ) {
                st.automatic = a;
                let _ = std::fs::write(&state, serde_json::to_string(&st).unwrap_or_default());
            }
            if f.language.is_some() || f.formats.is_some() {
                let lang = f.language.clone().unwrap_or_else(|| "en_US.UTF-8".into());
                let mut conf = format!("LANG={lang}\n");
                if let Some(fm) = &f.formats {
                    for k in [
                        "LC_TIME",
                        "LC_NUMERIC",
                        "LC_MONETARY",
                        "LC_PAPER",
                        "LC_MEASUREMENT",
                    ] {
                        conf.push_str(&format!("{k}={fm}\n"));
                    }
                }
                let _ = std::fs::write(dir.join("locale.conf"), conf);
            }
            let mut reader = gm_core::locales::Reader::new(&dir.join("i18n"));
            let words =
                gm_core::computer::ComputerFile::changes(&old, f, &mut |l| reader.describe(l));
            let mut message = format!("{}.", words.join(". "));
            if gm_core::computer::ComputerFile::needs_login(&old, f) {
                message.push_str(
                    " Apps use the new language and formats after the computer restarts.",
                );
            }
            ok(&message)
        }
        // As gimbald: gaming.json beside the others (the page reads it).
        Job::SetGaming(f) => {
            if let Ok(text) = std::fs::read_to_string(dir.join("gaming-job-fails")) {
                return Some(Outcome {
                    ok: false,
                    message: text.trim().to_string(),
                });
            }
            let old = std::fs::read_to_string(dir.join(gm_core::graphics::GAMING_FILE))
                .ok()
                .and_then(|t| gm_core::graphics::GamingFile::parse(&t).ok())
                .unwrap_or(gm_core::graphics::GamingFile {
                    version: 1,
                    ..Default::default()
                });
            let _ = std::fs::write(dir.join(gm_core::graphics::GAMING_FILE), f.to_json());
            let words = gm_core::graphics::GamingFile::changes(&old, f).join(", ");
            let _ = append_line(&dir.join("gaming-calls"), &words);
            let mut w = words;
            if let Some(first) = w.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            ok(&format!("{w}."))
        }
        // As gimbald: firewall.json beside the others (the page reads it).
        Job::SetFirewall(f) => {
            if let Ok(text) = std::fs::read_to_string(dir.join("firewall-job-fails")) {
                return Some(Outcome {
                    ok: false,
                    message: text.trim().to_string(),
                });
            }
            let _ = std::fs::write(dir.join(gm_core::firewall::FILE_NAME), f.to_json());
            let _ = append_line(&dir.join("firewall-calls"), &f.words());
            let mut w = f.words();
            if let Some(first) = w.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            ok(&format!("Firewall: {w}."))
        }
        // As gimbald: sharing.json; the stand-in's sharing-state.json follows,
        // as a rebuild would.
        Job::SetSharing(f) => {
            if let Ok(text) = std::fs::read_to_string(dir.join("sharing-job-fails")) {
                return Some(Outcome {
                    ok: false,
                    message: text.trim().to_string(),
                });
            }
            let _ = std::fs::write(dir.join(gm_core::sharing::FILE_NAME), f.to_json());
            let state = dir.join("sharing-state.json");
            let mut st: gm_core::sharing::State = std::fs::read_to_string(&state)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            if let Some(v) = f.ssh {
                st.ssh = v;
            }
            if let Some(v) = f.folders {
                st.folders = v;
            }
            if let Some(v) = f.remote_desktop {
                st.remote_desktop = v;
            }
            let _ = std::fs::write(&state, serde_json::to_string(&st).unwrap_or_default());
            let mut w = f.words();
            if let Some(first) = w.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            ok(&format!("Sharing: {w}."))
        }
        // As gimbald: the choice files written (apps.json merged), each call
        // recorded in restore-calls.
        Job::RestoreChoices { choices, apps } => {
            if let Ok(text) = std::fs::read_to_string(dir.join("restore-job-fails")) {
                return Some(Outcome {
                    ok: false,
                    message: text.trim().to_string(),
                });
            }
            let mut words = Vec::new();
            for (name, path) in choices {
                let text = std::fs::read_to_string(path).unwrap_or_default();
                let _ = std::fs::write(dir.join(format!("restored-{name}")), text);
                let _ = append_line(&dir.join("restore-calls"), name);
                let mut w = gm_core::restore::choice_words(name).to_string();
                if let Some(first) = w.get_mut(0..1) {
                    first.make_ascii_lowercase();
                }
                words.push(w);
            }
            for a in apps {
                let _ = append_line(
                    &dir.join("restore-calls"),
                    &format!(
                        "app {}",
                        a.file_name().unwrap_or_default().to_string_lossy()
                    ),
                );
            }
            ok(&format!("Brought over: {}.", words.join(", ")))
        }
        // As gimbald: only with shared folders on; the stand-in notes that a
        // password was set, never the password.
        Job::SetSharingPassword(pw) => {
            let on = std::fs::read_to_string(dir.join(gm_core::sharing::FILE_NAME))
                .ok()
                .and_then(|t| gm_core::sharing::SharingFile::parse(&t).ok())
                .and_then(|f| f.folders)
                == Some(true);
            if !on {
                return Some(Outcome {
                    ok: false,
                    message: "Turn shared folders on first.".into(),
                });
            }
            let _ = append_line(
                &dir.join("sharing-calls"),
                &format!("sharing password ({} characters)", pw.0.chars().count()),
            );
            ok("Your sharing password is set.")
        }
        // As gimbald: users.json, the stand-in's accounts, passwords noted by
        // name only.
        Job::SetUsers {
            file,
            passwords,
            delete_homes,
            expire,
        } => {
            if let Ok(text) = std::fs::read_to_string(dir.join("users-fails")) {
                return Some(Outcome {
                    ok: false,
                    message: text.trim().to_string(),
                });
            }
            let old = std::fs::read_to_string(dir.join(gm_core::users::FILE_NAME))
                .ok()
                .and_then(|t| gm_core::users::UsersFile::parse(&t).ok())
                .unwrap_or_default();
            let mut words = gm_core::users::UsersFile::changes(&old, file);
            let _ = std::fs::write(dir.join(gm_core::users::FILE_NAME), file.to_json());
            let path = dir.join("accounts.json");
            let mut accounts: Vec<gm_core::users::Account> = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            // Only the people taken out of users.json go; accounts made
            // elsewhere stay.
            accounts.retain(|a| {
                file.people.iter().any(|p| p.username == a.username)
                    || !old.people.iter().any(|p| p.username == a.username)
            });
            for p in &file.people {
                match accounts.iter_mut().find(|a| a.username == p.username) {
                    Some(a) => {
                        a.admin = p.admin;
                        a.name = p.name.clone();
                    }
                    None => accounts.push(gm_core::users::Account {
                        username: p.username.clone(),
                        name: p.name.clone(),
                        admin: p.admin,
                        ..Default::default()
                    }),
                }
            }
            if let (Some(n), Some(m)) = (&file.name, accounts.iter_mut().find(|a| a.main)) {
                m.name = n.clone();
            }
            let _ = std::fs::write(&path, serde_json::to_string(&accounts).unwrap_or_default());
            for line in passwords.0.lines() {
                if let Some((u, _)) = line.split_once(':') {
                    words.push(format!("Set a password for {u}"));
                }
            }
            for u in expire {
                words.push(format!("{u} chooses a new password at the next login"));
            }
            for d in delete_homes {
                words.push(format!("Deleted {d}'s files"));
            }
            let calls = dir.join("users-calls");
            let mut log = std::fs::read_to_string(&calls).unwrap_or_default();
            log.push_str(&format!("{}\n", words.join("; ")));
            let _ = std::fs::write(&calls, log);
            ok(&if words.is_empty() {
                "Nothing to change.".to_string()
            } else {
                format!("{}.", words.join(". "))
            })
        }
        _ => return None,
    })
}

async fn run_fake(dir: &Path, job: &Job, mut on: impl FnMut(Event)) -> Result<Outcome, String> {
    if let Some(outcome) = fake_history(dir, job) {
        on(Event::Log(outcome.message.clone()));
        return Ok(outcome);
    }
    if let Job::SystemUpdate { keep_kernel, mark } = job {
        if let Some((n, instead)) = mark {
            let marked = crate::known_good::fake_mark(dir, *n, "", true, *instead);
            if !marked.ok {
                return Ok(not_updated(marked));
            }
        }
        let outcome = fake_system_update(dir, *keep_kernel);
        on(Event::Log(outcome.message.clone()));
        return Ok(outcome);
    }
    let path = dir.join(gm_core::apps::FILE_NAME);
    let mut apps = Apps::parse(std::fs::read_to_string(&path).ok().as_deref())?;
    on(Event::Progress(
        0.2,
        "Building the system. This can take a while.".into(),
    ));
    on(Event::Log(
        "building '/nix/store/fake-system.drv'...".into(),
    ));
    glib::timeout_future(Duration::from_millis(20)).await;
    // What the real gimbald would get, for the tests to compare.
    if let Job::Deb(file, _) | Job::AppImage(file, _) | Job::Tar { path: file, .. } = job {
        std::fs::copy(&**file, dir.join("received")).map_err(|e| e.to_string())?;
    }
    let outcome = match job {
        Job::Deb(_, p) if p.control.package == "broken" => Outcome {
            ok: false,
            message:
                "Couldn't install broken. Nothing was changed. The build log is under Details."
                    .into(),
        },
        Job::Deb(_, p) => {
            let c = &p.control;
            apps.upsert(DebApp {
                id: c.package.clone(),
                version: c.version.clone(),
                maintainer: c.maintainer.clone(),
                summary: c.summary.clone(),
                file: gm_core::deb::store_file_name(c),
                sha256: "00".repeat(32),
                size: p.size,
                url: None,
                depends: c.depends.clone(),
                mode: gm_core::apps::Mode::Patch,
                mode_chosen: false,
                updated_by: None,
            });
            Outcome {
                ok: true,
                message: format!("Installed {}, version {}.", c.package, c.version),
            }
        }
        Job::AppImage(_, p) if p.meta.id == "broken" => Outcome {
            ok: false,
            message: format!(
                "Couldn't install {}. Nothing was changed. The build log is under Details.",
                p.meta.name
            ),
        },
        Job::AppImage(_, p) => {
            let m = &p.meta;
            apps.upsert_appimage(AppImageApp {
                id: m.id.clone(),
                name: m.name.clone(),
                version: m.version.clone(),
                publisher: m.publisher.clone(),
                summary: m.summary.clone(),
                file: gm_core::appimage::store_file_name(&m.id, &m.version),
                sha256: "00".repeat(32),
                size: p.size,
                url: p.url.clone(),
                update_info: p.update_info.clone(),
            });
            Outcome {
                ok: true,
                message: format!("Installed {}, version {}.", m.name, m.version),
            }
        }
        Job::Tar {
            id,
            name,
            version,
            publisher,
            summary,
            size,
            url,
            format,
            program,
            add_menu,
            ..
        } => {
            let fmt = match format.as_str() {
                "tar" => gm_core::tarapp::TarFormat::Tar,
                "tar.gz" => gm_core::tarapp::TarFormat::TarGz,
                "tar.xz" => gm_core::tarapp::TarFormat::TarXz,
                "tar.bz2" => gm_core::tarapp::TarFormat::TarBz2,
                _ => gm_core::tarapp::TarFormat::TarZst,
            };
            apps.upsert_tar(gm_core::apps::TarApp {
                id: id.clone(),
                name: name.clone(),
                version: version.clone(),
                publisher: publisher.clone(),
                summary: summary.clone(),
                file: gm_core::tarapp::store_file_name(id, version, fmt),
                sha256: "00".repeat(32),
                size: *size,
                url: (!url.is_empty()).then(|| url.clone()),
                mode: gm_core::apps::Mode::Patch,
                program: program.clone(),
                menu: add_menu.then(|| gm_core::apps::TarMenu {
                    name: name.clone(),
                    ..Default::default()
                }),
            });
            Outcome {
                ok: true,
                message: format!("Installed {name}, version {version}."),
            }
        }
        Job::UpdateAppImage { id, available, .. } => match apps.appimage(id).cloned() {
            Some(mut a) => {
                a.version = available.version.clone();
                a.url = Some(available.url.clone());
                apps.upsert_appimage(a);
                Outcome {
                    ok: true,
                    message: format!("Installed {id}, version {}.", available.version),
                }
            }
            None => Outcome {
                ok: false,
                message: format!("“{id}” isn't installed."),
            },
        },
        Job::Nix {
            attr,
            name,
            version,
            instead_of,
            channel,
        } => {
            // As gimbald: the chosen track's version; R takes none.
            let data = crate::versions_ui::fake_data(dir);
            let versions =
                gm_core::versions::versions_for(attr, false, &data.index, &data.packages);
            let version = versions
                .as_ref()
                .map(|v| v.of(*channel).to_string())
                .unwrap_or_else(|| version.clone());
            apps.upsert_nix(NixApp {
                attr: attr.clone(),
                name: name.clone(),
                version: version.clone(),
                instead_of: instead_of.clone(),
                channel: versions.map(|_| *channel),
                ..NixApp::default()
            });
            Outcome {
                ok: true,
                message: format!("Installed {name}, version {version}, from NixOS."),
            }
        }
        Job::Recipe {
            id,
            name,
            instead_of,
            channel,
        } => {
            let new = apps.recipe(id).is_none();
            apps.add_recipe_user(id, name, &fake_user(), instead_of);
            if new
                && crate::versions_ui::fake_data(dir)
                    .index
                    .recipes
                    .get(id)
                    .is_some_and(|r| !r.package.is_empty())
            {
                apps.set_channel(id, *channel);
            }
            Outcome {
                ok: true,
                message: format!("Set up {name}."),
            }
        }
        Job::SetChannels {
            apps: wanted,
            apply,
            ..
        } => {
            for (id, c) in wanted {
                apps.set_channel(id, *c);
            }
            Outcome {
                ok: true,
                message: if *apply {
                    "Changed.".into()
                } else {
                    "They will be most up to date after the next Gimbal OS update.".into()
                },
            }
        }
        // A package that doesn't build: the tests' way to fail it.
        Job::Translated(t) if t.packages.iter().any(|p| p == "failsbuild") => Outcome {
            ok: false,
            message: format!(
                "Couldn't install the packages {} needs. Nothing was changed.",
                t.name
            ),
        },
        Job::Translated(t) => {
            apps.upsert_translated(t.clone());
            Outcome {
                ok: true,
                message: format!("Installed the packages {} needs.", t.name),
            }
        }
        // gimbald's checks, as the stand-in.
        Job::Flake(f) => match gm_core::flake::entry_problem(f) {
            Some(problem) => Outcome {
                ok: false,
                message: problem,
            },
            None => {
                let updated = apps.upsert_flake(f.clone()).is_some();
                Outcome {
                    ok: true,
                    message: if updated {
                        format!("Updated {}.", f.name)
                    } else {
                        format!("Installed {} from its project's own recipe.", f.name)
                    },
                }
            }
        },
        Job::Remove(id) => {
            if apps.remove(id).is_some()
                || apps.remove_appimage(id).is_some()
                || apps.remove_tar(id).is_some()
                || apps.remove_nix(id).is_some()
                || apps.remove_translated(id).is_some()
                || apps.remove_flake(id).is_some()
                || apps.remove_recipe_user(id, &fake_user()).is_some()
            {
                Outcome {
                    ok: true,
                    message: format!("Removed {id}."),
                }
            } else {
                Outcome {
                    ok: false,
                    message: format!("“{id}” isn't installed."),
                }
            }
        }
        Job::InstallFlatpak { .. } | Job::UpdateFlatpak { .. } | Job::RemoveFlatpak { .. } => {
            Outcome {
                ok: false,
                message: "Flatpak changes don't go through gimbald.".into(),
            }
        }
        Job::UpdatePinned {
            id, name, version, ..
        } => {
            let pinned_path = dir.join(gm_core::pinned::FILE_NAME);
            let text = std::fs::read_to_string(&pinned_path).ok();
            let mut pinned = gm_core::pinned::parse(text.as_deref());
            if let Some(entry) = pinned.get_mut(id) {
                entry.version = version.clone();
                let _ = std::fs::write(&pinned_path, gm_core::pinned::to_json(&pinned));
            }
            if let Some(n) = apps.nixpkgs.iter_mut().find(|n| &n.attr == id) {
                n.version = version.clone();
            }
            Outcome {
                ok: true,
                message: if version.is_empty() {
                    format!("{name} is updated and still pinned.")
                } else {
                    format!("{name} is updated to version {version} and still pinned.")
                },
            }
        }
        Job::UpdateMaya { .. } => Outcome {
            ok: false,
            message: "Maya's updates don't go through gimbald.".into(),
        },

        // The stand-in "downloads": a file name with "wrong" in it is
        // another package; `latest/<id>` holds what "Check now" finds.
        Job::UpdateDeb {
            id,
            name,
            available,
            downloaded,
            ..
        } => {
            let _ = append_line(
                &dir.join("deb-jobs.log"),
                &format!("update {id} {}", available.version),
            );
            if let Some(f) = downloaded {
                // As on the system: the weekly download is deleted.
                let _ = std::fs::remove_file(f);
            }
            match apps.deb(id).cloned() {
                _ if available.file_name.contains("wrong") => Outcome {
                    ok: false,
                    message: format!(
                        "The download wasn't what Gimbal expected (it's wrong-package, not {id}), so nothing was installed."
                    ),
                },
                Some(mut d) => {
                    d.version = available.version.clone();
                    d.url = Some(available.url.clone());
                    apps.upsert(d);
                    Outcome {
                        ok: true,
                        message: format!("{name} is updated to version {}.", available.version),
                    }
                }
                None => Outcome {
                    ok: false,
                    message: format!("“{id}” isn't installed."),
                },
            }
        }
        Job::CheckDebNow {
            id,
            name,
            installed,
            ..
        } => {
            let found = std::fs::read_to_string(dir.join("latest").join(id))
                .unwrap_or_default()
                .trim()
                .to_string();
            if !gm_core::debver::is_newer(&found, installed) {
                Outcome {
                    ok: true,
                    message: format!("You already have the latest version of {name} ({found})."),
                }
            } else if let Some(mut d) = apps.deb(id).cloned() {
                d.version = found.clone();
                apps.upsert(d);
                Outcome {
                    ok: true,
                    message: format!("{name} is updated to version {found}."),
                }
            } else {
                Outcome {
                    ok: false,
                    message: format!("“{id}” isn't installed."),
                }
            }
        }
        Job::Apply => Outcome {
            ok: true,
            message: "The system is rebuilt.".into(),
        },
        // The stand-in: "no-fhs" doesn't build in compatibility mode.
        Job::SetDebMode { id, fhs, .. } => match apps.deb(id).cloned() {
            Some(_) if *fhs && id == "no-fhs" => Outcome {
                ok: false,
                message: format!(
                    "Couldn't switch {id} to compatibility mode. Nothing was changed. The build log is under Details."
                ),
            },
            Some(mut d) => {
                d.mode = if *fhs {
                    gm_core::apps::Mode::Fhs
                } else {
                    gm_core::apps::Mode::Patch
                };
                d.mode_chosen = *fhs;
                apps.upsert(d);
                Outcome {
                    ok: true,
                    message: format!("{id} now runs in another mode."),
                }
            }
            None => Outcome {
                ok: false,
                message: format!("“{id}” isn't an imported .deb."),
            },
        },
        Job::SystemUpdate { .. }
        | Job::GoBack { .. }
        | Job::KnownGood { .. }
        | Job::SetHistory(_)
        | Job::DeleteHistory
        | Job::RemoveSystems { .. }
        | Job::CollectGarbage
        | Job::FreeSnapshots { .. }
        | Job::AddDrive { .. }
        | Job::RemoveDrive { .. }
        | Job::SetKeyboard { .. }
        | Job::SetPower(_)
        | Job::SetComputer(_)
        | Job::SetSharing(_)
        | Job::SetFirewall(_)
        | Job::SetGaming(_)
        | Job::RestoreChoices { .. }
        | Job::SetSharingPassword(_)
        | Job::SetUsers { .. } => {
            unreachable!("handled above")
        }
    };
    if outcome.ok {
        std::fs::write(&path, apps.to_json()).map_err(|e| e.to_string())?;
        // M45: a pinned .deb/AppImage stays pinned at its new version.
        if let Job::UpdateDeb { id, available, .. } | Job::UpdateAppImage { id, available, .. } =
            job
        {
            let pinned_path = dir.join(gm_core::pinned::FILE_NAME);
            let text = std::fs::read_to_string(&pinned_path).ok();
            let mut pinned = gm_core::pinned::parse(text.as_deref());
            if let Some(entry) = pinned.get_mut(id) {
                entry.version = available.version.clone();
                let _ = std::fs::write(&pinned_path, gm_core::pinned::to_json(&pinned));
            }
        }
    }
    on(Event::Log(outcome.message.clone()));
    Ok(outcome)
}

/// The mark asked for before an update didn't work, so the update didn't
/// start (M55).
fn not_updated(marked: Outcome) -> Outcome {
    Outcome {
        ok: false,
        message: format!("{} Gimbal OS wasn't updated.", marked.message),
    }
}

/// The tests' stand-in for gimbald's `Update` (P5e): `flake.lock` moves
/// to `remote-rev`; a `kernel-needed` file (holding a version) is the
/// kernel guard, passed by `keep_kernel`, which writes `kernel-skip.json`;
/// a `space-short` file ("NEED FREE" in bytes) is M37's space check.
/// The prepared record goes after an update, as gimbald's does.
fn fake_system_update(dir: &Path, keep_kernel: bool) -> Outcome {
    let fail = |message: String| Outcome { ok: false, message };
    let lock_path = dir.join("flake.lock");
    let Ok(lock) = std::fs::read_to_string(&lock_path) else {
        return fail("The system's flake.lock is missing.".into());
    };
    let Some(current) = gm_core::sysupdate::parse_lock(&lock) else {
        return fail("The system's flake.lock can't be read.".into());
    };
    let Ok(next) = std::fs::read_to_string(dir.join("remote-rev")) else {
        return fail("Couldn't reach Gimbal OS's repository.".into());
    };
    let next = next.trim().to_string();
    if next == current.rev {
        return Outcome {
            ok: true,
            message: format!("Gimbal OS is already up to date ({}).", current.short()),
        };
    }
    if let Ok(kernel) = std::fs::read_to_string(dir.join("kernel-needed")) {
        if !keep_kernel {
            return fail(gm_core::sysupdate::kernel_message(kernel.trim(), "7.3.6"));
        }
        let _ = std::fs::write(
            dir.join("kernel-skip.json"),
            gm_core::sysupdate::keep_kernel_json(kernel.trim(), "7.3.6", "nixpkgs-rev", "sha256-x"),
        );
    }
    if let Ok(short) = std::fs::read_to_string(dir.join("space-short")) {
        let mut n = short
            .split_whitespace()
            .filter_map(|w| w.parse::<u64>().ok());
        if let (Some(need), Some(free)) = (n.next(), n.next()) {
            return fail(gm_core::sysupdate::space_update_message(
                gm_core::sysupdate::Space { need, free },
            ));
        }
    }
    if std::fs::write(&lock_path, lock.replace(&current.rev, &next)).is_err() {
        return fail("Couldn't write flake.lock.".into());
    }
    let _ = std::fs::remove_file(dir.join("prepared").join("state.json"));
    Outcome {
        ok: true,
        message: format!(
            "Gimbal OS is updated from {} to {}.",
            current.short(),
            next.get(..7).unwrap_or(&next)
        ),
    }
}

/// The account the tests' gimbald acts for.
pub(crate) fn fake_user() -> String {
    std::env::var("USER").unwrap_or_else(|_| "tester".into())
}

// ---- Install commands (P6a) ---------------------------------------------

/// "Install from a command…": paste the command (or the link) a web page
/// gives. Nothing is downloaded or run here; the link is matched against
/// gimbal-nix's index.
pub fn open_command(page: &Rc<AppsPage>) {
    set_note(page, "", false);
    let dialog = adw::AlertDialog::builder()
        .heading("Install from a command")
        .body("Paste the install command from the app's web page, for example curl -fsSL https://… | bash, just its link, or any other install command. Gimbal checks whether it knows that installer; nothing is run yet.")
        .default_response("check")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let entry = adw::EntryRow::builder()
        .title("Command or link")
        .activates_default(true)
        .build();
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.append(&entry);
    dialog.set_extra_child(Some(&list));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("check", "Check");
    dialog.set_response_appearance("check", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("check", false);
    let d = dialog.clone();
    entry.connect_changed(move |e| {
        // M48 E1: any command that runs something, link or not.
        d.set_response_enabled("check", gm_core::command::runs_something(&e.text()));
    });
    let form = Rc::new(CommandForm {
        dialog: dialog.clone(),
        entry,
    });
    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.command.replace(None);
        if response == "check" {
            check_command(&p, &f.entry.text());
        }
    });
    page.command.replace(Some(form));
    present(page, &dialog);
}

/// Copies a command to the clipboard, for running in a terminal.
fn copy(text: &str) {
    if let Some(display) = gtk::gdk::Display::default() {
        display.clipboard().set_text(text);
    }
}

/// A pasted command: the NixOS choice for a known installer, or the "not
/// known yet" note.
pub fn check_command(page: &Rc<AppsPage>, text: &str) {
    page.command_app.replace(None);
    page.from_folder.replace(None);
    check_command_for(page, text);
}

/// `check_command` for an app Gimbal knows by name (the welcome's install
/// commands): the sandbox's questions say which app they're about.
pub fn check_command_named(page: &Rc<AppsPage>, text: &str, app: &str) {
    page.command_app.replace(Some(app.to_string()));
    check_command_for(page, text);
}

/// What an install command installs, when it's one of a welcome app's
/// ways ("It installs Hermes's desktop app…", M36); empty otherwise.
pub(crate) fn command_way(command: &str) -> &'static str {
    gm_core::starter_apps::LIST
        .iter()
        .find(|a| a.runs(command.trim()))
        .and_then(|a| a.variant_of(command.trim()))
        .map_or("", |v| v.line)
}

fn check_command_for(page: &Rc<AppsPage>, text: &str) {
    let text = text.trim().to_string();
    let index = page.source.index();
    if let Some((key, app)) = index.for_command(&text) {
        return show_command_choice(page, key.to_string(), app.clone(), text);
    }
    if let Some((id, recipe)) = index.recipe_for_command(&text) {
        return show_recipe_choice(page, id.to_string(), recipe.clone(), text);
    }
    // M49: a project's own flake (or a repo that has one).
    if crate::flake_ui::offer(page, &text) {
        return;
    }
    show_unknown_command(page, text);
}

fn show_command_choice(page: &Rc<AppsPage>, key: String, app: nixindex::Entry, command: String) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("“{}” is available from NixOS", app.name))
        .default_response("install")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let choice = gtk::ListBox::new();
    choice.add_css_class("boxed-list");
    choice.set_selection_mode(gtk::SelectionMode::None);
    let use_nix = gtk::CheckButton::new();
    let use_vendor = gtk::CheckButton::new();
    use_vendor.set_group(Some(&use_nix));
    use_nix.set_active(true);
    let nix_row = adw::ActionRow::builder()
        .title(format!("NixOS version — {} · Recommended", app.version))
        .subtitle("Comes from NixOS, uses the system's own libraries, and is packaged and tested by NixOS. Usually the better choice.")
        .subtitle_lines(0)
        .use_markup(false)
        .activatable_widget(&use_nix)
        .build();
    nix_row.add_prefix(&use_nix);
    let updates = if app.self_updating {
        "It updates itself, usually sooner than the NixOS version. "
    } else {
        ""
    };
    let link = key.split_whitespace().next().unwrap_or(&key);
    let vendor_text = if app.distro.is_empty() {
        format!(
            "Installs into your home folder from {link}. {updates}Gimbal runs it in a sandbox first and shows you what it would install."
        )
    } else {
        // It installs with another Linux's package manager, as root.
        "Adds the vendor's package source for Ubuntu and installs from it as root, which Gimbal OS can't use. Gimbal runs it in a sandbox as Ubuntu and shows you the Gimbal OS packages it comes to.".to_string()
    };
    let vendor_row = adw::ActionRow::builder()
        .title("The vendor's installer")
        .subtitle(vendor_text)
        .subtitle_lines(0)
        .use_markup(false)
        .activatable_widget(&use_vendor)
        .build();
    vendor_row.add_prefix(&use_vendor);
    choice.append(&nix_row);
    choice.append(&vendor_row);
    content.append(&choice);
    if gm_core::command::parse(&command).uses_sudo {
        content.append(&small(
            "This command uses sudo. Gimbal never runs install scripts as root: the parts that need it are written down, not run.",
            "warning",
        ));
    }
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("install", "Install");
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    let d = dialog.clone();
    use_nix.connect_toggled(move |b| {
        d.set_response_label(
            "install",
            if b.is_active() { "Install" } else { "Continue" },
        );
    });
    let form = Rc::new(CommandChoice {
        dialog: dialog.clone(),
        key,
        app,
        command,
        use_nix,
        use_vendor,
        vendor_row: vendor_row.clone(),
    });
    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.command_choice.replace(None);
        if response != "install" {
            return;
        }
        if f.use_nix.is_active() {
            run(
                &p,
                Job::Nix {
                    attr: f.app.attr.clone(),
                    name: f.app.name.clone(),
                    version: f.app.version.clone(),
                    instead_of: f.key.clone(),
                    channel: crate::versions_ui::default_channel(&p),
                },
            );
        } else {
            let distro = match f.app.distro.as_str() {
                "ubuntu" => gm_core::sandbox::Distro::Ubuntu,
                _ => gm_core::sandbox::Distro::ThisSystem,
            };
            crate::sandbox_ui::start(&p, &f.command, distro);
        }
    });
    page.command_choice.replace(Some(form));
    present(page, &dialog);
}

/// A verified recipe's offer (P6c1): set the app up with NixOS settings,
/// or still try the vendor's installer in the sandbox.
fn show_recipe_choice(
    page: &Rc<AppsPage>,
    id: String,
    recipe: gm_core::nixindex::Recipe,
    command: String,
) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Set up “{}” the Gimbal way?", recipe.name))
        .body(&recipe.summary)
        .default_response("setup")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    for change in &recipe.changes {
        let row = adw::ActionRow::builder()
            .title(change)
            .use_markup(false)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name("object-select-symbolic"));
        list.append(&row);
    }
    content.append(&list);
    content.append(&small(
        &format!(
            "The vendor's installer expects a Linux with apt, so it can't set {} up on Gimbal OS. This recipe does the same with Gimbal OS settings, checked by Gimbal, and Remove undoes it. Your password is asked for.",
            recipe.name
        ),
        "dim-label",
    ));
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("vendor", "Try the vendor's installer");
    dialog.add_response("setup", "Set up");
    dialog.set_response_appearance("setup", adw::ResponseAppearance::Suggested);
    let p = page.clone();
    let key = gm_core::command::parse(&command)
        .urls
        .first()
        .map(|u| gm_core::command::normalize(u))
        .unwrap_or_default();
    dialog.connect_response(None, move |_, response| {
        p.recipe_choice.replace(None);
        match response {
            "setup" => run(
                &p,
                Job::Recipe {
                    id: id.clone(),
                    name: recipe.name.clone(),
                    instead_of: key.clone(),
                    channel: crate::versions_ui::default_channel(&p),
                },
            ),
            "vendor" => {
                let distro = match recipe.distro.as_str() {
                    "ubuntu" => gm_core::sandbox::Distro::Ubuntu,
                    _ => gm_core::sandbox::Distro::ThisSystem,
                };
                crate::sandbox_ui::start(&p, &command, distro);
            }
            _ => {}
        }
    });
    page.recipe_choice.replace(Some(dialog.clone()));
    present(page, &dialog);
}

pub(crate) fn show_unknown_command(page: &Rc<AppsPage>, command: String) {
    let parsed = gm_core::command::parse(&command);
    let mut body = String::from(
        "Gimbal doesn't know this installer, so it runs it once in a sandbox first: a throwaway home folder, the rest of the system read-only, and a fake sudo that only writes down what it's asked. Nothing on your computer changes until you've seen what it did and chosen Install.\n\nThe script can use the internet while it runs.",
    );
    if parsed.uses_sudo {
        body.push_str("\n\nThis one uses sudo, so it probably expects a different Linux. The parts that need root are written down, not run.");
    }
    // M48 E2: where it comes from when there's no web link.
    if parsed.urls.is_empty() {
        body = format!(
            "From a command (no web link), so Gimbal can't match it to an installer it knows.\n\n{body}"
        );
    }
    let way = command_way(&command);
    if !way.is_empty() {
        body = format!("{way}\n\n{body}");
    }
    let heading = match page.command_app.borrow().as_deref() {
        Some(app) => format!("Install {app}? Its installer runs in a sandbox first"),
        None => "Try this installer in a sandbox?".to_string(),
    };
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .default_response("sandbox")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("copy", "Copy the command");
    dialog.add_response("sandbox", "Try it in a sandbox");
    dialog.set_response_appearance("sandbox", adw::ResponseAppearance::Suggested);
    let p = page.clone();
    dialog.connect_response(None, move |_, response| {
        p.unknown.replace(None);
        match response {
            "copy" => {
                copy(&command);
                set_note(&p, "Copied the command.", false);
            }
            "sandbox" => {
                crate::sandbox_ui::start(&p, &command, gm_core::sandbox::Distro::ThisSystem)
            }
            _ => {}
        }
    });
    page.unknown.replace(Some(dialog.clone()));
    present(page, &dialog);
}
