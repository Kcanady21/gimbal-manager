// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal install|remove|search|list|try` (gimbal-manager-prompts/
//! M39-gimbal-install-command.md): `gm_core::terminal`'s choices run
//! against the real things. The Store's own index files and Flathub's
//! catalog for finding, `apps.json` and Flatpak for what's installed,
//! gimbald for every NixOS change (polkit asks for the password; nothing
//! here runs sudo or reads one), Flatpak for Flatpaks, `nix shell` for
//! `try`. gimbal-manager's `--apps` runs it; gimbald's tests drive it.
//! Nothing here is agentic (D16).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use gm_core::apps::{Apps, Channel};
use gm_core::flatpak::{Installed as FlatpakInstalled, Ref};
use gm_core::page::{Kind, instead_of};
use gm_core::search::{App, Have, Installed, InstalledApp, SearchIndex, Thing};
use gm_core::terminal::{
    self as t, Choice, Command, EXIT_FAILED, EXIT_OK, EXIT_REFUSED, FileKind, Found,
    FoundInstalled, Prefer, Target, Via,
};

use crate::flatpak::Flatpak;
use crate::{Client, Event, Outcome};

/// Where things are, and the programs used.
pub struct Env {
    /// `apps.json`'s folder.
    pub config_dir: PathBuf,
    pub index_path: PathBuf,
    pub packages_path: PathBuf,
    pub flatpak: Flatpak,
    /// gimbald's bus: `None` for the system bus.
    pub bus: Option<gio::DBusConnection>,
    /// Downloaded files go in `downloads/` here.
    pub cache_dir: PathBuf,
    pub home: PathBuf,
    pub user: String,
    /// For the Store's pages a terminal can't do (install scripts, the
    /// welcome's own apps).
    pub manager: PathBuf,
    pub nix: PathBuf,
    pub curl: PathBuf,
    pub dpkg_deb: String,
    pub unsquashfs: String,
    /// Whether there's a desktop to open Gimbal Manager on.
    pub desktop: bool,
    /// M41: the person's `settings.json` ("When you install an app").
    pub settings_path: PathBuf,
}

impl Env {
    /// This computer's.
    pub fn system() -> Env {
        Env {
            config_dir: "/etc/nixos".into(),
            index_path: gm_core::nixindex::PATH.into(),
            packages_path: gm_core::packages::PATH.into(),
            flatpak: Flatpak::system(),
            bus: None,
            cache_dir: glib::user_cache_dir().join("gimbal-manager"),
            home: glib::home_dir(),
            user: glib::user_name().to_string_lossy().to_string(),
            manager: "gimbal-manager".into(),
            nix: "nix".into(),
            curl: "curl".into(),
            dpkg_deb: "dpkg-deb".into(),
            unsquashfs: "unsquashfs".into(),
            desktop: std::env::var_os("WAYLAND_DISPLAY").is_some()
                || std::env::var_os("DISPLAY").is_some(),
            settings_path: crate::versions::path(),
        }
    }

    /// The tests' stand-in: everything under `dir` (`apps.json`,
    /// `nixpkgs-apps.json`, `nixpkgs-packages.json`, `flatpak/`), gimbald
    /// on `bus`.
    pub fn fake(dir: &Path, bus: Option<gio::DBusConnection>) -> Env {
        let mut env = Env::system();
        env.config_dir = dir.to_path_buf();
        env.index_path = dir.join("nixpkgs-apps.json");
        env.packages_path = dir.join("nixpkgs-packages.json");
        env.flatpak = Flatpak::fake(&dir.join("flatpak"));
        env.bus = bus;
        env.cache_dir = dir.join("cache");
        env.manager = dir.join("gimbal-manager");
        env.nix = dir.join("nix");
        env.desktop = true;
        env.settings_path = dir.join("settings.json");
        env
    }
}

/// The terminal: what's printed, what's typed, and whether anyone is there
/// to answer.
pub struct Io {
    out: RefCell<Box<dyn Write>>,
    input: RefCell<Box<dyn BufRead>>,
    pub interactive: bool,
    pub width: usize,
}

impl Io {
    pub fn new(
        out: Box<dyn Write>,
        input: Box<dyn BufRead>,
        interactive: bool,
        width: usize,
    ) -> Io {
        Io {
            out: RefCell::new(out),
            input: RefCell::new(input),
            interactive,
            width,
        }
    }

    /// Standard output and input; interactive when both are a terminal.
    pub fn stdio() -> Io {
        use std::io::IsTerminal;
        let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
        let width = std::env::var("COLUMNS")
            .ok()
            .and_then(|c| c.parse().ok())
            .unwrap_or(100);
        Io::new(
            Box::new(std::io::stdout()),
            Box::new(std::io::BufReader::new(std::io::stdin())),
            interactive,
            width,
        )
    }

    pub fn say(&self, line: &str) {
        let mut out = self.out.borrow_mut();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }

    fn read_line(&self) -> Option<String> {
        let mut line = String::new();
        match self.input.borrow_mut().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim().to_string()),
        }
    }

    /// "Install uv? [Y/n]": Enter is yes.
    /// A question whose answer is no unless "y" is typed.
    fn ask_first_no(&self, question: &str) -> bool {
        {
            let mut out = self.out.borrow_mut();
            let _ = write!(out, "{question} [y/N] ");
            let _ = out.flush();
        }
        matches!(
            self.read_line()
                .as_deref()
                .map(|l| l.trim().to_lowercase())
                .as_deref(),
            Some("y" | "yes")
        )
    }

    fn ask(&self, question: &str) -> bool {
        {
            let mut out = self.out.borrow_mut();
            let _ = write!(out, "{question} [Y/n] ");
            let _ = out.flush();
        }
        matches!(
            self.read_line()
                .as_deref()
                .map(str::to_lowercase)
                .as_deref(),
            Some("" | "y" | "yes")
        )
    }

    /// A number from 1 to `count`, or `None`.
    fn pick(&self, count: usize) -> Option<usize> {
        {
            let mut out = self.out.borrow_mut();
            let _ = write!(out, "Which one? (1-{count}, Enter to stop) ");
            let _ = out.flush();
        }
        let n: usize = self.read_line()?.parse().ok()?;
        (1..=count).contains(&n).then(|| n - 1)
    }
}

/// Runs a command line (what follows `gimbal`); returns the exit status.
pub async fn run(args: &[String], env: &Env, io: &Io) -> u8 {
    let command = match t::parse(args) {
        Ok(c) => c,
        Err(e) => {
            io.say(&e);
            return EXIT_REFUSED;
        }
    };
    match command {
        Command::Search { words, json } => search(env, io, &words, json),
        Command::List { json } => list(env, io, json),
        Command::Install {
            target,
            yes,
            prefer,
            verbose,
            channel,
        } => {
            let job = Job {
                env,
                io,
                yes,
                verbose,
                channel: channel.unwrap_or_else(|| crate::versions::default(&env.settings_path)),
                channel_given: channel.is_some(),
            };
            let target = t::with_folders(target, |f| {
                let p = match f.strip_prefix("~/") {
                    Some(rest) => env.home.join(rest),
                    None => PathBuf::from(f),
                };
                p.is_dir()
            });
            match target {
                Target::Name(name) => job.install_name(&name, prefer).await,
                Target::Folder(folder) => {
                    let path = match folder.strip_prefix("~/") {
                        Some(rest) => env.home.join(rest),
                        None => PathBuf::from(&folder),
                    };
                    let path = std::fs::canonicalize(&path).unwrap_or(path);
                    job.io.say(&t::folder_line(&folder));
                    job.open_manager(
                        &["--install-folder", &path.to_string_lossy()],
                        "Store → Install from a command",
                    )
                }
                Target::File(file) => {
                    let path = match file.strip_prefix("~/") {
                        Some(rest) => env.home.join(rest),
                        None => PathBuf::from(&file),
                    };
                    job.install_file(&path, "").await
                }
                Target::Link(url) => job.install_link(&url).await,
            }
        }
        Command::Remove { name, yes, verbose } => {
            Job {
                env,
                io,
                yes,
                verbose,
                channel: Channel::Stable,
                channel_given: false,
            }
            .remove(&name)
            .await
        }
        Command::Try { name, run } => try_it(env, io, &name, run),
    }
}

// ---- Reading what's there --------------------------------------------------

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// The Store's index: Flathub's catalog, gimbal-nix's index, the package
/// list.
fn index(env: &Env) -> SearchIndex {
    let catalog = env.flatpak.catalog();
    let nix = gm_core::nixindex::Index::parse(read(&env.index_path).as_deref());
    let packages = gm_core::packages::PackageList::parse(read(&env.packages_path).as_deref());
    SearchIndex::build(&catalog, &nix, &packages)
}

struct Have_ {
    apps: Apps,
    flatpaks: Vec<FlatpakInstalled>,
}

impl Have_ {
    fn read(env: &Env) -> Have_ {
        Have_ {
            apps: crate::installed(&env.config_dir).unwrap_or_default(),
            flatpaks: env.flatpak.installed().unwrap_or_default(),
        }
    }

    fn have(&self) -> Have<'_> {
        Have {
            apps: &self.apps,
            flatpaks: &self.flatpaks,
        }
    }
}

fn search(env: &Env, io: &Io, words: &str, json: bool) -> u8 {
    let index = index(env);
    let have = Have_::read(env);
    let nix: Vec<String> = have.apps.nixpkgs.iter().map(|n| n.attr.clone()).collect();
    let flatpak: Vec<String> = have.flatpaks.iter().map(|f| f.id.clone()).collect();
    let recipes: Vec<String> = have
        .apps
        .recipes
        .iter()
        .filter(|r| r.users.contains(&env.user))
        .map(|r| r.id.clone())
        .collect();
    let results = index.query(
        words,
        Installed {
            nix: &nix,
            flatpak: &flatpak,
            recipes: &recipes,
        },
    );
    let items = t::search_items(words, &results, &nix);
    if json {
        io.say(&serde_json::to_string_pretty(&items).unwrap_or_default());
    } else {
        for line in t::search_lines(words, &items, io.width) {
            io.say(&line);
        }
    }
    EXIT_OK
}

fn list(env: &Env, io: &Io, json: bool) -> u8 {
    let index = index(env);
    let have = Have_::read(env);
    let nix = gm_core::nixindex::Index::parse(read(&env.index_path).as_deref());
    let items = t::list_items_with(
        &index.installed_apps(&have.have()),
        &have.have(),
        Some(&nix),
    );
    if json {
        io.say(&serde_json::to_string_pretty(&items).unwrap_or_default());
    } else if items.is_empty() {
        io.say("Nothing is installed through Gimbal yet. Find something: gimbal search WORDS");
    } else {
        for item in &items {
            io.say(&t::list_line(item, io.width));
        }
    }
    EXIT_OK
}

// ---- Installing and removing -----------------------------------------------

/// gimbald's progress as lines: one per stage, the log only with
/// `--verbose`, and its end after a failure.
struct Progress<'a> {
    io: &'a Io,
    verbose: bool,
    last: RefCell<String>,
    tail: RefCell<VecDeque<String>>,
}

impl<'a> Progress<'a> {
    fn new(io: &'a Io, verbose: bool) -> Progress<'a> {
        Progress {
            io,
            verbose,
            last: RefCell::default(),
            tail: RefCell::default(),
        }
    }

    fn stage(&self, stage: &str) {
        if *self.last.borrow() != stage {
            self.io.say(&format!("{stage}…"));
            self.last.replace(stage.to_string());
        }
    }

    fn log(&self, line: &str) {
        if self.verbose {
            self.io.say(&format!("    {line}"));
        } else {
            let mut tail = self.tail.borrow_mut();
            if tail.len() == 15 {
                tail.pop_front();
            }
            tail.push_back(line.to_string());
        }
    }

    fn on(&self, event: Event) {
        match event {
            Event::Progress(_, stage) => self.stage(&stage),
            Event::Log(line) => self.log(&line),
        }
    }

    /// The end of the log, after a failure (it was kept back).
    fn failed(&self) {
        let tail = self.tail.borrow();
        if !tail.is_empty() {
            self.io.say("The last lines of the log:");
            for line in tail.iter() {
                self.io.say(&format!("    {line}"));
            }
        }
    }
}

/// What gimbald is asked to do.
enum Call {
    Nix {
        attr: String,
        of: String,
        channel: Channel,
    },
    Recipe {
        id: String,
        of: String,
        channel: Channel,
    },
    Deb {
        path: PathBuf,
        url: String,
    },
    AppImage {
        path: PathBuf,
        url: String,
    },
    Tar {
        path: PathBuf,
        url: String,
        fields: String,
    },
    Remove(String),
}

struct Job<'a> {
    env: &'a Env,
    io: &'a Io,
    yes: bool,
    verbose: bool,
    /// M41: the version track new NixOS installs get: `--latest`,
    /// `--stable`, or the person's default.
    channel: Channel,
    channel_given: bool,
}

impl Job<'_> {
    /// Asks, unless `--yes`; with no one to ask, says how to go on.
    /// M50: Gimbal's own checks of a file (the trial launch is Gimbal
    /// Manager's), said before the question. Warning signs always ask,
    /// `--yes` or not.
    fn screened(
        &self,
        file: &Path,
        mut input: gm_core::screen::Input,
        index: &gm_core::nixindex::Index,
    ) -> bool {
        input.published =
            crate::screened::github_published(input.sources.first().map(String::as_str), file);
        let s = gm_core::screen::check(&input, &gm_core::screen::known_publishers(index));
        for line in t::screened_lines(&s) {
            self.io.say(&line);
        }
        if s.label != gm_core::screen::Label::Warning {
            return true;
        }
        if !self.io.interactive {
            self.io.say(t::WARNING_REFUSED);
            return false;
        }
        self.io.ask_first_no(t::WARNING_QUESTION)
    }

    fn confirm(&self, question: &str) -> bool {
        if self.yes {
            self.io.say(question.trim_end_matches('?'));
            return true;
        }
        if !self.io.interactive {
            self.io.say(&format!(
                "{question} Run again with --yes to go ahead without being asked."
            ));
            return false;
        }
        self.io.ask(question)
    }

    async fn client(&self) -> Result<Client, String> {
        match &self.env.bus {
            Some(bus) => Ok(Client::on(bus.clone())),
            None => Client::system().await,
        }
    }

    /// Runs a gimbald job with its progress shown. Ctrl+C stops only the
    /// watching: gimbald finishes the job, and puts things back if it fails.
    async fn gimbald(&self, call: Call) -> u8 {
        let client = match self.client().await {
            Ok(c) => c,
            Err(e) => {
                self.io
                    .say(&format!("Couldn't reach Gimbal's system service: {e}"));
                return EXIT_FAILED;
            }
        };
        let progress = Progress::new(self.io, self.verbose);
        if self.io.interactive {
            self.io.say(t::WATCHING_LINE);
        }
        let on = |e| progress.on(e);
        let result = match &call {
            Call::Nix { attr, of, channel } => client.install_nixpkgs(attr, of, *channel, on).await,
            Call::Recipe { id, of, channel } => client.install_recipe(id, of, *channel, on).await,
            Call::Deb { path, url } => client.install_deb(path, url, on).await,
            Call::AppImage { path, url } => client.install_appimage(path, url, on).await,
            Call::Tar { path, url, fields } => client.install_tar(path, url, fields, on).await,
            Call::Remove(id) => client.remove(id, on).await,
        };
        self.finish(&progress, result)
    }

    fn finish(&self, progress: &Progress<'_>, result: Result<Outcome, String>) -> u8 {
        match result {
            Ok(o) if o.ok => {
                self.io.say(&o.message);
                EXIT_OK
            }
            Ok(o) => {
                progress.failed();
                self.io.say(&o.message);
                EXIT_FAILED
            }
            Err(e) => {
                progress.failed();
                self.io.say(&e);
                EXIT_FAILED
            }
        }
    }

    async fn install_name(&self, name: &str, prefer: Option<Prefer>) -> u8 {
        let index = index(self.env);
        match t::find(&index, name) {
            Found::One(app, via) => {
                if via == Via::Program {
                    self.io.say(&format!(
                        "“{name}” is the program in {}.",
                        t::install_id(&app)
                    ));
                } else if via == Via::Attr
                    && let Some(line) = t::also_line(&index, name, &app)
                {
                    self.io.say(&line);
                }
                self.install_app(&app, prefer).await
            }
            Found::Several(apps) => {
                for line in t::several_lines(name, &apps, self.io.width) {
                    self.io.say(&line);
                }
                if self.yes || !self.io.interactive {
                    self.io.say(&t::pick_one_line("install", &apps));
                    return EXIT_REFUSED;
                }
                match self.io.pick(apps.len()) {
                    Some(i) => self.install_app(&apps[i], prefer).await,
                    None => EXIT_REFUSED,
                }
            }
            Found::Welcome(app) => {
                self.io.say(&t::welcome_line(app));
                self.open_manager(&["--welcome-app", app.id], "the welcome's list of apps")
            }
            Found::NeedsSetup(attr) => {
                self.io.say(&t::needs_setup_line(&attr));
                EXIT_REFUSED
            }
            Found::NotFound(near) => {
                for line in t::not_found_lines(name, &near) {
                    self.io.say(&line);
                }
                EXIT_REFUSED
            }
        }
    }

    async fn install_app(&self, app: &App, prefer: Option<Prefer>) -> u8 {
        let have = Have_::read(self.env);
        let offered = t::offered(app, &have.have());
        let row = match t::choose(app, &have.have(), prefer) {
            Choice::Installed(k) => {
                self.io.say(&t::installed_line(&app.name, &k));
                return EXIT_OK;
            }
            Choice::Unavailable(p) => {
                self.io.say(&t::unavailable_line(&app.name, p, &offered));
                return EXIT_REFUSED;
            }
            Choice::Install(k) => k,
        };
        // M41: the question names the version the chosen track installs.
        let mut row = row;
        if matches!(row.kind, Kind::Nix | Kind::Recipe)
            && let Some(v) = self.versions(&row.id, row.kind == Kind::Recipe)
        {
            row.version = v.of(self.channel).to_string();
        }
        if let Some(line) = t::about_line(app) {
            self.io.say(&line);
        }
        if prefer.is_none()
            && let Some(line) = t::choice_line(&app.name, row.kind, &offered)
        {
            self.io.say(&line);
        }
        if t::not_open_source(app, row.kind) {
            self.io.say(&format!("{} isn't open source.", app.name));
        }
        if matches!(row.kind, Kind::Nix | Kind::Recipe)
            && let Some(line) = self.version_line(&row.id, row.kind == Kind::Recipe)
        {
            self.io.say(&line);
        }
        if matches!(row.kind, Kind::Nix | Kind::Recipe) {
            self.io.say(t::REBUILD_LINE);
        }
        if !self.confirm(&t::question(&app.name, &row)) {
            return EXIT_REFUSED;
        }
        let of = instead_of(app);
        let code = match row.kind {
            Kind::Nix => {
                self.gimbald(Call::Nix {
                    attr: row.id.clone(),
                    of,
                    channel: self.channel,
                })
                .await
            }
            Kind::Recipe => {
                self.gimbald(Call::Recipe {
                    id: row.id.clone(),
                    of,
                    channel: self.channel,
                })
                .await
            }
            Kind::Flatpak => {
                let mut r = Ref::flathub_app(&row.id);
                if let Some(b) = app.flatpak.as_ref().map(|f| f.branch.clone())
                    && !b.is_empty()
                {
                    r.branch = b;
                }
                let progress = Progress::new(self.io, self.verbose);
                let result = self
                    .env
                    .flatpak
                    .install(&r, |line| match gm_core::flatpak::stage(line) {
                        Some(stage) => progress.stage(&stage),
                        None => progress.log(line),
                    })
                    .await
                    .map(|()| Outcome {
                        ok: true,
                        message: format!("{} is installed.", app.name),
                    });
                self.finish(&progress, result)
            }
            _ => EXIT_REFUSED,
        };
        if code == EXIT_OK
            && row.kind == Kind::Nix
            && let Some(line) = t::self_update_line(&row.id, &app.name)
        {
            self.io.say(&line);
        }
        code
    }

    /// M41: both versions of a NixOS app or a recipe with a package.
    fn versions(&self, id: &str, recipe: bool) -> Option<gm_core::versions::Versions> {
        let nix = gm_core::nixindex::Index::parse(read(&self.env.index_path).as_deref());
        let packages =
            gm_core::packages::PackageList::parse(read(&self.env.packages_path).as_deref());
        gm_core::versions::versions_for(id, recipe, &nix, &packages)
    }

    /// M41: "Version: Most up to date · 2.5.3 (--stable for 2.4.2)".
    fn version_line(&self, id: &str, recipe: bool) -> Option<String> {
        let v = self.versions(id, recipe)?;
        Some(t::version_line(&v, self.channel, self.channel_given))
    }

    /// Offers the NixOS version of an imported file, the Store's first
    /// choice (A10, P5f F2). `Some(code)` when it was taken.
    async fn instead(
        &self,
        nix: Option<gm_core::nixindex::Entry>,
        file_name: &str,
        of: &str,
    ) -> Option<u8> {
        let n = nix?;
        let question = format!(
            "{} is also a NixOS package ({}), which updates with Gimbal OS and is usually the better choice. Install that instead of {file_name}?",
            n.name, n.version
        );
        let take = if self.yes {
            self.io.say(&format!(
                "{} is also a NixOS package: installing that.",
                n.name
            ));
            true
        } else {
            self.io.interactive && self.io.ask(&question)
        };
        if !take {
            return None;
        }
        self.io.say(t::REBUILD_LINE);
        Some(
            self.gimbald(Call::Nix {
                attr: n.attr,
                of: of.to_string(),
                channel: self.channel,
            })
            .await,
        )
    }

    async fn install_file(&self, path: &Path, url: &str) -> u8 {
        if !path.is_file() {
            self.io
                .say(&format!("There's no file at {}.", path.display()));
            return EXIT_REFUSED;
        }
        // Everything from here on, gimbald included, gets this copy.
        let opened = self.env.cache_dir.join(crate::opened::FOLDER);
        let opened = match crate::opened::Opened::copy(&opened, path) {
            Ok(o) => o,
            Err(e) => {
                self.io.say(&e);
                return EXIT_REFUSED;
            }
        };
        let path: &Path = &opened;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let kind = match t::file_kind(&name) {
            FileKind::Script => {
                self.io.say(t::SCRIPT_FILE_LINE);
                return EXIT_REFUSED;
            }
            FileKind::Other if crate::is_appimage(path) => FileKind::AppImage,
            FileKind::Other if crate::is_tar(path) => FileKind::Tar,
            FileKind::Other if is_deb(path) => FileKind::Deb,
            FileKind::Other => {
                self.io.say(&format!(
                    "{name} isn't a .deb, an AppImage or a tar app, the kinds of file Gimbal can install."
                ));
                return EXIT_REFUSED;
            }
            k => k,
        };
        let nix = gm_core::nixindex::Index::parse(read(&self.env.index_path).as_deref());
        if kind == FileKind::Tar {
            let known = Some(url).filter(|u| !u.is_empty());
            let p = match crate::tarapp::inspect_tar_from(path, known, &|| false) {
                Ok(p) => p,
                Err(e) => {
                    self.io.say(&e);
                    return EXIT_REFUSED;
                }
            };
            if let Some(alt) = nix.for_tar(&p.info.match_keys).cloned() {
                if !alt.builtin.is_empty() {
                    let msg = format!(
                        "{} is already built into Gimbal OS ({}). Install the tar file anyway?",
                        alt.name, alt.version
                    );
                    if self.yes || !self.io.interactive || !self.io.ask(&msg) {
                        self.io.say(&format!(
                            "Gimbal OS already includes {} ({}).",
                            alt.name, alt.version
                        ));
                        return EXIT_OK;
                    }
                } else if !alt.recipe.is_empty() {
                    let question = format!(
                        "{} has a Gimbal recipe ({}), which sets it up for Gimbal OS. Install that instead of the tar file?",
                        alt.name, alt.version
                    );
                    let take = self.yes || (self.io.interactive && self.io.ask(&question));
                    if take {
                        self.io.say(t::REBUILD_LINE);
                        return self
                            .gimbald(Call::Recipe {
                                id: alt.recipe,
                                of: p.info.id,
                                channel: self.channel,
                            })
                            .await;
                    }
                } else if !alt.attr.is_empty() {
                    let entry = gm_core::nixindex::Entry {
                        attr: alt.attr,
                        name: alt.name,
                        version: alt.version,
                        description: alt.description,
                        unfree: alt.unfree,
                        latest_version: alt.latest_version,
                        pname: alt.pname,
                        ..Default::default()
                    };
                    if let Some(code) = self.instead(Some(entry), "the tar file", &p.info.id).await
                    {
                        return code;
                    }
                }
            }
            for note in &p.info.notes {
                self.io.say(note);
            }
            let from = if url.is_empty() {
                p.url.clone()
            } else {
                Some(url.to_string())
            };
            let input = gm_core::screen::Input::from_link(
                gm_core::screen::Kind::Tar,
                &p.info.name,
                from.as_deref(),
            );
            if !self.screened(path, input, &nix) {
                return EXIT_REFUSED;
            }
            // A newer file starts from what was chosen for the installed one.
            let installed = crate::installed(&self.env.config_dir)
                .ok()
                .and_then(|a| a.tar(&p.info.id).cloned());
            let kept = installed
                .as_ref()
                .map(|t| t.program.clone())
                .filter(|prog| p.info.candidates.iter().any(|c| c.path == *prog));
            let app_name = installed.as_ref().map_or(&p.info.name, |t| &t.name).clone();
            let chosen_program = if let Some(kept) = kept {
                kept
            } else if p.info.ask_program && p.info.candidates.len() > 1 {
                let choices: Vec<String> = p
                    .info
                    .candidates
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("  {}. {}", i + 1, c.path))
                    .collect();
                if self.yes || !self.io.interactive {
                    self.io.say(&format!(
                        "Gimbal isn't sure which program starts {}. Run without --yes in a terminal to choose one:",
                        p.info.name
                    ));
                    for line in &choices {
                        self.io.say(line);
                    }
                    return EXIT_REFUSED;
                }
                self.io.say(&format!(
                    "Gimbal found more than one program in {}:",
                    p.info.name
                ));
                for line in &choices {
                    self.io.say(line);
                }
                let picked = {
                    let mut out = self.io.out.borrow_mut();
                    let _ = write!(
                        out,
                        "Which program starts it? [1-{}]: ",
                        p.info.candidates.len()
                    );
                    let _ = out.flush();
                    self.io.read_line()
                };
                match picked
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|i| p.info.candidates.get(i))
                {
                    Some(c) => c.path.clone(),
                    None => {
                        self.io.say("No valid choice made. Nothing was installed.");
                        return EXIT_REFUSED;
                    }
                }
            } else {
                p.info.program.clone()
            };
            // As in the window: an archive with an app's icon gets a menu
            // entry unless it was installed without one (M52 r2 G6).
            let add_menu = !p.info.command_only
                || match &installed {
                    Some(t) => t.menu.is_some(),
                    None => p.info.icon.is_some(),
                };
            let label = if !add_menu {
                format!(
                    "Add the command {} ({} {}) from this tar file?",
                    gm_core::tarapp::bin_name(&chosen_program, &p.info.id),
                    app_name,
                    p.info.version
                )
            } else {
                format!(
                    "Add {} {} ({}) to your apps?",
                    app_name, p.info.version, chosen_program
                )
            };
            if !self.confirm(&label) {
                return EXIT_REFUSED;
            }
            let menu = add_menu.then(|| {
                let (icon, icon_asar) = match &p.info.icon {
                    Some(gm_core::tarapp::IconSource::File(s)) => (s.clone(), String::new()),
                    Some(gm_core::tarapp::IconSource::Asar { asar, path }) => {
                        (path.clone(), asar.clone())
                    }
                    None => (String::new(), String::new()),
                };
                gm_core::apps::TarMenu {
                    name: app_name.clone(),
                    desktop_name: p.info.desktop_name.clone(),
                    desktop: p.info.shipped_desktop.clone().unwrap_or_default(),
                    icon,
                    icon_asar,
                    electron: p.info.electron,
                }
            });
            let fields = serde_json::json!({
                "id": p.info.id,
                "name": app_name,
                "version": p.info.version,
                "publisher": p.info.publisher,
                "summary": p.info.summary,
                "format": p.info.format.extension(),
                "program": chosen_program,
                "menu": menu,
            })
            .to_string();
            let url = from.unwrap_or_default();
            return self
                .gimbald(Call::Tar {
                    path: path.to_path_buf(),
                    url,
                    fields,
                })
                .await;
        }
        if kind == FileKind::AppImage {
            let p = match crate::inspect_appimage(path, &self.env.unsquashfs) {
                Ok(p) => p,
                Err(e) => {
                    self.io.say(&e);
                    return EXIT_REFUSED;
                }
            };
            if let Some(code) = self
                .instead(
                    nix.for_appimage(&p.meta.id, &p.meta.name).cloned(),
                    "the AppImage",
                    &p.meta.id,
                )
                .await
            {
                return code;
            }
            if let Some(problem) = &p.problem {
                self.io.say(problem);
                return EXIT_REFUSED;
            }
            let version = if p.meta.version.is_empty() {
                String::new()
            } else {
                format!(" {}", p.meta.version)
            };
            let from = if url.is_empty() {
                p.url.clone()
            } else {
                Some(url.to_string())
            };
            let input = gm_core::screen::Input::from_link(
                gm_core::screen::Kind::AppImage,
                &p.meta.name,
                from.as_deref(),
            );
            if !self.screened(path, input, &nix) {
                return EXIT_REFUSED;
            }
            if !self.confirm(&format!(
                "Add {}{version} to your apps (AppImage)?",
                p.meta.name
            )) {
                return EXIT_REFUSED;
            }
            let url = if url.is_empty() {
                p.url.clone().unwrap_or_default()
            } else {
                url.to_string()
            };
            return self
                .gimbald(Call::AppImage {
                    path: path.to_path_buf(),
                    url,
                })
                .await;
        }
        let preview = match crate::inspect_deb(path, &self.env.dpkg_deb) {
            Ok(p) => p,
            Err(e) => {
                self.io.say(&e);
                return EXIT_REFUSED;
            }
        };
        let c = &preview.control;
        let title = if c.summary.is_empty() {
            c.package.clone()
        } else {
            c.summary.clone()
        };
        if let Some(code) = self
            .instead(nix.for_deb(&c.package).cloned(), "the .deb", &c.package)
            .await
        {
            return code;
        }
        if let Some((id, r)) = nix.recipe_for_deb(&c.package) {
            let question = format!(
                "Gimbal can set up {} with NixOS instead, which updates with Gimbal OS. Do that instead of the .deb?",
                r.name
            );
            let take = if self.yes {
                self.io
                    .say(&format!("Gimbal sets up {} with NixOS instead.", r.name));
                true
            } else {
                self.io.interactive && self.io.ask(&question)
            };
            if take {
                self.io.say(t::REBUILD_LINE);
                return self
                    .gimbald(Call::Recipe {
                        id: id.to_string(),
                        of: c.package.clone(),
                        channel: self.channel,
                    })
                    .await;
            }
        }
        if gm_core::deb::only_apt_source(&preview.files) {
            self.io.say(&format!(
                "This file doesn't contain an app: it only adds {}'s download source to Ubuntu, which Gimbal OS doesn't use. Look for the app itself: gimbal search {}",
                gm_core::apps::publisher(&c.maintainer),
                c.package
            ));
            return EXIT_REFUSED;
        }
        if let Some(problem) = &preview.problem {
            self.io.say(problem);
            return EXIT_REFUSED;
        }
        let from = if url.is_empty() {
            crate::appimage::origin_url(path)
        } else {
            Some(url.to_string())
        };
        let input = gm_core::screen::Input::from_deb(
            &c.package,
            from.as_deref(),
            &preview.files,
            &preview.setgid,
            &preview.setuid,
            &preview.script_text,
        );
        if !self.screened(path, input, &nix) {
            return EXIT_REFUSED;
        }
        if !self.confirm(&format!(
            "Install {title} {} (.deb from {})?",
            c.version,
            gm_core::apps::publisher(&c.maintainer)
        )) {
            return EXIT_REFUSED;
        }
        self.gimbald(Call::Deb {
            path: path.to_path_buf(),
            url: url.to_string(),
        })
        .await
    }

    async fn install_link(&self, url: &str) -> u8 {
        if t::file_kind(url) == FileKind::Script {
            self.io.say(&t::script_link_line(url));
            let command = t::script_command(url);
            let opened = self.open_manager(
                &["--install-command", &command],
                "Store → Install from a command",
            );
            if opened != EXIT_OK {
                self.io.say("Paste this command there:");
                self.io.say(&format!("    {command}"));
            }
            return opened;
        }
        let dir = self.env.cache_dir.join("downloads");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.io
                .say(&format!("Couldn't make {}: {e}", dir.display()));
            return EXIT_FAILED;
        }
        let dest = dir.join(download_name(url));
        self.io.say(&format!("Downloading {url}…"));
        let status = std::process::Command::new(&self.env.curl)
            .args(["-fL", "--proto", "=https,http", "--retry", "2", "-#", "-o"])
            .arg(&dest)
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .status();
        match status {
            Ok(s) if s.success() => {}
            Ok(_) => {
                self.io.say("The download didn't work: check the link.");
                return EXIT_FAILED;
            }
            Err(e) => {
                self.io.say(&format!("Couldn't run curl: {e}"));
                return EXIT_FAILED;
            }
        }
        let url = if url.starts_with("https://") { url } else { "" };
        self.install_file(&dest, url).await
    }

    /// Opens Gimbal Manager for what only its window can do, or says where
    /// to go when there's no desktop.
    fn open_manager(&self, args: &[&str], place: &str) -> u8 {
        if !self.env.desktop {
            self.io.say(&format!(
                "There's no desktop here to open it on. On the desktop, open Gimbal Manager → {place}."
            ));
            return EXIT_REFUSED;
        }
        match std::process::Command::new(&self.env.manager)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(_) => EXIT_OK,
            Err(e) => {
                self.io.say(&format!("Couldn't open Gimbal Manager: {e}"));
                EXIT_FAILED
            }
        }
    }

    async fn remove(&self, name: &str) -> u8 {
        let index = index(self.env);
        let have = Have_::read(self.env);
        let installed = index.installed_apps(&have.have());
        let app = match t::find_installed(&installed, name) {
            FoundInstalled::One(a) => *a,
            FoundInstalled::Several(apps) => {
                for line in t::several_installed_lines(name, &apps) {
                    self.io.say(&line);
                }
                if self.yes || !self.io.interactive {
                    self.io.say(&format!(
                        "Run again with one of the names above, for example: gimbal remove {}",
                        apps[0].things.first().map(t::thing_id).unwrap_or_default()
                    ));
                    return EXIT_REFUSED;
                }
                match self.io.pick(apps.len()) {
                    Some(i) => apps[i].clone(),
                    None => return EXIT_REFUSED,
                }
            }
            FoundInstalled::None => {
                match which(name) {
                    Some(p) => {
                        self.io
                            .say(&t::elsewhere_line(name, &p, &self.env.home, &self.env.user))
                    }
                    None => self.io.say(&t::not_installed_line(name)),
                }
                return EXIT_REFUSED;
            }
        };
        if !self.confirm(&t::remove_question(&app)) {
            return EXIT_REFUSED;
        }
        self.remove_things(&app, &have.flatpaks).await
    }

    async fn remove_things(&self, app: &InstalledApp, flatpaks: &[FlatpakInstalled]) -> u8 {
        let mut code = EXIT_OK;
        for thing in &app.things {
            let done = match thing {
                Thing::Flatpak(id) => {
                    let Some(f) = flatpaks.iter().find(|f| f.id == *id) else {
                        continue;
                    };
                    let progress = Progress::new(self.io, self.verbose);
                    let result = self
                        .env
                        .flatpak
                        .remove(f, false, |line| match gm_core::flatpak::stage(line) {
                            Some(stage) => progress.stage(&stage),
                            None => progress.log(line),
                        })
                        .await
                        .map(|()| Outcome {
                            ok: true,
                            message: format!("{} is removed.", app.app.name),
                        });
                    self.finish(&progress, result)
                }
                other => {
                    self.gimbald(Call::Remove(t::thing_id(other).to_string()))
                        .await
                }
            };
            if done != EXIT_OK {
                code = done;
            }
        }
        code
    }
}

/// A `.deb` starts with an ar archive's magic.
fn is_deb(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 8];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"!<arch>\n"
}

/// The link's file name, kept to safe characters.
fn download_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or("");
    let clean: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
        .collect();
    if clean.is_empty() || clean.starts_with('.') {
        "download".into()
    } else {
        clean
    }
}

/// Where PATH finds a program.
fn which(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if name.contains('/') {
        return None;
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|d| d.join(name))
            .find(|p| {
                p.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
    })
}

// ---- Trying (I5b) -------------------------------------------------------------

fn try_it(env: &Env, io: &Io, name: &str, run: Option<Vec<String>>) -> u8 {
    let index = index(env);
    let app = match t::find(&index, name) {
        Found::One(app, _) => *app,
        Found::Several(apps) => {
            for line in t::several_lines(name, &apps, io.width) {
                io.say(&line);
            }
            if !io.interactive {
                io.say(&t::pick_one_line("try", &apps));
                return EXIT_REFUSED;
            }
            match io.pick(apps.len()) {
                Some(i) => apps[i].clone(),
                None => return EXIT_REFUSED,
            }
        }
        Found::Welcome(app) => {
            io.say(&format!(
                "{} can't be tried without installing. To install it: gimbal install {}",
                app.name, app.id
            ));
            return EXIT_REFUSED;
        }
        Found::NeedsSetup(attr) => {
            io.say(&t::needs_setup_line(&attr));
            return EXIT_REFUSED;
        }
        Found::NotFound(near) => {
            for line in t::not_found_lines(name, &near) {
                io.say(&line);
            }
            return EXIT_REFUSED;
        }
    };
    let trial = match t::trial(&app) {
        Ok(t) => t,
        Err(e) => {
            io.say(&e);
            return EXIT_REFUSED;
        }
    };
    if trial.unfree {
        io.say(&format!("{} isn't open source.", trial.name));
    }
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "bash".into());
    let (command, in_shell) = match run {
        Some(args) if !trial.program.is_empty() => {
            let mut c = vec![trial.program.clone()];
            c.extend(args);
            (c, false)
        }
        Some(_) => {
            io.say(&t::try_no_program_line(&trial));
            (vec![shell], true)
        }
        None => (vec![shell], true),
    };
    let argv = t::try_argv(&trial, &command);
    io.say(&format!(
        "Getting {} (nothing is installed; the first time it downloads)…",
        trial.name
    ));
    let mut c = std::process::Command::new(&env.nix);
    c.args(&argv[1..]).env("GIMBAL_TRY", &trial.attr);
    if trial.unfree {
        c.env("NIXPKGS_ALLOW_UNFREE", "1");
    }
    if in_shell {
        io.say(&t::try_ready_line(&trial));
    }
    let status = match c.status() {
        Ok(s) => s,
        Err(e) => {
            io.say(&format!("Couldn't run nix: {e}"));
            return EXIT_FAILED;
        }
    };
    if in_shell {
        io.say(&t::try_keep_line(&trial));
        return EXIT_OK;
    }
    status.code().map_or(EXIT_FAILED, |c| c as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_names() {
        assert_eq!(
            download_name("https://x.org/a/Foo-1.0.AppImage?dl=1"),
            "Foo-1.0.AppImage"
        );
        assert_eq!(download_name("https://x.org/"), "download");
        assert_eq!(download_name("https://x.org/..%2F..%2Fetc"), "download");
        assert_eq!(download_name("https://x.org/a b;c.deb"), "abc.deb");
    }

    #[test]
    fn f10_unsure_tar_refuses_with_yes_and_noninteractive_and_lists_choices() {
        let dir = std::env::temp_dir().join(format!("gm-term-tar-f10-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tar_path = dir.join("pack-1.0.tar");
        {
            let f = std::fs::File::create(&tar_path).unwrap();
            let mut b = tar::Builder::new(f);
            let elf = gm_core::tarapp::testing::elf_head(62);
            for name in ["pack-1.0/alpha", "pack-1.0/beta"] {
                let mut h = tar::Header::new_gnu();
                h.set_entry_type(tar::EntryType::Regular);
                h.set_mode(0o755);
                h.set_size(elf.len() as u64);
                h.set_cksum();
                b.append_data(&mut h, name, &elf[..]).unwrap();
            }
            b.finish().unwrap();
        }
        let env = Env::fake(&dir, None);
        let run = |yes: bool, interactive: bool, input: &str| {
            let out = std::rc::Rc::new(std::cell::RefCell::new(Vec::<u8>::new()));
            struct Shared(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);
            impl Write for Shared {
                fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                    self.0.borrow_mut().extend_from_slice(buf);
                    Ok(buf.len())
                }
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }
            let io = Io::new(
                Box::new(Shared(out.clone())),
                Box::new(std::io::Cursor::new(input.as_bytes().to_vec())),
                interactive,
                100,
            );
            let mut args = vec!["install".to_string()];
            if yes {
                args.push("--yes".to_string());
            }
            args.push(tar_path.display().to_string());
            let ctx = glib::MainContext::new();
            let code = ctx
                .with_thread_default(|| ctx.block_on(crate::terminal::run(&args, &env, &io)))
                .unwrap();
            let text = String::from_utf8_lossy(&out.borrow()).to_string();
            (code, text)
        };
        let (code, text) = run(true, true, "");
        assert_eq!(code, EXIT_REFUSED, "{text}");
        assert!(text.contains("alpha") && text.contains("beta"), "{text}");
        let (code, text) = run(false, false, "");
        assert_eq!(code, EXIT_REFUSED, "{text}");
        assert!(text.contains("alpha") && text.contains("beta"), "{text}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
