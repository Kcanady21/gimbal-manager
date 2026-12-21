// SPDX-License-Identifier: GPL-3.0-or-later
//! "Most up to date" or "Stable" in the Library and on app pages
//! (gimbal-manager-prompts/M41-most-up-to-date-or-stable.md, Part B). The
//! rules and words are gm-core's `versions`; gimbald keeps each app's track
//! in `apps.json` and the held apps in `apps-held.json`.

use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::apps::Channel;
use gm_core::nixindex::Index;
use gm_core::packages::PackageList;
use gm_core::versions as v;

use crate::apps_page::{self, AppsPage, Job, Source};

/// The index and package list both versions come from.
pub struct Data {
    pub index: Index,
    pub packages: PackageList,
}

/// The tests' files (`Source::Fake`), read on demand.
pub fn fake_data(dir: &Path) -> Data {
    Data {
        index: Index::parse(
            std::fs::read_to_string(dir.join("nixpkgs-apps.json"))
                .ok()
                .as_deref(),
        ),
        packages: PackageList::parse(
            std::fs::read_to_string(dir.join("nixpkgs-packages.json"))
                .ok()
                .as_deref(),
        ),
    }
}

pub fn read_settings(source: &Source) -> v::Settings {
    gm_system::versions::read(&source.settings_path())
}

/// The person's default for new installs.
pub fn default_channel(page: &AppsPage) -> Channel {
    page.versions.borrow().install_versions
}

/// Both versions of an app or a recipe, when it offers the choice (and
/// once the index is read).
pub fn versions_of(page: &AppsPage, id: &str, recipe: bool) -> Option<v::Versions> {
    let data = page.versions_data.borrow().clone()?;
    v::versions_for(id, recipe, &data.index, &data.packages)
}

pub fn offers(page: &AppsPage, id: &str, recipe: bool) -> bool {
    versions_of(page, id, recipe).is_some()
}

/// B1's row ("When you install an app") and the card's list.
pub fn widgets() -> (adw::ComboRow, gtk::ListBox, gtk::ListBox) {
    let model = gtk::StringList::new(&[v::PREFER_LATEST, v::PREFER_STABLE]);
    let row = adw::ComboRow::builder()
        .title(v::DEFAULT_TITLE)
        .subtitle(v::DEFAULT_LINE)
        .subtitle_lines(0)
        .use_markup(false)
        .model(&model)
        .build();
    row.set_widget_name("install-versions");
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_margin_bottom(12);
    list.append(&row);
    let card = gtk::ListBox::new();
    card.add_css_class("boxed-list");
    card.set_selection_mode(gtk::SelectionMode::None);
    card.set_margin_bottom(12);
    card.set_visible(false);
    card.set_widget_name("versions-card");
    (row, list, card)
}

fn index_of(c: Channel) -> u32 {
    match c {
        Channel::Latest => 0,
        Channel::Stable => 1,
    }
}

/// Saves the default when the row changes.
pub fn connect(page: &Rc<AppsPage>) {
    crate::screen_ui::connect_try_row(page);
    page.versions_row
        .set_selected(index_of(default_channel(page)));
    let p = page.clone();
    page.versions_row.connect_selected_notify(move |row| {
        let c = if row.selected() == 1 {
            Channel::Stable
        } else {
            Channel::Latest
        };
        if default_channel(&p) == c {
            return;
        }
        p.versions.borrow_mut().install_versions = c;
        let s = p.versions.borrow().clone();
        if let Err(e) = gm_system::versions::write(&p.source.settings_path(), &s) {
            apps_page::set_note(&p, &e, true);
        }
        // Rows that follow the default say nothing extra (B3).
        let p = p.clone();
        glib::idle_add_local_once(move || apps_page::draw(&p));
    });
}

/// The Library's version parts, drawn with its list: the default row and
/// the card (decision 6).
pub fn draw(page: &Rc<AppsPage>) {
    let want = index_of(default_channel(page));
    if page.versions_row.selected() != want {
        page.versions_row.set_selected(want);
    }
    while let Some(child) = page.versions_card.first_child() {
        page.versions_card.remove(&child);
    }
    let Some(data) = page.versions_data.borrow().clone() else {
        page.versions_card.set_visible(false);
        return;
    };
    let list = v::card_list(&page.apps.borrow(), &data.index, &data.packages);
    let shows = v::card_shows(&list, &page.versions.borrow().not_now);
    page.versions_card.set_visible(shows);
    if !shows {
        return;
    }
    let lines: Vec<String> = list.iter().map(v::card_line).collect();
    let row = adw::ActionRow::builder()
        .title(v::card_title(list.len()))
        .subtitle(lines.join("\n"))
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    row.add_prefix(&gtk::Image::from_icon_name(
        "software-update-available-symbolic",
    ));
    let switch = gtk::Button::builder()
        .label("Switch them")
        .valign(gtk::Align::Center)
        .build();
    switch.add_css_class("suggested-action");
    switch.set_widget_name("versions-switch");
    let not_now = gtk::Button::builder()
        .label("Not now")
        .valign(gtk::Align::Center)
        .build();
    not_now.set_widget_name("versions-not-now");
    row.add_suffix(&not_now);
    row.add_suffix(&switch);
    let ids: Vec<String> = list.iter().map(|n| n.id.clone()).collect();
    let (p, all) = (page.clone(), ids.clone());
    switch.connect_clicked(move |_| {
        let n = all.len();
        apps_page::run(
            &p,
            Job::SetChannels {
                apps: all.iter().map(|id| (id.clone(), Channel::Latest)).collect(),
                apply: false,
                name: if n == 1 {
                    "1 app to its most up-to-date version".into()
                } else {
                    format!("{n} apps to their most up-to-date versions")
                },
            },
        );
    });
    let p = page.clone();
    not_now.connect_clicked(move |_| {
        p.versions.borrow_mut().not_now = ids.clone();
        let s = p.versions.borrow().clone();
        if let Err(e) = gm_system::versions::write(&p.source.settings_path(), &s) {
            apps_page::set_note(&p, &e, true);
        }
        let p = p.clone();
        glib::idle_add_local_once(move || apps_page::draw(&p));
    });
    page.versions_card.append(&row);
}

/// The part of a Library row's subtitle for its version (B3): the hold,
/// or the track when it isn't the person's default; nothing otherwise.
pub fn row_note(page: &AppsPage, id: &str, channel: Option<Channel>) -> String {
    if let Some(h) = page.held.borrow().get(id) {
        return format!(" · {}", v::held_notice(id, h));
    }
    let recipe = page.apps.borrow().nix(id).is_none();
    if !offers(page, id, recipe) {
        return String::new();
    }
    v::library_note(channel.unwrap_or_default(), default_channel(page))
        .map(|w| format!(" · {w}"))
        .unwrap_or_default()
}

/// "Details" for a held app: the line that said why.
pub fn details_button(page: &Rc<AppsPage>, id: &str, name: &str) -> Option<gtk::Button> {
    let h = page.held.borrow().get(id).cloned()?;
    let b = gtk::Button::builder()
        .label("Details")
        .valign(gtk::Align::Center)
        .build();
    b.set_widget_name(&format!("held-details-{id}"));
    let (p, name, id) = (page.clone(), name.to_string(), id.to_string());
    b.connect_clicked(move |_| {
        let dialog = adw::AlertDialog::builder()
            .heading(v::held_notice(&name, &h))
            .body(format!(
                "Gimbal tries the newer version again with the next update. What the build said:\n\n{}",
                if h.why.is_empty() { "(no line was kept)" } else { &h.why }
            ))
            .build();
        dialog.set_widget_name(&format!("held-dialog-{id}"));
        dialog.add_response("close", "Close");
        apps_page::present(&p, &dialog);
    });
    Some(b)
}
