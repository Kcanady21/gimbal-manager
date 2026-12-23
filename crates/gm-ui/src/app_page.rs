// SPDX-License-Identifier: GPL-3.0-or-later
//! One page per app (gimbal-manager-prompts/P5c-one-page-per-app.md): what
//! the app is, its screenshots, every kind it comes in with the recommended
//! one first (D13), and "About". Installing, switching kinds, updating and
//! removing happen here (G1, G5-G8). Also browsing by category (G13).
//!
//! The rules live in `gm_core::page`; this is a view of it. Pages are
//! pushed onto the Apps tab's `AdwNavigationView` (G2).
//!
//! In the tests (`Source::Fake(dir)`): screenshots come from `dir/shots/`,
//! desktop files for Open from `dir/applications/`, and links that would
//! open in the browser are recorded in `dir/opened.log`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::catalog::{Block, Span};
use gm_core::page::{self as model, Button, DebCheck, Kind, KindRow, Page, State, instead_of};
use gm_core::search::{App, Category, Have, Installed};

use crate::apps_page::{self, AppsPage, Job, Source};

/// What Flathub said about the app's Flatpak (G5), fetched when the page
/// opens.
#[derive(Debug, Clone, PartialEq)]
pub enum Remote {
    Checking,
    Got { size: String, access: Vec<String> },
    Failed,
    NoFlathub,
}

/// The open app page, for the handlers and the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub struct AppPage {
    pub nav_page: adw::NavigationPage,
    /// The tab it's pushed in: the Store's or the Library's (S4).
    pub nav: adw::NavigationView,
    pub app: RefCell<App>,
    pub model: RefCell<Option<Page>>,
    pub icon: gtk::Image,
    pub developer: gtk::Label,
    pub summary: gtk::Label,
    pub shots_group: adw::PreferencesGroup,
    pub carousel: adw::Carousel,
    pub kinds: gtk::ListBox,
    pub status: gtk::Label,
    pub about_group: adw::PreferencesGroup,
    pub remote: RefCell<Remote>,
    /// The kinds whose rows are expanded, kept across redraws.
    pub expanded: RefCell<HashSet<Kind>>,
    /// The open large screenshot.
    pub large: RefCell<Option<adw::Dialog>>,
    /// M41: the version picked on this page before installing; `None`
    /// is the person's default.
    pub channel: std::cell::Cell<Option<gm_core::apps::Channel>>,
    /// The NixOS row was opened once to show both versions; after that
    /// it stays as the person leaves it.
    pub versions_opened: std::cell::Cell<bool>,
}

/// A category page, for the tests.
#[cfg_attr(not(test), allow(dead_code))]
pub struct CategoryPage {
    pub nav_page: adw::NavigationPage,
    pub list: gtk::ListBox,
    /// Rows still to add (added a few at a time, so the page opens at once).
    pub pending: std::cell::Cell<usize>,
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Nix => "nix",
        Kind::Recipe => "recipe",
        Kind::Deb => "deb",
        Kind::AppImage => "appimage",
        Kind::Tar => "tar",
        Kind::Flatpak => "flatpak",
        Kind::Translated => "translated",
        Kind::Flake => "flake",
    }
}

/// A toolbar page with a flat header: the back button and the title.
fn nav_page(title: &str, tag: &str, child: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    header.add_css_class("flat");
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(child));
    adw::NavigationPage::builder()
        .title(title)
        .tag(tag)
        .child(&view)
        .build()
}

/// What's installed now.
fn with_have<R>(page: &AppsPage, f: impl FnOnce(&Have<'_>) -> R) -> R {
    let apps = page.apps.borrow();
    let flatpaks = page.flatpaks.borrow();
    f(&Have {
        apps: &apps,
        flatpaks: &flatpaks,
    })
}

/// Opens an app's page in the Store.
pub fn open(page: &Rc<AppsPage>, app: App) {
    open_in(page, app, &page.nav);
}

/// Opens an app's page in a tab's own pages. One app page is open at a
/// time: one left open in the other tab is closed.
pub fn open_in(page: &Rc<AppsPage>, app: App, in_nav: &adw::NavigationView) {
    let old = page.app_page.borrow().clone();
    if let Some(old) = old
        && old.nav != *in_nav
        && old.nav.visible_page().as_ref() == Some(&old.nav_page)
    {
        old.nav.pop();
    }
    let app = match page.search.index.borrow().clone() {
        Some(index) => with_have(page, |have| index.with_imports(app, have)),
        None => app,
    };
    let icon = gtk::Image::builder().pixel_size(96).build();
    let name = gtk::Label::builder()
        .label(&app.name)
        .wrap(true)
        .xalign(0.0)
        .build();
    name.add_css_class("title-1");
    let developer = gtk::Label::builder().wrap(true).xalign(0.0).build();
    developer.add_css_class("dim-label");
    let summary = gtk::Label::builder().wrap(true).xalign(0.0).build();
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .valign(gtk::Align::Center)
        .build();
    text.append(&name);
    text.append(&developer);
    text.append(&summary);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    header.append(&icon);
    header.append(&text);
    let header_group = adw::PreferencesGroup::new();
    header_group.add(&header);

    let carousel = adw::Carousel::builder()
        .spacing(12)
        .allow_scroll_wheel(true)
        .height_request(360)
        .build();
    let dots = adw::CarouselIndicatorDots::builder()
        .carousel(&carousel)
        .build();
    let shots_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    shots_box.append(&carousel);
    shots_box.append(&dots);
    let shots_group = adw::PreferencesGroup::builder().visible(false).build();
    shots_group.add(&shots_box);

    let kinds = gtk::ListBox::new();
    kinds.add_css_class("boxed-list");
    kinds.set_selection_mode(gtk::SelectionMode::None);
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.add_css_class("dim-label");
    let kinds_group = adw::PreferencesGroup::builder()
        .title("Ways to install")
        .description("The recommended one updates with Gimbal OS where it can.")
        .build();
    kinds_group.add(&status);
    kinds_group.add(&kinds);
    let about_group = adw::PreferencesGroup::builder().title("About").build();

    let content = adw::PreferencesPage::new();
    content.add(&header_group);
    content.add(&shots_group);
    content.add(&kinds_group);
    content.add(&about_group);
    let nav = nav_page(&app.name, "app", &content);

    let remote = if app.flatpak.is_some() {
        Remote::Checking
    } else {
        Remote::Failed
    };
    let ap = Rc::new(AppPage {
        nav_page: nav,
        nav: in_nav.clone(),
        app: RefCell::new(app),
        model: RefCell::default(),
        icon,
        developer,
        summary,
        shots_group,
        carousel,
        kinds,
        status,
        about_group,
        remote: RefCell::new(remote),
        expanded: RefCell::default(),
        large: RefCell::default(),
        channel: std::cell::Cell::new(None),
        versions_opened: std::cell::Cell::new(false),
    });
    page.app_page.replace(Some(ap.clone()));
    draw(page, &ap);
    draw_about(page, &ap);
    set_icon(page, &ap);
    in_nav.push(&ap.nav_page);
    fetch_remote(page, &ap);
    fetch_shots(page, &ap);
}

/// Redraws the open page (after a job, a Flatpak change, update results).
pub fn redraw(page: &Rc<AppsPage>) {
    let open = page.app_page.borrow().clone();
    if let Some(ap) = open {
        draw(page, &ap);
    }
}

/// Forgets a page the view took off (back).
pub fn popped(page: &AppsPage, nav_page: &adw::NavigationPage) {
    let mine = page
        .app_page
        .borrow()
        .as_ref()
        .is_some_and(|ap| ap.nav_page == *nav_page);
    if mine {
        page.app_page.replace(None);
    }
    let category = page
        .category_page
        .borrow()
        .as_ref()
        .is_some_and(|c| c.nav_page == *nav_page);
    if category {
        page.category_page.replace(None);
    }
}

fn appimage_versions(page: &AppsPage) -> std::collections::BTreeMap<String, String> {
    page.updates
        .borrow()
        .iter()
        .filter_map(|(id, c)| {
            c.available
                .as_ref()
                .map(|a| (id.clone(), a.version.clone()))
        })
        .collect()
}

/// What the page shows about each imported `.deb`'s updates (P5d): where
/// it's checked (known even before the first check) and what was found.
fn deb_infos(page: &AppsPage) -> std::collections::BTreeMap<String, model::DebInfo> {
    let index = page.source.index();
    let hand_list = index.deb_updates;
    let bridge = index.apt_bridge;
    let saved = gm_system::deb_update::read_sources(&page.source.deb_sources());
    let own = page.source.own_updaters(&page.apps.borrow().debs);
    let known = gm_core::deb_update::Known {
        hand_list: &hand_list,
        saved: &saved,
        own: &own,
    };
    let checks = page.deb_checks.borrow();
    page.apps
        .borrow()
        .debs
        .iter()
        .map(|d| {
            let q = gm_core::deb_update::query(d, known);
            let info = model::DebInfo {
                source: q.as_ref().map(|q| q.source.describe()),
                weekly: q.as_ref().is_some_and(|q| q.source.is_fixed()),
                available: checks
                    .get(&d.id)
                    .and_then(|c| c.available.as_ref())
                    .map(|a| a.version.clone()),
                error: checks.get(&d.id).and_then(|c| c.error.clone()),
                updated_by: d.updated_by.as_ref().map(|b| {
                    bridge
                        .get(b)
                        .map(|x| x.name.clone())
                        .unwrap_or_else(|| b.clone())
                }),
            };
            (d.id.clone(), info)
        })
        .collect()
}

fn tar_infos(page: &AppsPage) -> std::collections::BTreeMap<String, model::DebInfo> {
    let saved = gm_system::deb_update::read_sources(&page.source.deb_sources());
    let checks = page.tar_checks.borrow();
    page.apps
        .borrow()
        .tars
        .iter()
        .map(|t| {
            let repo = gm_system::deb_update::tar_github_repo(t, &saved);
            let available = checks.get(&t.id).and_then(|c| c.newer_version.clone());
            let info = model::DebInfo {
                source: repo.map(|r| format!("GitHub ({r})")),
                weekly: false,
                available,
                error: None,
                updated_by: None,
            };
            (t.id.clone(), info)
        })
        .collect()
}

fn build_model(page: &AppsPage, ap: &AppPage) -> Page {
    let mut app = ap.app.borrow().clone();
    if let Some(index) = page.search.index.borrow().clone() {
        app = with_have(page, |have| index.with_imports(app, have));
        ap.app.replace(app.clone());
    }
    let flatpak = crate::flatpak_ui::pending_updates(page);
    let appimage = appimage_versions(page);
    let deb = deb_infos(page);
    let tar = tar_infos(page);
    let flake = crate::flake_ui::found_versions(page);
    with_have(page, |have| {
        model::build(
            &app,
            have,
            &model::Updates {
                flatpak: &flatpak,
                appimage: &appimage,
                deb: &deb,
                tar: &tar,
                flake: &flake,
            },
        )
    })
}

fn draw(page: &Rc<AppsPage>, ap: &Rc<AppPage>) {
    // Keep what's expanded.
    {
        let mut expanded = ap.expanded.borrow_mut();
        let mut child = ap.kinds.first_child();
        while let Some(c) = child {
            if let Ok(row) = c.clone().downcast::<adw::ExpanderRow>()
                && let Some(kind) = kind_of(&row)
            {
                if row.is_expanded() {
                    expanded.insert(kind);
                } else {
                    expanded.remove(&kind);
                }
            }
            child = c.next_sibling();
        }
    }
    while let Some(child) = ap.kinds.first_child() {
        ap.kinds.remove(&child);
    }
    let m = build_model(page, ap);
    ap.developer.set_label(&m.developer);
    ap.developer.set_visible(!m.developer.is_empty());
    ap.summary.set_label(&m.summary);
    ap.summary.set_visible(!m.summary.is_empty());
    ap.status.set_visible(m.kinds.is_empty());
    ap.status.set_label(
        "Nothing of this app is installed any more, and Gimbal can't install it from here.",
    );
    ap.kinds.set_visible(!m.kinds.is_empty());
    for k in &m.kinds {
        ap.kinds.append(&kind_row(page, ap, &m, k));
    }
    ap.model.replace(Some(m));
}

fn kind_of(row: &adw::ExpanderRow) -> Option<Kind> {
    let name = row.widget_name();
    [
        Kind::Nix,
        Kind::Recipe,
        Kind::Deb,
        Kind::AppImage,
        Kind::Tar,
        Kind::Flatpak,
        Kind::Translated,
    ]
    .into_iter()
    .find(|k| name == format!("kind-{}", kind_name(*k)))
}

fn line_row(text: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(text)
        .title_lines(0)
        .use_markup(false)
        .build()
}

fn button(label: &str, name: String, suggested: bool) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(label)
        .valign(gtk::Align::Center)
        .build();
    b.set_widget_name(&name);
    if suggested {
        b.add_css_class("suggested-action");
    }
    b
}

fn kind_row(page: &Rc<AppsPage>, ap: &Rc<AppPage>, m: &Page, k: &KindRow) -> adw::ExpanderRow {
    let mut subtitle = k.subtitle.clone();
    match &k.state {
        State::Installed => subtitle = format!("Installed · {subtitle}"),
        State::UpdateAvailable(v) => {
            subtitle = format!("Installed · {subtitle} · Update available: version {v}")
        }
        State::NotInstalled => {}
    }
    if let Some(sw) = gm_core::auto_update::switch_for(k.kind, &k.id) {
        subtitle.push_str(&crate::pinned_ui::suffix(page, sw, &k.id, &k.version));
        subtitle.push_str(&crate::pinned_ui::result_suffix(page, sw, &k.id));
    }
    // M50 F1: the screener's result when it was installed.
    if k.state.installed() {
        let screened_kind = match k.kind {
            Kind::Deb => Some(gm_core::screen::Kind::Deb),
            Kind::AppImage => Some(gm_core::screen::Kind::AppImage),
            Kind::Tar => Some(gm_core::screen::Kind::Tar),
            Kind::Flake => Some(gm_core::screen::Kind::Flake),
            _ => None,
        };
        if let Some(sk) = screened_kind
            && let Some(saved) = crate::screen_ui::kept(page, sk, &k.id)
        {
            subtitle.push_str(&format!("\n{}", gm_core::screen::checked_line(&saved)));
        }
    }
    let row = adw::ExpanderRow::builder()
        .title(&k.title)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    let name = kind_name(k.kind);
    row.set_widget_name(&format!("kind-{name}"));
    // An expander row puts each new suffix to the left of the ones before,
    // so they're added right to left: Remove, Open, Update, the main
    // button, then "Recommended".
    let flathub_missing = k.kind == Kind::Flatpak && *ap.remote.borrow() == Remote::NoFlathub;
    if k.state.installed() {
        let b = button("Remove", format!("remove-{name}"), false);
        let (p, k2, app_name) = (page.clone(), k.clone(), m.name.clone());
        b.connect_clicked(move |_| remove(&p, &k2, &app_name));
        row.add_suffix(&b);
        if launcher(page, ap, k).is_some() {
            let b = button("Open", format!("open-{name}"), false);
            let (p, a, k2) = (page.clone(), ap.clone(), k.clone());
            b.connect_clicked(move |_| {
                if let Err(e) = launch(&p, &a, &k2) {
                    apps_page::set_note(&p, &e, true);
                }
            });
            row.add_suffix(&b);
        }
        if k.kind == Kind::Deb {
            deb_buttons(page, ap, m, k, &row);
        }
        if k.kind == Kind::Tar {
            crate::tar_ui::tar_app_buttons(page, m, k, &row);
        }
        // Project Maya (HANDOFF-17): its models can move to another drive.
        if k.kind == Kind::Recipe && k.id == gm_core::maya_setup::RECIPE {
            let b = button("Move models…", "maya-move".into(), false);
            let p = page.clone();
            b.connect_clicked(move |_| crate::maya_setup_ui::move_models(&p));
            row.add_suffix(&b);
        }
        // M49 D3, D4: a flake app's update (built here first) and its branch.
        if k.kind == Kind::Flake {
            if matches!(k.state, State::UpdateAvailable(_)) {
                let b = button("Update", format!("update-{name}"), true);
                let (p, id) = (page.clone(), k.id.clone());
                b.connect_clicked(move |_| crate::flake_ui::update(&p, &id));
                row.add_suffix(&b);
            }
            let b = button("Follow branch…", format!("flake-branch-{name}"), false);
            let (p, id) = (page.clone(), k.id.clone());
            b.connect_clicked(move |_| crate::flake_ui::follow_branch(&p, &id));
            row.add_suffix(&b);
        }
        if let State::UpdateAvailable(v) = &k.state
            && matches!(k.kind, Kind::Flatpak | Kind::AppImage | Kind::Deb)
        {
            let b = button("Update", format!("update-{name}"), true);
            let (p, k2, v, app_name) = (page.clone(), k.clone(), v.clone(), m.name.clone());
            b.connect_clicked(move |_| update(&p, &k2, &v, &app_name));
            row.add_suffix(&b);
        }
    }
    match k.button {
        Button::Install => {
            let b = button("Install", format!("install-{name}"), k.recommended);
            b.set_sensitive(!flathub_missing);
            let (p, a, kind) = (page.clone(), ap.clone(), k.kind);
            b.connect_clicked(move |_| install(&p, &a, kind));
            row.add_suffix(&b);
        }
        Button::SwitchTo => {
            let b = button("Switch to this", format!("switch-{name}"), false);
            b.set_sensitive(!flathub_missing);
            let (p, a, kind) = (page.clone(), ap.clone(), k.kind);
            b.connect_clicked(move |_| confirm_switch(&p, &a, kind));
            row.add_suffix(&b);
        }
        Button::None => {}
    }
    if k.recommended {
        let label = gtk::Label::new(Some("Recommended"));
        label.add_css_class("accent");
        label.add_css_class("caption-heading");
        row.add_suffix(&label);
    }
    for line in &k.details {
        row.add_row(&line_row(line));
    }
    // M41: which version, before and after installing.
    if matches!(k.kind, Kind::Nix | Kind::Recipe) {
        version_rows(page, ap, m, k, &row);
    }
    // M51 F1: its room.
    if k.state.installed() && matches!(k.kind, Kind::Deb | Kind::AppImage | Kind::Tar | Kind::Flake)
    {
        row.add_row(&crate::room_ui::page_row(page, &k.id, &m.name));
    }
    // M40, M45: every Library kind has "Update automatically" (off pins).
    if k.state.installed()
        && let Some(kind) = gm_core::auto_update::switch_for(k.kind, &k.id)
    {
        row.add_row(&auto_switch(page, kind, &k.id, name));
    }
    if k.kind == Kind::Flatpak {
        match &*ap.remote.borrow() {
            Remote::Checking => row.add_row(&line_row("Checking with Flathub…")),
            Remote::NoFlathub => row.add_row(&line_row(
                "Flathub isn't set up yet. Gimbal sets it up the next time you're online.",
            )),
            Remote::Failed => row.add_row(&line_row(
                "Couldn't reach Flathub to check what this app can reach.",
            )),
            Remote::Got { size, access } => {
                if !size.is_empty() {
                    row.add_row(&line_row(&format!("Download size: {size}")));
                }
                if !access.is_empty() {
                    let mut text = String::from("What it can reach:");
                    for a in access {
                        text.push_str("\n• ");
                        text.push_str(a);
                    }
                    let r = line_row(&text);
                    r.set_widget_name("access");
                    row.add_row(&r);
                }
            }
        }
        if !k.comparison.is_empty() {
            row.add_row(&line_row(&k.comparison));
        }
        if !k.state.installed() {
            row.add_row(&line_row(
                "Flatpaks come from Flathub, not Gimbal OS. They run in Flatpak's sandbox with the access their developer chose.",
            ));
        }
    }
    row.set_expanded(ap.expanded.borrow().contains(&k.kind));
    row
}

/// "Update automatically" (M40): saved to `auto-update.json` at once; the
/// Library's rows follow.
fn auto_switch(
    page: &Rc<AppsPage>,
    kind: gm_core::auto_update::Switch,
    id: &str,
    name: &str,
) -> adw::SwitchRow {
    use gm_core::auto_update as au;
    let row = adw::SwitchRow::builder()
        .title(au::SWITCH_TITLE)
        .subtitle(kind.subtitle())
        .subtitle_lines(0)
        .active(page.auto.borrow().is_on(kind, id))
        .sensitive(!crate::pinned_ui::is_in_flight(page, id))
        .build();
    row.set_widget_name(&format!("auto-update-{name}"));
    let (p, id) = (page.clone(), id.to_string());
    row.connect_active_notify(move |r| {
        let on = r.is_active();
        apps_page::set_auto(&p, kind, &id, on);
    });
    row
}

// ---- Installing, switching, updating, removing (G6-G8) ------------------

/// M41 (B2, B3): the NixOS row's version. Not installed: both versions
/// to pick from when they differ, the default preselected, or a small
/// "Version" picker when they're the same (it decides future updates).
/// Installed: its track and "Switch to …", or the held notice.
fn version_rows(
    page: &Rc<AppsPage>,
    ap: &Rc<AppPage>,
    m: &Page,
    k: &KindRow,
    row: &adw::ExpanderRow,
) {
    use gm_core::apps::Channel;
    use gm_core::versions as v;
    let recipe = k.kind == Kind::Recipe;
    let Some(versions) = crate::versions_ui::versions_of(page, &k.id, recipe) else {
        return;
    };
    let default = crate::versions_ui::default_channel(page);
    if !k.state.installed() {
        let offer = v::offer(&versions, default);
        let chosen = ap.channel.get().unwrap_or(offer.preselected);
        // The row says the version it will install (the model's is the
        // stable one).
        let s = row.subtitle().replacen(
            &format!("Version {} ", versions.stable),
            &format!("Version {} ", versions.of(chosen)),
            1,
        );
        row.set_subtitle(&s);
        if offer.same {
            let model = gtk::StringList::new(&[v::LATEST, v::STABLE]);
            let picker = adw::ComboRow::builder()
                .title("Version")
                .subtitle("Decides which version future updates bring.")
                .use_markup(false)
                .model(&model)
                .selected(if chosen == Channel::Latest { 0 } else { 1 })
                .build();
            picker.set_widget_name("version-picker");
            let a = ap.clone();
            picker.connect_selected_notify(move |p| {
                a.channel.set(Some(if p.selected() == 0 {
                    Channel::Latest
                } else {
                    Channel::Stable
                }));
            });
            row.add_row(&picker);
        } else {
            let mut first: Option<gtk::CheckButton> = None;
            for (c, label) in &offer.choices {
                let check = gtk::CheckButton::new();
                check.set_valign(gtk::Align::Center);
                if let Some(f) = &first {
                    check.set_group(Some(f));
                } else {
                    first = Some(check.clone());
                }
                check.set_active(*c == chosen);
                let choice = adw::ActionRow::builder()
                    .title(label)
                    .subtitle(match c {
                        Channel::Latest => "New versions within a week or so",
                        Channel::Stable => "Only fixes until Gimbal OS's next big update",
                    })
                    .use_markup(false)
                    .activatable_widget(&check)
                    .build();
                choice.add_prefix(&check);
                choice.set_widget_name(match c {
                    Channel::Latest => "version-latest",
                    Channel::Stable => "version-stable",
                });
                let (a, r, c, ver) = (ap.clone(), row.clone(), *c, versions.of(*c).to_string());
                let old = versions.clone();
                check.connect_toggled(move |b| {
                    if !b.is_active() {
                        return;
                    }
                    a.channel.set(Some(c));
                    let other = old.of(match c {
                        Channel::Latest => Channel::Stable,
                        Channel::Stable => Channel::Latest,
                    });
                    let s = r.subtitle().replacen(
                        &format!("Version {other} "),
                        &format!("Version {ver} "),
                        1,
                    );
                    r.set_subtitle(&s);
                });
                row.add_row(&choice);
            }
            // Both versions are the point of the row: shown open, the first
            // time.
            if !ap.versions_opened.replace(true) {
                ap.expanded.borrow_mut().insert(k.kind);
            }
        }
        return;
    }
    let apps = page.apps.borrow().clone();
    let track = apps.channel_of(&k.id).unwrap_or_default();
    if let Some(h) = page.held.borrow().get(&k.id).cloned() {
        let line = line_row(&v::held_notice(&m.name, &h));
        line.set_widget_name("version-held");
        if let Some(b) = crate::versions_ui::details_button(page, &k.id, &m.name) {
            line.add_suffix(&b);
        }
        row.add_row(&line);
    }
    let line = line_row(&v::track_label(track, versions.of(track)));
    line.set_widget_name("version-track");
    let other = match track {
        Channel::Latest => Channel::Stable,
        Channel::Stable => Channel::Latest,
    };
    let b = button(v::switch_label(other), "version-switch".into(), false);
    let (p, id, name) = (page.clone(), k.id.clone(), m.name.clone());
    b.connect_clicked(move |_| {
        apps_page::run(
            &p,
            Job::SetChannels {
                apps: vec![(id.clone(), other)],
                apply: true,
                name: format!("{name}'s version"),
            },
        );
    });
    line.add_suffix(&b);
    row.add_row(&line);
}

fn install_job(app: &App, m: &Page, kind: Kind, channel: gm_core::apps::Channel) -> Option<Job> {
    let k = m.row(kind)?;
    match kind {
        Kind::Nix => Some(Job::Nix {
            attr: k.id.clone(),
            name: app.name.clone(),
            version: k.version.clone(),
            instead_of: instead_of(app),
            channel,
        }),
        Kind::Recipe => Some(Job::Recipe {
            id: k.id.clone(),
            name: app.name.clone(),
            instead_of: instead_of(app),
            channel,
        }),
        Kind::Flatpak => Some(Job::InstallFlatpak {
            id: k.id.clone(),
            name: app.name.clone(),
            branch: app
                .flatpak
                .as_ref()
                .map(|f| f.branch.clone())
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| "stable".into()),
        }),
        _ => None,
    }
}

/// The job that removes an installed kind (no question asked: the switch's
/// own dialog asked).
fn remove_job(page: &AppsPage, k: &KindRow, name: &str) -> Option<Job> {
    match k.kind {
        Kind::Flatpak => {
            let app = page
                .flatpaks
                .borrow()
                .iter()
                .find(|f| f.id == k.id)
                .cloned()?;
            Some(Job::RemoveFlatpak {
                app,
                name: name.to_string(),
                delete_data: false,
            })
        }
        _ => Some(Job::Remove(k.id.clone())),
    }
}

fn install(page: &Rc<AppsPage>, ap: &Rc<AppPage>, kind: Kind) {
    let app = ap.app.borrow().clone();
    let Some(m) = ap.model.borrow().clone() else {
        return;
    };
    if let Some(job) = install_job(
        &app,
        &m,
        kind,
        ap.channel
            .get()
            .unwrap_or_else(|| crate::versions_ui::default_channel(page)),
    ) {
        apps_page::run(page, job);
    }
}

/// G8: install this kind, then remove the installed ones.
fn confirm_switch(page: &Rc<AppsPage>, ap: &Rc<AppPage>, kind: Kind) {
    let app = ap.app.borrow().clone();
    let Some(m) = ap.model.borrow().clone() else {
        return;
    };
    let Some(new) = m.row(kind).cloned() else {
        return;
    };
    let old: Vec<KindRow> = m.installed().into_iter().cloned().collect();
    let olds: Vec<&str> = old.iter().map(|k| k.the()).collect();
    let mut body = format!(
        "Gimbal installs {}, then removes {}.",
        new.the(),
        join_and(&olds)
    );
    let flatpak_id = app
        .flatpak
        .as_ref()
        .map(|f| f.id.clone())
        .unwrap_or_default();
    if old.iter().any(|k| k.kind == Kind::Flatpak) {
        body.push_str(&format!(
            " The Flatpak's settings and files stay in your home folder (~/.var/app/{flatpak_id}), but {} keeps its own and may not use them.",
            new.the()
        ));
    } else if new.kind == Kind::Flatpak {
        body.push_str(&format!(
            " Your settings stay in your home folder, but the Flatpak keeps its own (~/.var/app/{flatpak_id}) and may not use them."
        ));
    }
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Switch {} to {}?", app.name, new.the()))
        .body(body)
        .default_response("switch")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("both", "Install both");
    dialog.add_response("switch", "Switch");
    dialog.set_response_appearance("switch", adw::ResponseAppearance::Suggested);
    let p = page.clone();
    let channel = ap
        .channel
        .get()
        .unwrap_or_else(|| crate::versions_ui::default_channel(page));
    dialog.connect_response(None, move |_, response| {
        p.switch_dialog.replace(None);
        let Some(job) = install_job(&app, &m, kind, channel) else {
            return;
        };
        match response {
            "both" => apps_page::run(&p, job),
            "switch" => {
                let removes: Vec<Job> = old
                    .iter()
                    .filter_map(|k| remove_job(&p, k, &app.name))
                    .collect();
                let olds: Vec<&str> = old.iter().map(|k| k.the()).collect();
                apps_page::run_switch(
                    &p,
                    job,
                    removes,
                    format!("{} is now {}.", app.name, new.the()),
                    format!("{} is still installed.", capitalize(&join_and(&olds))),
                );
            }
            _ => {}
        }
    });
    page.switch_dialog.replace(Some(dialog.clone()));
    apps_page::present(page, &dialog);
}

fn join_and(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn capitalize(text: &str) -> String {
    let mut c = text.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn update(page: &Rc<AppsPage>, k: &KindRow, version: &str, name: &str) {
    match k.kind {
        Kind::Flatpak => {
            let app = page
                .flatpaks
                .borrow()
                .iter()
                .find(|f| f.id == k.id)
                .cloned();
            if let Some(app) = app {
                apps_page::run(
                    page,
                    Job::UpdateFlatpak {
                        app: Some(app),
                        name: name.to_string(),
                        version: version.to_string(),
                        pinned: false,
                    },
                );
            }
        }
        Kind::Deb => {
            let available = page
                .deb_checks
                .borrow()
                .get(&k.id)
                .and_then(|c| c.available.clone());
            if let Some(available) = available {
                let job = apps_page::update_deb_job(page, &k.id, name, available);
                apps_page::run(page, job);
            }
        }
        Kind::AppImage => {
            let available = page
                .updates
                .borrow()
                .get(&k.id)
                .and_then(|c| c.available.clone());
            if let Some(available) = available {
                apps_page::run(
                    page,
                    Job::UpdateAppImage {
                        id: k.id.clone(),
                        name: name.to_string(),
                        available,
                    },
                );
            }
        }
        _ => {}
    }
}

fn remove(page: &Rc<AppsPage>, k: &KindRow, name: &str) {
    match k.kind {
        Kind::Flatpak => {
            let app = page
                .flatpaks
                .borrow()
                .iter()
                .find(|f| f.id == k.id)
                .cloned();
            if let Some(app) = app {
                crate::flatpak_ui::confirm_remove(page, &app);
            }
        }
        Kind::Translated => apps_page::confirm_remove(page, &k.id, &format!("Packages for {name}")),
        _ => apps_page::confirm_remove(page, &k.id, name),
    }
}

// ---- Where a .deb is checked for updates (P5d, U3, U6, U10) -------------

/// The `.deb` row's own buttons, added right to left like the others:
/// "Check now" for a weekly app; "Set where to check…" and "Ask the
/// assistant" when Gimbal doesn't know; "Forget" for a source the user set.
fn deb_buttons(
    page: &Rc<AppsPage>,
    ap: &Rc<AppPage>,
    m: &Page,
    k: &KindRow,
    row: &adw::ExpanderRow,
) {
    let Some(deb) = page.apps.borrow().deb(&k.id).cloned() else {
        return;
    };
    if k.state == State::Installed {
        row.add_row(&mode_row(page, &deb, &m.name));
    }
    let saved = gm_system::deb_update::read_sources(&page.source.deb_sources());
    if saved.contains_key(&k.id) && !page.source.index().deb_updates.contains_key(&k.id) {
        let b = button("Forget source", "forget-deb-source".into(), false);
        let (p, id) = (page.clone(), k.id.clone());
        b.connect_clicked(move |_| {
            let _ = gm_system::deb_update::forget_source(&p.source.deb_sources(), &id);
            apps_page::check_updates(&p, true);
            redraw(&p);
        });
        row.add_suffix(&b);
    }
    match &k.deb_check {
        DebCheck::Weekly(_) => {
            if k.state == State::Installed {
                let b = button("Check now", "check-deb-now".into(), false);
                let known = gm_core::deb_update::Known {
                    hand_list: &page.source.index().deb_updates,
                    saved: &saved,
                    own: &Default::default(),
                };
                let url = gm_core::deb_update::query(&deb, known)
                    .and_then(|q| match q.source {
                        gm_core::deb_update::Source::Fixed(u) => Some(u),
                        _ => None,
                    })
                    .unwrap_or_default();
                let (p, name, id, installed) = (
                    page.clone(),
                    m.name.clone(),
                    k.id.clone(),
                    deb.version.clone(),
                );
                b.connect_clicked(move |_| {
                    apps_page::run(
                        &p,
                        Job::CheckDebNow {
                            id: id.clone(),
                            name: name.clone(),
                            installed: installed.clone(),
                            url: url.clone(),
                        },
                    )
                });
                row.add_suffix(&b);
            }
        }
        DebCheck::Unknown => {
            // D16: only when allowed.
            if page
                .source
                .agent_allowed(gm_core::agents::UPDATE_SOURCES)
                .is_some()
            {
                let b = button("Ask the assistant", "agent-ask-deb-source".into(), false);
                let (p, a, d, name) = (page.clone(), ap.clone(), deb.clone(), m.name.clone());
                b.connect_clicked(move |_| ask_assistant(&p, &a, &d, &name));
                row.add_suffix(&b);
            }
            let b = button("Set where to check…", "set-deb-source".into(), false);
            let (p, d, name) = (page.clone(), deb.clone(), m.name.clone());
            b.connect_clicked(move |_| {
                source_dialog(&p, &d, &name, "");
            });
            row.add_suffix(&b);
        }
        DebCheck::Known(_) | DebCheck::NotDeb => {}
    }
}

/// "Doesn't open? Try compatibility mode", or "Back to normal mode" (P5f,
/// F4), inside the `.deb` row.
fn mode_row(page: &Rc<AppsPage>, deb: &gm_core::apps::DebApp, name: &str) -> adw::ActionRow {
    let fhs = deb.mode == gm_core::apps::Mode::Fhs;
    let (title, subtitle, label, widget, to_fhs) = if fhs {
        (
            "Runs in compatibility mode",
            if deb.mode_chosen {
                "You chose it, and updates keep it. Normal mode uses Gimbal OS's own libraries and starts faster."
            } else {
                "Gimbal chose it because the normal build failed. Normal mode uses Gimbal OS's own libraries and starts faster."
            },
            "Back to normal mode",
            "deb-mode-normal",
            false,
        )
    } else {
        (
            "Doesn't open?",
            "Compatibility mode runs it among files laid out like Ubuntu's. It starts more slowly, but more apps work that way.",
            "Try compatibility mode",
            "deb-mode-compat",
            true,
        )
    };
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    let b = button(label, widget.into(), false);
    let (p, id, name) = (page.clone(), deb.id.clone(), name.to_string());
    b.connect_clicked(move |_| {
        apps_page::run(
            &p,
            Job::SetDebMode {
                id: id.clone(),
                name: name.clone(),
                fhs: to_fhs,
            },
        )
    });
    row.add_suffix(&b);
    row
}

/// The open "Where does NAME publish updates?" dialog, for the tests.
pub struct SourceForm {
    pub dialog: adw::AlertDialog,
    pub entry: adw::EntryRow,
    pub check: gtk::Button,
    pub status: gtk::Label,
    /// The checked source, ready to save.
    pub verified: RefCell<Option<gm_core::deb_update::Source>>,
}

/// A source as text the dialog's field takes back (`parse_source`).
fn source_text(s: &gm_core::deb_update::Source) -> String {
    use gm_core::deb_update::Source;
    match s {
        Source::Apt(a) if a.component.is_empty() => format!("deb {}/ {}/", a.repo, a.dist),
        Source::Apt(a) => format!("deb {} {} {}", a.repo, a.dist, a.component),
        Source::GitHub(g) => format!("https://github.com/{}", g.repo),
        Source::VsCode(p) => {
            format!("https://update.code.visualstudio.com/api/update/{p}/stable/latest")
        }
        Source::Latest(u) | Source::Fixed(u) | Source::Electron(u) => u.clone(),
    }
}

/// "Set where to check…" (U3): the link or apt line, checked for real
/// before Save.
pub fn source_dialog(
    page: &Rc<AppsPage>,
    deb: &gm_core::apps::DebApp,
    name: &str,
    text: &str,
) -> Rc<SourceForm> {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Where does {name} publish updates?"))
        .body("Paste what the developer's site shows: a GitHub link, the apt line (deb https://… stable main), or the download link. Gimbal checks it before saving it.")
        .default_response("save")
        .close_response("cancel")
        .prefer_wide_layout(true)
        .build();
    let entry = adw::EntryRow::builder()
        .title("Link or apt line")
        .text(text)
        .build();
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.append(&entry);
    let check = gtk::Button::builder()
        .label("Check")
        .halign(gtk::Align::Start)
        .build();
    check.set_widget_name("check-deb-source");
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    status.add_css_class("caption");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.append(&list);
    content.append(&check);
    content.append(&status);
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("save", "Save");
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("save", false);
    let form = Rc::new(SourceForm {
        dialog: dialog.clone(),
        entry,
        check,
        status,
        verified: RefCell::default(),
    });
    let f = form.clone();
    form.entry.connect_changed(move |_| {
        f.verified.replace(None);
        f.dialog.set_response_enabled("save", false);
    });
    let (p, f, d, n) = (page.clone(), form.clone(), deb.clone(), name.to_string());
    form.check
        .connect_clicked(move |_| verify(&p, &f, &d, &n, ""));
    let (p, f, id) = (page.clone(), form.clone(), deb.id.clone());
    dialog.connect_response(None, move |_, response| {
        p.source_form.replace(None);
        if response != "save" {
            return;
        }
        let Some(source) = f.verified.borrow().clone() else {
            return;
        };
        match gm_system::deb_update::save_source(&p.source.deb_sources(), &id, &source) {
            Ok(()) => {
                apps_page::check_updates(&p, true);
                redraw(&p);
            }
            Err(e) => apps_page::set_note(&p, &e, true),
        }
    });
    page.source_form.replace(Some(form.clone()));
    apps_page::present(page, &dialog);
    form
}

/// Checks the field's source against the real web (the tests' stand-in in
/// a fake), and says what it found. `said` comes first in the result (the
/// assistant's reason and note).
fn verify(
    page: &Rc<AppsPage>,
    form: &Rc<SourceForm>,
    deb: &gm_core::apps::DebApp,
    name: &str,
    said: &str,
) {
    let show = |text: &str, css: &str| {
        form.status.set_label(text);
        form.status.set_visible(true);
        for c in ["error", "dim-label", "success"] {
            form.status.remove_css_class(c);
        }
        form.status.add_css_class(css);
    };
    let parsed = match gm_core::deb_update::parse_source(&form.entry.text()) {
        Ok(s) => s,
        Err(e) => {
            show(&format!("{said}{e}"), "error");
            return;
        }
    };
    show(&format!("{said}Checking…"), "dim-label");
    form.check.set_sensitive(false);
    let (source, d, n) = (page.source.clone(), deb.clone(), name.to_string());
    let (f, said) = (form.clone(), said.to_string());
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || match &source {
            Source::System => gm_system::deb_update::verify_source(
                parsed,
                &d,
                &n,
                &gm_system::appimage_update::fetch,
                &gm_system::deb_update::redirect,
            ),
            Source::Fake(dir) => {
                let (fetch, redirect) = apps_page::fake_web(dir);
                gm_system::deb_update::verify_source(parsed, &d, &n, &fetch, &redirect)
            }
        })
        .await
        .unwrap_or_else(|_| Err("The check stopped.".into()));
        f.check.set_sensitive(true);
        let set = |text: String, css: &str| {
            f.status.set_label(&text);
            f.status.set_visible(true);
            for c in ["error", "dim-label", "success"] {
                f.status.remove_css_class(c);
            }
            f.status.add_css_class(css);
        };
        match result {
            Ok((s, Some(found))) => {
                set(
                    format!("{said}Found version {} at {}.", found.version, s.describe()),
                    "success",
                );
                f.verified.replace(Some(s));
                f.dialog.set_response_enabled("save", true);
            }
            Ok((s, None)) => {
                set(
                    format!(
                        "{said}This link doesn't say which version it is, so Gimbal will check it once a week by downloading it, and you can check it any time with Check now."
                    ),
                    "success",
                );
                f.verified.replace(Some(s));
                f.dialog.set_response_enabled("save", true);
            }
            Err(e) => set(format!("{said}{e}"), "error"),
        }
    });
}

/// U10 and D16's AG4: may the assistant search the web for this? `then`
/// gets whether it may. Never and Always don't ask; "Always allow" sets
/// Always; providers that can't search never ask.
pub fn web_question(page: &Rc<AppsPage>, name: &str, then: impl Fn(bool) + 'static) {
    let search = crate::ask_page::gimbal_search(&crate::ask_page::backend_for(&page.source));
    if let Some(web) = page.source.agents().web_now(search) {
        then(web);
        return;
    }
    let dialog = adw::AlertDialog::builder()
        .heading("Let the assistant search the web?")
        .body(format!("To find where {name} publishes its updates, the assistant can search the web and read the pages it finds. It can't open your files or run programs. Without the web it answers from what it learned in training, which may be out of date and is less likely to be right."))
        .default_response("once")
        .close_response("decline")
        .build();
    dialog.add_response("decline", "Decline");
    dialog.add_response("once", "Allow this time");
    dialog.add_response("always", "Always allow");
    dialog.set_response_appearance("once", adw::ResponseAppearance::Suggested);
    let p = page.clone();
    dialog.connect_response(None, move |_, response| {
        p.web_dialog.replace(None);
        if response == "always" {
            let mut s = p.source.agents();
            s.web = gm_core::agents::Web::Always;
            let _ = gm_system::assistant::save_agents(&p.source.agent_settings().0, &s);
        }
        then(response == "once" || response == "always");
    });
    page.web_dialog.replace(Some(dialog.clone()));
    apps_page::present(page, &dialog);
}

/// "Ask the assistant" (U3, U10): its suggestion goes into the source
/// dialog and is checked like a typed one.
fn ask_assistant(page: &Rc<AppsPage>, _ap: &Rc<AppPage>, deb: &gm_core::apps::DebApp, name: &str) {
    let (p, d, n) = (page.clone(), deb.clone(), name.to_string());
    web_question(page, name, move |web| {
        let form = source_dialog(&p, &d, &n, "");
        form.status.set_label("Asking the assistant…");
        form.status.set_visible(true);
        form.check.set_sensitive(false);
        let (p, d, n) = (p.clone(), d.clone(), n.clone());
        glib::spawn_future_local(async move {
            let settings = p.source.agents().assistant;
            let message = gm_core::assistant::source_message(&d, &n);
            let backend = crate::ask_page::backend_for(&p.source);
            // AI8d decision 4: with the web allowed and Gimbal's search tool
            // there, any provider but Claude Code (which has its own) goes
            // through the director's tools.
            let through_director = web
                && settings.provider != gm_core::assistant::Provider::ClaudeCode
                && crate::ask_page::gimbal_search(&backend);
            let answer = match &p.source {
                Source::System if through_director => {
                    let task = gm_core::assistant::source_task();
                    let socket = backend.socket();
                    let m = message.clone();
                    gio::spawn_blocking(move || {
                        crate::ask_page::run_via_director(
                            &socket,
                            &task.system,
                            &task.schema,
                            &m,
                            true,
                        )
                    })
                    .await
                    .unwrap_or_else(|_| Err("The question stopped unexpectedly.".into()))
                }
                Source::System => {
                    let key = p.source.keyring().load(settings.provider).await;
                    gm_system::assistant::ask_value(
                        &settings,
                        key.as_deref(),
                        &gm_core::assistant::source_task(),
                        &message,
                        &p.source.places().cache,
                        web,
                    )
                    .await
                }
                Source::Fake(dir) => {
                    let _ = std::fs::write(
                        dir.join("assistant-fake/last-source-request.txt"),
                        format!("web={web} director={through_director}\n{message}"),
                    );
                    std::fs::read_to_string(dir.join("assistant-fake/source.json"))
                        .map_err(|e| e.to_string())
                        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
                }
            };
            form.check.set_sensitive(true);
            let parsed = answer.and_then(|v| gm_core::assistant::source_answer(&v));
            let note = if web {
                String::new()
            } else {
                "From the assistant's training, not the web: it may be out of date. ".into()
            };
            match parsed {
                Ok(a) => match a.source {
                    Some(s) => {
                        form.entry.set_text(&source_text(&s));
                        let said = format!("The assistant suggests this: {} {note}", a.why);
                        verify(&p, &form, &d, &n, &said);
                    }
                    None => {
                        form.status.set_label(&format!(
                            "The assistant doesn't know where {n} publishes updates. {note}{}",
                            a.why
                        ));
                    }
                },
                Err(e) => form.status.set_label(&e),
            }
        });
    });
}

// ---- Open (G7) -----------------------------------------------------------

fn applications_dir(page: &AppsPage) -> PathBuf {
    match &page.source {
        Source::System => PathBuf::from(gm_system::desktop::SYSTEM_APPLICATIONS),
        Source::Fake(dir) => dir.join("applications"),
    }
}

/// How an installed kind starts: a Flatpak or AppImage by its id, others
/// by their desktop file. `None` means no Open button.
#[derive(Debug, Clone)]
enum Launcher {
    Flatpak(String),
    AppImage(String),
    Desktop(PathBuf),
}

fn launcher(page: &AppsPage, ap: &AppPage, k: &KindRow) -> Option<Launcher> {
    let app = ap.app.borrow();
    match k.kind {
        Kind::Flatpak => Some(Launcher::Flatpak(k.id.clone())),
        Kind::AppImage => Some(Launcher::AppImage(k.id.clone())),
        Kind::Translated => None,
        // M49: the menu entry Gimbal made, or the package's own.
        Kind::Flake => {
            let f = page.apps.borrow().flake(&k.id).cloned()?;
            let program = f
                .menu
                .as_ref()
                .map(|m| m.program.clone())
                .unwrap_or_default();
            gm_system::desktop::find(
                &applications_dir(page),
                &[f.id.as_str(), f.attr.as_str()],
                &program,
            )
            .map(Launcher::Desktop)
        }
        Kind::Nix => {
            let n = app.nix.as_ref()?;
            gm_system::desktop::find(
                &applications_dir(page),
                &[n.pname.as_str(), n.attr.as_str()],
                &n.main_program,
            )
            .map(Launcher::Desktop)
        }
        Kind::Recipe | Kind::Deb => {
            gm_system::desktop::find(&applications_dir(page), &[k.id.as_str()], "")
                .map(Launcher::Desktop)
        }
        Kind::Tar => {
            let t = page.apps.borrow().tar(&k.id).cloned()?;
            let d = t
                .menu
                .as_ref()
                .map(|m| m.desktop_name.trim_end_matches(".desktop").to_string())
                .unwrap_or_default();
            let bin = gm_core::tarapp::bin_name(&t.program, &t.id);
            gm_system::desktop::find(&applications_dir(page), &[d.as_str(), t.id.as_str()], &bin)
                .map(Launcher::Desktop)
        }
    }
}

fn launch(page: &AppsPage, ap: &AppPage, k: &KindRow) -> Result<(), String> {
    match launcher(page, ap, k) {
        Some(Launcher::Flatpak(id)) => crate::flatpak_ui::launch(page, &id),
        Some(Launcher::AppImage(id)) => apps_page::launch_installed(page, &id),
        Some(Launcher::Desktop(path)) => match &page.source {
            Source::Fake(dir) => apps_page::append_line(
                &dir.join("launched.log"),
                &path.file_name().unwrap_or_default().to_string_lossy(),
            ),
            Source::System => app_info(&path)
                .ok_or_else(|| format!("Couldn't find {} among your apps.", path.display()))?
                .launch(&[], gio::AppLaunchContext::NONE)
                .map_err(|e| e.to_string()),
        },
        None => Err("Gimbal couldn't find how to start it.".into()),
    }
}

/// The system's entry for a desktop file in the applications folder: its
/// id is the file's name there.
fn app_info(path: &std::path::Path) -> Option<gio::AppInfo> {
    let id = path.file_name()?.to_string_lossy().to_string();
    gio::AppInfo::all()
        .into_iter()
        .find(|i| i.id().as_deref() == Some(id.as_str()))
}

// ---- The header icon, Flathub's details and screenshots ------------------

fn set_icon(page: &AppsPage, ap: &AppPage) {
    let app = ap.app.borrow();
    if let Some(path) = app.flatpak.as_ref().and_then(|f| page.flatpak.icon(f)) {
        ap.icon.set_from_file(Some(&path));
        return;
    }
    // An installed app's own icon, from its desktop file.
    if let Some(m) = ap.model.borrow().as_ref() {
        for k in m.installed() {
            if let Some(Launcher::Desktop(path)) = launcher(page, ap, k)
                && page.source == Source::System
                && let Some(info) = app_info(&path)
                && let Some(icon) = info.icon()
            {
                ap.icon.set_from_gicon(&icon);
                return;
            }
        }
    }
    ap.icon
        .set_icon_name(Some("application-x-executable-symbolic"));
}

/// Flathub's download size and what the Flatpak can reach, in the
/// background (G5).
fn fetch_remote(page: &Rc<AppsPage>, ap: &Rc<AppPage>) {
    let Some(f) = ap.app.borrow().flatpak.clone() else {
        return;
    };
    let flatpak = page.flatpak.clone();
    let mut r = gm_core::flatpak::Ref::flathub_app(&f.id);
    if !f.branch.is_empty() {
        r.branch = f.branch.clone();
    }
    let (p, a) = (page.clone(), ap.clone());
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            if !flatpak.has_flathub() {
                return Remote::NoFlathub;
            }
            match flatpak.remote_info(&r) {
                Ok((info, access)) => Remote::Got {
                    size: info.download_size,
                    access,
                },
                Err(_) => Remote::Failed,
            }
        })
        .await
        .unwrap_or(Remote::Failed);
        a.remote.replace(result);
        let still_open = p
            .app_page
            .borrow()
            .as_ref()
            .is_some_and(|open| Rc::ptr_eq(open, &a));
        if still_open {
            draw(&p, &a);
        }
    });
}

fn screenshots_for(page: &AppsPage) -> gm_system::screenshots::Screenshots {
    use gm_system::screenshots::{CAP, Fetcher, Screenshots};
    match &page.source {
        Source::System => Screenshots::system(),
        Source::Fake(dir) => Screenshots {
            dir: dir.join("cache").join("screenshots"),
            cap: CAP,
            fetcher: Fetcher::Local(dir.join("shots")),
        },
    }
}

/// The screenshots, one by one as they arrive (G10). Nothing shows until
/// one has arrived; failures only go to the log.
fn fetch_shots(page: &Rc<AppsPage>, ap: &Rc<AppPage>) {
    let shots = ap
        .app
        .borrow()
        .flatpak
        .as_ref()
        .map(|f| f.screenshots.clone())
        .unwrap_or_default();
    if shots.is_empty() {
        return;
    }
    let cache = screenshots_for(page);
    let (p, a) = (page.clone(), ap.clone());
    glib::spawn_future_local(async move {
        for shot in shots.into_iter().take(8) {
            let c = cache.clone();
            let url = shot.thumbnail.clone();
            let got = gio::spawn_blocking(move || {
                c.get(&url).and_then(|path| {
                    gtk::gdk::Texture::from_filename(&path).map_err(|e| e.to_string())
                })
            })
            .await
            .unwrap_or_else(|_| Err("The download stopped.".into()));
            match got {
                Ok(texture) => add_shot(&p, &a, &texture, &shot.source, &cache),
                Err(e) => eprintln!("gimbal-manager: screenshot: {e}"),
            }
        }
    });
}

fn add_shot(
    page: &Rc<AppsPage>,
    ap: &Rc<AppPage>,
    texture: &gtk::gdk::Texture,
    source: &str,
    cache: &gm_system::screenshots::Screenshots,
) {
    let picture = gtk::Picture::builder()
        .paintable(texture)
        .content_fit(gtk::ContentFit::Contain)
        .can_shrink(true)
        .hexpand(true)
        .build();
    picture.set_widget_name("screenshot");
    picture.set_cursor_from_name(Some("zoom-in"));
    let click = gtk::GestureClick::new();
    let (p, a, source, cache) = (page.clone(), ap.clone(), source.to_string(), cache.clone());
    click.connect_released(move |_, _, _, _| show_large(&p, &a, &source, &cache));
    picture.add_controller(click);
    ap.carousel.append(&picture);
    ap.shots_group.set_visible(true);
}

/// The full-size screenshot in a dialog.
fn show_large(
    page: &Rc<AppsPage>,
    ap: &Rc<AppPage>,
    source: &str,
    cache: &gm_system::screenshots::Screenshots,
) {
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Contain)
        .can_shrink(true)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&picture));
    let dialog = adw::Dialog::builder()
        .title(ap.app.borrow().name.as_str())
        .content_width(1100)
        .content_height(760)
        .child(&view)
        .build();
    let a = ap.clone();
    dialog.connect_closed(move |_| {
        a.large.replace(None);
    });
    ap.large.replace(Some(dialog.clone()));
    if let Some(window) = page.root.root().and_downcast::<gtk::Window>() {
        dialog.present(Some(&window));
    }
    let (c, url) = (cache.clone(), source.to_string());
    glib::spawn_future_local(async move {
        let got = gio::spawn_blocking(move || {
            c.get(&url)
                .and_then(|path| gtk::gdk::Texture::from_filename(&path).map_err(|e| e.to_string()))
        })
        .await
        .unwrap_or_else(|_| Err("The download stopped.".into()));
        match got {
            Ok(texture) => picture.set_paintable(Some(&texture)),
            Err(e) => eprintln!("gimbal-manager: screenshot: {e}"),
        }
    });
}

// ---- About (G11) ---------------------------------------------------------

fn escape(text: &str) -> String {
    glib::markup_escape_text(text).to_string()
}

/// A paragraph or list item as Pango markup: emphasis in italics, code in
/// a fixed-width font.
pub fn markup(spans: &[Span]) -> String {
    spans
        .iter()
        .map(|s| match s {
            Span::Text(t) => escape(t),
            Span::Em(t) => format!("<i>{}</i>", escape(t)),
            Span::Code(t) => format!("<tt>{}</tt>", escape(t)),
        })
        .collect()
}

fn text_label(markup_text: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .use_markup(true)
        .label(markup_text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .selectable(true)
        .build();
    label.set_widget_name("description");
    label
}

fn draw_about(page: &Rc<AppsPage>, ap: &AppPage) {
    let Some(m) = ap.model.borrow().clone() else {
        return;
    };
    let about = &m.about;
    let text = gtk::Box::new(gtk::Orientation::Vertical, 10);
    text.set_margin_bottom(6);
    for block in &about.description {
        match block {
            Block::Paragraph(spans) => text.append(&text_label(&markup(spans))),
            Block::List { ordered, items } => {
                let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
                list.set_margin_start(12);
                for (i, item) in items.iter().enumerate() {
                    let mark = if *ordered {
                        format!("{}.", i + 1)
                    } else {
                        "•".to_string()
                    };
                    list.append(&text_label(&format!("{mark}  {}", markup(item))));
                }
                text.append(&list);
            }
        }
    }
    if !about.description.is_empty() {
        ap.about_group.add(&text);
    }
    let rows = gtk::ListBox::new();
    rows.add_css_class("boxed-list");
    rows.set_selection_mode(gtk::SelectionMode::None);
    let link = |title: &str, url: &str| {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(url)
            .use_markup(false)
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
        let p = page.clone();
        let url = url.to_string();
        row.connect_activated(move |_| open_link(&p, &url));
        row
    };
    if !about.website.is_empty() {
        rows.append(&link("Website", &about.website));
    }
    if !about.bugtracker.is_empty() {
        rows.append(&link("Report a problem", &about.bugtracker));
    }
    if !about.licence.is_empty() {
        rows.append(&apps_page::detail_row("Licence", &about.licence));
    }
    if !about.updated.is_empty() {
        let row = adw::ActionRow::builder()
            .title(&about.updated)
            .use_markup(false)
            .build();
        rows.append(&row);
    }
    if rows.first_child().is_some() {
        ap.about_group.add(&rows);
    }
    ap.about_group
        .set_visible(!about.description.is_empty() || rows.first_child().is_some());
}

/// Opens a link in the default browser (only https and http links).
fn open_link(page: &AppsPage, url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    match &page.source {
        Source::Fake(dir) => {
            let _ = apps_page::append_line(&dir.join("opened.log"), url);
        }
        Source::System => {
            let window = page.root.root().and_downcast::<gtk::Window>();
            gtk::UriLauncher::new(url).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
        }
    }
}

// ---- Browsing (G13) ------------------------------------------------------

fn category_icon(c: Category) -> &'static str {
    match c {
        Category::AudioVideo => "applications-multimedia-symbolic",
        Category::Development => "utilities-terminal-symbolic",
        Category::Education => "accessories-dictionary-symbolic",
        Category::Game => "applications-games-symbolic",
        Category::Graphics => "applications-graphics-symbolic",
        Category::Network => "web-browser-symbolic",
        Category::Office => "x-office-document-symbolic",
        Category::Science => "applications-science-symbolic",
        Category::System => "applications-system-symbolic",
        Category::Utility => "applications-utilities-symbolic",
    }
}

/// The "Browse" group's rows, once.
pub fn fill_browse(page: &Rc<AppsPage>) {
    for c in Category::ALL {
        let row = adw::ActionRow::builder()
            .title(c.title())
            .use_markup(false)
            .activatable(true)
            .build();
        row.set_widget_name(&format!("category-{}", c.key()));
        row.add_prefix(&gtk::Image::from_icon_name(category_icon(c)));
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let p = page.clone();
        row.connect_activated(move |_| open_category(&p, c));
        page.browse_list.append(&row);
    }
}

/// Rows a category page adds per turn of the main loop.
const ROWS_PER_TURN: usize = 40;

pub fn open_category(page: &Rc<AppsPage>, category: Category) {
    let Some(index) = page.search.index.borrow().clone() else {
        return;
    };
    let (nix, flatpak, recipes) = crate::search_ui::installed_ids(page);
    let hits = index.for_category(
        category,
        Installed {
            nix: &nix,
            flatpak: &flatpak,
            recipes: &recipes,
        },
    );
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let group = adw::PreferencesGroup::builder()
        .title(category.title())
        .description(format!(
            "{} apps. Apps whose developer Flathub verified come first.",
            hits.len()
        ))
        .build();
    group.add(&list);
    let content = adw::PreferencesPage::new();
    content.add(&group);
    let cp = Rc::new(CategoryPage {
        nav_page: nav_page(category.title(), "category", &content),
        list,
        pending: std::cell::Cell::new(hits.len()),
    });
    page.category_page.replace(Some(cp.clone()));
    page.nav.push(&cp.nav_page);
    // A few rows at a time: a category has up to about a thousand apps.
    let hits = Rc::new(RefCell::new(hits.into_iter()));
    let p = page.clone();
    glib::idle_add_local(move || {
        let still_open = p
            .category_page
            .borrow()
            .as_ref()
            .is_some_and(|open| Rc::ptr_eq(open, &cp));
        if !still_open {
            return glib::ControlFlow::Break;
        }
        for _ in 0..ROWS_PER_TURN {
            match hits.borrow_mut().next() {
                Some(hit) => {
                    cp.list.append(&crate::search_ui::result_row(&p, &hit));
                    cp.pending.set(cp.pending.get().saturating_sub(1));
                }
                None => return glib::ControlFlow::Break,
            }
        }
        glib::ControlFlow::Continue
    });
}
