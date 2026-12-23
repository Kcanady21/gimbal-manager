// SPDX-License-Identifier: GPL-3.0-or-later
//! An app's page, as data (gimbal-manager-prompts/P5c-one-page-per-app.md,
//! G4-G9, G11): the header, every kind the app comes in with its state and
//! button, recommended first (D13), and the "About" fields. The UI is a thin
//! view of this, so the rules are tested without a display. No I/O.

use std::collections::BTreeMap;

use crate::catalog::Block;
use crate::flatpak::Update;
use crate::search::{App, Have, Thing};

/// The kinds an app comes in, in D13's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A NixOS package, or Gimbal's recipe for an app that needs setup.
    Nix,
    Recipe,
    /// M49: built from the project's own flake (installed only).
    Flake,
    Deb,
    AppImage,
    Tar,
    Flatpak,
    /// An install command's packages (installed only).
    Translated,
}

/// Whether a kind is installed, and whether an update waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    NotInstalled,
    Installed,
    UpdateAvailable(String),
}

impl State {
    pub fn installed(&self) -> bool {
        !matches!(self, State::NotInstalled)
    }
}

/// How an imported `.deb` is checked for updates (P5d).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DebCheck {
    /// Not a `.deb` row.
    #[default]
    NotDeb,
    /// Gimbal doesn't know where to check (U3): "Set where to check…".
    Unknown,
    /// Checked daily, at this source (in plain words).
    Known(String),
    /// Its link never names the version: weekly, and "Check now" (U6).
    Weekly(String),
}

/// What the Apps tab knows about one `.deb`'s updates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DebInfo {
    /// Where it's checked, in plain words; `None` when Gimbal doesn't know.
    pub source: Option<String>,
    /// Checked weekly by downloading (U6).
    pub weekly: bool,
    /// A newer version that was found.
    pub available: Option<String>,
    /// Why the last check didn't work, in plain words (M54).
    pub error: Option<String>,
    /// The app that installs and updates it through the apt bridge (M30),
    /// by name.
    pub updated_by: Option<String>,
}

/// What "Check for updates" found (M54 C): `updates` waiting, `checked` apps
/// that were really checked, and by name the ones Gimbal doesn't know where
/// to check (`unknown`) and the ones whose check didn't work (`failed`).
/// "Up to date" is only ever said of apps that were checked.
pub fn checked_note(
    updates: usize,
    checked: usize,
    unknown: &[String],
    failed: &[String],
) -> String {
    let names = |n: &[String]| match n {
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        many => format!("{} apps", many.len()),
    };
    let mut parts = Vec::new();
    match updates {
        0 => {}
        1 => parts.push("An update is available.".to_string()),
        n => parts.push(format!("{n} updates are available.")),
    }
    if !failed.is_empty() {
        parts.push(format!("Couldn't check {} just now.", names(failed)));
    }
    if !unknown.is_empty() {
        parts.push(format!(
            "Gimbal can't check {} for updates.",
            names(unknown)
        ));
    }
    if updates == 0 && parts.is_empty() {
        parts.push("Your apps are up to date.".into());
    } else if updates == 0 && checked > 0 {
        parts.push("Your other apps are up to date.".into());
    }
    parts.join(" ")
}

/// The main button of a kind that isn't installed (G6, G8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Install,
    /// Another kind is installed: install this one, then remove that.
    SwitchTo,
    /// Installed, or not something Gimbal can install from here.
    None,
}

/// One kind on the page (G5).
#[derive(Debug, Clone, PartialEq)]
pub struct KindRow {
    pub kind: Kind,
    /// What `apps.json` or Flatpak calls it: the attribute, recipe id,
    /// package name, AppImage id or Flatpak id.
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub recommended: bool,
    pub state: State,
    pub button: Button,
    /// The lines shown when the row is expanded.
    pub details: Vec<String>,
    /// The Flatpak row's comparison with the NixOS version, or empty.
    pub comparison: String,
    /// The version installed, or the one that would be.
    pub version: String,
    /// The `.deb` row's update source (P5d).
    pub deb_check: DebCheck,
}

impl KindRow {
    /// The thing this row stands for, as the installed list knows it.
    pub fn thing(&self) -> Thing {
        match self.kind {
            Kind::Nix => Thing::Nix(self.id.clone()),
            Kind::Recipe => Thing::Recipe(self.id.clone()),
            Kind::Deb => Thing::Deb(self.id.clone()),
            Kind::AppImage => Thing::AppImage(self.id.clone()),
            Kind::Tar => Thing::Tar(self.id.clone()),
            Kind::Flatpak => Thing::Flatpak(self.id.clone()),
            Kind::Translated => Thing::Translated(self.id.clone()),
            Kind::Flake => Thing::Flake(self.id.clone()),
        }
    }

    /// "the Flatpak", "the NixOS version", for sentences (G8).
    pub fn the(&self) -> &'static str {
        match self.kind {
            Kind::Nix | Kind::Recipe => "the NixOS version",
            Kind::Deb => "the .deb",
            Kind::AppImage => "the AppImage",
            Kind::Tar => "the tar app",
            Kind::Flatpak => "the Flatpak",
            Kind::Translated => "the install command's packages",
            Kind::Flake => "the project's own recipe",
        }
    }
}

/// The "About" section (G11).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct About {
    pub description: Vec<Block>,
    pub website: String,
    pub bugtracker: String,
    pub licence: String,
    pub updated: String,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub name: String,
    /// "from DEVELOPER", or empty when nothing names one.
    pub developer: String,
    pub summary: String,
    pub kinds: Vec<KindRow>,
    pub about: About,
}

impl Page {
    pub fn installed(&self) -> Vec<&KindRow> {
        self.kinds.iter().filter(|k| k.state.installed()).collect()
    }

    pub fn row(&self, kind: Kind) -> Option<&KindRow> {
        self.kinds.iter().find(|k| k.kind == kind)
    }
}

/// Updates waiting: Flatpak's list, and AppImages' by id -> version.
#[derive(Debug, Clone, Copy)]
pub struct Updates<'a> {
    pub flatpak: &'a [Update],
    pub appimage: &'a BTreeMap<String, String>,
    /// Imported `.deb`s by id (P5d).
    pub deb: &'a BTreeMap<String, DebInfo>,
    /// Imported tar apps by id (M52 / F8).
    pub tar: &'a BTreeMap<String, DebInfo>,
    /// M49: flake apps by id -> the newer commit found (short).
    pub flake: &'a BTreeMap<String, String>,
}

/// "The Flatpak is newer" or "The NixOS version is as new or newer".
pub fn comparison_line(flatpak_version: &str, nix_version: &str) -> &'static str {
    match crate::nixindex::compare(flatpak_version, nix_version) {
        Some(std::cmp::Ordering::Greater) => {
            "The Flatpak is newer. Choose it if you need what's new."
        }
        Some(_) => "The NixOS version is as new or newer.",
        None => "",
    }
}

fn versioned(version: &str, rest: &str) -> String {
    if version.is_empty() {
        rest.to_string()
    } else {
        format!("Version {version} · {rest}")
    }
}

/// What the NixOS version stands in for, for `apps.json`'s record: the
/// app's Flatpak, imported `.deb` or AppImage (the Store and `gimbal
/// install`, M39).
pub fn instead_of(app: &App) -> String {
    app.flatpak
        .as_ref()
        .map(|f| f.id.clone())
        .or_else(|| app.deb.clone())
        .or_else(|| app.appimage.clone())
        .unwrap_or_default()
}

/// Builds the page for an app, given what's installed and the updates
/// waiting.
pub fn build(app: &App, have: &Have<'_>, updates: &Updates<'_>) -> Page {
    let a = have.apps;
    let mut kinds: Vec<KindRow> = Vec::new();
    let row = |kind: Kind, id: &str| KindRow {
        kind,
        id: id.to_string(),
        title: String::new(),
        subtitle: String::new(),
        recommended: false,
        state: State::NotInstalled,
        button: Button::None,
        details: Vec::new(),
        comparison: String::new(),
        version: String::new(),
        deb_check: DebCheck::NotDeb,
    };

    if let Some(r) = &app.recipe {
        let mut k = row(Kind::Recipe, &r.id);
        k.title = "NixOS, set up by Gimbal".into();
        k.subtitle = "Set up by Gimbal".into();
        k.details = r.changes.clone();
        k.details
            .push("Gimbal does this with NixOS settings, and Remove undoes it.".into());
        if let Some(installed) = a.recipe(&r.id) {
            k.state = State::Installed;
            if !installed.users.is_empty() {
                k.details
                    .push(format!("Set up for {}", installed.users.join(", ")));
            }
        }
        kinds.push(k);
    } else if let Some(n) = &app.nix {
        let mut k = row(Kind::Nix, &n.attr);
        let record = a.nix(&n.attr);
        k.version = record
            .map(|r| r.version.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or(n.version.clone());
        k.title = "NixOS".into();
        k.subtitle = versioned(&k.version, "from NixOS");
        if n.unfree || record.is_some_and(|r| r.unfree) {
            k.subtitle.push_str(" · Not open source");
        }
        k.details = vec![
            format!("Package: {}", n.attr),
            "Installed for everyone on this computer".into(),
        ];
        if record.is_some() {
            k.state = State::Installed;
        }
        kinds.push(k);
    }

    if let Some(d) = app.deb.as_deref().and_then(|id| a.deb(id)) {
        let mut k = row(Kind::Deb, &d.id);
        k.version = d.version.clone();
        k.title = ".deb from the developer".into();
        let info = updates.deb.get(&d.id).cloned().unwrap_or_default();
        let by = info.updated_by.as_ref().map(|n| format!("Updated by {n}"));
        let how = match (&by, info.source.is_some()) {
            (Some(b), _) => b.as_str(),
            (None, true) => "Updates from the developer, through Gimbal",
            (None, false) => "No automatic updates",
        };
        k.subtitle = versioned(&d.version, how);
        if d.mode == crate::apps::Mode::Fhs {
            k.subtitle.push_str(" · compatibility mode");
        }
        let from = d
            .url
            .clone()
            .filter(|u| !u.is_empty())
            .unwrap_or(d.file.clone());
        k.details = vec![format!("From {from}")];
        k.deb_check = match &info.source {
            None => {
                k.details
                    .push("Gimbal doesn't know where to check this app for updates.".into());
                DebCheck::Unknown
            }
            Some(s) if info.weekly => {
                k.details.push(format!(
                    "Checked once a week at {s}, by downloading it: its link never says which version it is."
                ));
                DebCheck::Weekly(s.clone())
            }
            Some(s) => {
                k.details.push(format!("Checked at {s}"));
                DebCheck::Known(s.clone())
            }
        };
        if let Some(e) = &info.error {
            k.details
                .push(format!("The last check for updates didn't work. {e}"));
        }
        k.state = match &info.available {
            Some(v) if crate::debver::is_newer(v, &d.version) => State::UpdateAvailable(v.clone()),
            _ => State::Installed,
        };
        kinds.push(k);
    }

    if let Some(i) = app.appimage.as_deref().and_then(|id| a.appimage(id)) {
        let mut k = row(Kind::AppImage, &i.id);
        k.version = i.version.clone();
        k.title = "AppImage".into();
        let how = if i.update_info.is_some() {
            "Updates from the developer"
        } else {
            "No automatic updates"
        };
        k.subtitle = versioned(&i.version, how);
        k.details = vec![format!("From {}", i.url.clone().unwrap_or(i.file.clone()))];
        k.state = match updates.appimage.get(&i.id) {
            Some(v) if *v != i.version => State::UpdateAvailable(v.clone()),
            _ => State::Installed,
        };
        kinds.push(k);
    }

    if let Some(t) = app.tar.as_deref().and_then(|id| a.tar(id)) {
        let mut k = row(Kind::Tar, &t.id);
        k.version = t.version.clone();
        k.title = "Tar archive".into();
        let info = updates.tar.get(&t.id).cloned().unwrap_or_default();
        let from = t.url.clone().unwrap_or(t.file.clone());
        match &info.source {
            None => {
                k.subtitle = versioned(&t.version, "Install a newer tar file to update");
                k.details = vec![
                    "Gimbal Manager can't check this app for updates.".into(),
                    format!("From {from}"),
                ];
                k.deb_check = DebCheck::Unknown;
                k.state = State::Installed;
            }
            Some(s) => {
                let newer = info
                    .available
                    .as_deref()
                    .filter(|v| crate::tarapp::worth_offering(v, &t.version));
                k.subtitle = match newer {
                    Some(v) if t.version == crate::tarapp::UNKNOWN_VERSION => {
                        crate::tarapp::unknown_version_line(v)
                    }
                    Some(_) => versioned(&t.version, "Newer version available"),
                    None => versioned(&t.version, "Checks GitHub releases for updates"),
                };
                k.details = vec![format!("Checked at {s}"), format!("From {from}")];
                k.deb_check = DebCheck::Known(s.clone());
                k.state = match newer {
                    Some(v) => State::UpdateAvailable(v.to_string()),
                    None => State::Installed,
                };
            }
        }
        kinds.push(k);
    }

    if let Some(f) = &app.flatpak {
        let mut k = row(Kind::Flatpak, &f.id);
        let installed = have.flatpak(&f.id);
        k.version = installed
            .map(|i| i.version.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or(f.version.clone());
        k.title = "Flatpak".into();
        k.subtitle = versioned(&k.version, "Updates from Flathub");
        if f.open_source() == Some(false) {
            k.subtitle.push_str(" · Not open source");
        }
        if f.verified {
            k.details.push("Verified by Flathub".into());
        }
        if let Some(i) = installed {
            if i.installation == crate::flatpak::Installation::User {
                k.details.push("Installed just for you".into());
            }
            k.state = match updates
                .flatpak
                .iter()
                .find(|u| u.id == i.id && u.version != i.version)
            {
                Some(u) => State::UpdateAvailable(u.version.clone()),
                None => State::Installed,
            };
        }
        if let Some(n) = &app.nix {
            k.comparison = comparison_line(&f.version, &n.version).to_string();
        }
        kinds.push(k);
    }

    // M49: an app from its project's own flake.
    if let Some(f) = app.flake.as_deref().and_then(|id| a.flake(id)) {
        let mut k = row(Kind::Flake, &f.id);
        k.title = "From its project's own recipe".into();
        k.version = f.version();
        let branch = if f.r#ref.is_empty() {
            String::new()
        } else {
            format!(" · branch {}", f.r#ref)
        };
        k.subtitle = format!(
            "Commit {} · {}{branch}",
            f.version(),
            crate::flake::from_words(&f.url, &f.name)
        );
        k.details = vec![
            "Built on this computer from the project's own recipe. NixOS hasn't checked it.".into(),
            format!("Package {}", f.attr),
        ];
        k.state = match updates.flake.get(&f.id) {
            Some(v) if *v != f.version() => State::UpdateAvailable(v.clone()),
            _ => State::Installed,
        };
        kinds.push(k);
    }

    if let Some(t) = app.translated.as_deref().and_then(|id| a.translated(id)) {
        let mut k = row(Kind::Translated, &t.id);
        k.title = "NixOS packages for an install command".into();
        k.subtitle = format!("For {} · from an install command", t.name);
        k.details = t.debs.clone();
        k.state = State::Installed;
        kinds.push(k);
    }

    kinds.sort_by_key(|k| k.kind);
    if let Some(first) = kinds.first_mut() {
        first.recommended = true;
    }
    let any_installed = kinds.iter().any(|k| k.state.installed());
    for k in &mut kinds {
        let installable = matches!(k.kind, Kind::Nix | Kind::Recipe | Kind::Flatpak);
        k.button = match (k.state.installed(), installable, any_installed) {
            (false, true, false) => Button::Install,
            (false, true, true) => Button::SwitchTo,
            _ => Button::None,
        };
    }

    let developer = match (&app.flatpak, app.deb.as_deref().and_then(|id| a.deb(id))) {
        (Some(f), _) if !f.developer.is_empty() => f.from_developer(),
        (_, Some(d)) => format!("from {}", crate::apps::publisher(&d.maintainer)),
        _ => match app.appimage.as_deref().and_then(|id| a.appimage(id)) {
            Some(i) if !i.publisher.is_empty() => format!("from {}", i.publisher),
            _ => String::new(),
        },
    };

    let catalog = app.flatpak.as_ref();
    let nix_text = app
        .nix
        .as_ref()
        .map(|n| n.description.trim().to_string())
        .unwrap_or_default();
    let description = match catalog {
        Some(f) if !f.description.is_empty() => f.description.clone(),
        // The package's own words, when the header doesn't already say them.
        _ if !nix_text.is_empty() && nix_text != app.summary.trim() => {
            vec![Block::Paragraph(vec![crate::catalog::Span::Text(nix_text)])]
        }
        _ => Vec::new(),
    };
    let website = catalog
        .map(|f| f.homepage.clone())
        .filter(|h| !h.is_empty())
        .or_else(|| app.nix.as_ref().map(|n| n.homepage.clone()))
        .unwrap_or_default();
    let licence = match catalog.map(|f| f.licence_line()).filter(|l| !l.is_empty()) {
        Some(l) => l,
        None => match &app.nix {
            Some(n) if n.unfree => "Not open source".into(),
            Some(_) => "Open source".into(),
            None => String::new(),
        },
    };
    Page {
        name: app.name.clone(),
        developer,
        summary: app.summary.clone(),
        kinds,
        about: About {
            description,
            website,
            bugtracker: catalog.map(|f| f.bugtracker.clone()).unwrap_or_default(),
            licence,
            updated: catalog.map(|f| f.last_updated()).unwrap_or_default(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{Apps, DebApp, NixApp, RecipeApp};
    use crate::catalog::CatalogApp;
    use crate::flatpak::{Installation, Installed};
    use crate::search::{NixKind, RecipeKind};

    fn krita() -> App {
        App {
            name: "Krita".into(),
            summary: "Digital painting".into(),
            flatpak: Some(CatalogApp {
                id: "org.kde.krita".into(),
                name: "Krita".into(),
                developer: "KDE".into(),
                verified: true,
                license: "GPL-3.0-or-later".into(),
                homepage: "https://krita.org".into(),
                version: "5.3.5".into(),
                branch: "stable".into(),
                released: "2026-11-25".into(),
                bugtracker: "https://bugs.kde.org".into(),
                ..CatalogApp::default()
            }),
            nix: Some(NixKind {
                attr: "krita".into(),
                name: "Krita".into(),
                version: "5.3.1".into(),
                description: "Free and open source painting application".into(),
                unfree: false,
                homepage: "https://krita.org/".into(),
                pname: "krita".into(),
                main_program: "krita".into(),
            }),
            ..App::default()
        }
    }

    fn flatpak(id: &str, version: &str) -> Installed {
        Installed {
            id: id.into(),
            name: String::new(),
            version: version.into(),
            branch: "stable".into(),
            arch: "x86_64".into(),
            origin: "flathub".into(),
            installation: Installation::System,
        }
    }

    fn nix(attr: &str, version: &str) -> NixApp {
        NixApp {
            attr: attr.into(),
            name: "Krita".into(),
            version: version.into(),
            ..NixApp::default()
        }
    }

    fn build_with(app: &App, apps: &Apps, flatpaks: &[Installed], updates: &[Update]) -> Page {
        let appimage = BTreeMap::new();
        let deb = BTreeMap::new();
        build(
            app,
            &Have { apps, flatpaks },
            &Updates {
                flatpak: updates,
                appimage: &appimage,
                deb: &deb,
                tar: &BTreeMap::new(),
                flake: &BTreeMap::new(),
            },
        )
    }

    /// M54 C: an app nobody checked is never called up to date.
    #[test]
    fn what_a_check_for_updates_says() {
        let n = |v: &[&str]| -> Vec<String> { v.iter().map(|s| s.to_string()).collect() };
        let none = Vec::new();
        assert_eq!(
            checked_note(0, 3, &none, &none),
            "Your apps are up to date."
        );
        assert_eq!(checked_note(1, 3, &none, &none), "An update is available.");
        assert_eq!(
            checked_note(0, 8, &n(&["Vibe"]), &none),
            "Gimbal can't check Vibe for updates. Your other apps are up to date."
        );
        assert_eq!(
            checked_note(0, 0, &n(&["Vibe"]), &none),
            "Gimbal can't check Vibe for updates."
        );
        assert_eq!(
            checked_note(2, 4, &n(&["A", "B", "C"]), &n(&["Zoom", "Slack"])),
            "2 updates are available. Couldn't check Zoom and Slack just now. Gimbal can't check 3 apps for updates."
        );
    }

    #[test]
    fn nothing_installed_offers_every_kind_nixos_first() {
        let page = build_with(&krita(), &Apps::default(), &[], &[]);
        assert_eq!(page.developer, "from KDE");
        let kinds: Vec<(Kind, bool, Button)> = page
            .kinds
            .iter()
            .map(|k| (k.kind, k.recommended, k.button))
            .collect();
        assert_eq!(
            kinds,
            [
                (Kind::Nix, true, Button::Install),
                (Kind::Flatpak, false, Button::Install)
            ]
        );
        let n = page.row(Kind::Nix).unwrap();
        assert_eq!(n.subtitle, "Version 5.3.1 · from NixOS");
        assert_eq!(
            n.details,
            ["Package: krita", "Installed for everyone on this computer"]
        );
        let f = page.row(Kind::Flatpak).unwrap();
        assert_eq!(f.subtitle, "Version 5.3.5 · Updates from Flathub");
        assert_eq!(f.details, ["Verified by Flathub"]);
        assert_eq!(
            f.comparison,
            "The Flatpak is newer. Choose it if you need what's new."
        );
        assert_eq!(page.about.licence, "Open source (GPL-3.0-or-later)");
        assert_eq!(page.about.updated, "Last updated Nov 25, 2026");
        assert_eq!(page.about.website, "https://krita.org");
        assert_eq!(page.about.bugtracker, "https://bugs.kde.org");
    }

    #[test]
    fn one_kind_installed_offers_switching_and_updates_show() {
        let installed = [flatpak("org.kde.krita", "5.3.4")];
        let updates = [Update {
            id: "org.kde.krita".into(),
            version: "5.3.5".into(),
            ..Update::default()
        }];
        let page = build_with(&krita(), &Apps::default(), &installed, &updates);
        let f = page.row(Kind::Flatpak).unwrap();
        assert_eq!(f.state, State::UpdateAvailable("5.3.5".into()));
        assert_eq!(f.button, Button::None);
        assert_eq!(f.subtitle, "Version 5.3.4 · Updates from Flathub");
        let n = page.row(Kind::Nix).unwrap();
        assert_eq!(n.button, Button::SwitchTo);
        assert!(n.recommended, "recommended whether or not it's installed");

        // Both installed: no buttons to install anything.
        let apps = Apps {
            nixpkgs: vec![nix("krita", "5.3.1")],
            ..Apps::default()
        };
        let page = build_with(&krita(), &apps, &installed, &[]);
        assert_eq!(page.installed().len(), 2);
        assert!(page.kinds.iter().all(|k| k.button == Button::None));
        assert_eq!(page.row(Kind::Flatpak).unwrap().state, State::Installed);
    }

    #[test]
    fn a_recipe_takes_the_packages_place_and_imports_show_only_installed() {
        let steam = App {
            name: "Steam".into(),
            recipe: Some(RecipeKind {
                id: "steam".into(),
                name: "Steam".into(),
                summary: "Games".into(),
                changes: vec!["Turn on Steam".into()],
            }),
            flatpak: Some(CatalogApp {
                id: "com.valvesoftware.Steam".into(),
                name: "Steam".into(),
                license: "LicenseRef-proprietary".into(),
                version: "1.0.0.85".into(),
                ..CatalogApp::default()
            }),
            ..App::default()
        };
        let page = build_with(&steam, &Apps::default(), &[], &[]);
        let r = &page.kinds[0];
        assert_eq!((r.kind, r.recommended), (Kind::Recipe, true));
        assert_eq!(r.title, "NixOS, set up by Gimbal");
        assert_eq!(
            r.details,
            [
                "Turn on Steam",
                "Gimbal does this with NixOS settings, and Remove undoes it."
            ]
        );
        assert_eq!(
            page.row(Kind::Flatpak).unwrap().subtitle,
            "Version 1.0.0.85 · Updates from Flathub · Not open source"
        );
        assert_eq!(page.about.licence, "Not open source");
        let apps = Apps {
            recipes: vec![RecipeApp {
                id: "steam".into(),
                name: "Steam".into(),
                users: vec!["kyle".into()],
                instead_of: String::new(),
                channel: None,
            }],
            ..Apps::default()
        };
        let page = build_with(&steam, &apps, &[], &[]);
        assert_eq!(page.kinds[0].state, State::Installed);
        assert_eq!(page.row(Kind::Flatpak).unwrap().button, Button::SwitchTo);

        // A .deb joins only when the app says so (G3 decides that); it shows
        // between NixOS and Flatpak, installed, with nothing to install.
        let mut zoom = krita();
        zoom.deb = Some("zoom".into());
        let apps = Apps {
            debs: vec![DebApp {
                id: "zoom".into(),
                version: "6.4".into(),
                maintainer: "Zoom <x@zoom.us>".into(),
                file: "zoom_6.4_amd64.deb".into(),
                ..DebApp::default()
            }],
            ..Apps::default()
        };
        let page = build_with(&zoom, &apps, &[], &[]);
        let kinds: Vec<(Kind, Button)> = page.kinds.iter().map(|k| (k.kind, k.button)).collect();
        assert_eq!(
            kinds,
            [
                (Kind::Nix, Button::SwitchTo),
                (Kind::Deb, Button::None),
                (Kind::Flatpak, Button::SwitchTo)
            ]
        );
        let d = page.row(Kind::Deb).unwrap();
        assert_eq!(d.subtitle, "Version 6.4 · No automatic updates");
        assert_eq!(
            d.details,
            [
                "From zoom_6.4_amd64.deb",
                "Gimbal doesn't know where to check this app for updates."
            ]
        );
        assert_eq!(d.deb_check, DebCheck::Unknown);

        // P5d: a source, and a newer version found.
        let appimage = BTreeMap::new();
        let mut deb = BTreeMap::new();
        deb.insert(
            "zoom".to_string(),
            DebInfo {
                source: Some("its download link at zoom.us".into()),
                weekly: false,
                available: Some("6.5".into()),
                error: None,
                updated_by: None,
            },
        );
        let page = build(
            &zoom,
            &Have {
                apps: &apps,
                flatpaks: &[],
            },
            &Updates {
                flatpak: &[],
                appimage: &appimage,
                deb: &deb,
                tar: &BTreeMap::new(),
                flake: &BTreeMap::new(),
            },
        );
        let d = page.row(Kind::Deb).unwrap();
        assert_eq!(d.state, State::UpdateAvailable("6.5".into()));
        assert_eq!(
            d.subtitle,
            "Version 6.4 · Updates from the developer, through Gimbal"
        );
        assert_eq!(
            d.deb_check,
            DebCheck::Known("its download link at zoom.us".into())
        );
        // Bridged (M30): it says who updates it; the update stays offered.
        let mut bridged = deb.clone();
        bridged.get_mut("zoom").unwrap().updated_by = Some("ArtCraft Launcher".into());
        let page = build(
            &zoom,
            &Have {
                apps: &apps,
                flatpaks: &[],
            },
            &Updates {
                flatpak: &[],
                appimage: &appimage,
                deb: &bridged,
                tar: &BTreeMap::new(),
                flake: &BTreeMap::new(),
            },
        );
        let d = page.row(Kind::Deb).unwrap();
        assert_eq!(d.subtitle, "Version 6.4 · Updated by ArtCraft Launcher");
        assert_eq!(d.state, State::UpdateAvailable("6.5".into()));
        // An older one found is no update; a weekly source says so.
        deb.insert(
            "zoom".to_string(),
            DebInfo {
                source: Some("its download link at webex.com".into()),
                weekly: true,
                available: Some("6.3".into()),
                error: None,
                updated_by: None,
            },
        );
        let page = build(
            &zoom,
            &Have {
                apps: &apps,
                flatpaks: &[],
            },
            &Updates {
                flatpak: &[],
                appimage: &appimage,
                deb: &deb,
                tar: &BTreeMap::new(),
                flake: &BTreeMap::new(),
            },
        );
        let d = page.row(Kind::Deb).unwrap();
        assert_eq!(d.state, State::Installed);
        assert!(matches!(d.deb_check, DebCheck::Weekly(_)));
        assert_eq!(page.developer, "from KDE", "the catalog's developer first");
    }

    #[test]
    fn a_nixos_only_app_describes_itself_once() {
        let app = App {
            name: "moonlight-embedded".into(),
            summary: "Open source GameStream client".into(),
            nix: Some(NixKind {
                attr: "moonlight-embedded".into(),
                name: "moonlight-embedded".into(),
                version: "2.7.1".into(),
                description: "Open source GameStream client".into(),
                unfree: true,
                homepage: "https://example.org".into(),
                pname: "moonlight-embedded".into(),
                main_program: "moonlight".into(),
            }),
            ..App::default()
        };
        let page = build_with(&app, &Apps::default(), &[], &[]);
        assert_eq!(page.developer, "");
        assert!(page.about.description.is_empty(), "the header says it");
        assert_eq!(page.about.licence, "Not open source");
        assert_eq!(page.about.website, "https://example.org");
        assert_eq!(
            page.kinds[0].subtitle,
            "Version 2.7.1 · from NixOS · Not open source"
        );
        assert_eq!(
            comparison_line("1.0", "1.0"),
            "The NixOS version is as new or newer."
        );
        assert_eq!(comparison_line("", "1.0"), "");
    }
}
