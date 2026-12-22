// SPDX-License-Identifier: GPL-3.0-or-later
//! One search for apps across NixOS and Flathub (gimbal-manager-prompts/
//! P5b-flatpaks-and-search.md, F10-F13, F15). Each app is one entry, with
//! the kinds it comes in; an app counts as the same in both only when
//! gimbal-nix's hand list says so, or when its homepage *and* its name agree
//! with exactly one NixOS package (F12). Never on the name alone. An app
//! that needs system setup (Steam, Docker) is offered through its Gimbal
//! recipe as its NixOS kind, when Gimbal has one.
//!
//! P5c (gimbal-manager-prompts/P5c-one-page-per-app.md) adds the installed
//! side: imported `.deb`s and AppImages join the app their hand-list
//! attribute names (G3), installed things are grouped one row per app
//! (G12), and apps are browsed by category (G13). No I/O.

use std::collections::HashMap;

use crate::apps::Apps;
use crate::catalog::CatalogApp;
use crate::nixindex::Index;
use crate::packages::{Package, PackageList};

/// An app's NixOS kind.
#[derive(Debug, Clone, PartialEq)]
pub struct NixKind {
    pub attr: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub unfree: bool,
    /// From the NixOS package list, when it has the attribute.
    pub homepage: String,
    pub pname: String,
    pub main_program: String,
}

/// An app's NixOS kind when it's a Gimbal recipe (system setup, not just a
/// package).
#[derive(Debug, Clone, PartialEq)]
pub struct RecipeKind {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub changes: Vec<String>,
}

/// How a Flatpak and a NixOS package were found to be the same app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matched {
    /// gimbal-nix's hand list (`lib/flathub-nixpkgs.nix`).
    HandList,
    /// The same homepage and the same name (F12's automatic rule).
    Automatic,
}

/// One app in the search, with the kinds it comes in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct App {
    pub name: String,
    pub summary: String,
    pub flatpak: Option<CatalogApp>,
    pub nix: Option<NixKind>,
    /// The recipe, in place of `nix`, for an app that needs system setup.
    pub recipe: Option<RecipeKind>,
    pub matched: Option<Matched>,
    /// Installed only (G3, G4): the imported `.deb`'s and AppImage's ids in
    /// `apps.json`, and an install command's translated packages.
    pub deb: Option<String>,
    pub appimage: Option<String>,
    pub tar: Option<String>,
    pub translated: Option<String>,
    /// M49: an app from its project's own flake.
    pub flake: Option<String>,
}

impl App {
    /// "NixOS · Flatpak", in D13's order.
    pub fn kinds(&self) -> String {
        let mut kinds = Vec::new();
        if self.nix.is_some() {
            kinds.push("NixOS");
        }
        if self.recipe.is_some() {
            kinds.push("NixOS (set up by Gimbal)");
        }
        if self.flatpak.is_some() {
            kinds.push("Flatpak");
        }
        kinds.join(" · ")
    }
}

/// One thing installed, by kind and its id in `apps.json` or Flatpak.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Thing {
    Deb(String),
    Nix(String),
    Recipe(String),
    Translated(String),
    AppImage(String),
    Tar(String),
    Flatpak(String),
    /// M49: an app from its project's own flake.
    Flake(String),
}

/// Everything installed: `apps.json` and Flatpak's list.
#[derive(Debug, Clone, Copy)]
pub struct Have<'a> {
    pub apps: &'a Apps,
    pub flatpaks: &'a [crate::flatpak::Installed],
}

impl Have<'_> {
    /// Every installed thing, in the list's order: `.deb`s, NixOS apps,
    /// recipes, install commands' packages, AppImages, Flatpaks.
    pub fn things(&self) -> Vec<Thing> {
        let a = self.apps;
        a.debs
            .iter()
            .map(|d| Thing::Deb(d.id.clone()))
            .chain(a.nixpkgs.iter().map(|n| Thing::Nix(n.attr.clone())))
            .chain(a.recipes.iter().map(|r| Thing::Recipe(r.id.clone())))
            .chain(a.translated.iter().map(|t| Thing::Translated(t.id.clone())))
            .chain(a.flakes.iter().map(|f| Thing::Flake(f.id.clone())))
            .chain(a.appimages.iter().map(|i| Thing::AppImage(i.id.clone())))
            .chain(a.tars.iter().map(|t| Thing::Tar(t.id.clone())))
            .chain(self.flatpaks.iter().map(|f| Thing::Flatpak(f.id.clone())))
            .collect()
    }

    pub fn flatpak(&self, id: &str) -> Option<&crate::flatpak::Installed> {
        self.flatpaks.iter().find(|f| f.id == id)
    }

    /// Whether this app's thing of each kind is installed.
    pub fn has(&self, thing: &Thing) -> bool {
        let a = self.apps;
        match thing {
            Thing::Deb(id) => a.deb(id).is_some(),
            Thing::Nix(attr) => a.nix(attr).is_some(),
            Thing::Recipe(id) => a.recipe(id).is_some(),
            Thing::Translated(id) => a.translated(id).is_some(),
            Thing::Flake(id) => a.flake(id).is_some(),
            Thing::AppImage(id) => a.appimage(id).is_some(),
            Thing::Tar(id) => a.tar(id).is_some(),
            Thing::Flatpak(id) => self.flatpak(id).is_some(),
        }
    }
}

/// An installed app: the app, and its things that are installed (G12).
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledApp {
    pub app: App,
    pub things: Vec<Thing>,
}

/// Browsing (G13): Flathub's main categories, in plain words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    AudioVideo,
    Development,
    Education,
    Game,
    Graphics,
    Network,
    Office,
    Science,
    System,
    Utility,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::AudioVideo,
        Category::Development,
        Category::Education,
        Category::Game,
        Category::Graphics,
        Category::Network,
        Category::Office,
        Category::Science,
        Category::System,
        Category::Utility,
    ];

    /// The freedesktop main category.
    pub fn key(self) -> &'static str {
        match self {
            Category::AudioVideo => "AudioVideo",
            Category::Development => "Development",
            Category::Education => "Education",
            Category::Game => "Game",
            Category::Graphics => "Graphics",
            Category::Network => "Network",
            Category::Office => "Office",
            Category::Science => "Science",
            Category::System => "System",
            Category::Utility => "Utility",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Category::AudioVideo => "Audio & Video",
            Category::Development => "Development",
            Category::Education => "Education",
            Category::Game => "Games",
            Category::Graphics => "Graphics & Photos",
            Category::Network => "Internet & Chat",
            Category::Office => "Office",
            Category::Science => "Science",
            Category::System => "System",
            Category::Utility => "Utilities",
        }
    }

    /// Whether an app with these categories belongs here. `Audio` and
    /// `Video` alone count as Audio & Video.
    pub fn has(self, categories: &[String]) -> bool {
        categories.iter().any(|c| {
            c == self.key() || (self == Category::AudioVideo && (c == "Audio" || c == "Video"))
        })
    }
}

/// What's installed, for marking results.
#[derive(Debug, Clone, Copy, Default)]
pub struct Installed<'a> {
    /// `apps.json` nixpkgs attributes.
    pub nix: &'a [String],
    /// Installed Flatpak app ids.
    pub flatpak: &'a [String],
    /// Recipe ids set up for this account.
    pub recipes: &'a [String],
}

/// A result: the app and which of its kinds are installed.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub app: App,
    pub nix_installed: bool,
    pub flatpak_installed: bool,
}

impl Hit {
    pub fn installed(&self) -> bool {
        self.nix_installed || self.flatpak_installed
    }
}

/// A query's results: apps first, then other NixOS packages (F10).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Results {
    pub apps: Vec<Hit>,
    pub more_from_nixos: Vec<Package>,
}

pub const MAX_APPS: usize = 50;
pub const MAX_MORE: usize = 20;

struct Keys {
    name: String,
    /// Keywords, the Flatpak id and the attribute.
    words: String,
    summary: String,
}

/// The search's index, built once (F12's matching included).
pub struct SearchIndex {
    apps: Vec<App>,
    keys: Vec<Keys>,
    packages: Vec<Package>,
    package_keys: Vec<(String, String)>,
    by_flatpak: HashMap<String, usize>,
    by_attr: HashMap<String, usize>,
    by_recipe: HashMap<String, usize>,
    /// Hand lists (G3): `.deb` package name and AppImage key -> attribute.
    deb_attr: HashMap<String, String>,
    appimage_attr: HashMap<String, String>,
    needs_setup: Vec<String>,
}

/// A NixOS kind from the package list.
pub fn nix_kind(p: &Package) -> NixKind {
    NixKind {
        attr: p.attr.clone(),
        name: p.pname.clone(),
        version: p.version.clone(),
        description: p.description.clone(),
        unfree: p.unfree,
        homepage: p.homepage.clone(),
        pname: p.pname.clone(),
        main_program: p.main_program.clone(),
    }
}

/// Lowercase, with common accents taken off: "Café" and "cafe" match.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => out.push('a'),
            'ç' | 'č' | 'ć' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ñ' | 'ň' | 'ń' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'š' | 'ś' => out.push('s'),
            'ž' | 'ź' | 'ż' => out.push('z'),
            'ß' => out.push_str("ss"),
            'ł' => out.push('l'),
            'ř' => out.push('r'),
            _ => out.push(c),
        }
    }
    out
}

/// A homepage for comparing: https, no `www.`, no trailing `/`, lowercase
/// host. Empty stays empty.
pub fn normalize_homepage(url: &str) -> String {
    let url = url.trim();
    if url.is_empty() {
        return String::new();
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        host.to_ascii_lowercase()
    } else {
        format!("{}/{path}", host.to_ascii_lowercase())
    }
}

/// The names a Flatpak goes by for F12: its name lowercased with spaces as
/// `-`, and the last part of its id lowercased.
fn flatpak_names(app: &CatalogApp) -> [String; 2] {
    [
        fold(&app.name)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-"),
        app.id.rsplit('.').next().unwrap_or("").to_lowercase(),
    ]
}

impl SearchIndex {
    /// Builds the index from Flathub's catalog, gimbal-nix's index (its
    /// hand lists and `needsSetup`) and the NixOS package list.
    pub fn build(catalog: &[CatalogApp], index: &Index, packages: &PackageList) -> SearchIndex {
        let needs_setup = index.needs_setup.clone();
        let setup = |attr: &str| needs_setup.iter().any(|a| a == attr);
        let nix_of_package = |p: &Package| nix_kind(p);
        let nix_of_entry = |e: &crate::nixindex::Entry| {
            let p = packages.get(&e.attr);
            NixKind {
                attr: e.attr.clone(),
                name: e.name.clone(),
                version: e.version.clone(),
                description: e.description.clone(),
                unfree: e.unfree,
                homepage: p.map(|p| p.homepage.clone()).unwrap_or_default(),
                pname: p.map(|p| p.pname.clone()).unwrap_or_default(),
                main_program: p.map(|p| p.main_program.clone()).unwrap_or_default(),
            }
        };
        // Homepage -> packages, for the automatic rule.
        let mut by_homepage: HashMap<String, Vec<&Package>> = HashMap::new();
        for p in &packages.packages {
            let h = normalize_homepage(&p.homepage);
            if !h.is_empty() && !setup(&p.attr) {
                by_homepage.entry(h).or_default().push(p);
            }
        }

        let recipe_kind = |id: &str, r: &crate::nixindex::Recipe| RecipeKind {
            id: id.to_string(),
            name: r.name.clone(),
            summary: r.summary.clone(),
            changes: r.changes.clone(),
        };
        let recipe_for: HashMap<&str, (&String, &crate::nixindex::Recipe)> = index
            .recipes
            .iter()
            .filter(|(_, r)| !r.flathub.is_empty())
            .map(|(id, r)| (r.flathub.as_str(), (id, r)))
            .collect();
        let mut apps: Vec<App> = Vec::new();
        for app in catalog {
            if let Some((id, r)) = recipe_for.get(app.id.as_str()) {
                apps.push(App {
                    name: app.name.clone(),
                    summary: app.summary.clone(),
                    flatpak: Some(app.clone()),
                    recipe: Some(recipe_kind(id, r)),
                    matched: Some(Matched::HandList),
                    ..App::default()
                });
                continue;
            }
            let (nix, matched) = if let Some(e) = index.flathub.get(&app.id)
                && !setup(&e.attr)
            {
                (Some(nix_of_entry(e)), Some(Matched::HandList))
            } else {
                let names = flatpak_names(app);
                let found: Vec<&&Package> = by_homepage
                    .get(&normalize_homepage(&app.homepage))
                    .map(|list| {
                        list.iter()
                            .filter(|p| {
                                names.iter().any(|n| {
                                    !n.is_empty() && (p.pname == *n || p.main_program == *n)
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                match found.as_slice() {
                    [one] => (Some(nix_of_package(one)), Some(Matched::Automatic)),
                    _ => (None, None),
                }
            };
            apps.push(App {
                name: app.name.clone(),
                summary: app.summary.clone(),
                flatpak: Some(app.clone()),
                nix,
                matched,
                ..App::default()
            });
        }
        // Recipes without a Flatpak in the catalog: their own entries.
        let with_flatpak: std::collections::HashSet<String> = apps
            .iter()
            .filter_map(|a| a.recipe.as_ref().map(|r| r.id.clone()))
            .collect();
        let standalone: Vec<App> = index
            .recipes
            .iter()
            .filter(|(id, _)| !with_flatpak.contains(id.as_str()))
            .map(|(id, r)| App {
                name: r.name.clone(),
                summary: r.summary.clone(),
                recipe: Some(recipe_kind(id, r)),
                ..App::default()
            })
            .collect();
        apps.extend(standalone);
        // Hand-listed NixOS apps without a Flatpak: their own entries.
        let mut seen: std::collections::HashSet<String> = apps
            .iter()
            .filter_map(|a| a.nix.as_ref().map(|n| n.attr.clone()))
            .collect();
        for e in index
            .apps
            .values()
            .chain(index.appimages.values())
            .chain(index.flathub.values())
        {
            if setup(&e.attr) || !seen.insert(e.attr.clone()) {
                continue;
            }
            apps.push(App {
                name: e.name.clone(),
                summary: e.description.clone(),
                nix: Some(nix_of_entry(e)),
                ..App::default()
            });
        }

        let keys = apps
            .iter()
            .map(|a| {
                let mut words = String::new();
                if let Some(f) = &a.flatpak {
                    words.push_str(&f.keywords.join(" "));
                    words.push(' ');
                    words.push_str(&f.id);
                }
                if let Some(n) = &a.nix {
                    words.push(' ');
                    words.push_str(&n.attr);
                }
                if let Some(r) = &a.recipe {
                    words.push(' ');
                    words.push_str(&r.id);
                }
                Keys {
                    name: fold(&a.name),
                    words: fold(&words),
                    summary: fold(&a.summary),
                }
            })
            .collect();
        let by_flatpak = apps
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.flatpak.as_ref().map(|f| (f.id.clone(), i)))
            .collect();
        let by_attr = apps
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.nix.as_ref().map(|n| (n.attr.clone(), i)))
            .collect();
        let by_recipe = apps
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.recipe.as_ref().map(|r| (r.id.clone(), i)))
            .collect();
        let deb_attr = index
            .apps
            .iter()
            .map(|(k, e)| (k.clone(), e.attr.clone()))
            .collect();
        let appimage_attr = index
            .appimages
            .iter()
            .map(|(k, e)| (k.clone(), e.attr.clone()))
            .collect();
        let packages: Vec<Package> = packages
            .packages
            .iter()
            .filter(|p| !setup(&p.attr))
            .cloned()
            .collect();
        let package_keys = packages
            .iter()
            .map(|p| {
                (
                    fold(&format!("{} {}", p.attr, p.pname)),
                    fold(&p.description),
                )
            })
            .collect();
        SearchIndex {
            apps,
            keys,
            packages,
            package_keys,
            by_flatpak,
            by_attr,
            by_recipe,
            deb_attr,
            appimage_attr,
            needs_setup,
        }
    }

    /// How many apps the index has.
    pub fn len(&self) -> usize {
        self.apps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    /// The app a Flatpak belongs to.
    pub fn for_flatpak(&self, id: &str) -> Option<&App> {
        self.by_flatpak.get(id).map(|i| &self.apps[*i])
    }

    /// The app a NixOS attribute belongs to.
    pub fn for_attr(&self, attr: &str) -> Option<&App> {
        self.by_attr.get(attr).map(|i| &self.apps[*i])
    }

    /// The app a recipe stands for.
    pub fn for_recipe(&self, id: &str) -> Option<&App> {
        self.by_recipe.get(id).map(|i| &self.apps[*i])
    }

    /// A NixOS package from the list, by attribute (not just the apps).
    pub fn package(&self, attr: &str) -> Option<&Package> {
        self.packages
            .binary_search_by(|p| p.attr.as_str().cmp(attr))
            .ok()
            .map(|i| &self.packages[i])
    }

    /// NixOS packages whose program is called `program` (`rg` → ripgrep),
    /// for `gimbal install` (M39, I2). The attribute itself isn't counted.
    pub fn by_program(&self, program: &str) -> Vec<&Package> {
        self.packages
            .iter()
            .filter(|p| p.main_program == program && p.attr != program)
            .collect()
    }

    /// The app a NixOS package belongs to: its index app, else one made from
    /// the package ("More from NixOS").
    pub fn app_for_package(&self, p: &Package) -> App {
        self.for_attr(&p.attr).cloned().unwrap_or_else(|| App {
            name: p.pname.clone(),
            summary: p.description.clone(),
            nix: Some(nix_kind(p)),
            ..App::default()
        })
    }

    /// The index app an installed thing belongs to (G3): by its id, or for
    /// an import, by the attribute its hand-list entry names.
    fn index_of(&self, thing: &Thing, have: &Have<'_>) -> Option<usize> {
        match thing {
            Thing::Nix(attr) => self.by_attr.get(attr).copied(),
            Thing::Recipe(id) => self.by_recipe.get(id).copied(),
            Thing::Flatpak(id) => self.by_flatpak.get(id).copied(),
            Thing::Deb(id) => self
                .deb_attr
                .get(id)
                .and_then(|attr| self.by_attr.get(attr).copied()),
            Thing::AppImage(id) => {
                let name = have
                    .apps
                    .appimage(id)
                    .map(|a| a.name.to_lowercase())
                    .unwrap_or_default();
                self.appimage_attr
                    .get(id)
                    .or_else(|| self.appimage_attr.get(&name))
                    .and_then(|attr| self.by_attr.get(attr).copied())
            }
            Thing::Translated(_) | Thing::Flake(_) | Thing::Tar(_) => None,
        }
    }

    /// An app for an installed thing no index app covers, from its record.
    fn app_from_record(&self, thing: &Thing, have: &Have<'_>) -> App {
        let a = have.apps;
        match thing {
            Thing::Nix(attr) => {
                let record = a.nix(attr);
                let name = record.map(|n| n.name.clone()).unwrap_or(attr.clone());
                let mut nix = match self.package(attr) {
                    Some(p) => nix_kind(p),
                    None => NixKind {
                        attr: attr.clone(),
                        name: name.clone(),
                        version: record.map(|n| n.version.clone()).unwrap_or_default(),
                        description: String::new(),
                        unfree: record.is_some_and(|n| n.unfree),
                        homepage: String::new(),
                        pname: record.map(|n| n.pname.clone()).unwrap_or_default(),
                        main_program: String::new(),
                    },
                };
                nix.name = name.clone();
                App {
                    name,
                    summary: nix.description.clone(),
                    nix: Some(nix),
                    ..App::default()
                }
            }
            Thing::Recipe(id) => {
                let name = a.recipe(id).map(|r| r.name.clone()).unwrap_or(id.clone());
                App {
                    name: name.clone(),
                    recipe: Some(RecipeKind {
                        id: id.clone(),
                        name,
                        summary: String::new(),
                        changes: Vec::new(),
                    }),
                    ..App::default()
                }
            }
            Thing::Deb(id) => {
                let d = a.deb(id);
                App {
                    name: d
                        .map(|d| d.summary.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(id.clone()),
                    ..App::default()
                }
            }
            Thing::AppImage(id) => {
                let i = a.appimage(id);
                App {
                    name: i.map(|i| i.name.clone()).unwrap_or(id.clone()),
                    summary: i.map(|i| i.summary.clone()).unwrap_or_default(),
                    ..App::default()
                }
            }
            Thing::Tar(id) => {
                let t = a.tar(id);
                App {
                    name: t.map(|t| t.name.clone()).unwrap_or(id.clone()),
                    summary: t.map(|t| t.summary.clone()).unwrap_or_default(),
                    ..App::default()
                }
            }
            Thing::Flake(id) => App {
                name: a.flake(id).map(|f| f.name.clone()).unwrap_or(id.clone()),
                summary: "From its project's own recipe".into(),
                ..App::default()
            },
            Thing::Translated(id) => App {
                name: a
                    .translated(id)
                    .map(|t| format!("Packages for {}", t.name))
                    .unwrap_or(id.clone()),
                ..App::default()
            },
            Thing::Flatpak(id) => {
                let f = have.flatpak(id);
                App {
                    name: f
                        .map(|f| f.display_name().to_string())
                        .unwrap_or(id.clone()),
                    flatpak: Some(CatalogApp {
                        id: id.clone(),
                        name: f.map(|f| f.name.clone()).unwrap_or_default(),
                        version: f.map(|f| f.version.clone()).unwrap_or_default(),
                        branch: f.map(|f| f.branch.clone()).unwrap_or("stable".into()),
                        ..CatalogApp::default()
                    }),
                    ..App::default()
                }
            }
        }
    }

    /// Adds an app's installed imports (G3): a `.deb` or AppImage whose
    /// hand-list attribute is this app's NixOS one.
    pub fn with_imports(&self, mut app: App, have: &Have<'_>) -> App {
        let Some(attr) = app.nix.as_ref().map(|n| n.attr.clone()) else {
            return app;
        };
        if app.deb.is_none() {
            app.deb = have
                .apps
                .debs
                .iter()
                .find(|d| self.deb_attr.get(&d.id) == Some(&attr))
                .map(|d| d.id.clone());
        }
        if app.appimage.is_none() {
            app.appimage = have
                .apps
                .appimages
                .iter()
                .find(|i| {
                    self.appimage_attr
                        .get(&i.id)
                        .or_else(|| self.appimage_attr.get(&i.name.to_lowercase()))
                        == Some(&attr)
                })
                .map(|i| i.id.clone());
        }
        app
    }

    /// The installed apps, one per app (G12): things that are the same app
    /// (F12, G3) together, A-Z by name.
    pub fn installed_apps(&self, have: &Have<'_>) -> Vec<InstalledApp> {
        let mut by_index: HashMap<usize, usize> = HashMap::new();
        let mut out: Vec<InstalledApp> = Vec::new();
        for thing in have.things() {
            match self.index_of(&thing, have) {
                Some(i) => match by_index.get(&i) {
                    Some(&at) => out[at].things.push(thing),
                    None => {
                        by_index.insert(i, out.len());
                        out.push(InstalledApp {
                            app: self.apps[i].clone(),
                            things: vec![thing],
                        });
                    }
                },
                None => out.push(InstalledApp {
                    app: self.app_from_record(&thing, have),
                    things: vec![thing],
                }),
            }
        }
        for item in &mut out {
            for thing in &item.things {
                match thing {
                    Thing::Deb(id) => item.app.deb = Some(id.clone()),
                    Thing::AppImage(id) => item.app.appimage = Some(id.clone()),
                    Thing::Tar(id) => item.app.tar = Some(id.clone()),
                    Thing::Translated(id) => item.app.translated = Some(id.clone()),
                    Thing::Flake(id) => item.app.flake = Some(id.clone()),
                    _ => {}
                }
            }
        }
        out.sort_by_cached_key(|i| fold(&i.app.name));
        out
    }

    /// The installed app an installed thing belongs to.
    pub fn installed_app(&self, thing: &Thing, have: &Have<'_>) -> Option<InstalledApp> {
        self.installed_apps(have)
            .into_iter()
            .find(|i| i.things.contains(thing))
    }

    /// One category's apps (G13): one row per app, apps whose developer
    /// Flathub verified first, then A-Z. NixOS-only apps have no
    /// categories, so they come only through a Flatpak twin.
    pub fn for_category(&self, category: Category, installed: Installed<'_>) -> Vec<Hit> {
        let mut found: Vec<(bool, &str, usize)> = self
            .apps
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                let f = a.flatpak.as_ref()?;
                category
                    .has(&f.categories)
                    .then_some((!f.verified, self.keys[i].name.as_str(), i))
            })
            .collect();
        found.sort();
        found
            .into_iter()
            .map(|(_, _, i)| self.hit(i, installed))
            .collect()
    }

    fn hit(&self, i: usize, installed: Installed<'_>) -> Hit {
        let app = self.apps[i].clone();
        Hit {
            nix_installed: app
                .nix
                .as_ref()
                .is_some_and(|n| installed.nix.contains(&n.attr))
                || app
                    .recipe
                    .as_ref()
                    .is_some_and(|r| installed.recipes.contains(&r.id)),
            flatpak_installed: app
                .flatpak
                .as_ref()
                .is_some_and(|f| installed.flatpak.contains(&f.id)),
            app,
        }
    }

    /// Whether search keeps this attribute out (it needs system setup).
    pub fn needs_setup(&self, attr: &str) -> bool {
        self.needs_setup.iter().any(|a| a == attr)
    }

    /// Searches: apps ranked by where the words are found (the name, then
    /// keywords, ids and attributes, then the summary), then other NixOS
    /// packages that aren't one of those apps.
    pub fn query(&self, text: &str, installed: Installed<'_>) -> Results {
        let q = fold(text.trim());
        let words: Vec<&str> = q.split_whitespace().collect();
        if words.is_empty() {
            return Results::default();
        }
        let mut ranked: Vec<(u8, usize, usize)> = Vec::new();
        for (i, k) in self.keys.iter().enumerate() {
            let everywhere =
                |w: &&str| k.name.contains(*w) || k.words.contains(*w) || k.summary.contains(*w);
            if !words.iter().all(everywhere) {
                continue;
            }
            let rank = if k.name == q {
                0
            } else if k.name.starts_with(&q) {
                1
            } else if words.iter().all(|w| {
                k.name
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|n| n.starts_with(w))
            }) {
                2
            } else if words
                .iter()
                .all(|w| k.name.contains(*w) || k.words.contains(*w))
            {
                3
            } else {
                4
            };
            ranked.push((rank, k.name.len(), i));
        }
        ranked.sort();
        let apps: Vec<Hit> = ranked
            .iter()
            .take(MAX_APPS)
            .map(|&(_, _, i)| self.hit(i, installed))
            .collect();

        // Other NixOS packages: not an app above, nor any app in the index
        // (those are found by their own words).
        let mut more: Vec<(u8, usize)> = Vec::new();
        for (i, (names, description)) in self.package_keys.iter().enumerate() {
            let p = &self.packages[i];
            if self.by_attr.contains_key(&p.attr) {
                continue;
            }
            let rank = if p.attr == q || p.pname == q {
                0
            } else if words.iter().all(|w| names.contains(*w)) {
                if p.attr.starts_with(&q) { 1 } else { 2 }
            } else if words
                .iter()
                .all(|w| names.contains(*w) || description.contains(*w))
            {
                3
            } else {
                continue;
            };
            more.push((rank, i));
        }
        more.sort_by(|a, b| {
            (a.0, self.packages[a.1].attr.len(), &self.packages[a.1].attr).cmp(&(
                b.0,
                self.packages[b.1].attr.len(),
                &self.packages[b.1].attr,
            ))
        });
        Results {
            apps,
            more_from_nixos: more
                .into_iter()
                .take(MAX_MORE)
                .map(|(_, i)| self.packages[i].clone())
                .collect(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn flatpak(id: &str, name: &str, homepage: &str, summary: &str) -> CatalogApp {
        CatalogApp {
            id: id.into(),
            name: name.into(),
            summary: summary.into(),
            homepage: homepage.into(),
            branch: "stable".into(),
            ..CatalogApp::default()
        }
    }

    fn package(attr: &str, pname: &str, homepage: &str, main: &str) -> String {
        format!(r#""{attr}":["{pname}","1.0","About {attr}","{homepage}","{main}",0]"#)
    }

    pub(crate) fn fixture() -> SearchIndex {
        let catalog = vec![
            // Hand list.
            flatpak(
                "org.kde.okular",
                "Okular",
                "https://okular.kde.org",
                "Document viewer",
            ),
            // Automatic: same homepage, mainProgram = name.
            flatpak(
                "com.moonlight_stream.Moonlight",
                "Moonlight",
                "https://moonlight-stream.org",
                "Stream games",
            ),
            // Homepage agrees, name doesn't: separate.
            flatpak(
                "org.example.Viewer",
                "Fancy Viewer",
                "https://example.org/",
                "Views",
            ),
            // Name agrees, homepage doesn't: separate.
            flatpak(
                "io.other.Krita",
                "Krita",
                "https://not-krita.example",
                "A different Krita",
            ),
            // Two packages fit: separate.
            flatpak(
                "org.twins.Twin",
                "Twin",
                "https://twins.example",
                "Two of them",
            ),
            // Needs setup: no NixOS kind.
            flatpak(
                "com.valvesoftware.Steam",
                "Steam",
                "https://store.steampowered.com/",
                "Games",
            ),
            flatpak("org.cafe.Cafe", "Café Racer", "", "Coffee"),
        ];
        let index: Index = serde_json::from_str(
            r#"{"flathub":{"org.kde.okular":{"attr":"kdePackages.okular","name":"Okular","version":"26.08.3"}},
                "apps":{"brave-origin":{"attr":"brave-origin","name":"Brave Origin","version":"1.100","description":"Web browser"}},
                "needsSetup":["steam","docker"],
                "recipes":{
                  "steam":{"name":"Steam","summary":"Valve's game store.","changes":["Turn on Steam"],"flathub":"com.valvesoftware.Steam"},
                  "docker":{"name":"Docker","summary":"Runs containers.","changes":["Turn on the Docker service"]}}}"#,
        )
        .unwrap();
        let packages = PackageList::parse(Some(&format!(
            "{{\"packages\":{{{}}}}}",
            [
                package(
                    "moonlight-qt",
                    "moonlight-qt",
                    "https://moonlight-stream.org",
                    "moonlight"
                ),
                package(
                    "viewer-tool",
                    "viewer-tool",
                    "https://www.example.org",
                    "viewer-tool"
                ),
                package("krita", "krita", "https://krita.org/", "krita"),
                package("twin-a", "twin", "https://twins.example/", "twin"),
                package("twin-b", "twin", "https://twins.example", "twin"),
                package("steam", "steam", "https://store.steampowered.com/", "steam"),
                package(
                    "moonlight-embedded",
                    "moonlight-embedded",
                    "https://github.com/moonlight-stream/moonlight-embedded",
                    "moonlight"
                ),
                package("docker", "docker", "https://www.docker.com", "docker"),
                package("brave-origin", "brave-origin", "", "brave-origin"),
            ]
            .join(",")
        )));
        SearchIndex::build(&catalog, &index, &packages)
    }

    #[test]
    fn same_app_only_by_the_hand_list_or_homepage_and_name() {
        let s = fixture();
        let okular = s.for_flatpak("org.kde.okular").unwrap();
        assert_eq!(okular.nix.as_ref().unwrap().attr, "kdePackages.okular");
        assert_eq!(okular.matched, Some(Matched::HandList));
        assert_eq!(okular.kinds(), "NixOS · Flatpak");

        let moon = s.for_flatpak("com.moonlight_stream.Moonlight").unwrap();
        assert_eq!(moon.nix.as_ref().unwrap().attr, "moonlight-qt");
        assert_eq!(moon.matched, Some(Matched::Automatic));
        assert_eq!(s.for_attr("moonlight-qt").unwrap().name, "Moonlight");

        for id in ["org.example.Viewer", "io.other.Krita", "org.twins.Twin"] {
            let app = s.for_flatpak(id).unwrap();
            assert_eq!(app.nix, None, "{id}");
            assert_eq!(app.kinds(), "Flatpak");
        }
        // Steam needs setup: its recipe is the NixOS kind, never the package.
        let steam = s.for_flatpak("com.valvesoftware.Steam").unwrap();
        assert_eq!(steam.nix, None);
        assert_eq!(steam.recipe.as_ref().unwrap().id, "steam");
        assert_eq!(steam.kinds(), "NixOS (set up by Gimbal) · Flatpak");
        assert_eq!(s.for_recipe("steam").unwrap().name, "Steam");
        // A recipe with no Flatpak is its own entry.
        let r = s.query("docker", Installed::default());
        assert_eq!(r.apps[0].app.kinds(), "NixOS (set up by Gimbal)");
        assert!(r.more_from_nixos.is_empty(), "docker's package needs setup");
        // A hand-listed NixOS app with no Flatpak is its own entry.
        assert_eq!(s.for_attr("brave-origin").unwrap().kinds(), "NixOS");
        assert!(s.needs_setup("steam"));
    }

    #[test]
    fn ranking_and_more_from_nixos() {
        let s = fixture();
        let installed_nix = vec!["moonlight-qt".to_string()];
        let none: Vec<String> = Vec::new();
        let r = s.query(
            "moon",
            Installed {
                nix: &installed_nix,
                flatpak: &none,
                recipes: &none,
            },
        );
        assert_eq!(r.apps.len(), 1, "one row for both kinds");
        assert_eq!(r.apps[0].app.name, "Moonlight");
        assert!(r.apps[0].nix_installed && !r.apps[0].flatpak_installed);
        let more: Vec<&str> = r.more_from_nixos.iter().map(|p| p.attr.as_str()).collect();
        assert_eq!(
            more,
            ["moonlight-embedded"],
            "moonlight-qt is already the app above"
        );

        // Name before keywords and summary; accents ignored.
        let r = s.query("cafe", Installed::default());
        assert_eq!(r.apps[0].app.name, "Café Racer");
        let r = s.query("VIEWER", Installed::default());
        let names: Vec<&str> = r.apps.iter().map(|h| h.app.name.as_str()).collect();
        assert_eq!(
            names,
            ["Fancy Viewer", "Okular"],
            "a name word, then a summary"
        );
        // Every word must be found.
        assert!(
            s.query("moonlight krita", Installed::default())
                .apps
                .is_empty()
        );
        assert_eq!(s.query("  ", Installed::default()), Results::default());
        // Steam: the recipe, installed once it's set up; its package never
        // shows.
        let recipes = vec!["steam".to_string()];
        let r = s.query(
            "steam",
            Installed {
                recipes: &recipes,
                ..Installed::default()
            },
        );
        assert_eq!(r.apps[0].app.kinds(), "NixOS (set up by Gimbal) · Flatpak");
        assert!(r.apps[0].nix_installed && !r.apps[0].flatpak_installed);
        assert!(r.more_from_nixos.is_empty());
        // Exact names first among packages.
        let r = s.query("krita", Installed::default());
        assert_eq!(r.more_from_nixos[0].attr, "krita");
    }

    #[test]
    fn installed_things_are_one_row_per_app() {
        use crate::apps::{AppImageApp, Apps, DebApp, NixApp, TranslatedApp};
        use crate::flatpak::{Installation, Installed as Flatpak};
        let catalog = vec![CatalogApp {
            id: "us.zoom.Zoom".into(),
            name: "Zoom".into(),
            homepage: "https://zoom.us".into(),
            branch: "stable".into(),
            categories: vec!["Network".into()],
            ..CatalogApp::default()
        }];
        let index: Index = serde_json::from_str(
            r#"{"apps":{"zoom":{"attr":"zoom-us","name":"Zoom","version":"6.4"},
                        "fake-zoom":{"attr":"not-zoom","name":"Zoom","version":"1"}},
                "appimages":{"zoom":{"attr":"zoom-us","name":"Zoom","version":"6.4"}},
                "flathub":{"us.zoom.Zoom":{"attr":"zoom-us","name":"Zoom","version":"6.4"}}}"#,
        )
        .unwrap();
        let s = SearchIndex::build(&catalog, &index, &PackageList::parse(None));
        let deb = |id: &str, summary: &str| DebApp {
            id: id.into(),
            summary: summary.into(),
            version: "1".into(),
            ..DebApp::default()
        };
        let apps = Apps {
            debs: vec![deb("zoom", "Zoom"), deb("zoom-copy", "Zoom")],
            nixpkgs: vec![NixApp {
                attr: "hello".into(),
                name: "hello".into(),
                version: "2.12".into(),
                ..NixApp::default()
            }],
            translated: vec![TranslatedApp {
                id: "command-ollama".into(),
                name: "Ollama".into(),
                instead_of: String::new(),
                debs: vec!["curl".into()],
                packages: vec![],
                libraries: vec![],
            }],
            appimages: vec![AppImageApp {
                id: "zoom.appimage.id".into(),
                name: "ZOOM".into(),
                version: "6.3".into(),
                publisher: String::new(),
                summary: String::new(),
                file: String::new(),
                sha256: String::new(),
                size: 0,
                url: None,
                update_info: None,
            }],
            ..Apps::default()
        };
        let flatpaks = [Flatpak {
            id: "us.zoom.Zoom".into(),
            name: "Zoom".into(),
            version: "6.4".into(),
            branch: "stable".into(),
            arch: "x86_64".into(),
            origin: "flathub".into(),
            installation: Installation::System,
        }];
        let have = Have {
            apps: &apps,
            flatpaks: &flatpaks,
        };
        let rows: Vec<(String, Vec<Thing>)> = s
            .installed_apps(&have)
            .into_iter()
            .map(|i| (i.app.name, i.things))
            .collect();
        assert_eq!(
            rows,
            [
                ("hello".to_string(), vec![Thing::Nix("hello".into())]),
                (
                    "Packages for Ollama".to_string(),
                    vec![Thing::Translated("command-ollama".into())]
                ),
                (
                    "Zoom".to_string(),
                    vec![
                        Thing::Deb("zoom".into()),
                        Thing::AppImage("zoom.appimage.id".into()),
                        Thing::Flatpak("us.zoom.Zoom".into())
                    ]
                ),
                // The same name, but its package isn't on the hand list: its
                // own row (never merged on the name alone).
                ("Zoom".to_string(), vec![Thing::Deb("zoom-copy".into())]),
            ]
        );
        let zoom = s
            .installed_app(&Thing::Flatpak("us.zoom.Zoom".into()), &have)
            .unwrap()
            .app;
        assert_eq!(zoom.deb.as_deref(), Some("zoom"));
        assert_eq!(
            zoom.appimage.as_deref(),
            Some("zoom.appimage.id"),
            "by its lowercased name"
        );
        // A search result gets its imports the same way.
        let found = s.with_imports(s.for_attr("zoom-us").unwrap().clone(), &have);
        assert_eq!(found.deb.as_deref(), Some("zoom"));
        // Nothing installed: nothing joins.
        let empty = Apps::default();
        let none = Have {
            apps: &empty,
            flatpaks: &[],
        };
        assert!(s.installed_apps(&none).is_empty());
        assert_eq!(
            s.with_imports(s.for_attr("zoom-us").unwrap().clone(), &none)
                .deb,
            None
        );
    }

    #[test]
    fn categories_list_verified_developers_first_then_a_to_z() {
        let app = |id: &str, name: &str, verified: bool, cats: &[&str]| CatalogApp {
            id: id.into(),
            name: name.into(),
            verified,
            branch: "stable".into(),
            categories: cats.iter().map(|c| c.to_string()).collect(),
            ..CatalogApp::default()
        };
        let catalog = vec![
            app("org.a.Zed", "Zed Player", true, &["AudioVideo", "Player"]),
            app("org.a.Amp", "amp", false, &["Audio"]),
            app("org.a.Bee", "Bee", true, &["Video"]),
            app("org.a.Calc", "Calc", true, &["Office"]),
            app("org.kde.okular", "Okular", false, &["Graphics", "Office"]),
        ];
        let index: Index = serde_json::from_str(
            r#"{"flathub":{"org.kde.okular":{"attr":"kdePackages.okular","name":"Okular","version":"1"}}}"#,
        )
        .unwrap();
        let s = SearchIndex::build(&catalog, &index, &PackageList::parse(None));
        let names = |c: Category| -> Vec<String> {
            s.for_category(c, Installed::default())
                .into_iter()
                .map(|h| h.app.name)
                .collect()
        };
        assert_eq!(names(Category::AudioVideo), ["Bee", "Zed Player", "amp"]);
        assert_eq!(names(Category::Office), ["Calc", "Okular"]);
        let office = s.for_category(Category::Office, Installed::default());
        assert_eq!(
            office[1].app.kinds(),
            "NixOS · Flatpak",
            "one row, both kinds"
        );
        assert!(names(Category::Game).is_empty());
        assert_eq!(Category::Network.title(), "Internet & Chat");
        assert_eq!(Category::ALL.len(), 10);
    }

    #[test]
    fn homepages_and_folding() {
        assert_eq!(
            normalize_homepage("https://www.Example.org/"),
            "example.org"
        );
        assert_eq!(
            normalize_homepage("http://example.org/a/b/"),
            "example.org/a/b"
        );
        assert_eq!(normalize_homepage(""), "");
        assert_eq!(fold("Ångström Café ß"), "angstrom cafe ss");
    }
}
