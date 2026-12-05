// SPDX-License-Identifier: GPL-3.0-or-later
//! One search for apps across NixOS and Flathub (gimbal-manager-prompts/
//! P5b-flatpaks-and-search.md, part 3). The box sits above "Installed by
//! you"; while it has text, the results take the lists' place: one row per
//! app with the kinds it comes in (F10, F12), then "More from NixOS" for
//! other matching packages. Picking an app with both kinds shows the
//! NixOS-first choice (F13); a Flatpak goes on to its preview (F8).
//!
//! The index (`gm_core::search`) is built off the main thread from Flathub's
//! catalog, gimbal-nix's index and the NixOS package list, whenever the
//! catalog is read.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::search::{App, Hit, Installed, Results, SearchIndex};

use crate::apps_page::{self, AppsPage, Job, Source};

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
    /// The open choice between kinds (F13), for the handlers and tests.
    pub choice: RefCell<Option<Rc<ChoiceForm>>>,
    /// The open NixOS-only confirmation.
    pub nix_confirm: RefCell<Option<adw::AlertDialog>>,
    /// The open "Set up?" for a recipe without a Flatpak.
    pub recipe_dialog: RefCell<Option<adw::AlertDialog>>,
}

/// The NixOS-or-Flatpak choice (F13).
#[cfg_attr(not(test), allow(dead_code))]
pub struct ChoiceForm {
    pub dialog: adw::AlertDialog,
    pub app: App,
    pub use_nix: gtk::CheckButton,
    pub use_flatpak: gtk::CheckButton,
    pub comparison: gtk::Label,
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
            choice: RefCell::default(),
            nix_confirm: RefCell::default(),
            recipe_dialog: RefCell::default(),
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
            SearchIndex::build(&catalog, &index, &packages)
        })
        .await;
        if let Ok(built) = built {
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

fn installed_now(page: &AppsPage) -> (Vec<String>, Vec<String>) {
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
    )
}

/// Shows the results for the box's text, or the lists when it's empty.
pub fn show(page: &Rc<AppsPage>) {
    let s = &page.search;
    let text = s.entry.text().to_string();
    let searching = !text.trim().is_empty();
    page.installed_group.set_visible(!searching);
    if searching {
        page.home_group.set_visible(false);
        page.found_group.set_visible(false);
    } else {
        crate::sandbox_ui::refresh_home(page);
    }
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
    let (nix, flatpak) = installed_now(page);
    let recipes = my_recipes(page);
    let results = index.query(
        &text,
        Installed {
            nix: &nix,
            flatpak: &flatpak,
            recipes: &recipes,
        },
    );
    s.status.set_visible(results.apps.is_empty());
    s.status
        .set_label(&format!("No apps found for “{}”.", text.trim()));
    s.results.set_visible(!results.apps.is_empty());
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

fn result_row(page: &Rc<AppsPage>, hit: &Hit) -> adw::ActionRow {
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
    let hit = hit.clone();
    row.connect_activated(move |_| open(&p, &hit));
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
        .build();
    let installed = page.apps.borrow().nix(&pkg.attr).is_some();
    if installed {
        let label = gtk::Label::new(Some("Installed"));
        label.add_css_class("dim-label");
        row.add_suffix(&label);
    } else {
        let button = gtk::Button::builder()
            .label("Install")
            .valign(gtk::Align::Center)
            .build();
        button.set_widget_name(&format!("install-nix-{}", pkg.attr));
        let p = page.clone();
        let nix = gm_core::search::NixKind {
            attr: pkg.attr.clone(),
            name: pkg.pname.clone(),
            version: pkg.version.clone(),
            description: pkg.description.clone(),
            unfree: pkg.unfree,
        };
        button.connect_clicked(move |_| confirm_nix(&p, &nix, ""));
        row.add_suffix(&button);
    }
    page.search.more_rows.borrow_mut().push(row.clone());
    row
}

/// An app picked from the results: its one kind, or the choice (F13).
pub fn open(page: &Rc<AppsPage>, hit: &Hit) {
    let app = &hit.app;
    if let Some(recipe) = &app.recipe {
        match &app.flatpak {
            Some(_) if !hit.installed() => show_choice(page, app),
            Some(f) if hit.flatpak_installed => {
                crate::flatpak_ui::open_flatpak(page, &f.id, &f.branch)
            }
            _ if hit.nix_installed => {
                apps_page::set_note(page, &format!("{} is already set up.", app.name), false)
            }
            _ => show_recipe(page, recipe, ""),
        }
        return;
    }
    match (&app.nix, &app.flatpak) {
        (Some(_), Some(_)) if !hit.installed() => show_choice(page, app),
        (Some(_), Some(f)) if hit.flatpak_installed => {
            crate::flatpak_ui::open_flatpak(page, &f.id, &f.branch)
        }
        (Some(_), _) if hit.nix_installed => {
            apps_page::set_note(page, &format!("{} is already installed.", app.name), false);
        }
        (Some(nix), None) => confirm_nix(page, nix, ""),
        (_, Some(f)) => crate::flatpak_ui::open_flatpak(page, &f.id, &f.branch),
        (None, None) => {}
    }
}

/// "The Flatpak is newer" or "The NixOS version is as new or newer".
pub fn comparison_line(flatpak_version: &str, nix_version: &str) -> &'static str {
    match gm_core::nixindex::compare(flatpak_version, nix_version) {
        Some(std::cmp::Ordering::Greater) => {
            "The Flatpak is newer. Choose it if you need what's new."
        }
        Some(_) => "The NixOS version is as new or newer.",
        None => "",
    }
}

fn show_choice(page: &Rc<AppsPage>, app: &App) {
    let Some(f) = &app.flatpak else {
        return;
    };
    if app.nix.is_none() && app.recipe.is_none() {
        return;
    }
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Install “{}”", app.name))
        .body("It comes two ways. Pick one.")
        .default_response("next")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let choice = gtk::ListBox::new();
    choice.add_css_class("boxed-list");
    choice.set_selection_mode(gtk::SelectionMode::None);
    let use_nix = gtk::CheckButton::new();
    let use_flatpak = gtk::CheckButton::new();
    use_flatpak.set_group(Some(&use_nix));
    use_nix.set_active(true);
    let (nix_title, nix_subtitle) = match (&app.nix, &app.recipe) {
        (Some(nix), _) => {
            let mut title = format!("NixOS version — {} · Recommended", nix.version);
            if nix.unfree {
                title.push_str(" · Not open source");
            }
            (
                title,
                "Updates with Gimbal OS, uses the system's own libraries, and is packaged and tested by NixOS. Usually the better choice.".to_string(),
            )
        }
        (None, Some(r)) => (
            "NixOS, set up by Gimbal · Recommended".to_string(),
            format!(
                "{}. Updates with Gimbal OS, and Remove undoes it.",
                r.changes.join(". ")
            ),
        ),
        (None, None) => return,
    };
    let nix_row = adw::ActionRow::builder()
        .title(nix_title)
        .subtitle(nix_subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .activatable_widget(&use_nix)
        .build();
    nix_row.add_prefix(&use_nix);
    let mut flatpak_title = format!("Flatpak — {}, {}", f.version, f.from_developer());
    if f.verified {
        flatpak_title.push_str(" · Verified by Flathub");
    }
    let flatpak_row = adw::ActionRow::builder()
        .title(flatpak_title)
        .subtitle("From Flathub. Runs in Flatpak's sandbox and updates from Gimbal Manager. You'll see what it can reach before it's installed.")
        .subtitle_lines(0)
        .use_markup(false)
        .activatable_widget(&use_flatpak)
        .build();
    flatpak_row.add_prefix(&use_flatpak);
    choice.append(&nix_row);
    choice.append(&flatpak_row);
    content.append(&choice);
    let comparison = apps_page::small(
        app.nix
            .as_ref()
            .map(|nix| comparison_line(&f.version, &nix.version))
            .unwrap_or(""),
        "dim-label",
    );
    content.append(&comparison);
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("next", "Install");
    dialog.set_response_appearance("next", adw::ResponseAppearance::Suggested);
    let form = Rc::new(ChoiceForm {
        dialog: dialog.clone(),
        app: app.clone(),
        use_nix: use_nix.clone(),
        use_flatpak,
        comparison,
    });
    // The Flatpak goes on to its own preview first (F8).
    let f2 = form.clone();
    use_nix.connect_toggled(move |b| {
        f2.dialog
            .set_response_label("next", if b.is_active() { "Install" } else { "Next" });
    });
    let p = page.clone();
    let f = form.clone();
    dialog.connect_response(None, move |_, response| {
        p.search.choice.replace(None);
        if response != "next" {
            return;
        }
        let Some(flatpak) = &f.app.flatpak else {
            return;
        };
        if f.use_nix.is_active()
            && let Some(r) = &f.app.recipe
        {
            set_up_recipe(&p, r, &flatpak.id);
        } else if f.use_nix.is_active()
            && let Some(nix) = &f.app.nix
        {
            install_nix(&p, nix, &flatpak.id, &f.app.name);
        } else {
            crate::flatpak_ui::open_flatpak(&p, &flatpak.id, &flatpak.branch);
        }
    });
    page.search.choice.replace(Some(form));
    apps_page::present(page, &dialog);
}

fn install_nix(page: &Rc<AppsPage>, nix: &gm_core::search::NixKind, instead_of: &str, name: &str) {
    apps_page::run(
        page,
        Job::Nix {
            attr: nix.attr.clone(),
            name: name.to_string(),
            version: nix.version.clone(),
            instead_of: instead_of.to_string(),
        },
    );
}

fn set_up_recipe(page: &Rc<AppsPage>, r: &gm_core::search::RecipeKind, instead_of: &str) {
    apps_page::run(
        page,
        Job::Recipe {
            id: r.id.clone(),
            name: r.name.clone(),
            instead_of: instead_of.to_string(),
        },
    );
}

/// A recipe with no Flatpak (Docker, Tailscale): what it changes, then
/// "Set up".
fn show_recipe(page: &Rc<AppsPage>, r: &gm_core::search::RecipeKind, instead_of: &str) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Set up “{}”?", r.name))
        .body(&r.summary)
        .default_response("setup")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    for change in &r.changes {
        let row = adw::ActionRow::builder()
            .title(change)
            .use_markup(false)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name("object-select-symbolic"));
        list.append(&row);
    }
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.append(&list);
    content.append(&apps_page::small(
        "Gimbal does this with NixOS settings, and Remove undoes it. Your password is asked for.",
        "dim-label",
    ));
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("setup", "Set up");
    dialog.set_response_appearance("setup", adw::ResponseAppearance::Suggested);
    let p = page.clone();
    let r2 = r.clone();
    let instead_of = instead_of.to_string();
    dialog.connect_response(None, move |_, response| {
        p.search.recipe_dialog.replace(None);
        if response == "setup" {
            set_up_recipe(&p, &r2, &instead_of);
        }
    });
    page.search.recipe_dialog.replace(Some(dialog.clone()));
    apps_page::present(page, &dialog);
}

/// A NixOS app with nothing to choose between: say what it is, then install.
fn confirm_nix(page: &Rc<AppsPage>, nix: &gm_core::search::NixKind, instead_of: &str) {
    let mut body = if nix.description.is_empty() {
        format!(
            "Version {}, from NixOS. It updates with Gimbal OS.",
            nix.version
        )
    } else {
        format!(
            "{}.\nVersion {}, from NixOS. It updates with Gimbal OS.",
            nix.description.trim_end_matches('.'),
            nix.version
        )
    };
    if nix.unfree {
        body.push_str(" It isn't open source.");
    }
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Install “{}”?", nix.name))
        .body(body)
        .default_response("install")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("install", "Install");
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    let p = page.clone();
    let nix = nix.clone();
    let instead_of = instead_of.to_string();
    dialog.connect_response(None, move |_, response| {
        p.search.nix_confirm.replace(None);
        if response == "install" {
            install_nix(&p, &nix, &instead_of, &nix.name);
        }
    });
    page.search.nix_confirm.replace(Some(dialog.clone()));
    apps_page::present(page, &dialog);
}

/// F15: what an installed Flatpak is also installed as, if anything.
pub fn installed_twin_of_flatpak(page: &AppsPage, id: &str) -> Option<String> {
    let index = page.search.index.borrow().clone()?;
    let app = index.for_flatpak(id)?;
    if let Some(r) = &app.recipe {
        return my_recipes(page)
            .contains(&r.id)
            .then(|| "the NixOS version".to_string());
    }
    let attr = app.nix.as_ref()?.attr.clone();
    page.apps
        .borrow()
        .nix(&attr)
        .map(|_| "the NixOS version".to_string())
}

/// F15: whether an installed NixOS app's Flatpak is installed too.
pub fn flatpak_twin_installed(page: &AppsPage, attr: &str) -> bool {
    let Some(index) = page.search.index.borrow().clone() else {
        return false;
    };
    let Some(id) = index
        .for_attr(attr)
        .and_then(|a| a.flatpak.as_ref())
        .map(|f| f.id.clone())
    else {
        return false;
    };
    page.flatpaks.borrow().iter().any(|f| f.id == id)
}

/// F15 for recipes: whether a recipe's Flatpak is installed too.
pub fn flatpak_twin_of_recipe_installed(page: &AppsPage, id: &str) -> bool {
    let Some(index) = page.search.index.borrow().clone() else {
        return false;
    };
    let Some(fid) = index
        .for_recipe(id)
        .and_then(|a| a.flatpak.as_ref())
        .map(|f| f.id.clone())
    else {
        return false;
    };
    page.flatpaks.borrow().iter().any(|f| f.id == fid)
}
