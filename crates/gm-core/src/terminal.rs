// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal install|remove|search|list|try` (gimbal-manager-prompts/
//! M39-gimbal-install-command.md) as data: the arguments, finding NAME in
//! the Store's own index (every NixOS package, Gimbal's recipes, Flathub),
//! the kind D13 picks (the app page's own rule, `page::build`), and the
//! lines and JSON the terminal prints. No I/O: `gm_system::terminal` runs it.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use crate::page::{self, Button, Kind, KindRow};
use crate::search::{App, Have, Installed, InstalledApp, Results, SearchIndex, Thing, fold};
use crate::starter_apps::{self, StarterApp};

/// Exit statuses (I4): done or already there; not found, refused or more
/// than one match; the install itself failed.
pub const EXIT_OK: u8 = 0;
pub const EXIT_REFUSED: u8 = 1;
pub const EXIT_FAILED: u8 = 2;

pub const USAGE: &str = "Use: gimbal install NAME | FILE | LINK [--latest | --stable], gimbal remove NAME, gimbal search WORDS, gimbal list, gimbal try NAME [-- ARGS]";

/// The kind asked for with `--nixos` or `--flatpak`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefer {
    Nix,
    Flatpak,
}

/// What `gimbal install` was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Name(String),
    File(String),
    Link(String),
    /// M50 G1: a project folder cloned by hand (`./PengVIn`), told apart
    /// from a file by `with_folders`.
    Folder(String),
}

/// `target`'s file, when it names an existing folder, as a folder.
pub fn with_folders(t: Target, is_dir: impl Fn(&str) -> bool) -> Target {
    match t {
        Target::File(f) if is_dir(&f) => Target::Folder(f),
        t => t,
    }
}

/// The screener's result before `gimbal install FILE` asks (M50 E).
pub fn screened_lines(s: &crate::screen::Screened) -> Vec<String> {
    let mut out = vec![format!("{}. {}", s.label.title(), s.line(false))];
    for r in &s.reasons {
        out.push(format!("  - {}", r.text));
        out.extend(r.evidence.iter().take(2).map(|e| format!("      {e}")));
    }
    for n in &s.notes {
        out.push(match n.level {
            crate::screen::Level::Notice => format!("  Notice: {}", n.text),
            crate::screen::Level::Info => format!("  ({})", n.text.trim_end_matches('.')),
        });
    }
    out
}

pub const WARNING_QUESTION: &str =
    "Gimbal saw things in this file that malware does. Install it anyway?";
pub const WARNING_REFUSED: &str = "Gimbal saw things in this file that malware does, so it isn't installed without being asked. Run it in a terminal to decide.";

/// What `gimbal install FOLDER` says before opening Gimbal Manager.
pub fn folder_line(folder: &str) -> String {
    format!(
        "{folder} is a project folder: Gimbal Manager checks its installer before anything is installed."
    )
}

/// A file or link, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Deb,
    AppImage,
    Tar,
    Script,
    Other,
}

pub fn file_kind(name: &str) -> FileKind {
    let path = name.split(['?', '#']).next().unwrap_or(name);
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".deb") {
        FileKind::Deb
    } else if lower.ends_with(".appimage") {
        FileKind::AppImage
    } else if crate::tarapp::has_tar_suffix(&lower) {
        FileKind::Tar
    } else if lower.ends_with(".sh") {
        FileKind::Script
    } else {
        FileKind::Other
    }
}

/// A name, a file (it has a `/`, or a file's ending) or a link.
pub fn target(arg: &str) -> Target {
    if arg.starts_with("https://") || arg.starts_with("http://") {
        Target::Link(arg.to_string())
    } else if arg.contains('/') || file_kind(arg) != FileKind::Other {
        Target::File(arg.to_string())
    } else {
        Target::Name(arg.to_string())
    }
}

/// One command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Install {
        target: Target,
        yes: bool,
        prefer: Option<Prefer>,
        verbose: bool,
        /// M41: `--latest` or `--stable` over the person's default.
        channel: Option<crate::apps::Channel>,
    },
    Remove {
        name: String,
        yes: bool,
        verbose: bool,
    },
    Search {
        words: String,
        json: bool,
    },
    List {
        json: bool,
    },
    /// `run`: what follows `--` (the program's arguments), or `None` for a
    /// shell.
    Try {
        name: String,
        run: Option<Vec<String>>,
    },
}

fn unknown(flag: &str) -> String {
    format!("Unknown option “{flag}”. {USAGE}")
}

/// Reads the arguments after `gimbal` (`install uv -y`).
pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some((verb, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    let flag = |a: &String| a.len() > 1 && a.starts_with('-');
    match verb.as_str() {
        "install" | "remove" => {
            let (mut yes, mut verbose, mut prefer) = (false, false, None);
            let mut channel: Option<crate::apps::Channel> = None;
            let mut names = Vec::new();
            for a in rest {
                let wanted = match a.as_str() {
                    "--latest" if verb == "install" => Some(crate::apps::Channel::Latest),
                    "--stable" if verb == "install" => Some(crate::apps::Channel::Stable),
                    _ => None,
                };
                if let Some(c) = wanted {
                    if channel.is_some_and(|had| had != c) {
                        return Err("Choose one: --latest or --stable.".into());
                    }
                    channel = Some(c);
                    continue;
                }
                match a.as_str() {
                    "-y" | "--yes" => yes = true,
                    "-v" | "--verbose" => verbose = true,
                    "--nixos" if verb == "install" => prefer = Some(Prefer::Nix),
                    "--flatpak" if verb == "install" => prefer = Some(Prefer::Flatpak),
                    _ if flag(a) => return Err(unknown(a)),
                    _ => names.push(a.clone()),
                }
            }
            let [name] = names.as_slice() else {
                return Err(if names.is_empty() {
                    format!("Say what to {verb}, for example: gimbal {verb} uv")
                } else {
                    format!("One at a time, please: gimbal {verb} NAME")
                });
            };
            if verb == "install" {
                Ok(Command::Install {
                    target: target(name),
                    yes,
                    prefer,
                    verbose,
                    channel,
                })
            } else {
                Ok(Command::Remove {
                    name: name.clone(),
                    yes,
                    verbose,
                })
            }
        }
        "search" => {
            let mut json = false;
            let mut words = Vec::new();
            for a in rest {
                match a.as_str() {
                    "--json" => json = true,
                    _ if flag(a) => return Err(unknown(a)),
                    _ => words.push(a.as_str()),
                }
            }
            if words.is_empty() {
                return Err("Say what to search for, for example: gimbal search python".into());
            }
            Ok(Command::Search {
                words: words.join(" "),
                json,
            })
        }
        "list" => match rest {
            [] => Ok(Command::List { json: false }),
            [j] if j == "--json" => Ok(Command::List { json: true }),
            [a, ..] if flag(a) => Err(unknown(a)),
            _ => Err("gimbal list takes no names: it lists everything installed.".into()),
        },
        "try" => {
            let (before, run) = match rest.iter().position(|a| a == "--") {
                Some(i) => (&rest[..i], Some(rest[i + 1..].to_vec())),
                None => (rest, None),
            };
            match before {
                [name] if !flag(name) => Ok(Command::Try {
                    name: name.clone(),
                    run,
                }),
                [a, ..] if flag(a) => Err(unknown(a)),
                [] => Err("Say what to try, for example: gimbal try cowsay -- hello".into()),
                _ => Err("One at a time, please: gimbal try NAME [-- ARGS]".into()),
            }
        }
        other => Err(format!("Unknown command “{other}”. {USAGE}")),
    }
}

// ---- Finding NAME (I2) ----------------------------------------------------

/// How NAME was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Via {
    Recipe,
    Attr,
    FlatpakId,
    Name,
    /// By the program it runs (`rg` → ripgrep).
    Program,
}

/// What NAME is.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    One(Box<App>, Via),
    Several(Vec<App>),
    /// One of the welcome's apps Gimbal installs its own way (Hermes,
    /// RStudio…): the welcome's list does it.
    Welcome(&'static StarterApp),
    /// A NixOS package that needs system setup Gimbal has no recipe for.
    NeedsSetup(String),
    /// Nothing; up to five names that are close.
    NotFound(Vec<String>),
}

/// What to type to get this app: its recipe id, its attribute (when it's a
/// plain name), its Flatpak id, else its name.
pub fn install_id(app: &App) -> String {
    if let Some(r) = &app.recipe {
        return r.id.clone();
    }
    if let Some(n) = &app.nix
        && crate::packages::top_level(&n.attr)
    {
        return n.attr.clone();
    }
    if let Some(f) = &app.flatpak {
        return f.id.clone();
    }
    app.nix
        .as_ref()
        .map(|n| n.attr.clone())
        .unwrap_or_else(|| app.name.clone())
}

fn dedup(apps: Vec<App>) -> Vec<App> {
    let mut seen = std::collections::HashSet::new();
    apps.into_iter()
        .filter(|a| seen.insert(install_id(a)))
        .collect()
}

/// Finds NAME: a recipe id, an attribute, a Flatpak id, an app's name, a
/// welcome app's name, then the program a package runs. Identifiers are
/// exact and win; names can match more than one app.
pub fn find(index: &SearchIndex, name: &str) -> Found {
    let n = name.trim();
    if let Some(app) = index.for_recipe(n) {
        return Found::One(Box::new(app.clone()), Via::Recipe);
    }
    if let Some(app) = index.for_attr(n) {
        return Found::One(Box::new(app.clone()), Via::Attr);
    }
    // The index leaves these packages out: they come only as a recipe.
    if index.needs_setup(n) {
        return Found::NeedsSetup(n.to_string());
    }
    if let Some(p) = index.package(n) {
        return Found::One(Box::new(index.app_for_package(p)), Via::Attr);
    }
    if let Some(app) = index.for_flatpak(n) {
        return Found::One(Box::new(app.clone()), Via::FlatpakId);
    }
    let q = fold(n);
    let results = index.query(n, Installed::default());
    let by_id: Vec<App> = results
        .apps
        .iter()
        .filter(|h| {
            h.app
                .flatpak
                .as_ref()
                .is_some_and(|f| f.id.eq_ignore_ascii_case(n))
        })
        .map(|h| h.app.clone())
        .collect();
    if let [app] = by_id.as_slice() {
        return Found::One(Box::new(app.clone()), Via::FlatpakId);
    }
    let named = dedup(
        results
            .apps
            .iter()
            .filter(|h| fold(&h.app.name) == q)
            .map(|h| h.app.clone())
            .collect(),
    );
    match named.len() {
        0 => {}
        1 => return Found::One(Box::new(named.into_iter().next().expect("one")), Via::Name),
        _ => return Found::Several(named),
    }
    if let Some(s) = starter_apps::store_extras(n)
        .into_iter()
        .find(|s| fold(s.name) == q || s.id == n)
    {
        return Found::Welcome(s);
    }
    let programs: Vec<App> = dedup(
        index
            .by_program(n)
            .into_iter()
            .filter(|p| !index.needs_setup(&p.attr))
            .map(|p| index.app_for_package(p))
            .collect(),
    );
    match programs.len() {
        0 => {}
        1 => {
            return Found::One(
                Box::new(programs.into_iter().next().expect("one")),
                Via::Program,
            );
        }
        _ => return Found::Several(programs),
    }
    Found::NotFound(near(&results))
}

/// "code: Fast, effective, mind-blowing, coding CLI", said before asking,
/// so a name that means something else is seen.
pub fn about_line(app: &App) -> Option<String> {
    let summary = app.summary.trim();
    (!summary.is_empty()).then(|| format!("{}: {summary}", install_id(app)))
}

/// Other packages whose program is NAME (`code` is also VS Code's):
/// "Also run as “code”: vscode, vscode-fhs. For one of those: gimbal
/// install vscode". `None` when there are none.
pub fn also_line(index: &SearchIndex, name: &str, chosen: &App) -> Option<String> {
    let chosen = install_id(chosen);
    let others: Vec<&str> = index
        .by_program(name.trim())
        .into_iter()
        .filter(|p| p.attr != chosen && !index.needs_setup(&p.attr))
        .map(|p| p.attr.as_str())
        .collect();
    let first = others.first()?;
    let shown: Vec<&str> = others.iter().take(3).copied().collect();
    let more = if others.len() > 3 { " and others" } else { "" };
    Some(format!(
        "Also run as “{}”: {}{more}. For one of those: gimbal install {first}",
        name.trim(),
        shown.join(", ")
    ))
}

/// Up to five names close to a search: apps first, then packages.
fn near(results: &Results) -> Vec<String> {
    results
        .apps
        .iter()
        .map(|h| install_id(&h.app))
        .chain(results.more_from_nixos.iter().map(|p| p.attr.clone()))
        .take(5)
        .collect()
}

// ---- Choosing the kind (I3, D13) -----------------------------------------

/// What `gimbal install` does with a found app.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    Install(KindRow),
    /// Already installed in this kind: nothing to do.
    Installed(KindRow),
    /// The kind asked for isn't one the app comes in (or nothing can be
    /// installed from here).
    Unavailable(Option<Prefer>),
}

fn page_of(app: &App, have: &Have<'_>) -> page::Page {
    let (appimage, deb, flake) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    page::build(
        app,
        have,
        &page::Updates {
            flatpak: &[],
            appimage: &appimage,
            deb: &deb,
            tar: &BTreeMap::new(),
            flake: &flake,
        },
    )
}

fn wanted(kind: Kind, prefer: Option<Prefer>) -> bool {
    match prefer {
        None => true,
        Some(Prefer::Nix) => matches!(kind, Kind::Nix | Kind::Recipe),
        Some(Prefer::Flatpak) => kind == Kind::Flatpak,
    }
}

/// The app page's own choice: the first kind its Install button is on
/// (D13's order), or the kind asked for.
pub fn choose(app: &App, have: &Have<'_>, prefer: Option<Prefer>) -> Choice {
    let p = page_of(app, have);
    if let Some(k) = p.installed().first() {
        return Choice::Installed((*k).clone());
    }
    p.kinds
        .iter()
        .find(|k| k.button == Button::Install && wanted(k.kind, prefer))
        .cloned()
        .map_or(Choice::Unavailable(prefer), Choice::Install)
}

/// The kinds the app could be installed as from here, in D13's order.
pub fn offered(app: &App, have: &Have<'_>) -> Vec<Kind> {
    page_of(app, have)
        .kinds
        .iter()
        .filter(|k| matches!(k.kind, Kind::Nix | Kind::Recipe | Kind::Flatpak))
        .map(|k| k.kind)
        .collect()
}

pub fn kind_words(kind: Kind) -> &'static str {
    match kind {
        Kind::Nix => "NixOS package",
        Kind::Recipe => "NixOS package, set up by Gimbal",
        Kind::Deb => ".deb",
        Kind::AppImage => "AppImage",
        Kind::Tar => "tar app",
        Kind::Flatpak => "Flatpak",
        Kind::Translated => "packages for an install command",
        Kind::Flake => "app from its project's own recipe",
    }
}

fn a_kind(kind: Kind) -> String {
    match kind {
        Kind::AppImage => "an AppImage".into(),
        Kind::Translated => kind_words(kind).into(),
        _ => format!("a {}", kind_words(kind)),
    }
}

fn the_kind(kind: Kind) -> String {
    match kind {
        Kind::Translated => kind_words(kind).into(),
        _ => format!("the {}", kind_words(kind)),
    }
}

fn flag_for(kind: Kind) -> &'static str {
    match kind {
        Kind::Flatpak => "--flatpak",
        _ => "--nixos",
    }
}

/// "GIMP comes as a NixOS package and a Flatpak. Installing the NixOS
/// package (add --flatpak for the other)." `None` with one kind.
pub fn choice_line(name: &str, chosen: Kind, offered: &[Kind]) -> Option<String> {
    let other = offered.iter().find(|k| **k != chosen)?;
    let all: Vec<String> = offered.iter().map(|k| a_kind(*k)).collect();
    Some(format!(
        "{name} comes as {}. Installing {} (add {} for the other).",
        all.join(" and "),
        the_kind(chosen),
        flag_for(*other)
    ))
}

/// "Install GIMP 3.0.4 (NixOS package)?"
pub fn question(name: &str, row: &KindRow) -> String {
    let verb = if row.kind == Kind::Recipe {
        "Set up"
    } else {
        "Install"
    };
    let version = if row.version.is_empty() {
        String::new()
    } else {
        format!(" {}", row.version)
    };
    format!("{verb} {name}{version} ({})?", kind_words(row.kind))
}

/// Whether the kind about to be installed isn't open source.
pub fn not_open_source(app: &App, kind: Kind) -> bool {
    match kind {
        Kind::Nix => app.nix.as_ref().is_some_and(|n| n.unfree),
        Kind::Flatpak => app
            .flatpak
            .as_ref()
            .is_some_and(|f| f.open_source() == Some(false)),
        _ => false,
    }
}

/// "GIMP is already installed (the Flatpak)."
pub fn installed_line(name: &str, row: &KindRow) -> String {
    format!("{name} is already installed ({}).", the_kind(row.kind))
}

/// Why `--nixos`/`--flatpak` can't be done.
pub fn unavailable_line(name: &str, prefer: Option<Prefer>, offered: &[Kind]) -> String {
    let as_what = match prefer {
        Some(Prefer::Nix) => "a NixOS package",
        Some(Prefer::Flatpak) => "a Flatpak",
        None => return format!("{name} can't be installed from the terminal."),
    };
    let comes: Vec<String> = offered.iter().map(|k| a_kind(*k)).collect();
    if comes.is_empty() {
        format!("{name} doesn't come as {as_what}.")
    } else {
        format!(
            "{name} doesn't come as {as_what}, only as {}.",
            comes.join(" and ")
        )
    }
}

/// A NixOS package or recipe means a rebuild: said before asking.
pub const REBUILD_LINE: &str =
    "This adds it to Gimbal OS and builds the system again, which can take a few minutes.";

/// Said before a gimbald job: the job isn't this command's to stop.
pub const WATCHING_LINE: &str = "(Ctrl+C stops watching; the change keeps going, and Gimbal Manager's Library shows when it's done.)";

/// Programs that update themselves, which a NixOS package can't (I4).
pub fn self_update_line(attr: &str, name: &str) -> Option<String> {
    let command = match attr {
        "uv" => "uv self update",
        "rustup" => "rustup self update",
        "bun" => "bun upgrade",
        "deno" => "deno upgrade",
        "yt-dlp" => "yt-dlp -U",
        _ => return None,
    };
    Some(format!(
        "Gimbal OS keeps {name} up to date with the system, so “{command}” won't work here."
    ))
}

// ---- What the terminal prints ---------------------------------------------

/// Cuts a line to the terminal's width, with "…".
pub fn fit(line: &str, width: usize) -> String {
    if width < 10 || line.chars().count() <= width {
        return line.to_string();
    }
    let mut out: String = line.chars().take(width - 1).collect();
    out.push('…');
    out
}

fn kind_keys(app: &App) -> Vec<&'static str> {
    let mut k = Vec::new();
    if app.nix.is_some() {
        k.push("nixos");
    }
    if app.recipe.is_some() {
        k.push("recipe");
    }
    if app.flatpak.is_some() {
        k.push("flatpak");
    }
    k
}

fn key_words(key: &str) -> &'static str {
    match key {
        "nixos" => "NixOS",
        "recipe" => "NixOS, set up by Gimbal",
        "flatpak" => "Flatpak",
        "deb" => ".deb",
        "appimage" => "AppImage",
        "command" => "install command",
        _ => "",
    }
}

/// A search result, for lines and `--json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchItem {
    /// What to type: `gimbal install ID`.
    pub id: String,
    pub name: String,
    /// "nixos", "recipe", "flatpak", in D13's order.
    pub kinds: Vec<&'static str>,
    pub installed: bool,
    pub version: String,
    pub summary: String,
}

/// The Store's results as items: exact names first (`uv` for "uv"), then
/// apps, then other NixOS packages (F10).
pub fn search_items(words: &str, results: &Results, installed_nix: &[String]) -> Vec<SearchItem> {
    let apps = results.apps.iter().map(|h| SearchItem {
        id: install_id(&h.app),
        name: h.app.name.clone(),
        kinds: kind_keys(&h.app),
        installed: h.installed(),
        version: h
            .app
            .nix
            .as_ref()
            .map(|n| n.version.clone())
            .or_else(|| h.app.flatpak.as_ref().map(|f| f.version.clone()))
            .unwrap_or_default(),
        summary: h.app.summary.clone(),
    });
    let more = results.more_from_nixos.iter().map(|p| SearchItem {
        id: p.attr.clone(),
        name: p.pname.clone(),
        kinds: vec!["nixos"],
        installed: installed_nix.contains(&p.attr),
        version: p.version.clone(),
        summary: p.description.clone(),
    });
    let q = fold(words.trim());
    let (mut exact, rest): (Vec<SearchItem>, Vec<SearchItem>) = apps
        .chain(more)
        .partition(|i| fold(&i.id) == q || fold(&i.name) == q);
    exact.extend(rest);
    exact
}

/// At most this many lines, then "… and N more".
pub const MAX_LINES: usize = 20;

/// "uv (NixOS 0.13.10) — Extremely fast Python package installer", or with
/// the name when it isn't the id: "org.gimp.GIMP — GIMP (Flatpak 3.0) — …".
pub fn search_line(item: &SearchItem, width: usize) -> String {
    let kinds: Vec<&str> = item.kinds.iter().map(|k| key_words(k)).collect();
    let mut what = kinds.join(", ");
    if !item.version.is_empty() {
        what = format!("{what} {}", item.version);
    }
    if item.installed {
        what.push_str(", installed");
    }
    let mut line = if item.name == item.id || item.name.is_empty() {
        format!("{} ({what})", item.id)
    } else {
        format!("{} — {} ({what})", item.id, item.name)
    };
    if !item.summary.is_empty() {
        line = format!("{line} — {}", item.summary.trim());
    }
    fit(&line, width)
}

pub fn search_lines(words: &str, items: &[SearchItem], width: usize) -> Vec<String> {
    if items.is_empty() {
        return vec![format!("Nothing found for “{words}”.")];
    }
    let mut lines: Vec<String> = items
        .iter()
        .take(MAX_LINES)
        .map(|i| search_line(i, width))
        .collect();
    if items.len() > MAX_LINES {
        lines.push(format!("… and {} more", items.len() - MAX_LINES));
    }
    lines.push("Install one with: gimbal install NAME (the first word of its line)".into());
    lines
}

/// An installed app, for `list` and `--json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListItem {
    /// What to type: `gimbal remove ID`.
    pub id: String,
    pub name: String,
    /// "deb", "nixos", "recipe", "command", "appimage", "flatpak".
    pub kinds: Vec<&'static str>,
    pub version: String,
    /// M41: a NixOS app's or recipe's version track: `latest` or `stable`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<&'static str>,
}

/// The track of a NixOS app or a recipe with a choice of version (M41).
fn track_of(
    thing: &Thing,
    have: &Have<'_>,
    index: Option<&crate::nixindex::Index>,
) -> Option<crate::apps::Channel> {
    match thing {
        Thing::Nix(attr) if attr != "R" => have.apps.nix(attr).map(|n| n.track()),
        Thing::Recipe(id) => {
            let r = have.apps.recipe(id)?;
            let offers = index
                .and_then(|i| i.recipes.get(id))
                .is_some_and(|x| !x.package.is_empty());
            offers.then(|| r.track())
        }
        _ => None,
    }
}

pub fn thing_id(thing: &Thing) -> &str {
    match thing {
        Thing::Deb(id)
        | Thing::Nix(id)
        | Thing::Recipe(id)
        | Thing::Translated(id)
        | Thing::AppImage(id)
        | Thing::Flatpak(id)
        | Thing::Flake(id)
        | Thing::Tar(id) => id,
    }
}

fn thing_key(thing: &Thing) -> &'static str {
    match thing {
        Thing::Deb(_) => "deb",
        Thing::Nix(_) => "nixos",
        Thing::Recipe(_) => "recipe",
        Thing::Translated(_) => "command",
        Thing::Flake(_) => "flake",
        Thing::AppImage(_) => "appimage",
        Thing::Tar(_) => "tar",
        Thing::Flatpak(_) => "flatpak",
    }
}

pub fn thing_kind(thing: &Thing) -> Kind {
    match thing {
        Thing::Deb(_) => Kind::Deb,
        Thing::Nix(_) => Kind::Nix,
        Thing::Recipe(_) => Kind::Recipe,
        Thing::Translated(_) => Kind::Translated,
        Thing::Flake(_) => Kind::Flake,
        Thing::AppImage(_) => Kind::AppImage,
        Thing::Tar(_) => Kind::Tar,
        Thing::Flatpak(_) => Kind::Flatpak,
    }
}

fn version_of(thing: &Thing, have: &Have<'_>) -> String {
    let a = have.apps;
    match thing {
        Thing::Deb(id) => a.deb(id).map(|d| d.version.clone()),
        Thing::Nix(attr) => a.nix(attr).map(|n| n.version.clone()),
        Thing::AppImage(id) => a.appimage(id).map(|i| i.version.clone()),
        Thing::Tar(id) => a.tar(id).map(|t| t.version.clone()),
        Thing::Flatpak(id) => have.flatpak(id).map(|f| f.version.clone()),
        Thing::Flake(id) => a.flake(id).map(|f| f.version()),
        Thing::Recipe(_) | Thing::Translated(_) => None,
    }
    .unwrap_or_default()
}

pub fn list_items(apps: &[InstalledApp], have: &Have<'_>) -> Vec<ListItem> {
    list_items_with(apps, have, None)
}

/// With the index, recipes' tracks too (M41).
pub fn list_items_with(
    apps: &[InstalledApp],
    have: &Have<'_>,
    index: Option<&crate::nixindex::Index>,
) -> Vec<ListItem> {
    apps.iter()
        .filter_map(|i| {
            let first = i.things.first()?;
            Some(ListItem {
                track: i
                    .things
                    .iter()
                    .find_map(|t| track_of(t, have, index))
                    .map(crate::apps::Channel::as_str),
                id: thing_id(first).to_string(),
                name: i.app.name.clone(),
                kinds: i.things.iter().map(thing_key).collect(),
                version: i
                    .things
                    .iter()
                    .map(|t| version_of(t, have))
                    .find(|v| !v.is_empty())
                    .unwrap_or_default(),
            })
        })
        .collect()
}

pub fn list_line(item: &ListItem, width: usize) -> String {
    let kinds: Vec<&str> = item.kinds.iter().map(|k| key_words(k)).collect();
    let mut what = kinds.join(" and ");
    if !item.version.is_empty() {
        what = format!("{what} {}", item.version);
    }
    match item.track {
        Some("latest") => what.push_str(", most up to date"),
        Some("stable") => what.push_str(", stable"),
        _ => {}
    }
    let line = if item.name == item.id || item.name.is_empty() {
        format!("{} ({what})", item.id)
    } else {
        format!("{} — {} ({what})", item.id, item.name)
    };
    fit(&line, width)
}

/// M41: which version a NixOS install gets, and how to get the other.
pub fn version_line(
    v: &crate::versions::Versions,
    channel: crate::apps::Channel,
    given: bool,
) -> String {
    use crate::apps::Channel;
    let mut line = format!(
        "Version: {}",
        crate::versions::track_label(channel, v.of(channel))
    );
    if v.differ() {
        let (flag, other) = match channel {
            Channel::Latest => ("--stable", Channel::Stable),
            Channel::Stable => ("--latest", Channel::Latest),
        };
        line.push_str(&format!(" ({flag} for {})", v.of(other)));
    } else if !given {
        line.push_str(" (your default)");
    }
    line
}

/// The numbered list when several apps match (I3).
pub fn several_lines(name: &str, apps: &[App], width: usize) -> Vec<String> {
    let mut lines = vec![format!("Several apps match “{name}”:")];
    for (i, app) in apps.iter().enumerate() {
        let kinds: Vec<&str> = kind_keys(app).iter().map(|k| key_words(k)).collect();
        let mut line = format!(
            "  {}. {} — {} ({})",
            i + 1,
            install_id(app),
            app.name,
            kinds.join(", ")
        );
        if !app.summary.is_empty() {
            line = format!("{line} — {}", app.summary.trim());
        }
        lines.push(fit(&line, width));
    }
    lines
}

/// When there's no one to ask which.
pub fn pick_one_line(verb: &str, apps: &[App]) -> String {
    match apps.first() {
        Some(a) => format!(
            "Run again with one of the names above, for example: gimbal {verb} {}",
            install_id(a)
        ),
        None => String::new(),
    }
}

pub fn not_found_lines(name: &str, near: &[String]) -> Vec<String> {
    let mut lines = vec![format!(
        "Nothing called “{name}” was found in NixOS's packages, Gimbal's recipes or Flathub."
    )];
    if !near.is_empty() {
        lines.push(format!("Did you mean: {}?", near.join(", ")));
    }
    lines.push(format!("To look wider: gimbal search {name}"));
    lines.push(format!(
        "If {name} has an install command on its website, paste it into Gimbal Manager → Store → Install from a command."
    ));
    lines
}

pub fn needs_setup_line(attr: &str) -> String {
    format!(
        "{attr} needs system setup that Gimbal doesn't have a recipe for yet. Add it to /etc/nixos/configuration.nix, then run gimbal apply."
    )
}

pub fn welcome_line(app: &StarterApp) -> String {
    format!(
        "{} installs its own way, from Gimbal Manager's list of apps. Opening it there.",
        app.name
    )
}

/// What a `.sh` link becomes: the Store's "Install from a command" runs it
/// in the sandbox first (P6), never the terminal.
pub fn script_command(url: &str) -> String {
    format!("curl -fsSL {url} | sh")
}

pub const SCRIPT_FILE_LINE: &str = "Gimbal can install .deb files and AppImages. For an install script, paste its command into Gimbal Manager → Store → Install from a command: it runs the script in a sandbox first.";

pub fn script_link_line(url: &str) -> String {
    format!(
        "{url} is an install script. Opening Gimbal Manager's Install from a command with it: it runs the script in a sandbox first."
    )
}

// ---- Removing (I5) ---------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum FoundInstalled {
    One(Box<InstalledApp>),
    Several(Vec<InstalledApp>),
    None,
}

/// An installed app by one of its ids, its name, or its program.
pub fn find_installed(apps: &[InstalledApp], name: &str) -> FoundInstalled {
    let n = name.trim();
    let q = fold(n);
    let tests: [&dyn Fn(&InstalledApp) -> bool; 3] = [
        &|i| {
            i.things
                .iter()
                .any(|t| thing_id(t) == n || thing_id(t).eq_ignore_ascii_case(n))
        },
        &|i| fold(&i.app.name) == q,
        &|i| i.app.nix.as_ref().is_some_and(|x| x.main_program == n),
    ];
    for test in tests {
        let found: Vec<InstalledApp> = apps.iter().filter(|i| test(i)).cloned().collect();
        match found.len() {
            0 => continue,
            1 => return FoundInstalled::One(Box::new(found.into_iter().next().expect("one"))),
            _ => return FoundInstalled::Several(found),
        }
    }
    FoundInstalled::None
}

/// "Remove GIMP (the NixOS package and the Flatpak)?"
pub fn remove_question(app: &InstalledApp) -> String {
    let kinds: Vec<String> = app.things.iter().map(|t| the_kind(thing_kind(t))).collect();
    format!("Remove {} ({})?", app.app.name, kinds.join(" and "))
}

pub fn several_installed_lines(name: &str, apps: &[InstalledApp]) -> Vec<String> {
    let mut lines = vec![format!("Several installed apps match “{name}”:")];
    for (i, a) in apps.iter().enumerate() {
        let id = a.things.first().map(thing_id).unwrap_or_default();
        lines.push(format!("  {}. {id} — {}", i + 1, a.app.name));
    }
    lines
}

/// Where a program that Gimbal didn't install came from, and how to
/// remove it (I5). `program` is where PATH finds it.
pub fn elsewhere_line(name: &str, program: &Path, home: &Path, user: &str) -> String {
    let dir = program.parent().unwrap_or(program);
    let under = |p: &Path| dir.starts_with(p);
    let per_user = Path::new("/etc/profiles/per-user").join(user);
    if under(&home.join(".nix-profile"))
        || under(&home.join(".local/state/nix/profile"))
        || under(Path::new("/nix/var/nix/profiles/per-user"))
    {
        format!(
            "{name} was installed with “nix profile”, so Gimbal doesn't manage it. Remove it with: nix profile remove {name}"
        )
    } else if under(&per_user) {
        format!(
            "{name} comes from your own packages list (Home Manager or users.users in /etc/nixos). Take it out there, then run gimbal apply."
        )
    } else if under(Path::new("/run/current-system/sw")) {
        format!(
            "{name} is part of Gimbal OS or your /etc/nixos/configuration.nix, so gimbal remove can't take it away. If you added it there, take it out and run gimbal apply."
        )
    } else if under(home) {
        format!(
            "{name} is in {}, outside Gimbal: its own installer put it there. Use that installer's uninstall, or delete it from that folder.",
            dir.display()
        )
    } else {
        format!(
            "{name} is part of the system ({}), not something Gimbal installed.",
            dir.display()
        )
    }
}

pub fn not_installed_line(name: &str) -> String {
    format!("Nothing called “{name}” was installed through Gimbal. See what is: gimbal list")
}

// ---- Trying (I5b) -----------------------------------------------------------

/// A NixOS package to try.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trial {
    pub attr: String,
    pub name: String,
    pub unfree: bool,
    /// Its `mainProgram`, or empty.
    pub program: String,
}

/// What can be tried: NixOS packages only.
pub fn trial(app: &App) -> Result<Trial, String> {
    let id = install_id(app);
    if let Some(n) = &app.nix {
        return Ok(Trial {
            attr: n.attr.clone(),
            name: app.name.clone(),
            unfree: n.unfree,
            program: n.main_program.clone(),
        });
    }
    if app.recipe.is_some() {
        return Err(format!(
            "{} needs system setup, so it can't be tried without installing. To set it up: gimbal install {id}",
            app.name
        ));
    }
    Err(format!(
        "{} is only a Flatpak, and Flatpaks can't be tried without installing. To install it: gimbal install {id}",
        app.name
    ))
}

/// `nix shell` from Gimbal's own nixpkgs (the system's flake registry
/// pins `nixpkgs` to it), running `command`.
pub fn try_argv(trial: &Trial, command: &[String]) -> Vec<String> {
    let mut argv = vec!["nix".to_string(), "shell".to_string()];
    if trial.unfree {
        argv.push("--impure".into());
    }
    argv.push(format!("nixpkgs#{}", trial.attr));
    argv.push("--command".into());
    argv.extend(command.iter().cloned());
    argv
}

pub fn try_ready_line(trial: &Trial) -> String {
    format!(
        "{} is ready in this shell. Type exit when you're done; nothing was installed.",
        trial.name
    )
}

pub fn try_no_program_line(trial: &Trial) -> String {
    format!(
        "{} doesn't say which program to run, so here's a shell with it instead.",
        trial.name
    )
}

pub fn try_keep_line(trial: &Trial) -> String {
    format!("To keep it: gimbal install {}", trial.attr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{Apps, NixApp};
    use crate::flatpak::{Installation, Installed as FlatpakInstalled};
    use crate::search::tests::fixture;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn arguments() {
        assert_eq!(
            parse(&args("install -y ./x.deb")),
            Ok(Command::Install {
                target: Target::File("./x.deb".into()),
                yes: true,
                prefer: None,
                verbose: false,
                channel: None,
            })
        );
        assert_eq!(
            parse(&args("install gimp --flatpak")),
            Ok(Command::Install {
                target: Target::Name("gimp".into()),
                yes: false,
                prefer: Some(Prefer::Flatpak),
                verbose: false,
                channel: None,
            })
        );
        // M41: the version over the person's default.
        assert_eq!(
            parse(&args("install orca-slicer --stable")),
            Ok(Command::Install {
                target: Target::Name("orca-slicer".into()),
                yes: false,
                prefer: None,
                verbose: false,
                channel: Some(crate::apps::Channel::Stable),
            })
        );
        assert!(matches!(
            parse(&args("install uv --latest -y")),
            Ok(Command::Install {
                channel: Some(crate::apps::Channel::Latest),
                yes: true,
                ..
            })
        ));
        assert_eq!(
            parse(&args("install uv --latest --stable")),
            Err("Choose one: --latest or --stable.".into())
        );
        assert!(parse(&args("remove uv --stable")).is_err());
        assert!(matches!(
            parse(&args("install https://example.org/app.AppImage")),
            Ok(Command::Install {
                target: Target::Link(_),
                ..
            })
        ));
        assert!(matches!(
            parse(&args("install Foo.AppImage")),
            Ok(Command::Install {
                target: Target::File(_),
                ..
            })
        ));
        assert_eq!(
            parse(&args("remove btop --yes")),
            Ok(Command::Remove {
                name: "btop".into(),
                yes: true,
                verbose: false
            })
        );
        assert_eq!(
            parse(&args("search python linter --json")),
            Ok(Command::Search {
                words: "python linter".into(),
                json: true
            })
        );
        assert_eq!(parse(&args("list")), Ok(Command::List { json: false }));
        assert_eq!(
            parse(&args("try cowsay -- hello -n")),
            Ok(Command::Try {
                name: "cowsay".into(),
                run: Some(vec!["hello".into(), "-n".into()])
            })
        );
        assert_eq!(
            parse(&args("try uv")),
            Ok(Command::Try {
                name: "uv".into(),
                run: None
            })
        );
        // Mistakes, in plain words.
        assert!(
            parse(&args("install"))
                .unwrap_err()
                .contains("Say what to install")
        );
        assert!(
            parse(&args("install a b"))
                .unwrap_err()
                .contains("One at a time")
        );
        assert!(
            parse(&args("install uv --force"))
                .unwrap_err()
                .contains("Unknown option “--force”")
        );
        assert!(parse(&args("remove x --flatpak")).is_err());
        assert!(parse(&args("list x")).is_err());
        assert!(parse(&args("try")).is_err());
        assert!(
            parse(&args("frobnicate"))
                .unwrap_err()
                .contains("Unknown command")
        );
        assert_eq!(parse(&[]), Err(USAGE.into()));
    }

    #[test]
    fn file_kinds() {
        assert_eq!(file_kind("a.DEB"), FileKind::Deb);
        assert_eq!(
            file_kind("https://x/Foo-1.0.AppImage?dl=1"),
            FileKind::AppImage
        );
        assert_eq!(
            file_kind("https://astral.sh/uv/install.sh"),
            FileKind::Script
        );
        assert_eq!(file_kind("https://x/download"), FileKind::Other);
    }

    #[test]
    fn identifiers_win_and_names_can_be_several() {
        let s = fixture();
        // A recipe id.
        assert!(matches!(find(&s, "steam"), Found::One(a, Via::Recipe) if a.name == "Steam"));
        // An attribute beats a different app with the same name (the
        // Flatpak called Krita from another homepage).
        match find(&s, "krita") {
            Found::One(a, Via::Attr) => assert_eq!(a.nix.unwrap().attr, "krita"),
            other => panic!("{other:?}"),
        }
        // A hand-listed attribute with a dot, and a merged app by attr.
        assert!(
            matches!(find(&s, "kdePackages.okular"), Found::One(a, Via::Attr) if a.name == "Okular")
        );
        assert!(
            matches!(find(&s, "moonlight-qt"), Found::One(a, Via::Attr) if a.flatpak.is_some())
        );
        // A Flatpak id, also typed in lower case.
        assert!(matches!(
            find(&s, "org.example.Viewer"),
            Found::One(_, Via::FlatpakId)
        ));
        assert!(matches!(
            find(&s, "org.example.viewer"),
            Found::One(_, Via::FlatpakId)
        ));
        // A name, accents ignored.
        assert!(
            matches!(find(&s, "cafe racer"), Found::One(a, Via::Name) if a.name == "Café Racer")
        );
        assert!(matches!(find(&s, "Moonlight"), Found::One(a, Via::Name) if a.nix.is_some()));
        // A needs-setup package Gimbal has a recipe for is its recipe.
        assert!(matches!(find(&s, "docker"), Found::One(_, Via::Recipe)));
    }

    #[test]
    fn programs_and_nothing() {
        let s = fixture();
        // Two packages run "twin" but the Flatpak named Twin wins by name.
        assert!(matches!(find(&s, "Twin"), Found::One(a, Via::Name) if a.flatpak.is_some()));
        // "viewer-tool" is an attr; its program the same, so not by program.
        assert!(matches!(find(&s, "viewer-tool"), Found::One(_, Via::Attr)));
        match find(&s, "nothing-like-this") {
            Found::NotFound(near) => assert!(near.is_empty()),
            other => panic!("{other:?}"),
        }
        match find(&s, "moon") {
            Found::NotFound(near) => assert_eq!(near, ["moonlight-qt", "moonlight-embedded"]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn several_by_program() {
        // Two packages whose program is "mc", neither named mc.
        let packages = crate::packages::PackageList::parse(Some(
            r#"{"packages":{"mc-a":["mc-a","1","A","","mc",0],"mc-b":["mc-b","2","B","","mc",0],"rg-tool":["ripgrep","15","Search","","rg",0]}}"#,
        ));
        let s = SearchIndex::build(&[], &Default::default(), &packages);
        match find(&s, "mc") {
            Found::Several(apps) => {
                let ids: Vec<String> = apps.iter().map(install_id).collect();
                assert_eq!(ids, ["mc-a", "mc-b"]);
                let lines = several_lines("mc", &apps, 80);
                assert_eq!(lines[1], "  1. mc-a — mc-a (NixOS) — A");
                assert_eq!(
                    pick_one_line("install", &apps),
                    "Run again with one of the names above, for example: gimbal install mc-a"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(
            matches!(find(&s, "rg"), Found::One(a, Via::Program) if install_id(&a) == "rg-tool")
        );
    }

    fn nix_app(attr: &str) -> NixApp {
        NixApp {
            attr: attr.into(),
            name: attr.into(),
            version: "1.0".into(),
            ..NixApp::default()
        }
    }

    #[test]
    fn the_store_s_choice() {
        let s = fixture();
        let apps = Apps::default();
        let have = Have {
            apps: &apps,
            flatpaks: &[],
        };
        let moon = s.for_flatpak("com.moonlight_stream.Moonlight").unwrap();
        // D13: the NixOS package first, the Flatpak with --flatpak.
        match choose(moon, &have, None) {
            Choice::Install(k) => {
                assert_eq!(k.kind, Kind::Nix);
                assert_eq!(
                    question(&moon.name, &k),
                    "Install Moonlight 1.0 (NixOS package)?"
                );
            }
            other => panic!("{other:?}"),
        }
        let offered = offered(moon, &have);
        assert_eq!(offered, [Kind::Nix, Kind::Flatpak]);
        assert_eq!(
            choice_line("Moonlight", Kind::Nix, &offered).unwrap(),
            "Moonlight comes as a NixOS package and a Flatpak. Installing the NixOS package (add --flatpak for the other)."
        );
        assert!(
            matches!(choose(moon, &have, Some(Prefer::Flatpak)), Choice::Install(k) if k.kind == Kind::Flatpak)
        );
        // A recipe is "set up".
        let steam = s.for_recipe("steam").unwrap();
        assert!(
            matches!(choose(steam, &have, None), Choice::Install(k) if question("Steam", &k) == "Set up Steam (NixOS package, set up by Gimbal)?")
        );
        // Only a Flatpak: --nixos can't.
        let viewer = s.for_flatpak("org.example.Viewer").unwrap();
        assert_eq!(
            choose(viewer, &have, Some(Prefer::Nix)),
            Choice::Unavailable(Some(Prefer::Nix))
        );
        assert_eq!(
            unavailable_line(
                "Fancy Viewer",
                Some(Prefer::Nix),
                &offered_of(viewer, &have)
            ),
            "Fancy Viewer doesn't come as a NixOS package, only as a Flatpak."
        );
        // Already installed in one kind: nothing to do, whatever was asked.
        let apps = Apps {
            nixpkgs: vec![nix_app("moonlight-qt")],
            ..Apps::default()
        };
        let have = Have {
            apps: &apps,
            flatpaks: &[],
        };
        match choose(moon, &have, Some(Prefer::Flatpak)) {
            Choice::Installed(k) => assert_eq!(
                installed_line("Moonlight", &k),
                "Moonlight is already installed (the NixOS package)."
            ),
            other => panic!("{other:?}"),
        }
    }

    fn offered_of(app: &App, have: &Have<'_>) -> Vec<Kind> {
        offered(app, have)
    }

    #[test]
    fn not_open_source_and_self_updating() {
        let packages = crate::packages::PackageList::parse(Some(
            r#"{"packages":{"discord":["discord","1","Chat","","discord",1],"uv":["uv","0.13.10","Python","","uv",0]}}"#,
        ));
        let s = SearchIndex::build(&[], &Default::default(), &packages);
        let Found::One(d, _) = find(&s, "discord") else {
            panic!()
        };
        assert!(not_open_source(&d, Kind::Nix));
        let Found::One(uv, _) = find(&s, "uv") else {
            panic!()
        };
        assert!(!not_open_source(&uv, Kind::Nix));
        assert_eq!(
            self_update_line("uv", "uv").unwrap(),
            "Gimbal OS keeps uv up to date with the system, so “uv self update” won't work here."
        );
        assert_eq!(self_update_line("btop", "btop"), None);
    }

    #[test]
    fn search_and_list_lines_and_json() {
        let s = fixture();
        let installed = vec!["moonlight-qt".to_string()];
        let none: Vec<String> = Vec::new();
        let results = s.query(
            "moon",
            Installed {
                nix: &installed,
                flatpak: &none,
                recipes: &none,
            },
        );
        let items = search_items("moon", &results, &installed);
        assert_eq!(items[0].id, "moonlight-qt");
        assert_eq!(items[0].kinds, ["nixos", "flatpak"]);
        assert!(items[0].installed);
        assert_eq!(
            search_line(&items[0], 200),
            "moonlight-qt — Moonlight (NixOS, Flatpak 1.0, installed) — Stream games"
        );
        assert_eq!(
            search_line(&items[1], 200),
            "moonlight-embedded (NixOS 1.0) — About moonlight-embedded"
        );
        assert_eq!(search_line(&items[1], 20), "moonlight-embedded …");
        // The JSON's field names are part of the interface.
        let json = serde_json::to_value(&items[1]).unwrap();
        let keys: Vec<&String> = json.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            ["id", "installed", "kinds", "name", "summary", "version"]
        );
        let lines = search_lines("moon", &items, 200);
        assert_eq!(lines.len(), 3);
        assert_eq!(search_lines("zz", &[], 80), ["Nothing found for “zz”."]);

        let apps = Apps {
            nixpkgs: vec![nix_app("moonlight-qt")],
            ..Apps::default()
        };
        let flatpaks = vec![FlatpakInstalled {
            id: "org.example.Viewer".into(),
            name: "Fancy Viewer".into(),
            version: "2.0".into(),
            branch: "stable".into(),
            arch: "x86_64".into(),
            origin: "flathub".into(),
            installation: Installation::System,
        }];
        let have = Have {
            apps: &apps,
            flatpaks: &flatpaks,
        };
        let installed = s.installed_apps(&have);
        let items = list_items(&installed, &have);
        let lines: Vec<String> = items.iter().map(|i| list_line(i, 200)).collect();
        assert_eq!(
            lines,
            [
                "org.example.Viewer — Fancy Viewer (Flatpak 2.0)",
                "moonlight-qt — Moonlight (NixOS 1.0, stable)"
            ]
        );
        let json = serde_json::to_value(&items[0]).unwrap();
        let keys: Vec<&String> = json.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["id", "kinds", "name", "version"]);
        // M41: each NixOS app's track, in words and in the JSON.
        assert_eq!(items[1].track, Some("stable"));
        let mut latest = apps.clone();
        latest.set_channel("moonlight-qt", crate::apps::Channel::Latest);
        let have2 = Have {
            apps: &latest,
            flatpaks: &flatpaks,
        };
        let items2 = list_items(&s.installed_apps(&have2), &have2);
        assert_eq!(
            list_line(&items2[1], 200),
            "moonlight-qt — Moonlight (NixOS 1.0, most up to date)"
        );
        assert_eq!(serde_json::to_value(&items2[1]).unwrap()["track"], "latest");

        // Removing finds them by id, name or program.
        assert!(matches!(
            find_installed(&installed, "moonlight-qt"),
            FoundInstalled::One(_)
        ));
        assert!(matches!(
            find_installed(&installed, "fancy viewer"),
            FoundInstalled::One(_)
        ));
        match find_installed(&installed, "moonlight") {
            FoundInstalled::One(i) => {
                assert_eq!(remove_question(&i), "Remove Moonlight (the NixOS package)?")
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(find_installed(&installed, "gimp"), FoundInstalled::None);
    }

    #[test]
    fn exact_first_and_other_programs() {
        let packages = crate::packages::PackageList::parse(Some(
            r#"{"packages":{"code":["code","0.6","A coding CLI","","coder",0],"vscode":["vscode","1.149","Code editor","","code",1],"vscode-fhs":["vscode","1.149","Code editor","","code",1],"uvicorn":["uvicorn","1","Server","","uvicorn",0],"uv":["uv","0.13","Python","","uv",0]}}"#,
        ));
        let s = SearchIndex::build(&[], &Default::default(), &packages);
        let r = s.query("uv", Installed::default());
        let items = search_items("uv", &r, &[]);
        assert_eq!(items[0].id, "uv");
        let Found::One(code, Via::Attr) = find(&s, "code") else {
            panic!()
        };
        assert_eq!(about_line(&code).unwrap(), "code: A coding CLI");
        assert_eq!(
            also_line(&s, "code", &code).unwrap(),
            "Also run as “code”: vscode, vscode-fhs. For one of those: gimbal install vscode"
        );
        let Found::One(uv, _) = find(&s, "uv") else {
            panic!()
        };
        assert_eq!(also_line(&s, "uv", &uv), None);
    }

    #[test]
    fn where_other_programs_come_from() {
        let home = Path::new("/home/pat");
        let line = |p: &str| elsewhere_line("x", Path::new(p), home, "pat");
        assert!(line("/home/pat/.nix-profile/bin/x").contains("nix profile remove x"));
        assert!(line("/home/pat/.local/state/nix/profile/bin/x").contains("nix profile remove x"));
        assert!(line("/etc/profiles/per-user/pat/bin/x").contains("your own packages list"));
        assert!(line("/run/current-system/sw/bin/x").contains("part of Gimbal OS"));
        assert!(line("/home/pat/.local/bin/x").contains("in /home/pat/.local/bin, outside Gimbal"));
        assert!(line("/run/wrappers/bin/x").contains("part of the system (/run/wrappers/bin)"));
    }

    #[test]
    fn trying() {
        let s = fixture();
        let Found::One(krita, _) = find(&s, "krita") else {
            panic!()
        };
        let t = trial(&krita).unwrap();
        assert_eq!(t.program, "krita");
        assert_eq!(
            try_argv(&t, &["krita".into(), "--version".into()]),
            [
                "nix",
                "shell",
                "nixpkgs#krita",
                "--command",
                "krita",
                "--version"
            ]
        );
        let unfree = Trial {
            unfree: true,
            ..t.clone()
        };
        assert_eq!(try_argv(&unfree, &["bash".into()])[2], "--impure");
        assert_eq!(try_keep_line(&t), "To keep it: gimbal install krita");
        // Recipes and Flatpaks can't be tried.
        let steam = s.for_recipe("steam").unwrap();
        assert!(trial(steam).unwrap_err().contains("gimbal install steam"));
        let viewer = s.for_flatpak("org.example.Viewer").unwrap();
        assert!(trial(viewer).unwrap_err().contains("only a Flatpak"));
    }

    #[test]
    fn lines_in_plain_words() {
        let lines = not_found_lines("zzz", &["zz".into()]);
        assert_eq!(lines[1], "Did you mean: zz?");
        assert!(lines[3].contains("Install from a command"));
        assert_eq!(
            script_command("https://astral.sh/uv/install.sh"),
            "curl -fsSL https://astral.sh/uv/install.sh | sh"
        );
        assert_eq!(fit("short", 80), "short");
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[test]
    fn an_existing_folder_is_a_folder_and_files_stay_files() {
        let dirs = |f: &str| f == "./PengVIn" || f == "~/src/x";
        assert_eq!(
            with_folders(target("./PengVIn"), dirs),
            Target::Folder("./PengVIn".into())
        );
        assert_eq!(
            with_folders(target("~/src/x"), dirs),
            Target::Folder("~/src/x".into())
        );
        assert_eq!(
            with_folders(target("./x.deb"), dirs),
            Target::File("./x.deb".into())
        );
        assert_eq!(
            with_folders(target("gimp"), dirs),
            Target::Name("gimp".into())
        );
        assert!(folder_line("./PengVIn").starts_with("./PengVIn is a project folder"));
    }
}
