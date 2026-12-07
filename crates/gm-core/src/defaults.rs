// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Default apps (gimbal-manager-prompts/M14-default-apps.md):
//! the kinds of file and their types, `mimeapps.list` read and edited as
//! text, and what a kind's row says.
//!
//! The page works on a [`Snapshot`]: the apps, which ones can open each
//! type, what opens each type now, and the two lists of choices (Gimbal's
//! in `/etc/xdg/mimeapps.list`, the person's in `~/.config/mimeapps.list`).
//! gm-system fills it from GIO; [`Snapshot::stand_in`] fills it from plain
//! data, deciding as GIO does, for the tests.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// The section that names the default app for each type.
pub const DEFAULTS: &str = "Default Applications";

/// A kind of file or link on the page (DA1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    /// The widget names' part, like `web`.
    pub id: &'static str,
    pub title: &'static str,
    /// The type whose app the row shows (DA4).
    pub main: &'static str,
    /// Types that are always part of the kind.
    pub fixed: &'static [&'static str],
    /// Every known type starting with one of these is part of it too.
    pub prefixes: &'static [&'static str],
    /// Types the prefixes would take that belong to another kind.
    pub except: &'static [&'static str],
}

const WEB: Kind = Kind {
    id: "web",
    title: "Web browser",
    main: "x-scheme-handler/https",
    fixed: &[
        "x-scheme-handler/http",
        "x-scheme-handler/https",
        "text/html",
        "application/xhtml+xml",
    ],
    prefixes: &[],
    except: &[],
};

/// Every kind, in the page's order (DA1).
pub const KINDS: &[Kind] = &[
    WEB,
    Kind {
        id: "email",
        title: "Email",
        main: "x-scheme-handler/mailto",
        fixed: &["x-scheme-handler/mailto"],
        prefixes: &[],
        except: &[],
    },
    Kind {
        id: "folders",
        title: "Folders",
        main: "inode/directory",
        fixed: &["inode/directory"],
        prefixes: &[],
        except: &[],
    },
    Kind {
        id: "pdf",
        title: "PDFs",
        main: "application/pdf",
        fixed: &["application/pdf"],
        prefixes: &[],
        except: &[],
    },
    Kind {
        id: "images",
        title: "Images",
        main: "image/png",
        fixed: &["image/png", "image/jpeg"],
        prefixes: &["image/"],
        except: &[],
    },
    Kind {
        id: "music",
        title: "Music",
        main: "audio/mpeg",
        fixed: &["audio/mpeg", "audio/flac"],
        prefixes: &["audio/"],
        except: &[],
    },
    Kind {
        id: "video",
        title: "Video",
        main: "video/mp4",
        fixed: &["video/mp4", "video/x-matroska", "video/webm"],
        prefixes: &["video/"],
        except: &[],
    },
    Kind {
        id: "text",
        title: "Text files",
        main: "text/plain",
        fixed: &[
            "text/plain",
            "application/json",
            "application/xml",
            "application/yaml",
            "application/toml",
            "application/javascript",
            "application/sql",
            "application/x-shellscript",
        ],
        prefixes: &["text/"],
        except: &["text/html"],
    },
];

/// The kind with this id.
pub fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.id == id)
}

// mimeapps.list as text.

/// The `[Default Applications]` section of a `mimeapps.list`: each type's
/// apps, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MimeApps {
    pub defaults: BTreeMap<String, Vec<String>>,
}

impl MimeApps {
    pub fn parse(text: &str) -> MimeApps {
        let mut out = MimeApps::default();
        let mut inside = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                inside = section == DEFAULTS;
                continue;
            }
            if !inside {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let apps: Vec<String> = v
                    .split(';')
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .map(String::from)
                    .collect();
                if !apps.is_empty() {
                    out.defaults.insert(k.trim().to_string(), apps);
                }
            }
        }
        out
    }

    /// The type's first app.
    pub fn first(&self, t: &str) -> Option<&str> {
        self.defaults
            .get(t)
            .and_then(|a| a.first())
            .map(String::as_str)
    }
}

/// The text with these types taken out of `[Default Applications]`; other
/// sections and lines are kept as they were. An emptied section is kept,
/// header only.
pub fn remove_defaults(text: &str, types: &[String]) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim();
        if let Some(section) = t.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = section == DEFAULTS;
        } else if inside
            && let Some((k, _)) = t.split_once('=')
            && types.iter().any(|x| x == k.trim())
        {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The text with `app` the default for these types, as GIO writes it: the
/// app first, ahead of any others the person had named. The section is
/// added if missing.
pub fn set_defaults(text: &str, app: &str, types: &[String]) -> String {
    let old = MimeApps::parse(text);
    let text = remove_defaults(text, types);
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let header = format!("[{DEFAULTS}]");
    let at = match lines.iter().position(|l| l.trim() == header) {
        Some(i) => i + 1,
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(header);
            lines.len()
        }
    };
    for (i, t) in types.iter().enumerate() {
        let mut apps = vec![app.to_string()];
        for a in old.defaults.get(t).into_iter().flatten() {
            if a != app {
                apps.push(a.clone());
            }
        }
        lines.insert(at + i, format!("{t}={};", apps.join(";")));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

// What the page reads.

/// One app as the page needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    /// The desktop id, like `zen.desktop`.
    pub id: String,
    pub name: String,
    /// False for apps hidden from menus (`NoDisplay`): offered only when
    /// they're already the default.
    #[serde(default = "yes")]
    pub shown: bool,
    /// The types it says it opens. Only the stand-in reads these; GIO
    /// answers [`Snapshot::candidates`] itself.
    #[serde(default)]
    pub types: Vec<String>,
}

fn yes() -> bool {
    true
}

/// Everything the page shows, read at once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Installed apps, by id.
    pub apps: BTreeMap<String, App>,
    /// For each known type, the apps that can open it.
    pub candidates: BTreeMap<String, Vec<String>>,
    /// For each known type, the app that opens it now.
    pub current: BTreeMap<String, String>,
    /// Gimbal's choices (`/etc/xdg/mimeapps.list`).
    pub system: MimeApps,
    /// The person's own (`~/.config/mimeapps.list`).
    pub person: MimeApps,
    /// `~/.config/mango-mimeapps.list`, read before the person's.
    pub desktop: MimeApps,
    /// Each type in words ("PNG image"), for Other file types.
    pub descriptions: BTreeMap<String, String>,
}

impl Snapshot {
    /// Every type the page knows of: the lists' types, what apps claim,
    /// and the kinds' own.
    pub fn known_types(
        apps: &[App],
        system: &MimeApps,
        person: &MimeApps,
        desktop: &MimeApps,
    ) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = BTreeSet::new();
        for a in apps {
            out.extend(a.types.iter().cloned());
        }
        for m in [system, person, desktop] {
            out.extend(m.defaults.keys().cloned());
        }
        for k in KINDS {
            out.extend(k.fixed.iter().map(|t| t.to_string()));
        }
        out
    }

    /// Decides as GIO does, from plain data: the desktop's list, then the
    /// person's, then Gimbal's, each skipping apps that aren't installed;
    /// otherwise the first app (by name) that says it opens the type.
    pub fn stand_in(
        apps: Vec<App>,
        system: MimeApps,
        person: MimeApps,
        desktop: MimeApps,
        descriptions: BTreeMap<String, String>,
    ) -> Snapshot {
        let types = Snapshot::known_types(&apps, &system, &person, &desktop);
        let mut sorted = apps.clone();
        sorted.sort_by_key(|a| a.name.to_lowercase());
        let by_id: BTreeMap<String, App> = apps.into_iter().map(|a| (a.id.clone(), a)).collect();
        let mut candidates = BTreeMap::new();
        let mut current = BTreeMap::new();
        for t in &types {
            let can: Vec<String> = sorted
                .iter()
                .filter(|a| a.types.iter().any(|x| x == t))
                .map(|a| a.id.clone())
                .collect();
            let chosen = [&desktop, &person, &system]
                .iter()
                .flat_map(|m| m.defaults.get(t).into_iter().flatten())
                .find(|id| by_id.contains_key(*id))
                .cloned()
                .or_else(|| can.first().cloned());
            if let Some(c) = chosen {
                current.insert(t.clone(), c);
            }
            if !can.is_empty() {
                candidates.insert(t.clone(), can);
            }
        }
        Snapshot {
            apps: by_id,
            candidates,
            current,
            system,
            person,
            desktop,
            descriptions,
        }
    }

    pub fn name(&self, id: &str) -> String {
        self.apps
            .get(id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| id.trim_end_matches(".desktop").to_string())
    }

    pub fn can_open(&self, app: &str, t: &str) -> bool {
        self.candidates
            .get(t)
            .is_some_and(|c| c.iter().any(|a| a == app))
    }

    /// Gimbal's choice for a type, if it's installed.
    pub fn gimbals_choice(&self, t: &str) -> Option<&str> {
        self.system
            .defaults
            .get(t)?
            .iter()
            .find(|id| self.apps.contains_key(*id))
            .map(String::as_str)
    }

    /// Whether the person (or the desktop's list) chose this type's app.
    pub fn changed(&self, t: &str) -> bool {
        self.person.defaults.contains_key(t) || self.desktop.defaults.contains_key(t)
    }

    /// Every type the person changed, for Back to Gimbal's choices.
    pub fn changed_types(&self) -> Vec<String> {
        let mut out: BTreeSet<String> = self.person.defaults.keys().cloned().collect();
        out.extend(self.desktop.defaults.keys().cloned());
        out.into_iter().collect()
    }

    /// The types that make up a kind (DA1).
    pub fn kind_types(&self, k: &Kind) -> Vec<String> {
        let mut out: BTreeSet<String> = k.fixed.iter().map(|t| t.to_string()).collect();
        if !k.prefixes.is_empty() {
            let known = self
                .candidates
                .keys()
                .chain(self.current.keys())
                .chain(self.system.defaults.keys())
                .chain(self.person.defaults.keys());
            for t in known {
                if k.prefixes.iter().any(|p| t.starts_with(p)) && !k.except.iter().any(|e| e == t) {
                    out.insert(t.clone());
                }
            }
        }
        out.into_iter().collect()
    }

    /// The apps a kind's drop-down offers, by name: those that open its
    /// main type (for the web, both `http` and `https`, DA3), hidden ones
    /// only when they're already the default, and the app opening it now.
    pub fn offered(&self, k: &Kind) -> Vec<String> {
        self.offered_for(k.main, k.id == WEB.id)
    }

    /// The same for one type (DA5).
    pub fn offered_for_type(&self, t: &str) -> Vec<String> {
        self.offered_for(t, false)
    }

    fn offered_for(&self, main: &str, web: bool) -> Vec<String> {
        let now = self.current.get(main);
        let mut out: Vec<String> = self
            .candidates
            .get(main)
            .into_iter()
            .flatten()
            .filter(|a| !web || self.can_open(a, "x-scheme-handler/http"))
            .filter(|a| self.apps.get(*a).is_none_or(|x| x.shown) || Some(*a) == now)
            .cloned()
            .collect();
        if let Some(n) = now
            && !out.contains(n)
        {
            out.push(n.clone());
        }
        out.sort_by_key(|a| self.name(a).to_lowercase());
        out.dedup();
        out
    }

    /// The types picking `app` for a kind changes (DA3): those of the kind
    /// it can open. For the web, its four types together or nothing.
    pub fn to_set(&self, k: &Kind, app: &str) -> Vec<String> {
        if k.id == WEB.id
            && !(self.can_open(app, "x-scheme-handler/http")
                && self.can_open(app, "x-scheme-handler/https"))
        {
            return Vec::new();
        }
        self.kind_types(k)
            .into_iter()
            .filter(|t| {
                self.can_open(app, t)
                    || (t == k.main && self.current.get(t).is_some_and(|c| c == app))
            })
            .collect()
    }

    /// Splits a pick into the types to set and the types to give back to
    /// Gimbal: where the app picked is Gimbal's own choice, the person's
    /// line goes, so they follow Gimbal's choice if it changes later.
    pub fn split_pick(&self, app: &str, types: &[String]) -> (Vec<String>, Vec<String>) {
        let mut set = Vec::new();
        let mut back = Vec::new();
        for t in types {
            if self.gimbals_choice(t) == Some(app) {
                if self.changed(t) {
                    back.push(t.clone());
                }
            } else {
                set.push(t.clone());
            }
        }
        (set, back)
    }

    /// What a kind's row says (DA3, DA4).
    pub fn kind_state(&self, k: &Kind) -> KindState {
        let app = self.current.get(k.main).cloned();
        let mut others: Vec<String> = Vec::new();
        if let Some(a) = &app {
            // Only types someone chose for: what GIO guesses for the rest
            // isn't a choice anyone made.
            for t in self.kind_types(k) {
                let chosen = self.system.defaults.contains_key(&t) || self.changed(&t);
                if let Some(c) = self.current.get(&t)
                    && chosen
                    && c != a
                {
                    let n = self.name(c);
                    if !others.contains(&n) {
                        others.push(n);
                    }
                }
            }
        }
        others.sort();
        KindState { app, others }
    }

    /// The types listed under Other file types: every type with an app,
    /// by description, matching the search (DA5).
    pub fn type_list(&self, query: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .current
            .keys()
            .filter(|t| matches(query, &self.describe(t), t))
            .cloned()
            .collect();
        out.sort_by_key(|t| (self.describe(t).to_lowercase(), t.clone()));
        out
    }

    pub fn describe(&self, t: &str) -> String {
        self.descriptions
            .get(t)
            .filter(|d| !d.is_empty())
            .cloned()
            .unwrap_or_else(|| t.to_string())
    }
}

/// A kind's row: the app opening its main type, and the other apps some of
/// its types still open in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KindState {
    pub app: Option<String>,
    pub others: Vec<String>,
}

impl KindState {
    /// The row's subtitle: empty, or "Some types still open in Gimage".
    pub fn words(&self) -> String {
        match self.others.as_slice() {
            [] => String::new(),
            [a] => format!("Some types still open in {a}"),
            [a, b] => format!("Some types still open in {a} or {b}"),
            [a, b, rest @ ..] => format!(
                "Some types still open in {a}, {b} or {} other {}",
                rest.len(),
                if rest.len() == 1 { "app" } else { "apps" }
            ),
        }
    }
}

/// What follows Gimbal's app in an open drop-down.
pub const GIMBALS: &str = " (Gimbal's choice)";

/// The drop-down's words for an app: its name, and "(Gimbal's choice)"
/// after the app Gimbal picked.
pub fn choice_words(name: &str, gimbals: bool) -> String {
    if gimbals {
        format!("{name}{GIMBALS}")
    } else {
        name.to_string()
    }
}

/// The closed drop-down shows the name alone: the row has no room for
/// more.
pub fn shown_words(words: &str) -> &str {
    words.strip_suffix(GIMBALS).unwrap_or(words)
}

/// Every word of the search is in the description or the type.
pub fn matches(query: &str, description: &str, t: &str) -> bool {
    let hay = format!("{} {}", description.to_lowercase(), t.to_lowercase());
    query
        .split_whitespace()
        .all(|w| hay.contains(&w.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYSTEM: &str = "[Default Applications]
x-scheme-handler/http=zen.desktop
x-scheme-handler/https=zen.desktop
text/html=zen.desktop
application/xhtml+xml=zen.desktop
application/pdf=zen.desktop
image/png=gimage.desktop
image/jpeg=gimage.desktop
image/heic=gimage.desktop
text/plain=text.desktop
text/x-nix=text.desktop
inode/directory=files.desktop
";

    fn app(id: &str, name: &str, types: &[&str]) -> App {
        App {
            id: id.into(),
            name: name.into(),
            shown: true,
            types: types.iter().map(|t| t.to_string()).collect(),
        }
    }

    fn apps() -> Vec<App> {
        vec![
            app(
                "zen.desktop",
                "Zen Browser",
                &[
                    "x-scheme-handler/http",
                    "x-scheme-handler/https",
                    "x-scheme-handler/mailto",
                    "text/html",
                    "application/xhtml+xml",
                    "application/pdf",
                    "image/png",
                    "image/jpeg",
                ],
            ),
            app(
                "gimage.desktop",
                "Gimage",
                &["image/png", "image/jpeg", "image/heic"],
            ),
            app("text.desktop", "Gimbal Text", &["text/plain", "text/x-nix"]),
            app("vim.desktop", "Vim", &["text/plain"]),
            app("files.desktop", "Gimbal Files", &["inode/directory"]),
            app(
                "onlyhttps.desktop",
                "Half Browser",
                &["x-scheme-handler/https"],
            ),
            App {
                shown: false,
                ..app("hidden.desktop", "Hidden Viewer", &["image/png"])
            },
        ]
    }

    fn snap(person: &str) -> Snapshot {
        Snapshot::stand_in(
            apps(),
            MimeApps::parse(SYSTEM),
            MimeApps::parse(person),
            MimeApps::default(),
            BTreeMap::from([("image/png".into(), "PNG image".into())]),
        )
    }

    fn k(id: &str) -> &'static Kind {
        kind(id).unwrap()
    }

    #[test]
    fn parses_only_the_defaults_section() {
        let m = MimeApps::parse(
            "# hi\n[Added Associations]\nimage/png=zen.desktop;\n\n[Default Applications]\nimage/png=a.desktop;b.desktop;\ntext/plain = c.desktop\nempty=\n",
        );
        assert_eq!(
            m.defaults.get("image/png").unwrap(),
            &vec!["a.desktop".to_string(), "b.desktop".to_string()]
        );
        assert_eq!(m.first("text/plain"), Some("c.desktop"));
        assert!(!m.defaults.contains_key("empty"));
        assert_eq!(m.defaults.len(), 2);
    }

    #[test]
    fn removing_types_keeps_everything_else() {
        let text = "[Default Applications]\nimage/png=zen.desktop\ntext/plain=vim.desktop\n\n[Added Associations]\nimage/png=zen.desktop;\n";
        let out = remove_defaults(text, &["image/png".into()]);
        assert_eq!(
            out,
            "[Default Applications]\ntext/plain=vim.desktop\n\n[Added Associations]\nimage/png=zen.desktop;\n"
        );
    }

    #[test]
    fn setting_puts_the_app_first_and_adds_the_section() {
        let out = set_defaults(
            "",
            "zen.desktop",
            &["image/png".into(), "image/jpeg".into()],
        );
        let m = MimeApps::parse(&out);
        assert_eq!(m.first("image/png"), Some("zen.desktop"));
        assert_eq!(m.first("image/jpeg"), Some("zen.desktop"));
        let out = set_defaults(
            "[Added Associations]\nx=y;\n[Default Applications]\nimage/png=a.desktop;zen.desktop;\n",
            "zen.desktop",
            &["image/png".into()],
        );
        assert_eq!(
            MimeApps::parse(&out).defaults["image/png"],
            vec!["zen.desktop".to_string(), "a.desktop".to_string()]
        );
        assert!(out.contains("[Added Associations]\nx=y;"));
    }

    #[test]
    fn the_stand_in_decides_as_gio_does() {
        let s = snap("");
        assert_eq!(s.current["image/png"], "gimage.desktop");
        // No one chose: the first app by name that opens it.
        assert_eq!(s.current["x-scheme-handler/mailto"], "zen.desktop");
        // The person's choice wins, unless the app is gone.
        let s = snap("[Default Applications]\nimage/png=zen.desktop\ntext/plain=gone.desktop\n");
        assert_eq!(s.current["image/png"], "zen.desktop");
        assert_eq!(s.current["text/plain"], "text.desktop");
        // The desktop's list wins over the person's.
        let s = Snapshot::stand_in(
            apps(),
            MimeApps::parse(SYSTEM),
            MimeApps::parse("[Default Applications]\nimage/png=zen.desktop\n"),
            MimeApps::parse("[Default Applications]\nimage/png=hidden.desktop\n"),
            BTreeMap::new(),
        );
        assert_eq!(s.current["image/png"], "hidden.desktop");
        assert!(s.changed("image/png"));
    }

    #[test]
    fn kinds_take_their_types() {
        let s = snap("");
        assert_eq!(
            s.kind_types(k("images")),
            vec!["image/heic", "image/jpeg", "image/png"]
        );
        let text = s.kind_types(k("text"));
        assert!(text.contains(&"text/x-nix".to_string()));
        assert!(text.contains(&"application/json".to_string()));
        assert!(!text.contains(&"text/html".to_string()));
        assert_eq!(s.kind_types(k("web")).len(), 4);
    }

    #[test]
    fn the_web_offers_only_apps_opening_both_kinds_of_link() {
        let s = snap("");
        assert_eq!(s.offered(k("web")), vec!["zen.desktop"]);
        assert!(s.to_set(k("web"), "onlyhttps.desktop").is_empty());
        assert_eq!(s.to_set(k("web"), "zen.desktop").len(), 4);
    }

    #[test]
    fn hidden_apps_are_offered_only_when_already_chosen() {
        let s = snap("");
        assert_eq!(
            s.offered(k("images")),
            vec!["gimage.desktop", "zen.desktop"]
        );
        let s = snap("[Default Applications]\nimage/png=hidden.desktop\n");
        assert_eq!(
            s.offered(k("images")),
            vec!["gimage.desktop", "hidden.desktop", "zen.desktop"]
        );
    }

    #[test]
    fn picking_an_app_moves_only_the_types_it_opens() {
        let s = snap("");
        assert_eq!(
            s.to_set(k("images"), "zen.desktop"),
            vec!["image/jpeg", "image/png"]
        );
        let text = set_defaults("", "zen.desktop", &s.to_set(k("images"), "zen.desktop"));
        let s = snap(&text);
        let st = s.kind_state(k("images"));
        assert_eq!(st.app.as_deref(), Some("zen.desktop"));
        assert_eq!(st.words(), "Some types still open in Gimage");
        // Gimbal's own choices say nothing.
        assert_eq!(snap("").kind_state(k("images")).words(), "");
    }

    #[test]
    fn picking_gimbals_own_app_gives_the_type_back() {
        let s = snap("[Default Applications]\nimage/png=zen.desktop\nimage/jpeg=zen.desktop\n");
        let types = s.to_set(k("images"), "gimage.desktop");
        let (set, back) = s.split_pick("gimage.desktop", &types);
        assert!(set.is_empty(), "{set:?}");
        assert_eq!(back, vec!["image/jpeg", "image/png"]);
        // Another app is set as usual.
        let s = snap("");
        let (set, back) = s.split_pick("zen.desktop", &s.to_set(k("images"), "zen.desktop"));
        assert_eq!(set, vec!["image/jpeg", "image/png"]);
        assert!(back.is_empty());
    }

    #[test]
    fn mixed_words_for_more_apps() {
        let st = |o: &[&str]| KindState {
            app: Some("a".into()),
            others: o.iter().map(|x| x.to_string()).collect(),
        };
        assert_eq!(st(&["A", "B"]).words(), "Some types still open in A or B");
        assert_eq!(
            st(&["A", "B", "C"]).words(),
            "Some types still open in A, B or 1 other app"
        );
        assert_eq!(
            st(&["A", "B", "C", "D"]).words(),
            "Some types still open in A, B or 2 other apps"
        );
    }

    #[test]
    fn gimbals_choice_and_what_changed() {
        let s = snap("[Default Applications]\napplication/pdf=zen.desktop\n");
        assert_eq!(s.gimbals_choice("image/png"), Some("gimage.desktop"));
        assert_eq!(s.gimbals_choice("x-scheme-handler/mailto"), None);
        assert_eq!(s.changed_types(), vec!["application/pdf"]);
        assert_eq!(choice_words("Gimage", true), "Gimage (Gimbal's choice)");
    }

    #[test]
    fn a_kind_with_no_app() {
        let s = snap("");
        assert!(s.offered(k("music")).is_empty());
        assert_eq!(s.kind_state(k("music")).app, None);
    }

    #[test]
    fn other_types_are_listed_by_description_and_searched() {
        let s = snap("");
        let all = s.type_list("");
        assert!(all.contains(&"image/png".to_string()));
        assert!(!all.contains(&"audio/mpeg".to_string()));
        assert_eq!(s.type_list("png"), vec!["image/png"]);
        assert_eq!(s.type_list("PNG image"), vec!["image/png"]);
        assert_eq!(s.type_list("x-nix"), vec!["text/x-nix"]);
        assert!(s.type_list("nothing-like-this").is_empty());
        assert_eq!(s.describe("text/x-nix"), "text/x-nix");
        assert_eq!(
            s.offered_for_type("text/plain"),
            vec!["text.desktop", "vim.desktop"]
        );
    }
}
