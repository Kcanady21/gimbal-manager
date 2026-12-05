// SPDX-License-Identifier: GPL-3.0-or-later
//! One search for apps across NixOS and Flathub (gimbal-manager-prompts/
//! P5b-flatpaks-and-search.md, F10-F13, F15). Each app is one entry, with
//! the kinds it comes in; an app counts as the same in both only when
//! gimbal-nix's hand list says so, or when its homepage *and* its name agree
//! with exactly one NixOS package (F12). Never on the name alone. An app
//! that needs system setup (Steam, Docker) is offered through its Gimbal
//! recipe as its NixOS kind, when Gimbal has one. No I/O.

use std::collections::HashMap;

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
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    pub summary: String,
    pub flatpak: Option<CatalogApp>,
    pub nix: Option<NixKind>,
    /// The recipe, in place of `nix`, for an app that needs system setup.
    pub recipe: Option<RecipeKind>,
    pub matched: Option<Matched>,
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
    needs_setup: Vec<String>,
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
        let nix_of_package = |p: &Package| NixKind {
            attr: p.attr.clone(),
            name: p.pname.clone(),
            version: p.version.clone(),
            description: p.description.clone(),
            unfree: p.unfree,
        };
        let nix_of_entry = |e: &crate::nixindex::Entry| NixKind {
            attr: e.attr.clone(),
            name: e.name.clone(),
            version: e.version.clone(),
            description: e.description.clone(),
            unfree: e.unfree,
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
                    nix: None,
                    recipe: Some(recipe_kind(id, r)),
                    matched: Some(Matched::HandList),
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
                recipe: None,
                matched,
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
                flatpak: None,
                nix: None,
                recipe: Some(recipe_kind(id, r)),
                matched: None,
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
                flatpak: None,
                nix: Some(nix_of_entry(e)),
                recipe: None,
                matched: None,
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
        self.apps
            .iter()
            .find(|a| a.recipe.as_ref().is_some_and(|r| r.id == id))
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
            .map(|&(_, _, i)| {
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
            })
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
mod tests {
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

    fn fixture() -> SearchIndex {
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
