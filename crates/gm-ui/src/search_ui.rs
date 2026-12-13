// SPDX-License-Identifier: GPL-3.0-or-later
//! One search for apps across NixOS and Flathub (gimbal-manager-prompts/
//! P5b-flatpaks-and-search.md, part 3). The box sits above "Installed by
//! you"; while it has text, the results take the lists' place: one row per
//! app with the kinds it comes in (F10, F12), then "More from NixOS" for
//! other matching packages. Picking an app or a package opens its page
//! (P5c, G1), where its kinds are offered, NixOS first (D13).
//!
//! The index (`gm_core::search`) is built off the main thread from Flathub's
//! catalog, gimbal-nix's index and the NixOS package list, whenever the
//! catalog is read.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::search::{Hit, Installed, Results, SearchIndex};

use crate::apps_page::{self, AppsPage, Source};

/// The search's widgets and state.
pub struct SearchUi {
    pub entry_group: adw::PreferencesGroup,
    pub entry: gtk::SearchEntry,
    pub results_group: adw::PreferencesGroup,
    pub results: gtk::ListBox,
    /// "Nothing found" and "Search isn't ready yet".
    pub status: gtk::Label,
    pub more_group: adw::PreferencesGroup,
    pub more: adw::ExpanderRow,
    /// The rows added to `more`, so they can be taken out again.
    pub more_rows: RefCell<Vec<adw::ActionRow>>,
    pub index: RefCell<Option<Rc<SearchIndex>>>,
    /// The last results shown (for the tests).
    pub last: RefCell<Results>,
}

impl SearchUi {
    pub fn new() -> SearchUi {
        let entry = gtk::SearchEntry::builder()
            .placeholder_text("Search for apps")
            .hexpand(true)
            .build();
        entry.set_widget_name("search-apps");
        let entry_group = adw::PreferencesGroup::new();
        entry_group.add(&entry);
        let results = gtk::ListBox::new();
        results.add_css_class("boxed-list");
        results.set_selection_mode(gtk::SelectionMode::None);
        let status = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .build();
        status.add_css_class("dim-label");
        let results_group = adw::PreferencesGroup::builder()
            .title("Apps")
            .description("NixOS versions are recommended: they update with Gimbal OS.")
            .visible(false)
            .build();
        results_group.add(&status);
        results_group.add(&results);
        let more = adw::ExpanderRow::builder()
            .title("More from NixOS")
            .subtitle("Other packages, such as command-line tools")
            .expanded(false)
            .build();
        let more_list = gtk::ListBox::new();
        more_list.add_css_class("boxed-list");
        more_list.set_selection_mode(gtk::SelectionMode::None);
        more_list.append(&more);
        let more_group = adw::PreferencesGroup::builder().visible(false).build();
        more_group.add(&more_list);
        SearchUi {
            entry_group,
            entry,
            results_group,
            results,
            status,
            more_group,
            more,
            more_rows: RefCell::default(),
            index: RefCell::default(),
            last: RefCell::default(),
        }
    }
}

/// Wires the box: results as you type (GTK's search delay), Escape clears.
pub fn connect(page: &Rc<AppsPage>) {
    let weak = Rc::downgrade(page);
    page.search.entry.connect_search_changed(move |_| {
        if let Some(p) = weak.upgrade() {
            show(&p);
        }
    });
    page.search.entry.connect_stop_search(|e| e.set_text(""));
}

/// Rebuilds the index off the main thread from what's been read, then shows
/// the current query again.
pub fn rebuild(page: &Rc<AppsPage>) {
    // A plain copy: the build runs on another thread.
    let catalog: Vec<gm_core::catalog::CatalogApp> = page.catalog.borrow().as_ref().clone();
    let index = page.source.index();
    let list_path = match &page.source {
        Source::System => std::path::PathBuf::from(gm_core::packages::PATH),
        Source::Fake(dir) => dir.join("nixpkgs-packages.json"),
    };
    let p = page.clone();
    glib::spawn_future_local(async move {
        let built = gio::spawn_blocking(move || {
            let packages = gm_core::packages::PackageList::parse(
                std::fs::read_to_string(&list_path).ok().as_deref(),
            );
            let built = SearchIndex::build(&catalog, &index, &packages);
            // M41: both versions of each app come from these.
            (built, crate::versions_ui::Data { index, packages })
        })
        .await;
        if let Ok((built, data)) = built {
            p.versions_data.replace(Some(Rc::new(data)));
            p.search.index.replace(Some(Rc::new(built)));
            show(&p);
            apps_page::draw(&p);
        }
    });
}

/// The account recipes are set up for: gimbald records the caller's name.
fn me(page: &AppsPage) -> String {
    match &page.source {
        Source::Fake(_) => std::env::var("USER").unwrap_or_else(|_| "tester".into()),
        Source::System => glib::user_name().to_string_lossy().to_string(),
    }
}

/// Recipes set up for this account.
fn my_recipes(page: &AppsPage) -> Vec<String> {
    let me = me(page);
    page.apps
        .borrow()
        .recipes
        .iter()
        .filter(|r| r.users.contains(&me))
        .map(|r| r.id.clone())
        .collect()
}

/// What's installed, as ids: NixOS attributes, Flatpaks, my recipes.
pub(crate) fn installed_ids(page: &AppsPage) -> (Vec<String>, Vec<String>, Vec<String>) {
    (
        page.apps
            .borrow()
            .nixpkgs
            .iter()
            .map(|n| n.attr.clone())
            .collect(),
        page.flatpaks
            .borrow()
            .iter()
            .map(|f| f.id.clone())
            .collect(),
        my_recipes(page),
    )
}

/// The "Browse" group shows with the list, once the index has Flathub's
/// categories to browse.
pub fn show_browse(page: &AppsPage) {
    let searching = !page.search.entry.text().trim().is_empty();
    let ready = page.search.index.borrow().is_some() && !page.catalog.borrow().is_empty();
    page.browse_group.set_visible(!searching && ready);
    page.starter_group.set_visible(!searching);
}

/// Shows the results for the box's text, or the lists when it's empty.
pub fn show(page: &Rc<AppsPage>) {
    let s = &page.search;
    let text = s.entry.text().to_string();
    let searching = !text.trim().is_empty();
    // The installed lists are in the Library tab (S4) and stay as they are.
    show_browse(page);
    s.results_group.set_visible(searching);
    while let Some(child) = s.results.first_child() {
        s.results.remove(&child);
    }
    clear_more(page);
    if !searching {
        s.more_group.set_visible(false);
        s.last.replace(Results::default());
        return;
    }
    let Some(index) = s.index.borrow().clone() else {
        s.status.set_label("Search is getting ready…");
        s.status.set_visible(true);
        s.results.set_visible(false);
        s.more_group.set_visible(false);
        return;
    };
    let (nix, flatpak, recipes) = installed_ids(page);
    let results = index.query(
        &text,
        Installed {
            nix: &nix,
            flatpak: &flatpak,
            recipes: &recipes,
        },
    );
    // The welcome's apps Gimbal installs its own way (Hermes, RStudio…)
    // aren't in the index; they're found by name (0.39.2).
    let extras = gm_core::starter_apps::store_extras(&text);
    let found = !results.apps.is_empty() || !extras.is_empty();
    s.status.set_visible(!found);
    s.status
        .set_label(&format!("No apps found for “{}”.", text.trim()));
    s.results.set_visible(found);
    for app in &extras {
        s.results.append(&starter_row(app));
    }
    for hit in &results.apps {
        s.results.append(&result_row(page, hit));
    }
    s.more_group
        .set_visible(!results.more_from_nixos.is_empty());
    s.more.set_subtitle(&format!(
        "{} other {} matching “{}”, such as command-line tools",
        results.more_from_nixos.len(),
        if results.more_from_nixos.len() == 1 {
            "package"
        } else {
            "packages"
        },
        text.trim()
    ));
    for p in &results.more_from_nixos {
        s.more.add_row(&more_row(page, p));
    }
    s.last.replace(results);
}

fn clear_more(page: &AppsPage) {
    for r in page.search.more_rows.borrow_mut().drain(..) {
        page.search.more.remove(&r);
    }
}

/// A welcome app found by name: it opens the welcome's list with the app
/// ticked, where it installs from its own source.
fn starter_row(app: &'static gm_core::starter_apps::StarterApp) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(app.name)
        .subtitle(format!("{} · {}", app.source.label(), app.line))
        .subtitle_lines(2)
        .use_markup(false)
        .activatable(true)
        .build();
    row.set_widget_name(&format!("store-starter-{}", app.id));
    row.add_prefix(&gtk::Image::from_icon_name(
        "application-x-executable-symbolic",
    ));
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let id = app.id;
    row.connect_activated(move |row| {
        let _ = row.activate_action("app.welcome-apps", Some(&id.to_variant()));
    });
    row
}

pub(crate) fn result_row(page: &Rc<AppsPage>, hit: &Hit) -> adw::ActionRow {
    let app = &hit.app;
    let mut subtitle = app.kinds();
    if !app.summary.is_empty() {
        subtitle = format!("{subtitle} · {}", app.summary);
    }
    let row = adw::ActionRow::builder()
        .title(&app.name)
        .subtitle(subtitle)
        .subtitle_lines(2)
        .use_markup(false)
        .activatable(true)
        .build();
    row.add_prefix(&crate::flatpak_ui::icon(page, app.flatpak.as_ref()));
    if hit.installed() {
        let label = gtk::Label::new(Some("Installed"));
        label.add_css_class("dim-label");
        row.add_suffix(&label);
    }
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let p = page.clone();
    let app = hit.app.clone();
    row.connect_activated(move |_| crate::app_page::open(&p, app.clone()));
    row
}

fn more_row(page: &Rc<AppsPage>, pkg: &gm_core::packages::Package) -> adw::ActionRow {
    let mut subtitle = pkg.version.clone();
    if !pkg.description.is_empty() {
        subtitle = format!("{subtitle} · {}", pkg.description);
    }
    if pkg.unfree {
        subtitle.push_str(" · Not open source");
    }
    let row = adw::ActionRow::builder()
        .title(&pkg.attr)
        .subtitle(subtitle)
        .use_markup(false)
        .activatable(true)
        .build();
    row.set_widget_name(&format!("more-{}", pkg.attr));
    if page.apps.borrow().nix(&pkg.attr).is_some() {
        let label = gtk::Label::new(Some("Installed"));
        label.add_css_class("dim-label");
        row.add_suffix(&label);
    }
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let p = page.clone();
    let pkg = pkg.clone();
    row.connect_activated(move |_| {
        let index = p.search.index.borrow().clone();
        if let Some(index) = index {
            crate::app_page::open(&p, index.app_for_package(&pkg));
        }
    });
    page.search.more_rows.borrow_mut().push(row.clone());
    row
}
