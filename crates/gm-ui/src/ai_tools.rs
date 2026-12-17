// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8's Tools section (AI-D16 to AI-D22): what agents use besides a model.
//! SearXNG and Camofox install as Gimbal recipes; Tavily, Brave, Exa and
//! Firecrawl take a key kept in the desktop keyring; tool servers found in
//! other apps' settings can be shared through the director's tools address.
//! The section shows each app's tools and its own way to add the address.
//!
//! Every widget is named `agent-tools-…`. With AI off (D16) it isn't shown,
//! the local markers are gone and the units stopped.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use adw::prelude::*;
use gimbal_ai::client::Client as DirectorClient;
use gimbal_ai::tools::plan::ToolPlan;
use gimbal_ai::tools::{self, Added, GrantedFolder, Grants, Shared, Tools};
use gm_core::apps::{Apps, Channel};
use gm_system::Client;

use crate::apps_page::{AppsPage, Source};
use crate::local_ai_page::{Backend, LocalAi};

pub const LOCAL: [(&str, &str, &str, &str); 2] = [
    (
        "searxng",
        "SearXNG",
        "Private web search on this computer.",
        "http://127.0.0.1:13301",
    ),
    (
        "camofox",
        "Camofox",
        "A real browser agents can open, read and click in, on this computer.",
        "http://127.0.0.1:13302",
    ),
];

pub const ONLINE: [(&str, &str, &str, &str, &str); 4] = [
    (
        "tavily",
        "Tavily",
        "Search and page reading for agents.",
        "https://app.tavily.com/home",
        "TAVILY_API_KEY",
    ),
    (
        "brave",
        "Brave Search",
        "Search from Brave's own index. Free tier: 2,000 searches a month.",
        "https://api-dashboard.search.brave.com/app/keys",
        "BRAVE_API_KEY",
    ),
    (
        "exa",
        "Exa",
        "Search that finds pages by meaning.",
        "https://dashboard.exa.ai/api-keys",
        "EXA_API_KEY",
    ),
    (
        "firecrawl",
        "Firecrawl",
        "Reads pages into clean text, including pages built by scripts. Free tier: 1,000 credits a month.",
        "https://www.firecrawl.dev/app/api-keys",
        "FIRECRAWL_API_KEY",
    ),
];

/// AI8c: Firecrawl on this computer is the `firecrawl` recipe; its entry in
/// `tools.json` is `firecrawl-local` (online Firecrawl is `firecrawl`).
pub const FIRECRAWL_RECIPE: &str = "firecrawl";
/// AI-D21: offered on computers with 32 GB of memory or more. A 32 GB
/// computer reports a little under 32 GiB (firmware and the graphics take
/// some), so the line is 30 GiB.
pub const FIRECRAWL_MIN_MIB: u64 = 30 * 1024;
/// Step 0: about 1.6 GB idle and 1.7 GB while reading a page (Dec 16, 2026).
pub const FIRECRAWL_TEXT: &str = "Reads pages into clean text, using Camoufox. Runs in Docker on this computer only. Uses about 2 GB of memory while AI is on.";
pub const FIRECRAWL_SMALL: &str =
    "Firecrawl on this computer needs 32 GB of memory. Online Firecrawl works with a key.";

pub const APPS: [(&str, &str); 4] = [
    ("opencode", "OpenCode"),
    ("claude-code", "Claude Code"),
    ("hermes", "Hermes"),
    ("other", "Other apps"),
];

#[derive(Clone)]
pub struct LocalRow {
    row: adw::ActionRow,
    install: gtk::Button,
    test: gtk::Button,
    remove: gtk::Button,
    copy: gtk::Button,
}

/// AI8c's row: Gimbal's own Firecrawl (Install, Test, Remove) or the
/// person's own at an address (Use my own Firecrawl…).
#[derive(Clone)]
pub struct FirecrawlRow {
    row: adw::ActionRow,
    install: gtk::Button,
    own: gtk::Button,
    test: gtk::Button,
    remove: gtk::Button,
}

pub struct OnlineRow {
    id: &'static str,
    env: &'static str,
    row: adw::ExpanderRow,
    entry: adw::PasswordEntryRow,
    save: gtk::Button,
    test: gtk::Button,
    remove: gtk::Button,
}

pub struct AppRow {
    app: &'static str,
    row: adw::ActionRow,
}

#[allow(dead_code)]
pub struct AiTools {
    pub root: adw::PreferencesPage,
    pub backend: Backend,
    pub source: Source,
    pub local_group: adw::PreferencesGroup,
    pub searxng: LocalRow,
    pub camofox: LocalRow,
    pub firecrawl: FirecrawlRow,
    pub online_group: adw::PreferencesGroup,
    pub online: Vec<OnlineRow>,
    pub defaults_group: adw::PreferencesGroup,
    pub search_row: adw::ComboRow,
    pub read_row: adw::ComboRow,
    pub advanced: adw::ExpanderRow,
    pub local_pages: adw::SwitchRow,
    pub added_group: adw::PreferencesGroup,
    pub added_list: gtk::ListBox,
    pub found_group: adw::PreferencesGroup,
    pub found_list: gtk::ListBox,
    pub add_button: gtk::Button,
    pub found_note: gtk::Label,
    pub address: adw::ActionRow,
    /// The address the row shows; Copy takes this (G3).
    pub address_text: RefCell<String>,
    pub copy_address: gtk::Button,
    pub apps_group: adw::PreferencesGroup,
    pub apps_list: gtk::ListBox,
    pub app_rows: Vec<AppRow>,
    pub connects: Arc<AtomicU32>,
    pub last_note: RefCell<String>,
    pub apps: RefCell<Option<Rc<AppsPage>>>,
    /// Local AI's page, so installing/removing a tool can start or stop the
    /// director when there is no model.
    pub local: RefCell<Option<Rc<LocalAi>>>,
    pub state: RefCell<serde_json::Value>,
    pub lists: RefCell<BTreeMap<String, serde_json::Value>>,
    pub found: RefCell<Vec<tools::FoundServer>>,
    pub dialog: RefCell<Option<adw::AlertDialog>>,
    /// The plan last shown, for the tests.
    pub add_plan: RefCell<Option<ToolPlan>>,
    /// The last dialog's title/extra widgets are found by name.
    drawing: Cell<bool>,
    pub search_ids: RefCell<Vec<String>>,
    pub read_ids: RefCell<Vec<String>>,
}

fn boxed(name: &str) -> gtk::ListBox {
    let l = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    l.add_css_class("boxed-list");
    l.set_widget_name(name);
    l
}

fn button(label: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.set_widget_name(name);
    b.set_valign(gtk::Align::Center);
    b
}

fn copy_button(name: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name("edit-copy-symbolic");
    b.set_widget_name(name);
    b.set_tooltip_text(Some("Copy"));
    b.set_valign(gtk::Align::Center);
    b.add_css_class("flat");
    b
}

fn action_row(title: &str, name: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder()
        .title(title)
        .subtitle_lines(0)
        .use_markup(false)
        .build();
    r.set_widget_name(name);
    r
}

fn local_row(id: &str, title: &str, subtitle: &str, address: &str) -> LocalRow {
    let row = action_row(title, &format!("agent-tools-local-{id}"));
    row.set_subtitle(subtitle);
    let install = button("Install", &format!("agent-tools-install-{id}"));
    let test = button("Test", &format!("agent-tools-test-{id}"));
    let remove = button("Remove", &format!("agent-tools-remove-{id}"));
    remove.add_css_class("destructive-action");
    let copy = copy_button(&format!("agent-tools-copy-{id}"));
    copy.set_tooltip_text(Some(address));
    for b in [&install, &test, &remove, &copy] {
        row.add_suffix(b);
    }
    LocalRow {
        row,
        install,
        test,
        remove,
        copy,
    }
}

fn backend_for(source: &Source) -> Backend {
    Backend {
        fake: match source {
            Source::System => None,
            Source::Fake(d) => Some(d.clone()),
        },
    }
}

pub fn build(source: Source) -> Rc<AiTools> {
    let backend = backend_for(&source);
    let root = adw::PreferencesPage::new();
    root.set_widget_name("agent-tools");

    let intro = adw::PreferencesGroup::builder()
        .title("Tools")
        .description("Tools are what agents use besides a model: searching the web, reading pages and a browser.")
        .build();
    intro.set_widget_name("agent-tools-intro");
    root.add(&intro);

    let local_group = adw::PreferencesGroup::builder()
        .title("On this computer")
        .description("Free and private. They listen only on this computer.")
        .build();
    local_group.set_widget_name("agent-tools-local");
    let local_list = boxed("agent-tools-local-list");
    let searxng = local_row(LOCAL[0].0, LOCAL[0].1, LOCAL[0].2, LOCAL[0].3);
    let camofox = local_row(LOCAL[1].0, LOCAL[1].1, LOCAL[1].2, LOCAL[1].3);
    local_list.append(&searxng.row);
    local_list.append(&camofox.row);
    let firecrawl = {
        let row = action_row("Firecrawl", "agent-tools-firecrawl-local");
        row.set_subtitle(FIRECRAWL_TEXT);
        let install = button("Install", "agent-tools-firecrawl-local-install");
        let own = button("Use my own…", "agent-tools-firecrawl-local-own");
        own.set_tooltip_text(Some(
            "Use a Firecrawl you run elsewhere, such as on a home server",
        ));
        let test = button("Test", "agent-tools-firecrawl-local-test");
        let remove = button("Remove", "agent-tools-firecrawl-local-remove");
        remove.add_css_class("destructive-action");
        for b in [&install, &own, &test, &remove] {
            row.add_suffix(b);
        }
        FirecrawlRow {
            row,
            install,
            own,
            test,
            remove,
        }
    };
    local_list.append(&firecrawl.row);
    local_group.add(&local_list);
    root.add(&local_group);

    let online_group = adw::PreferencesGroup::builder()
        .title("Online, with a key")
        .description("Keys stay in the desktop keyring; apps only use the tools address.")
        .build();
    online_group.set_widget_name("agent-tools-online");
    let online_list = boxed("agent-tools-online-list");
    let mut online = Vec::new();
    for (id, title, description, link, env) in ONLINE {
        let row = adw::ExpanderRow::builder()
            .title(title)
            .subtitle(description)
            .subtitle_lines(0)
            .build();
        row.set_widget_name(&format!("agent-tools-online-{id}"));
        let entry = adw::PasswordEntryRow::builder().title("API key").build();
        entry.set_widget_name(&format!("agent-tools-key-{id}"));
        let save = button("Save", &format!("agent-tools-save-{id}"));
        save.add_css_class("suggested-action");
        let test = button("Test", &format!("agent-tools-test-{id}"));
        let remove = button("Remove key", &format!("agent-tools-remove-key-{id}"));
        remove.add_css_class("destructive-action");
        entry.add_suffix(&save);
        entry.add_suffix(&test);
        entry.add_suffix(&remove);
        row.add_row(&entry);
        let get = gtk::LinkButton::with_label(link, "Where to get a key");
        get.set_widget_name(&format!("agent-tools-link-{id}"));
        get.set_halign(gtk::Align::Start);
        row.add_row(&get);
        online_list.append(&row);
        online.push(OnlineRow {
            id,
            env,
            row,
            entry,
            save,
            test,
            remove,
        });
    }
    online_group.add(&online_list);
    root.add(&online_group);

    let defaults_group = adw::PreferencesGroup::builder().title("Defaults").build();
    defaults_group.set_widget_name("agent-tools-defaults");
    let search_row = adw::ComboRow::builder()
        .title("Default search tool")
        .build();
    search_row.set_widget_name("agent-tools-default-search");
    let read_row = adw::ComboRow::builder()
        .title("Default page reader")
        .subtitle("Local readers come first; online ones use credits.")
        .build();
    read_row.set_widget_name("agent-tools-default-read");
    defaults_group.add(&search_row);
    defaults_group.add(&read_row);
    root.add(&defaults_group);

    let advanced_group = adw::PreferencesGroup::new();
    let advanced = adw::ExpanderRow::builder().title("Advanced").build();
    advanced.set_widget_name("agent-tools-advanced");
    let local_pages = adw::SwitchRow::builder()
        .title("Let tools open pages on this computer and home network")
        .subtitle("Web pages can carry text aimed at the model. With this on, that text could make a tool open pages on this computer or your home network, such as your router's settings. Turn it on only if you need it.")
        .build();
    local_pages.set_widget_name("agent-tools-local-pages");
    advanced.add_row(&local_pages);
    advanced_group.add(&advanced);
    root.add(&advanced_group);

    let added_group = adw::PreferencesGroup::builder()
        .title("Added tools")
        .description("Tools you added from the registry or pasted in. They run in the sandbox unless you allowed otherwise.")
        .build();
    added_group.set_widget_name("agent-tools-added");
    let added_list = boxed("agent-tools-added-list");
    added_group.add(&added_list);
    added_group.set_visible(false);
    root.add(&added_group);

    let found_group = adw::PreferencesGroup::builder()
        .title("Found on this computer")
        .description("Tool servers other apps have already set up. Sharing adds them to the tools address; it never changes the other app.")
        .build();
    found_group.set_widget_name("agent-tools-found");
    let found_list = boxed("agent-tools-found-list");
    let found_note = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    found_note.set_widget_name("agent-tools-found-note");
    found_group.add(&found_list);
    let add_row = action_row("Add a tool…", "agent-tools-add-row");
    add_row
        .set_subtitle("From the tool registry, or paste a command, an address or a tool's JSON.");
    let add_button = button("Add a tool…", "agent-tools-add");
    add_row.add_suffix(&add_button);
    found_group.add(&add_row);
    found_group.add(&found_note);
    root.add(&found_group);

    let apps_group = adw::PreferencesGroup::builder()
        .title("Use from other apps")
        .description("Add this one tools address to an app. The app never sees a key.")
        .build();
    apps_group.set_widget_name("agent-tools-apps");
    let address = action_row("Tools address", "agent-tools-address");
    address.set_subtitle("http://127.0.0.1:13300/mcp");
    address.set_subtitle_selectable(true);
    let copy_address = copy_button("agent-tools-copy-address");
    address.add_suffix(&copy_address);

    apps_group.add(&address);
    let apps_list = boxed("agent-tools-app-list");
    let mut app_rows = Vec::new();
    for (app, title) in APPS {
        let row = action_row(title, &format!("agent-tools-app-{app}"));
        let choose = button("Choose tools…", &format!("agent-tools-choose-{app}"));
        let how = button("Connect…", &format!("agent-tools-how-{app}"));
        row.add_suffix(&choose);
        row.add_suffix(&how);
        apps_list.append(&row);
        app_rows.push(AppRow { app, row });
    }
    apps_group.add(&apps_list);
    root.add(&apps_group);

    let page = Rc::new(AiTools {
        root,
        backend,
        source,
        local_group,
        searxng,
        camofox,
        firecrawl,
        online_group,
        online,
        defaults_group,
        search_row,
        read_row,
        advanced,
        local_pages,
        added_group,
        added_list,
        found_group,
        found_list,
        add_button,
        found_note,
        address,
        address_text: RefCell::new(format!(
            "http://127.0.0.1:{}/mcp",
            gimbal_ai::protocol::PORT
        )),
        copy_address: copy_address.clone(),
        apps_group,
        apps_list,
        app_rows,
        connects: Arc::new(AtomicU32::new(0)),
        last_note: RefCell::default(),
        apps: RefCell::default(),
        local: RefCell::default(),
        state: RefCell::default(),
        lists: RefCell::default(),
        found: RefCell::default(),
        dialog: RefCell::default(),
        add_plan: RefCell::default(),
        drawing: Cell::new(false),
        search_ids: RefCell::default(),
        read_ids: RefCell::default(),
    });
    connect(&page);
    draw(&page);
    page
}

fn ai_on(page: &AiTools) -> bool {
    page.source.agents().enabled
}

fn apps_path(source: &Source) -> PathBuf {
    source.config_dir().join("apps.json")
}

fn load_apps(source: &Source) -> Apps {
    Apps::parse(std::fs::read_to_string(apps_path(source)).ok().as_deref()).unwrap_or_default()
}

fn save_apps(source: &Source, apps: &Apps) {
    let p = apps_path(source);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, apps.to_json());
}

fn recipe_available(source: &Source, id: &str) -> bool {
    match source {
        Source::System => source.index().recipes.contains_key(id),
        Source::Fake(dir) => {
            let p = dir.join("nixpkgs-apps.json");
            if p.exists() {
                source.index().recipes.contains_key(id)
            } else {
                // A test's stand-in Gimbal OS has both recipes unless it
                // says otherwise.
                true
            }
        }
    }
}

fn recipe_installed(source: &Source, id: &str) -> bool {
    load_apps(source).recipe(id).is_some()
}

/// A recipe's entry in `tools.json` after Install or Remove. Firecrawl's is
/// `firecrawl-local` with its gate's socket as the address (AI8c); online
/// Firecrawl's `firecrawl` entry is never touched by it.
fn mark_ready(t: &mut Tools, socket: &std::path::Path, id: &str, on: bool) {
    if id == FIRECRAWL_RECIPE {
        if on {
            t.ready.insert(
                tools::FIRECRAWL_LOCAL.to_string(),
                tools::Ready {
                    on: true,
                    key: false,
                    url: Some(format!("unix:{}", socket.display())),
                },
            );
        } else if firecrawl_is_gimbals(t) {
            t.ready.remove(tools::FIRECRAWL_LOCAL);
        }
    } else {
        t.ready.entry(id.to_string()).or_default().on = on;
    }
}

/// Whether `firecrawl-local` is Gimbal's own stack (its socket), not the
/// person's own Firecrawl at an address.
fn firecrawl_is_gimbals(cfg: &Tools) -> bool {
    cfg.ready
        .get(tools::FIRECRAWL_LOCAL)
        .and_then(|r| r.url.as_deref())
        .is_some_and(|u| u.starts_with("unix:"))
}

/// The person's own Firecrawl's address, when one is set.
fn own_firecrawl(cfg: &Tools) -> Option<String> {
    cfg.ready
        .get(tools::FIRECRAWL_LOCAL)
        .and_then(|r| r.url.clone())
        .filter(|u| !u.starts_with("unix:"))
}

/// Total memory, from the backend's `/proc/meminfo` (a stand-in in tests).
fn ram_total_mib(page: &AiTools) -> u64 {
    gimbal_ai::memory::ram_total_mib(&page.backend.root())
}

fn local_ready(cfg: &Tools, id: &str) -> bool {
    cfg.ready(id).on
}

fn search_candidates(cfg: &Tools) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if local_ready(cfg, "searxng") {
        out.push(("searxng".into(), "SearXNG (this computer)".into()));
    }
    for (id, title, _, _, _) in ONLINE {
        if cfg.ready(id).key {
            out.push((id.into(), format!("{title} (online)")));
        }
    }
    out
}

fn read_candidates(cfg: &Tools) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if cfg.firecrawl_local_ready() {
        let own = !firecrawl_is_gimbals(cfg);
        out.push((
            tools::FIRECRAWL_LOCAL.into(),
            if own {
                "Firecrawl (your own)".into()
            } else {
                "Firecrawl (this computer)".into()
            },
        ));
    }
    if local_ready(cfg, "camofox") {
        out.push(("camofox".into(), "Camofox (this computer)".into()));
    }
    if cfg.ready("firecrawl").key {
        out.push((
            "firecrawl".into(),
            "Firecrawl (online, uses credits)".into(),
        ));
    }
    for id in ["tavily", "exa"] {
        if cfg.ready(id).key {
            let title = ONLINE.iter().find(|o| o.0 == id).unwrap().1;
            out.push((id.into(), format!("{title} (online, uses credits)")));
        }
    }
    out
}

fn combo(
    row: &adw::ComboRow,
    entries: &[(String, String)],
    selected: Option<&str>,
    ids: &RefCell<Vec<String>>,
) {
    let labels: Vec<&str> = entries.iter().map(|(_, l)| l.as_str()).collect();
    let list = gtk::StringList::new(&labels);
    row.set_model(Some(&list));
    ids.replace(entries.iter().map(|(id, _)| id.clone()).collect());
    let at = selected
        .and_then(|s| ids.borrow().iter().position(|id| id == s))
        .unwrap_or(0);
    row.set_selected(at as u32);
}

fn local_pages_file(backend: &Backend) -> PathBuf {
    match &backend.fake {
        Some(d) => d.join("ai-tools.json"),
        None => PathBuf::from("/etc/gimbal/ai-tools.json"),
    }
}

fn read_local_pages(backend: &Backend) -> bool {
    std::fs::read_to_string(local_pages_file(backend))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("local_pages")?.as_bool())
        .unwrap_or(false)
}

/// The local tools' markers and units (decision 9): a marker exists while AI
/// is on and the recipe is installed, and nothing else. The director's own
/// marker follows "AI on and (a model or a tool)" in local_ai_director.
pub fn sync_units(backend: &Backend, ai_on: bool) {
    let dirs = backend.dirs();
    let source = match &backend.fake {
        Some(d) => Source::Fake(d.clone()),
        None => Source::System,
    };
    for (id, marker, unit) in [
        ("searxng", dirs.searxng_marker(), "gimbal-searxng.service"),
        ("camofox", dirs.camofox_marker(), "gimbal-camofox.service"),
        (
            FIRECRAWL_RECIPE,
            dirs.firecrawl_marker(),
            "gimbal-firecrawl.service",
        ),
    ] {
        let installed = recipe_installed(&source, id);
        let on = ai_on && installed;
        if on {
            if let Some(d) = marker.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if !marker.exists() {
                let _ = std::fs::write(&marker, "");
            }
        } else {
            let _ = std::fs::remove_file(&marker);
        }
        backend.systemctl(&[if on { "start" } else { "stop" }, unit]);
    }
}

/// Whether anything is set up that needs the director: a local tool, an
/// online key, or a shared server (decision 10).
pub fn any_tool_set_up(tools: &Tools) -> bool {
    !tools.shared.is_empty()
        || !tools.added.is_empty()
        || tools
            .ready
            .values()
            .any(|r| r.on || r.key || r.url.is_some())
}

pub fn configured_tools(backend: &Backend) -> Tools {
    Tools::load(&backend.dirs().tools())
}

fn note(page: &AiTools, text: &str) {
    page.last_note.replace(text.to_string());
    if let Some(apps) = page.apps.borrow().as_ref() {
        crate::apps_page::confirm(apps, text);
    }
}

fn present(page: &AiTools, d: &adw::AlertDialog) {
    match page.apps.borrow().as_ref() {
        Some(apps) => crate::apps_page::present(apps, d),
        None => d.present(Some(&page.root)),
    }
}

pub fn refresh(page: &Rc<AiTools>) {
    if !ai_on(page) {
        page.connects.store(0, Ordering::SeqCst);
        return;
    }
    sync_units(&page.backend, true);
    draw(page);
    let backend = page.backend.clone();
    let connects = page.connects.clone();
    let (tx, rx) =
        async_channel::unbounded::<(serde_json::Value, BTreeMap<String, serde_json::Value>)>();
    gio::spawn_blocking(move || {
        connects.fetch_add(1, Ordering::SeqCst);
        let mut state = serde_json::Value::Null;
        let mut lists = BTreeMap::new();
        if let Ok(mut c) = DirectorClient::connect(&backend.socket(), Some(Duration::from_secs(3)))
        {
            state = c
                .call_value("tools", serde_json::json!({}))
                .unwrap_or_default();
            for (app, _) in APPS {
                if let Ok(v) = c.call_value("tools.list", serde_json::json!({"app":app,"all":true}))
                {
                    lists.insert(app.to_string(), v);
                }
            }
        }
        let _ = tx.send_blocking((state, lists));
    });
    let p = page.clone();
    glib::spawn_future_local(async move {
        if let Ok((state, lists)) = rx.recv().await {
            p.state.replace(state);
            p.lists.replace(lists);
            draw(&p);
        }
    });
}

pub fn ai_switched(page: &Rc<AiTools>) {
    let on = ai_on(page);
    sync_units(&page.backend, on);
    if on {
        refresh(page);
    } else {
        page.state.replace(serde_json::Value::Null);
        page.lists.borrow_mut().clear();
    }
}

fn draw(page: &Rc<AiTools>) {
    page.drawing.set(true);
    let dirs = page.backend.dirs();
    let mut cfg = Tools::load(&dirs.tools());
    let apps = load_apps(&page.source);
    // A recipe installed from the Store is already set up: show it as such.
    let mut changed = false;
    for (id, _, _, _) in LOCAL {
        let installed = apps.recipe(id).is_some();
        let entry = cfg.ready.entry(id.to_string()).or_default();
        if installed && !entry.on {
            entry.on = true;
            changed = true;
        }
    }
    // AI8c: the Firecrawl recipe installed (here or in the Store) means
    // Gimbal's own stack; removed elsewhere, its entry goes.
    let firecrawl_installed = apps.recipe(FIRECRAWL_RECIPE).is_some();
    if firecrawl_installed != firecrawl_is_gimbals(&cfg) {
        mark_ready(
            &mut cfg,
            &dirs.firecrawl_socket(),
            FIRECRAWL_RECIPE,
            firecrawl_installed,
        );
        changed = true;
    }
    if changed {
        let _ = cfg.save(&dirs.tools());
    }
    let state = page.state.borrow().clone();
    let running = |id: &str| {
        state
            .get("tools")
            .and_then(|t| t.as_array())
            .and_then(|a| a.iter().find(|t| t["id"] == id))
            .and_then(|t| t.get("running"))
            .and_then(|r| r.as_bool())
    };
    for (id, title, _, address) in LOCAL {
        let row = if id == "searxng" {
            &page.searxng
        } else {
            &page.camofox
        };
        let available = recipe_available(&page.source, id);
        let installed = apps.recipe(id).is_some();
        row.row.set_visible(available);
        if !available {
            continue;
        }
        row.install.set_visible(!installed);
        row.test.set_visible(installed);
        row.remove.set_visible(installed);
        row.copy.set_visible(installed);
        let subtitle = if !installed {
            "Not installed".to_string()
        } else {
            match running(id) {
                Some(true) => format!("Installed · Running · {address}"),
                Some(false) => format!("Installed · Stopped · {address}"),
                None => format!("Installed · {address}"),
            }
        };
        row.row.set_subtitle(&subtitle);
        let _ = title;
    }
    draw_firecrawl(
        page,
        &cfg,
        firecrawl_installed,
        running(tools::FIRECRAWL_LOCAL),
    );
    for row in &page.online {
        let ready = cfg.ready(row.id);
        let subtitle = if ready.key {
            format!("Key saved · {}", row.env)
        } else {
            "No key saved".to_string()
        };
        row.row.set_subtitle(&subtitle);
        row.save.set_sensitive(true);
        row.test.set_sensitive(ready.key);
        row.remove.set_sensitive(ready.key);
        if !ready.key {
            row.entry.set_text("");
        }
    }
    let searches = search_candidates(&cfg);
    let reads = read_candidates(&cfg);
    page.defaults_group
        .set_visible(searches.len() >= 2 || reads.len() >= 2);
    page.search_row.set_visible(searches.len() >= 2);
    page.read_row.set_visible(reads.len() >= 2);
    let search_sel = cfg.default_search.clone().or_else(|| cfg.search_backend());
    let read_sel = cfg.default_read.clone().or_else(|| cfg.read_backend());
    combo(
        &page.search_row,
        &searches,
        search_sel.as_deref(),
        &page.search_ids,
    );
    combo(&page.read_row, &reads, read_sel.as_deref(), &page.read_ids);
    let address = state
        .get("address")
        .and_then(|a| a.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("http://127.0.0.1:{}/mcp", gimbal_ai::protocol::PORT));
    page.address.set_subtitle(&address);
    page.address_text.replace(address);
    page.local_pages.set_active(read_local_pages(&page.backend));
    // Found servers, directly from their apps' settings (the values that
    // would go to the keyring stay in this process).
    // Each app's share: how many tools and about how much room they take.
    for row in &page.app_rows {
        let subtitle = page
            .lists
            .borrow()
            .get(row.app)
            .map(|l| {
                let n = l
                    .get("count")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                let t = l
                    .get("about_tokens")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                let tools = if n == 1 {
                    "1 tool".to_string()
                } else {
                    format!("{n} tools")
                };
                format!("{tools} · about {t} tokens of descriptions")
            })
            .unwrap_or_else(|| "Local AI isn't running, so its tools can't be listed.".into());
        row.row.set_subtitle(&subtitle);
    }
    let found = tools::found(&dirs);
    page.found.replace(found.servers);
    draw_found(page, &cfg);
    draw_added(page, &cfg, &state);
    page.drawing.set(false);
}

/// AI8c's row: Gimbal's own at 32 GB and above (Install, Test, Remove), a
/// plain line below that, and the person's own Firecrawl at an address.
fn draw_firecrawl(page: &Rc<AiTools>, cfg: &Tools, installed: bool, running: Option<bool>) {
    let r = &page.firecrawl;
    let available = recipe_available(&page.source, FIRECRAWL_RECIPE);
    let big = ram_total_mib(page) >= FIRECRAWL_MIN_MIB;
    let own = own_firecrawl(cfg);
    r.row.set_visible(available || own.is_some());
    r.install.set_visible(available && big && !installed);
    r.own.set_visible(!installed && own.is_none());
    r.test.set_visible(installed || own.is_some());
    r.remove.set_visible(installed || own.is_some());
    let subtitle = if installed {
        let state = match running {
            Some(true) => "Running",
            Some(false) => "Stopped",
            None => "On this computer only",
        };
        format!("Installed · {state} · Uses about 2 GB of memory while AI is on.")
    } else if let Some(address) = &own {
        format!("Your own Firecrawl · {address}")
    } else if big {
        FIRECRAWL_TEXT.to_string()
    } else {
        FIRECRAWL_SMALL.to_string()
    };
    r.row.set_subtitle(&subtitle);
}

/// Install asks first: it sets up Docker too when it isn't, and replaces the
/// person's own Firecrawl when one is set.
fn ask_install_firecrawl(page: &Rc<AiTools>) {
    let cfg = Tools::load(&page.backend.dirs().tools());
    let docker = load_apps(&page.source).recipe("docker").is_some();
    let mut body = String::from(
        "Firecrawl reads pages into clean text for your AI tools, using Camoufox. It runs in Docker as you, on this computer only, and uses about 2 GB of memory while AI is on.",
    );
    if !docker {
        body.push_str("\n\nDocker will be set up too, and you'll be added to its group, which can act as an administrator.");
    }
    if let Some(address) = own_firecrawl(&cfg) {
        body.push_str(&format!("\n\nIt replaces your own Firecrawl at {address}."));
    }
    let d = adw::AlertDialog::builder()
        .heading("Install Firecrawl?")
        .body(body)
        .build();
    d.set_widget_name("agent-tools-firecrawl-local-install-dialog");
    d.add_response("cancel", "Cancel");
    d.add_response("install", "Install");
    d.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    let p = page.clone();
    d.connect_response(Some("install"), move |_, _| {
        // The own address's key isn't needed any more.
        let _ = clear_key(&p.backend, tools::FIRECRAWL_LOCAL, "FIRECRAWL_API_KEY");
        install(&p, FIRECRAWL_RECIPE, "Firecrawl");
        if p.source == Source::System && !in_docker_group() {
            note(
                &p,
                "Firecrawl is being installed. Sign out and back in once afterwards, so it can use Docker.",
            );
        }
    });
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

/// Whether this session's account is already in the docker group (a group
/// added by a rebuild takes effect at the next sign-in).
fn in_docker_group() -> bool {
    let gid = std::fs::read_to_string("/etc/group").ok().and_then(|t| {
        t.lines().find_map(|l| {
            let mut f = l.split(':');
            (f.next()? == "docker").then(|| f.nth(1)?.parse::<u32>().ok())?
        })
    });
    let Some(gid) = gid else { return false };
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("Groups:").map(str::to_string))
        })
        .is_some_and(|g| g.split_whitespace().any(|x| x.parse() == Ok(gid)))
}

/// Remove: Gimbal's own stops, its images and settings go (while Docker
/// still runs), then the recipe; the person's own is only forgotten.
fn ask_remove_firecrawl(page: &Rc<AiTools>) {
    let cfg = Tools::load(&page.backend.dirs().tools());
    let gimbals = load_apps(&page.source).recipe(FIRECRAWL_RECIPE).is_some();
    let (heading, body) = if gimbals {
        (
            "Remove Firecrawl?".to_string(),
            "Firecrawl stops, and its images and settings on this computer are deleted. Docker stays set up if you installed it yourself.".to_string(),
        )
    } else {
        (
            "Stop using your own Firecrawl?".to_string(),
            format!(
                "Gimbal forgets its address ({}) and its key. Your Firecrawl isn't changed.",
                own_firecrawl(&cfg).unwrap_or_default()
            ),
        )
    };
    let d = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    d.set_widget_name("agent-tools-firecrawl-local-remove-dialog");
    d.add_response("cancel", "Cancel");
    d.add_response("remove", "Remove");
    d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let p = page.clone();
    d.connect_response(Some("remove"), move |_, _| {
        if gimbals {
            remove_firecrawl(&p);
        } else {
            let _ = clear_key(&p.backend, tools::FIRECRAWL_LOCAL, "FIRECRAWL_API_KEY");
            let _ = Tools::update(&p.backend.dirs().tools(), |t| {
                t.ready.remove(tools::FIRECRAWL_LOCAL);
            });
            note(&p, "Gimbal no longer uses your own Firecrawl.");
            sync_director(&p);
            refresh(&p);
        }
    });
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

fn remove_firecrawl(page: &Rc<AiTools>) {
    let backend = page.backend.clone();
    let p = page.clone();
    note(page, "Stopping Firecrawl…");
    glib::spawn_future_local(async move {
        let b = backend.clone();
        let _ = gio::spawn_blocking(move || {
            let dirs = b.dirs();
            let _ = std::fs::remove_file(dirs.firecrawl_marker());
            // ExecStop takes the stack down.
            b.systemctl(&["stop", "gimbal-firecrawl.service"]);
            remove_firecrawl_images(&b);
            let _ = std::fs::remove_dir_all(dirs.firecrawl_dir());
        })
        .await;
        do_remove(&p, FIRECRAWL_RECIPE, "Firecrawl");
    });
}

/// Gimbal's Firecrawl images (all named `gimbal-firecrawl/…`), each only if
/// no container uses it: `docker rmi` refuses those. Tests write down what
/// would run in `ai-tools-docker`.
fn remove_firecrawl_images(backend: &Backend) {
    if let Some(d) = &backend.fake {
        use std::io::Write;
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(d.join("ai-tools-docker"))
            .and_then(|mut f| writeln!(f, "rmi gimbal-firecrawl/*"));
        return;
    }
    let listed = std::process::Command::new("docker")
        .args([
            "image",
            "ls",
            "--filter",
            "reference=gimbal-firecrawl/*",
            "--format",
            "{{.Repository}}:{{.Tag}}",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    let Ok(out) = listed else { return };
    for image in String::from_utf8_lossy(&out.stdout).lines() {
        if image.starts_with("gimbal-firecrawl/") {
            let _ = std::process::Command::new("docker")
                .args(["rmi", image])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

/// AI8c decision 8: the address (and key, if it needs one) of a Firecrawl
/// the person runs elsewhere. A home-network address is allowed: the person
/// typed it.
fn open_own_firecrawl(page: &Rc<AiTools>) {
    let d = adw::AlertDialog::builder()
        .heading("Use my own Firecrawl")
        .body("The address of a Firecrawl you run elsewhere, such as http://192.168.1.20:3002 on a home server. Gimbal's tools send it the pages they read.")
        .build();
    d.set_widget_name("agent-tools-firecrawl-own-dialog");
    let list = boxed("agent-tools-firecrawl-own-list");
    let address = adw::EntryRow::builder().title("Address").build();
    address.set_widget_name("agent-tools-firecrawl-own-address");
    let key = adw::PasswordEntryRow::builder()
        .title("Key (optional)")
        .build();
    key.set_widget_name("agent-tools-firecrawl-own-key");
    list.append(&address);
    list.append(&key);
    d.set_extra_child(Some(&list));
    d.add_response("cancel", "Cancel");
    d.add_response("save", "Save and test");
    d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    d.set_response_enabled("save", false);
    {
        let d = d.clone();
        address.connect_changed(move |e| {
            d.set_response_enabled("save", tools::clean_url(e.text().trim()).is_ok());
        });
    }
    let p = page.clone();
    d.connect_response(Some("save"), move |_, _| {
        let Ok(url) = tools::clean_url(address.text().trim()) else {
            note(&p, "That isn't a web address Gimbal can use.");
            return;
        };
        let url = url.trim_end_matches('/').to_string();
        let k = key.text().to_string();
        key.set_text("");
        let has_key = !k.trim().is_empty();
        if has_key
            && let Err(e) = store_key(
                &p.backend,
                tools::FIRECRAWL_LOCAL,
                "FIRECRAWL_API_KEY",
                "Gimbal AI tools: your own Firecrawl",
                k.trim(),
            )
        {
            note(&p, &e);
            return;
        }
        let _ = Tools::update(&p.backend.dirs().tools(), |t| {
            t.ready.insert(
                tools::FIRECRAWL_LOCAL.to_string(),
                tools::Ready {
                    on: true,
                    key: has_key,
                    url: Some(url.clone()),
                },
            );
        });
        sync_director(&p);
        refresh(&p);
        run_test(&p, tools::FIRECRAWL_LOCAL);
    });
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

fn draw_found(page: &Rc<AiTools>, cfg: &Tools) {
    page.found_list.remove_all();
    let servers = page.found.borrow().clone();
    let mut shown = 0;
    for s in &servers {
        let shared = cfg.shared_named(&s.id).is_some();
        let title = format!("{} · {}", s.title, app_label(&s.app));
        let row = action_row(&title, &format!("agent-tools-found-{}-{}", s.app, s.id));
        let mut subtitle = if let Some(url) = &s.url {
            url.clone()
        } else {
            std::iter::once(s.command.as_str())
                .chain(s.args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ")
        };
        if !s.env_keys.is_empty() || !s.header_keys.is_empty() {
            let keys: Vec<String> = s
                .env_keys
                .iter()
                .chain(s.header_keys.iter())
                .cloned()
                .collect();
            subtitle.push_str(&format!(" · Keyring: {}", keys.join(", ")));
        }
        row.set_subtitle(&subtitle);
        let b = if shared {
            button("Stop sharing", &format!("agent-tools-unshare-{}", s.id))
        } else {
            button(
                "Share with all apps",
                &format!("agent-tools-share-{}", s.id),
            )
        };
        let server = s.clone();
        let p = page.clone();
        b.connect_clicked(move |_| {
            if shared {
                unshare(&p, &server.id);
            } else {
                ask_share(&p, &server);
            }
        });
        row.add_suffix(&b);
        page.found_list.append(&row);
        shown += 1;
    }
    page.found_group
        .set_visible(shown > 0 || !page.found_note.text().is_empty());
}

fn app_label(app: &str) -> &str {
    match app {
        "claude-code" => "Claude Code",
        "opencode" => "OpenCode",
        "hermes" => "Hermes",
        _ => app,
    }
}

fn command_line(s: &tools::FoundServer) -> String {
    if let Some(url) = &s.url {
        return url.clone();
    }
    std::iter::once(s.command.as_str())
        .chain(s.args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

fn ask_share(page: &Rc<AiTools>, server: &tools::FoundServer) {
    let mut body = format!(
        "{} ({}) will run as:\n{}\n\nIt will be available to every app through the tools address.",
        server.title,
        app_label(&server.app),
        command_line(server)
    );
    let keys: Vec<String> = server
        .env_keys
        .iter()
        .chain(server.header_keys.iter())
        .cloned()
        .collect();
    if !keys.is_empty() {
        body.push_str(&format!(
            "\n\nThese values will be kept in the keyring: {}.",
            keys.join(", ")
        ));
    }
    let d = adw::AlertDialog::builder()
        .heading("Share this tool with all apps?")
        .body(&body)
        .build();
    d.set_widget_name("agent-tools-share-dialog");
    d.add_response("cancel", "Cancel");
    d.add_response("share", "Share");
    d.set_response_appearance("share", adw::ResponseAppearance::Suggested);
    let server = server.clone();
    let p = page.clone();
    d.connect_response(Some("share"), move |_, _| share(&p, &server));
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

fn key_file(backend: &Backend, tool: &str, name: &str) -> PathBuf {
    match &backend.fake {
        Some(d) => d.join("keyring").join(format!("{tool}-{name}")),
        None => PathBuf::new(),
    }
}

fn store_key(
    backend: &Backend,
    tool: &str,
    name: &str,
    label: &str,
    key: &str,
) -> Result<(), String> {
    match &backend.fake {
        Some(_) => {
            let p = key_file(backend, tool, name);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            std::fs::write(p, key).map_err(|e| e.to_string())
        }
        None => tools::key_store(tool, name, label, key),
    }
}

fn clear_key(backend: &Backend, tool: &str, name: &str) -> Result<(), String> {
    match &backend.fake {
        Some(_) => {
            let _ = std::fs::remove_file(key_file(backend, tool, name));
            Ok(())
        }
        None => tools::key_clear(tool, name),
    }
}

fn share(page: &Rc<AiTools>, server: &tools::FoundServer) {
    let backend = page.backend.clone();
    let server = server.clone();
    let p = page.clone();
    let job = move || -> Result<(), String> {
        for (name, value) in &server.secret_env {
            store_key(
                &backend,
                &server.id,
                name,
                &format!("Gimbal AI tool: {}", server.title),
                value,
            )?;
        }
        for (name, value) in &server.secret_headers {
            store_key(
                &backend,
                &server.id,
                name,
                &format!("Gimbal AI tool: {}", server.title),
                value,
            )?;
        }
        let dirs = backend.dirs();
        Tools::update(&dirs.tools(), |t| {
            t.shared.retain(|s| s.id != server.id);
            t.shared.push(Shared {
                id: server.id.clone(),
                title: server.title.clone(),
                from: server.app.clone(),
                command: server.command.clone(),
                args: server.args.clone(),
                env: server.env.clone(),
                env_keys: server.env_keys.clone(),
                url: server.url.clone(),
                headers: server.headers.clone(),
                header_keys: server.header_keys.clone(),
            });
        })
        .map_err(|e| e.to_string())?;
        Ok(())
    };
    if page.source == Source::System {
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(job).await;
            match r {
                Ok(Ok(())) => {
                    note(&p, "Shared with all apps.");
                    sync_director(&p);
                    refresh(&p);
                }
                _ => note(&p, "The tool couldn't be shared."),
            }
        });
    } else {
        match job() {
            Ok(()) => {
                note(page, "Shared with all apps.");
                sync_director(page);
                refresh(page);
            }
            Err(e) => note(page, &e),
        }
    }
}

fn unshare(page: &Rc<AiTools>, id: &str) {
    let backend = page.backend.clone();
    let id = id.to_string();
    let p = page.clone();
    let job = move || -> Result<(), String> {
        let dirs = backend.dirs();
        let mut keys = Vec::new();
        Tools::update(&dirs.tools(), |t| {
            if let Some(old) = t.shared.iter().find(|s| s.id == id) {
                keys = old
                    .env_keys
                    .iter()
                    .chain(old.header_keys.iter())
                    .cloned()
                    .collect();
            }
            t.shared.retain(|s| s.id != id);
        })
        .map_err(|e| e.to_string())?;
        for name in keys {
            let _ = clear_key(&backend, &id, &name);
        }
        Ok(())
    };
    if page.source == Source::System {
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(job).await;
            match r {
                Ok(Ok(())) => {
                    note(&p, "Stopped sharing.");
                    sync_director(&p);
                    refresh(&p);
                }
                _ => note(&p, "The tool couldn't be removed."),
            }
        });
    } else {
        let _ = job();
        note(page, "Stopped sharing.");
        sync_director(page);
        refresh(page);
    }
}

/// The director follows "AI on and (a model or a tool)".
fn sync_director(page: &AiTools) {
    if let Some(local) = page.local.borrow().as_ref() {
        crate::local_ai_director::sync(local);
    }
}

fn save_online(page: &Rc<AiTools>, id: &'static str, env_name: &'static str, label: &str) {
    let row = page.online.iter().find(|r| r.id == id).unwrap();
    let key = row.entry.text().trim().to_string();
    if key.is_empty() {
        return;
    }
    row.entry.set_text("");
    let backend = page.backend.clone();
    let p = page.clone();
    let label = label.to_string();
    let job = move || -> Result<(), String> {
        store_key(&backend, id, env_name, &label, &key)?;
        let dirs = backend.dirs();
        Tools::update(&dirs.tools(), |t| {
            let r = t.ready.entry(id.to_string()).or_default();
            r.key = true;
        })
        .map_err(|e| e.to_string())?;
        Ok(())
    };
    if page.source == Source::System {
        glib::spawn_future_local(async move {
            match gio::spawn_blocking(job).await {
                Ok(Ok(())) => {
                    note(&p, "Key saved in the keyring.");
                    sync_director(&p);
                    refresh(&p);
                }
                _ => note(&p, "The key couldn't be saved in the keyring."),
            }
        });
    } else {
        match job() {
            Ok(()) => {
                note(page, "Key saved in the keyring.");
                sync_director(page);
                refresh(page);
            }
            Err(e) => note(page, &e),
        }
    }
}

fn remove_online(page: &Rc<AiTools>, id: &'static str, env_name: &'static str) {
    let backend = page.backend.clone();
    let p = page.clone();
    let job = move || -> Result<(), String> {
        clear_key(&backend, id, env_name)?;
        let dirs = backend.dirs();
        Tools::update(&dirs.tools(), |t| {
            let r = t.ready.entry(id.to_string()).or_default();
            r.key = false;
        })
        .map_err(|e| e.to_string())?;
        Ok(())
    };
    if page.source == Source::System {
        glib::spawn_future_local(async move {
            match gio::spawn_blocking(job).await {
                Ok(Ok(())) => {
                    note(&p, "Key removed.");
                    sync_director(&p);
                    refresh(&p);
                }
                _ => note(&p, "The key couldn't be removed."),
            }
        });
    } else {
        let _ = job();
        note(page, "Key removed.");
        sync_director(page);
        refresh(page);
    }
}

fn install(page: &Rc<AiTools>, id: &'static str, title: &'static str) {
    let backend = page.backend.clone();
    let p = page.clone();
    if page.source == Source::System {
        // The Store's own progress dialog, as Maya's setup has (F12).
        if let Some(apps) = page.apps.borrow().clone() {
            let p = page.clone();
            let job = crate::apps_page::Job::Recipe {
                id: id.to_string(),
                name: title.to_string(),
                instead_of: String::new(),
                channel: Channel::Stable,
            };
            crate::apps_page::run_then(
                &apps,
                job,
                Some(Box::new(move |_, ok| {
                    if ok {
                        let socket = p.backend.dirs().firecrawl_socket();
                        let _ = Tools::update(&p.backend.dirs().tools(), |t| {
                            mark_ready(t, &socket, id, true);
                        });
                        note(&p, &format!("{title} is installed."));
                        sync_units(&p.backend, true);
                        sync_director(&p);
                        refresh(&p);
                    }
                })),
            );
            return;
        }
        glib::spawn_future_local(async move {
            note(&p, &format!("Installing {title}…"));
            match Client::system().await {
                Ok(client) => match client.install_recipe(id, "", Channel::Stable, |_| {}).await {
                    Ok(done) if done.ok => {
                        let socket = p.backend.dirs().firecrawl_socket();
                        let _ = Tools::update(&p.backend.dirs().tools(), |t| {
                            mark_ready(t, &socket, id, true);
                        });
                        note(&p, &format!("{title} is installed."));
                        sync_units(&p.backend, true);
                        sync_director(&p);
                        refresh(&p);
                    }
                    Ok(done) => note(&p, &done.message),
                    Err(e) => note(&p, &e),
                },
                Err(e) => note(&p, &e),
            }
        });
    } else {
        let mut apps = load_apps(&page.source);
        let user = glib::user_name().to_string_lossy().to_string();
        apps.add_recipe_user(id, title, &user, "");
        save_apps(&page.source, &apps);
        let socket = backend.dirs().firecrawl_socket();
        let _ = Tools::update(&backend.dirs().tools(), |t| {
            mark_ready(t, &socket, id, true);
        });
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(
                page.backend
                    .fake
                    .as_ref()
                    .unwrap()
                    .join("ai-tools-installs"),
            )
            .and_then(|mut f| {
                use std::io::Write;
                writeln!(f, "install-recipe {id}")
            });
        note(page, &format!("{title} is installed."));
        sync_units(&backend, true);
        sync_director(page);
        refresh(page);
    }
}

fn remove_recipe(page: &Rc<AiTools>, id: &'static str, title: &'static str) {
    let d = adw::AlertDialog::builder()
        .heading(format!("Remove {title}?"))
        .body("Its settings stay on this computer. You can install it again later.")
        .build();
    d.set_widget_name("agent-tools-remove-dialog");
    d.add_response("cancel", "Cancel");
    d.add_response("remove", "Remove");
    d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let p = page.clone();
    d.connect_response(Some("remove"), move |_, _| do_remove(&p, id, title));
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

fn do_remove(page: &Rc<AiTools>, id: &'static str, title: &'static str) {
    let backend = page.backend.clone();
    let p = page.clone();
    if page.source == Source::System {
        if let Some(apps) = page.apps.borrow().clone() {
            let p = page.clone();
            crate::apps_page::run_then(
                &apps,
                crate::apps_page::Job::Remove(id.to_string()),
                Some(Box::new(move |_, ok| {
                    if ok {
                        let socket = p.backend.dirs().firecrawl_socket();
                        let _ = Tools::update(&p.backend.dirs().tools(), |t| {
                            mark_ready(t, &socket, id, false);
                        });
                        note(&p, &format!("{title} is removed."));
                        sync_units(&p.backend, ai_on(&p));
                        sync_director(&p);
                        refresh(&p);
                    }
                })),
            );
            return;
        }
        glib::spawn_future_local(async move {
            match Client::system().await {
                Ok(client) => match client.remove(id, |_| {}).await {
                    Ok(done) if done.ok => {
                        let socket = p.backend.dirs().firecrawl_socket();
                        let _ = Tools::update(&p.backend.dirs().tools(), |t| {
                            mark_ready(t, &socket, id, false);
                        });
                        note(&p, &format!("{title} is removed."));
                        sync_units(&p.backend, ai_on(&p));
                        sync_director(&p);
                        refresh(&p);
                    }
                    Ok(done) => note(&p, &done.message),
                    Err(e) => note(&p, &e),
                },
                Err(e) => note(&p, &e),
            }
        });
    } else {
        let mut apps = load_apps(&page.source);
        let user = glib::user_name().to_string_lossy().to_string();
        apps.remove_recipe_user(id, &user);
        save_apps(&page.source, &apps);
        let socket = backend.dirs().firecrawl_socket();
        let _ = Tools::update(&backend.dirs().tools(), |t| {
            mark_ready(t, &socket, id, false);
        });
        note(page, &format!("{title} is removed."));
        sync_units(&backend, ai_on(page));
        sync_director(page);
        refresh(page);
    }
}

fn set_default(page: &Rc<AiTools>, search: bool, id: String) {
    let dirs = page.backend.dirs();
    let _ = Tools::update(&dirs.tools(), |t| {
        if search {
            t.default_search = Some(id);
        } else {
            t.default_read = Some(id);
        }
    });
}

fn set_local_pages(page: &Rc<AiTools>, on: bool) {
    let backend = page.backend.clone();
    let p = page.clone();
    if page.source == Source::System {
        glib::spawn_future_local(async move {
            let result = match Client::system().await {
                Ok(client) => client.set_ai_local_pages(on, |_| {}).await,
                Err(e) => Err(e),
            };
            match result {
                Ok(done) if done.ok => {
                    note(&p, &done.message);
                    draw(&p);
                }
                Ok(done) => {
                    note(&p, &done.message);
                    p.drawing.set(true);
                    p.local_pages.set_active(!on);
                    p.drawing.set(false);
                }
                Err(e) => {
                    note(&p, &e);
                    p.drawing.set(true);
                    p.local_pages.set_active(!on);
                    p.drawing.set(false);
                }
            }
        });
    } else {
        let path = local_pages_file(&backend);
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(
            &path,
            format!(
                "{{\"local_pages\": {}}}\n",
                if on { "true" } else { "false" }
            ),
        );
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(backend.fake.as_ref().unwrap().join("ai-tools-local-pages"))
            .and_then(|mut f| {
                use std::io::Write;
                writeln!(f, "{on}")
            });
        draw(page);
    }
}

fn run_test(page: &Rc<AiTools>, id: &str) {
    if page.source != Source::System {
        let line = format!("tools.test {id}\n");
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(page.backend.fake.as_ref().unwrap().join("ai-tools-tests"))
            .and_then(|mut f| {
                use std::io::Write;
                f.write_all(line.as_bytes())
            });
        note(page, "Test finished.");
        return;
    }
    let backend = page.backend.clone();
    let id = id.to_string();
    let p = page.clone();
    note(page, "Testing…");
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            let mut c = DirectorClient::connect(&backend.socket(), Some(Duration::from_secs(120)))?;
            c.call_value("tools.test", serde_json::json!({"id":id}))
        })
        .await;
        match result {
            Ok(Ok(v)) => note(
                &p,
                v.get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("Test finished."),
            ),
            Ok(Err(e)) => note(&p, &e.message),
            Err(_) => note(&p, "The test stopped unexpectedly."),
        }
    });
}

fn how_text(app: &str, port: u16) -> (String, String) {
    let (path, entry) = match app {
        "opencode" => (
            "~/.config/opencode/opencode.json",
            format!(
                "{{\n  \"mcp\": {{\n    \"gimbal\": {{\n      \"type\": \"remote\",\n      \"url\": \"http://127.0.0.1:{port}/mcp/opencode\"\n    }}\n  }}\n}}"
            ),
        ),
        "claude-code" => (
            "~/.claude.json",
            format!(
                "{{\n  \"mcpServers\": {{\n    \"gimbal\": {{\n      \"type\": \"http\",\n      \"url\": \"http://127.0.0.1:{port}/mcp/claude-code\"\n    }}\n  }}\n}}"
            ),
        ),
        "hermes" => (
            "~/.hermes/config.yaml",
            format!("mcp_servers:\n  gimbal:\n    url: http://127.0.0.1:{port}/mcp/hermes\n"),
        ),
        _ => (
            "the app's MCP settings",
            format!("http://127.0.0.1:{port}/mcp"),
        ),
    };
    (path.to_string(), entry)
}

fn show_how(page: &Rc<AiTools>, app: &'static str, title: &str) {
    let (path, entry) = how_text(app, page.backend.dirs_socket_port());
    let d = adw::AlertDialog::builder()
        .heading(format!("Connect {title}"))
        .body(format!(
            "Add this MCP entry to {path}. Its address is only for this computer."
        ))
        .build();
    d.set_widget_name("agent-tools-how-dialog");
    let text = gtk::Label::builder()
        .label(&entry)
        .selectable(true)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["monospace"])
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .child(&text)
        .min_content_height(120)
        .max_content_height(260)
        .build();
    d.set_extra_child(Some(&scroll));
    d.add_response("close", "Close");
    d.add_response("copy", "Copy");
    d.set_response_appearance("copy", adw::ResponseAppearance::Suggested);
    let copy_text = entry.clone();
    d.connect_response(Some("copy"), move |_, _| {
        if let Some(display) = gtk::gdk::Display::default() {
            display.clipboard().set_text(&copy_text);
        }
    });
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

pub fn show_choices(page: &Rc<AiTools>, app: &'static str, title: &str) {
    let Some(list) = page.lists.borrow().get(app).cloned() else {
        note(
            page,
            "The director isn't running, so there are no tools to choose.",
        );
        return;
    };
    let tools = list
        .get("tools")
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default();
    let d = adw::AlertDialog::builder()
        .heading(format!("{title}: choose tools"))
        .body("Every tool is on unless you switch it off here.")
        .build();
    d.set_widget_name("agent-tools-choose-dialog");
    let list_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for t in tools {
        let name = t.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let title = t.get("title").and_then(|n| n.as_str()).unwrap_or(name);
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(name)
            .subtitle_lines(0)
            .build();
        let sw = gtk::Switch::builder()
            .active(t.get("enabled").and_then(|e| e.as_bool()).unwrap_or(true))
            .valign(gtk::Align::Center)
            .build();
        sw.set_widget_name(&format!("agent-tools-switch-{app}-{name}"));
        row.add_suffix(&sw);
        row.set_activatable_widget(Some(&sw));
        let dirs = page.backend.dirs();
        let app = app.to_string();
        let name = name.to_string();
        sw.connect_active_notify(move |s| {
            let on = s.is_active();
            let name = name.clone();
            let _ = Tools::update(&dirs.tools(), |cfg| cfg.set_tool(&app, &name, on));
        });
        list_box.append(&row);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list_box)
        .min_content_height(200)
        .max_content_height(420)
        .build();
    d.set_extra_child(Some(&scroll));
    d.add_response("done", "Done");
    d.set_response_appearance("done", adw::ResponseAppearance::Suggested);
    let p = page.clone();
    d.connect_response(Some("done"), move |_, _| refresh(&p));
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

fn connect(page: &Rc<AiTools>) {
    {
        let p = page.clone();
        page.add_button.connect_clicked(move |_| open_add(&p));
    }
    {
        let p = page.clone();
        page.firecrawl
            .install
            .connect_clicked(move |_| ask_install_firecrawl(&p));
        let p = page.clone();
        page.firecrawl
            .own
            .connect_clicked(move |_| open_own_firecrawl(&p));
        let p = page.clone();
        page.firecrawl
            .test
            .connect_clicked(move |_| run_test(&p, tools::FIRECRAWL_LOCAL));
        let p = page.clone();
        page.firecrawl
            .remove
            .connect_clicked(move |_| ask_remove_firecrawl(&p));
    }
    {
        let p = page.clone();
        page.searxng
            .install
            .connect_clicked(move |_| install(&p, "searxng", "SearXNG"));
    }
    {
        let p = page.clone();
        page.camofox
            .install
            .connect_clicked(move |_| install(&p, "camofox", "Camofox"));
    }
    {
        let p = page.clone();
        page.searxng
            .remove
            .connect_clicked(move |_| remove_recipe(&p, "searxng", "SearXNG"));
    }
    {
        let p = page.clone();
        page.camofox
            .remove
            .connect_clicked(move |_| remove_recipe(&p, "camofox", "Camofox"));
    }
    for (id, address) in [(LOCAL[0].0, LOCAL[0].3), (LOCAL[1].0, LOCAL[1].3)] {
        let row = if id == "searxng" {
            &page.searxng
        } else {
            &page.camofox
        };
        {
            let p = page.clone();
            let address = address.to_string();
            row.copy.connect_clicked(move |b| {
                b.clipboard().set_text(&address);
                note(&p, "Address copied.");
            });
        }
        {
            let p = page.clone();
            let id = id.to_string();
            row.test.connect_clicked(move |_| run_test(&p, &id));
        }
    }
    for row in &page.online {
        let p = page.clone();
        let (id, env, title) = (
            row.id,
            row.env,
            ONLINE.iter().find(|o| o.0 == row.id).unwrap().1,
        );
        {
            let p = p.clone();
            row.save
                .connect_clicked(move |_| save_online(&p, id, env, title));
        }
        {
            let p = p.clone();
            row.test.connect_clicked(move |_| run_test(&p, id));
        }
        {
            let p = p.clone();
            row.remove
                .connect_clicked(move |_| remove_online(&p, id, env));
        }
    }
    {
        let p = page.clone();
        page.copy_address.connect_clicked(move |b| {
            b.clipboard().set_text(&p.address_text.borrow());
        });
    }
    {
        let p = page.clone();
        page.search_row.connect_selected_notify(move |r| {
            if p.drawing.get() {
                return;
            }
            if let Some(id) = p.search_ids.borrow().get(r.selected() as usize).cloned() {
                set_default(&p, true, id);
            }
        });
    }
    {
        let p = page.clone();
        page.read_row.connect_selected_notify(move |r| {
            if p.drawing.get() {
                return;
            }
            if let Some(id) = p.read_ids.borrow().get(r.selected() as usize).cloned() {
                set_default(&p, false, id);
            }
        });
    }
    {
        let p = page.clone();
        page.local_pages.connect_active_notify(move |s| {
            if p.drawing.get() {
                return;
            }
            let on = s.is_active();
            p.drawing.set(true);
            s.set_active(!on);
            p.drawing.set(false);
            set_local_pages(&p, on);
        });
    }
    for row in &page.app_rows {
        let p = page.clone();
        let app = row.app;
        let title = APPS.iter().find(|a| a.0 == app).unwrap().1;
        // The row's buttons, by name.
        let find = |name: &str| {
            fn walk(w: &gtk::Widget, name: &str) -> Option<gtk::Button> {
                if w.widget_name() == name {
                    return w.clone().downcast::<gtk::Button>().ok();
                }
                let mut c = w.first_child();
                while let Some(x) = c {
                    if let Some(b) = walk(&x, name) {
                        return Some(b);
                    }
                    c = x.next_sibling();
                }
                None
            }
            walk(row.row.upcast_ref(), name)
        };
        if let Some(b) = find(&format!("agent-tools-how-{app}")) {
            let p = p.clone();
            b.connect_clicked(move |_| {
                if app == "other" {
                    show_how(&p, app, title);
                    return;
                }
                if let Some(local) = p.local.borrow().clone() {
                    crate::other_devices::open_connect(&local, app);
                } else {
                    show_how(&p, app, title);
                }
            });
        }
        if let Some(b) = find(&format!("agent-tools-choose-{app}")) {
            let p = p.clone();
            b.connect_clicked(move |_| show_choices(&p, app, title));
        }
    }
}

// --------------------------------------------------------- AI8b added tools

fn how_row_label(kind: &str) -> &'static str {
    match kind {
        "url" => "Online",
        "oci" => "In Docker",
        _ => "On this computer",
    }
}

fn sandbox_label(added: &Added, sandboxed: bool) -> String {
    match added.kind.as_str() {
        "url" => format!("Online, at {}", added.url.clone().unwrap_or_default()),
        "oci" => "In Docker".into(),
        _ if sandboxed => "In the sandbox".into(),
        _ => "Without the sandbox".into(),
    }
}

fn draw_added(page: &Rc<AiTools>, cfg: &Tools, state: &serde_json::Value) {
    page.added_list.remove_all();
    let rows_state = state
        .get("tools")
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default();
    for added in &cfg.added {
        let row_state = rows_state
            .iter()
            .find(|r| r["id"] == added.id.as_str())
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let sandboxed = row_state
            .get("sandboxed")
            .and_then(|b| b.as_bool())
            .unwrap_or(added.kind != "url");
        let title = added.title.clone();
        let row = action_row(&title, &format!("agent-tools-added-{}", added.id));
        let mut parts = vec![
            format!("Version {}", added.version),
            how_row_label(&added.kind).to_string(),
        ];
        if added.kind != "url" && added.kind != "oci" {
            parts.push(sandbox_label(added, sandboxed));
        }
        if let Some(err) = row_state.get("error").and_then(|e| e.as_str())
            && !err.is_empty()
        {
            parts.push(err.to_string());
        }
        row.set_subtitle(&parts.join(" · "));
        if added.kind != "url" && added.kind != "oci" && !sandboxed {
            let label = gtk::Label::builder()
                .label("Without the sandbox")
                .css_classes(["warning"])
                .build();
            label.set_widget_name(&format!("agent-tools-added-sandbox-{}", added.id));
            row.add_prefix(&label);
        }
        let test = button("Test", &format!("agent-tools-added-test-{}", added.id));
        let settings = button(
            "Settings and access…",
            &format!("agent-tools-added-settings-{}", added.id),
        );
        let check = button(
            "Check for a newer version",
            &format!("agent-tools-added-check-{}", added.id),
        );
        let remove = button("Remove", &format!("agent-tools-added-remove-{}", added.id));
        remove.add_css_class("destructive-action");
        for b in [&test, &settings, &check, &remove] {
            row.add_suffix(b);
        }
        {
            let p = page.clone();
            let id = added.id.clone();
            test.connect_clicked(move |_| run_test(&p, &id));
        }
        {
            let p = page.clone();
            let added = added.clone();
            let row_state = row_state.clone();
            settings.connect_clicked(move |_| open_settings(&p, &added, &row_state));
        }
        {
            let p = page.clone();
            let added = added.clone();
            check.connect_clicked(move |_| check_update(&p, &added));
        }
        {
            let p = page.clone();
            let added = added.clone();
            remove.connect_clicked(move |_| ask_remove_added(&p, &added));
        }
        page.added_list.append(&row);
    }
    page.added_group.set_visible(!cfg.added.is_empty());
}

fn background_call<F>(backend: Backend, method: String, params: serde_json::Value, then: F)
where
    F: FnOnce(Result<serde_json::Value, gimbal_ai::client::Failed>) + 'static,
{
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || {
            let mut c = DirectorClient::connect(&backend.socket(), Some(Duration::from_secs(120)))?;
            c.call_value(&method, params)
        })
        .await;
        match r {
            Ok(Ok(v)) => then(Ok(v)),
            Ok(Err(e)) => then(Err(e)),
            Err(_) => then(Err(gimbal_ai::client::Failed {
                message: "The director stopped unexpectedly.".into(),
                code: Some("connect".into()),
                data: None,
            })),
        }
    });
}

fn watch_tool_events(
    backend: Backend,
    prefix: &'static str,
    id: String,
    mut on_event: impl FnMut(&serde_json::Value) + 'static,
) {
    let (tx, rx) = async_channel::unbounded::<serde_json::Value>();
    let sock = backend.socket();
    std::thread::spawn(move || {
        if let Ok(c) = DirectorClient::connect(&sock, None) {
            let _ = c.events(|v| {
                let ev = v.get("event").and_then(|e| e.as_str()).unwrap_or("");
                let same_id = v.get("id").and_then(|x| x.as_str()) == Some(id.as_str());
                if ev.starts_with(prefix) && same_id {
                    let stop = ev.ends_with(".done") || ev.ends_with(".failed");
                    let _ = tx.send_blocking(v);
                    !stop
                } else {
                    true
                }
            });
        }
    });
    glib::spawn_future_local(async move {
        while let Ok(v) = rx.recv().await {
            on_event(&v);
        }
    });
}

#[derive(Clone)]
enum TextWidget {
    Entry(adw::EntryRow),
    Secret(adw::PasswordEntryRow),
}

fn connect_text_changed(w: &TextWidget, f: impl Fn(String) + 'static) {
    match w {
        TextWidget::Entry(e) => {
            let f = f;
            e.connect_changed(move |e| f(e.text().to_string()));
        }
        TextWidget::Secret(e) => {
            let f = f;
            e.connect_changed(move |e| f(e.text().to_string()));
        }
    }
}

impl TextWidget {
    fn text(&self) -> String {
        match self {
            TextWidget::Entry(e) => e.text().to_string(),
            TextWidget::Secret(e) => e.text().to_string(),
        }
    }
    fn set_text(&self, s: &str) {
        match self {
            TextWidget::Entry(e) => e.set_text(s),
            TextWidget::Secret(e) => e.set_text(s),
        }
    }
}

struct PlanForm {
    plan: ToolPlan,
    entries: BTreeMap<String, TextWidget>,
    keep: BTreeMap<String, gtk::CheckButton>,
    grants: Rc<RefCell<Grants>>,
    existing_secrets: BTreeSet<String>,
}

#[derive(Clone)]
struct GrantWidgets {
    list: gtk::ListBox,
    grants: Rc<RefCell<Grants>>,
}

fn refresh_grants_section(g: &GrantWidgets) {
    g.list.remove_all();
    let folders = g.grants.borrow().folders.clone();
    for (i, f) in folders.iter().enumerate() {
        let row = action_row(
            &if f.write {
                format!("Can read and change {}", f.path)
            } else {
                format!("Can read {}", f.path)
            },
            &format!("agent-tools-grant-folder-{i}"),
        );
        row.set_subtitle("Files in this folder, including any passwords saved in them, can be read by this tool.");
        let sw = gtk::Switch::builder()
            .active(true)
            .valign(gtk::Align::Center)
            .build();
        sw.set_widget_name(&format!("agent-tools-folder-on-{i}"));
        {
            let grants = g.grants.clone();
            let list = g.list.clone();
            let path = f.path.clone();
            sw.connect_active_notify(move |s| {
                if !s.is_active() {
                    grants.borrow_mut().folders.retain(|f| f.path != path);
                    let _ = &list;
                }
            });
        }
        row.add_suffix(&sw);
        let change = gtk::Switch::builder()
            .active(f.write)
            .valign(gtk::Align::Center)
            .build();
        change.set_widget_name(&format!("agent-tools-folder-write-{i}"));
        change.set_tooltip_text(Some("Can change files in this folder"));
        {
            let grants = g.grants.clone();
            let path = f.path.clone();
            change.connect_active_notify(move |s| {
                let mut b = grants.borrow_mut();
                if let Some(x) = b.folders.iter_mut().find(|x| x.path == path) {
                    x.write = s.is_active();
                }
            });
        }
        row.add_suffix(&change);
        g.list.append(&row);
    }
    let _ = (0..folders.len()).last();
}

fn show_grant_refused(parent: Option<&gtk::Window>) {
    let d = adw::AlertDialog::builder()
        .heading("Gimbal can't give a tool this folder")
        .body(tools::GRANT_REFUSED_MESSAGE)
        .build();
    d.set_widget_name("agent-tools-grant-refused");
    d.add_response("close", "Close");
    d.present(parent);
}

fn folder_refused(path: &str) -> bool {
    tools::grant_refused(path, &glib::user_runtime_dir())
}

fn build_grants_section(
    box_: &gtk::Box,
    grants: Rc<RefCell<Grants>>,
    parent: Option<gtk::Window>,
) -> GrantWidgets {
    let heading = gtk::Label::builder()
        .label("Its own folder and the internet")
        .xalign(0.0)
        .wrap(true)
        .build();
    heading.set_widget_name("agent-tools-grant-own");
    box_.append(&heading);
    let list = boxed("agent-tools-grant-list");
    box_.append(&list);
    let gw = GrantWidgets {
        list: list.clone(),
        grants: grants.clone(),
    };
    refresh_grants_section(&gw);
    let give = gtk::Button::with_label("Give it access to a folder…");
    give.set_widget_name("agent-tools-add-give-folder");
    give.set_halign(gtk::Align::Start);
    {
        let grants = grants.clone();
        let gw2 = gw.clone();
        let parent = parent.clone();
        give.connect_clicked(move |_| {
            let fd = gtk::FileDialog::builder()
                .title("Folder the tool can read")
                .build();
            let grants = grants.clone();
            let gw3 = gw2.clone();
            let parent_refuse = parent.clone();
            fd.select_folder(parent.as_ref(), gio::Cancellable::NONE, move |r| {
                if let Ok(file) = r
                    && let Some(path) = file.path()
                {
                    let s = path.display().to_string();
                    if folder_refused(&s) {
                        show_grant_refused(parent_refuse.as_ref());
                        return;
                    }
                    let mut b = grants.borrow_mut();
                    if !b.folders.iter().any(|f| f.path == s) {
                        b.folders.push(GrantedFolder {
                            path: s,
                            write: false,
                        });
                    }
                    drop(b);
                    refresh_grants_section(&gw3);
                }
            });
        });
    }
    box_.append(&give);
    let desktop = gtk::Switch::builder().valign(gtk::Align::Center).build();
    desktop.set_active(grants.borrow().desktop);
    desktop.set_widget_name("agent-tools-add-grant-desktop");
    let desk_row = action_row("Can open windows", "agent-tools-grant-desktop-row");
    desk_row.set_subtitle("The desktop's Wayland socket only.");
    desk_row.add_suffix(&desktop);
    {
        let grants = grants.clone();
        desktop.connect_active_notify(move |s| grants.borrow_mut().desktop = s.is_active());
    }
    box_.append(&desk_row);
    let local = gtk::Switch::builder().valign(gtk::Align::Center).build();
    local.set_active(grants.borrow().local_network);
    local.set_widget_name("agent-tools-add-grant-local");
    let local_row = action_row(
        "Can reach programs on this computer and your home network",
        "agent-tools-grant-local-row",
    );
    local_row.set_subtitle("Off by default. Turn it on only for a tool that talks to a local app.");
    local_row.add_suffix(&local);
    {
        let grants = grants.clone();
        local.connect_active_notify(move |s| grants.borrow_mut().local_network = s.is_active());
    }
    box_.append(&local_row);
    // The switches returned in PlanForm are found by name in tests; keep a
    // pair of invisible anchors here for the caller to clone the real ones.
    gw
}

fn open_add(page: &Rc<AiTools>) {
    let d = adw::AlertDialog::builder()
        .heading("Add a tool…")
        .body("Find a tool in the registry, or paste what its instructions give you.")
        .build();
    d.set_widget_name("agent-tools-add-dialog");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_widget_name("agent-tools-add-content");
    // Search.
    let search_title = gtk::Label::builder()
        .label("Search the registry")
        .xalign(0.0)
        .css_classes(["heading"])
        .build();
    content.append(&search_title);
    let search_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let search = gtk::Entry::builder()
        .placeholder_text("Search tools…")
        .hexpand(true)
        .build();
    search.set_widget_name("agent-tools-add-search");
    let search_go = gtk::Button::with_label("Search");
    search_go.set_widget_name("agent-tools-add-search-go");
    search_box.append(&search);
    search_box.append(&search_go);
    content.append(&search_box);
    let results = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    results.set_widget_name("agent-tools-add-results");
    content.append(&results);
    let more = gtk::Button::with_label("More");
    more.set_widget_name("agent-tools-add-more");
    more.set_halign(gtk::Align::Start);
    more.set_visible(false);
    content.append(&more);
    // Paste.
    let paste_title = gtk::Label::builder()
        .label("Or paste it")
        .xalign(0.0)
        .css_classes(["heading"])
        .margin_top(8)
        .build();
    content.append(&paste_title);
    let paste = gtk::Entry::builder()
        .placeholder_text("A command, an address, or the JSON from the tool's instructions — tools apps call MCP servers.")
        .build();
    paste.set_widget_name("agent-tools-add-paste");
    content.append(&paste);
    let cont = gtk::Button::with_label("Continue");
    cont.set_widget_name("agent-tools-add-continue");
    cont.set_halign(gtk::Align::Start);
    content.append(&cont);
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    status.set_widget_name("agent-tools-add-status");
    content.append(&status);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&content)
        .min_content_height(360)
        .max_content_height(520)
        .build();
    d.set_extra_child(Some(&scroll));
    d.add_response("close", "Close");
    d.set_response_appearance("close", adw::ResponseAppearance::Default);

    // Search results state.
    let query_state = Rc::new(RefCell::new(String::new()));
    let cursor_state = Rc::new(RefCell::new(Option::<String>::None));
    let results_ref = results.clone();
    let status_ref = status.clone();
    let more_ref = more.clone();
    let p_for_rows = page.clone();
    let fill_results = {
        let results = results_ref.clone();
        let status = status_ref.clone();
        let _ = &more_ref;
        let page = p_for_rows.clone();
        move |entries: &[serde_json::Value], append: bool| {
            if !append {
                results.remove_all();
            }
            for (i, e) in entries.iter().enumerate() {
                let idx = if append {
                    results.observe_children().n_items() as usize + i
                } else {
                    i
                };
                let title = e.get("title").and_then(|x| x.as_str()).unwrap_or("");
                let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("");
                let desc = e.get("description").and_then(|x| x.as_str()).unwrap_or("");
                let pubr = e.get("publisher").and_then(|x| x.as_str()).unwrap_or("");
                let ver = e.get("version").and_then(|x| x.as_str()).unwrap_or("");
                let how = e.get("how").and_then(|x| x.as_str()).unwrap_or("");
                let row = action_row(
                    &format!("{title} · {name}"),
                    &format!("agent-tools-add-result-{idx}"),
                );
                row.set_subtitle(&format!("{desc} · {pubr} · {ver} · {how}"));
                let choose = button("Choose", &format!("agent-tools-add-choose-{idx}"));
                let p = page.clone();
                let entry_name = name.to_string();
                let entry_version = ver.to_string();
                choose.connect_clicked(move |_| {
                    plan_registry(&p, &entry_name, &entry_version, None);
                });
                row.add_suffix(&choose);
                results.append(&row);
            }
            status.set_text("");
        }
    };
    let fill_results = Rc::new(fill_results);
    {
        let page = page.clone();
        let search = search.clone();
        let status = status.clone();
        let query_state = query_state.clone();
        let cursor_state = cursor_state.clone();
        let more = more.clone();
        let fill_results = fill_results.clone();
        let do_search = {
            let page = page.clone();
            let status = status.clone();
            let search = search.clone();
            let query_state = query_state.clone();
            let cursor_state = cursor_state.clone();
            let more = more.clone();
            let fill_results = fill_results.clone();
            move |next: bool| {
                let q = if next {
                    query_state.borrow().clone()
                } else {
                    search.text().trim().to_string()
                };
                if !next {
                    query_state.replace(q.clone());
                    cursor_state.replace(None);
                }
                let cursor = if next {
                    cursor_state.borrow().clone()
                } else {
                    None
                };
                status.set_text("Searching…");
                let backend = page.backend.clone();
                let status2 = status.clone();
                let fill = fill_results.clone();
                let more2 = more.clone();
                let cursor_state2 = cursor_state.clone();
                let params = serde_json::json!({"query": q, "cursor": cursor});
                background_call(backend, "tools.registry".into(), params, move |r| match r {
                    Ok(v) => {
                        let entries = v
                            .get("entries")
                            .and_then(|e| e.as_array())
                            .cloned()
                            .unwrap_or_default();
                        if entries.is_empty() {
                            status2.set_text("No tools found.");
                        }
                        fill(&entries, next);
                        let nc = v
                            .get("next_cursor")
                            .and_then(|c| c.as_str())
                            .map(str::to_string);
                        more2.set_visible(nc.is_some());
                        cursor_state2.replace(nc);
                    }
                    Err(e) => status2.set_text(&e.message),
                });
            }
        };
        let do_search = Rc::new(do_search);
        {
            let ds = do_search.clone();
            search_go.connect_clicked(move |_| ds(false));
        }
        {
            let ds = do_search.clone();
            search.connect_activate(move |_| ds(false));
        }
        {
            let ds = do_search.clone();
            more.connect_clicked(move |_| ds(true));
        }
    }
    {
        let p = page.clone();
        let paste = paste.clone();
        let status = status.clone();
        cont.connect_clicked(move |_| {
            let text = paste.text().to_string();
            if text.trim().is_empty() {
                status.set_text("Paste a command, an address or the JSON first.");
                return;
            }
            plan_pasted(&p, &text, None);
        });
    }
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

fn plan_registry(page: &Rc<AiTools>, name: &str, version: &str, id: Option<&str>) {
    let backend = page.backend.clone();
    let page = page.clone();
    let name = name.to_string();
    let version = version.to_string();
    let id = id.map(str::to_string);
    background_call(
        backend,
        "tools.plan".into(),
        serde_json::json!({"registry": {"name": name, "version": version}}),
        move |r| match r {
            Ok(v) => match serde_json::from_value::<ToolPlan>(v) {
                Ok(mut plan) => {
                    if let Some(id) = &id {
                        plan.id = id.clone();
                    }
                    show_plan(&page, plan, id.is_some(), Vec::new());
                }
                Err(e) => note(&page, &format!("The plan wasn't readable: {e}")),
            },
            Err(e) => note(&page, &e.message),
        },
    );
}

fn plan_pasted(page: &Rc<AiTools>, text: &str, id: Option<&str>) {
    let backend = page.backend.clone();
    let page = page.clone();
    let text = text.to_string();
    let id = id.map(str::to_string);
    background_call(
        backend,
        "tools.plan".into(),
        serde_json::json!({"pasted": text}),
        move |r| match r {
            Ok(v) => match serde_json::from_value::<ToolPlan>(v) {
                Ok(mut plan) => {
                    if let Some(id) = &id {
                        plan.id = id.clone();
                    }
                    show_plan(&page, plan, id.is_some(), Vec::new());
                }
                Err(e) => note(&page, &format!("The plan wasn't readable: {e}")),
            },
            Err(e) => note(&page, &e.message),
        },
    );
}

fn show_plan(page: &Rc<AiTools>, plan: ToolPlan, updating: bool, changes: Vec<String>) {
    page.add_plan.replace(Some(plan.clone()));
    let heading = if updating {
        format!("Update {}", plan.title)
    } else {
        format!("Add {}?", plan.title)
    };
    let d = adw::AlertDialog::builder()
        .heading(&heading)
        .body(&plan.description)
        .build();
    d.set_widget_name("agent-tools-plan-dialog");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_widget_name("agent-tools-plan-content");
    // Publisher and vouches.
    if !plan.publisher.is_empty() {
        let l = gtk::Label::builder()
            .label(format!("Publisher: {}", plan.publisher))
            .xalign(0.0)
            .wrap(true)
            .build();
        l.set_widget_name("agent-tools-plan-publisher");
        content.append(&l);
    }
    if !plan.vouches.is_empty() {
        let l = gtk::Label::builder()
            .label(&plan.vouches)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();
        l.set_widget_name("agent-tools-plan-vouches");
        content.append(&l);
    }
    let ver_l = gtk::Label::builder()
        .label(format!("Version {}", plan.version))
        .xalign(0.0)
        .wrap(true)
        .build();
    ver_l.set_widget_name("agent-tools-plan-version");
    content.append(&ver_l);
    if let Some(repo) = &plan.repository {
        let link = gtk::LinkButton::with_label(repo, "Repository");
        link.set_widget_name("agent-tools-plan-repository");
        link.set_halign(gtk::Align::Start);
        content.append(&link);
    }
    for c in &changes {
        let l = gtk::Label::builder()
            .label(format!("Changed: {c}"))
            .xalign(0.0)
            .wrap(true)
            .build();
        l.set_widget_name("agent-tools-plan-change");
        content.append(&l);
    }
    // How it runs.
    let how = match plan.kind.as_str() {
        "url" => format!("Online, at {}", plan.url.clone().unwrap_or_default()),
        "oci" => "In Docker".to_string(),
        _ => "On this computer, in the sandbox".to_string(),
    };
    let how_l = gtk::Label::builder()
        .label(format!("How it runs: {how}"))
        .xalign(0.0)
        .wrap(true)
        .build();
    how_l.set_widget_name("agent-tools-plan-how");
    content.append(&how_l);
    if let Some(n) = &plan.network_note {
        let l = gtk::Label::builder()
            .label(n)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();
        content.append(&l);
    }
    if !plan.command.is_empty() {
        let cmd = gtk::Label::builder()
            .label(&plan.command)
            .selectable(true)
            .wrap(true)
            .xalign(0.0)
            .css_classes(["monospace", "caption"])
            .build();
        cmd.set_widget_name("agent-tools-plan-command");
        content.append(&cmd);
    }
    if let Some(blocked) = &plan.blocked {
        let l = gtk::Label::builder()
            .label(blocked)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["error"])
            .build();
        l.set_widget_name("agent-tools-plan-blocked");
        content.append(&l);
    }
    // Settings.
    let grants = Rc::new(RefCell::new(plan.access.clone()));
    let mut entries = BTreeMap::new();
    let mut keep = BTreeMap::new();
    let mut labels = BTreeMap::new();
    if !plan.settings.is_empty() {
        let h = gtk::Label::builder()
            .label("Settings")
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        content.append(&h);
        for s in &plan.settings {
            let title = if s.description.is_empty() {
                s.name.clone()
            } else {
                format!("{} ({})", s.name, s.description)
            };
            let title = if s.required {
                format!("{title} · required")
            } else {
                title
            };
            let widget = if s.secret {
                let e = adw::PasswordEntryRow::builder().title(&title).build();
                e.set_widget_name(&format!("agent-tools-add-setting-{}", s.name));
                if let Some(def) = &s.default {
                    e.set_text(def);
                }
                if let Some(choices) = s.choices.first() {
                    let _ = choices;
                }
                content.append(&e);
                TextWidget::Secret(e)
            } else {
                let e = adw::EntryRow::builder().title(&title).build();
                e.set_widget_name(&format!("agent-tools-add-setting-{}", s.name));
                if let Some(def) = &s.default {
                    e.set_text(def);
                } else if let Some(c) = s.choices.first() {
                    e.set_text(c);
                }
                content.append(&e);
                TextWidget::Entry(e)
            };
            if s.file_path {
                let choose = gtk::Button::with_label("Choose folder…");
                choose.set_widget_name(&format!("agent-tools-add-folder-{}", s.name));
                choose.set_halign(gtk::Align::Start);
                let entry = widget.clone();
                let grants2 = grants.clone();
                let name = s.name.clone();
                let page_for_folder = page.clone();
                choose.connect_clicked(move |_| {
                    let win = page_for_folder.root.root().and_downcast::<gtk::Window>();
                    let fd = gtk::FileDialog::builder()
                        .title("Folder for this setting")
                        .build();
                    let entry = entry.clone();
                    let grants2 = grants2.clone();
                    let name = name.clone();
                    let win_refuse = win.clone();
                    fd.select_folder(win.as_ref(), gio::Cancellable::NONE, move |r| {
                        if let Ok(file) = r
                            && let Some(path) = file.path()
                        {
                            let s = path.display().to_string();
                            if folder_refused(&s) {
                                show_grant_refused(win_refuse.as_ref());
                                return;
                            }
                            entry.set_text(&s);
                            let mut b = grants2.borrow_mut();
                            if !b.folders.iter().any(|f| f.path == s) {
                                b.folders.push(GrantedFolder {
                                    path: s,
                                    write: false,
                                });
                            }
                        }
                        let _ = &name;
                    });
                });
                content.append(&choose);
            }
            let note_l = gtk::Label::builder()
                .wrap(true)
                .xalign(0.0)
                .css_classes(["dim-label", "caption"])
                .build();
            note_l.set_widget_name(&format!("agent-tools-add-note-{}", s.name));
            let cur = s.default.clone().unwrap_or_default();
            let local_note_text = "This points at your home network. The tool can't reach it unless you turn on Can reach programs on this computer and your home network.";
            if !s.secret
                && (s.local_note
                    || gimbal_ai::tools::is_local_address_for_setting(
                        &cur,
                        &s.name,
                        &s.description,
                        &s.format,
                        false,
                    ))
            {
                note_l.set_text(local_note_text);
            }
            if !s.secret {
                let note_live = note_l.clone();
                let name = s.name.clone();
                let description = s.description.clone();
                let format = s.format.clone();
                connect_text_changed(&widget, move |t| {
                    if gimbal_ai::tools::is_local_address_for_setting(
                        &t,
                        &name,
                        &description,
                        &format,
                        false,
                    ) {
                        note_live.set_text(local_note_text);
                    } else if note_live.text() == local_note_text {
                        note_live.set_text("");
                    }
                });
            }
            content.append(&note_l);
            labels.insert(s.name.clone(), note_l);
            if s.secret {
                let check = gtk::CheckButton::with_label("Keep in the keyring");
                check.set_active(true);
                check.set_widget_name(&format!("agent-tools-add-keyring-{}", s.name));
                content.append(&check);
                keep.insert(s.name.clone(), check);
            }
            entries.insert(s.name.clone(), widget);
        }
    }
    // What it can use.
    let h = gtk::Label::builder()
        .label("What it can use")
        .xalign(0.0)
        .css_classes(["heading"])
        .build();
    content.append(&h);
    let gw = build_grants_section(
        &content,
        grants.clone(),
        page.root.root().and_downcast::<gtk::Window>(),
    );
    let _ = &gw;
    // Find the real switches by name in the content.
    let find_switch = |name: &str| -> gtk::Switch {
        fn walk(w: &gtk::Widget, name: &str) -> Option<gtk::Switch> {
            if w.widget_name() == name {
                return w.clone().downcast::<gtk::Switch>().ok();
            }
            let mut c = w.first_child();
            while let Some(x) = c {
                if let Some(s) = walk(&x, name) {
                    return Some(s);
                }
                c = x.next_sibling();
            }
            None
        }
        walk(content.upcast_ref(), name).expect("the grant switch")
    };
    let desktop_switch = find_switch("agent-tools-add-grant-desktop");
    let local_switch = find_switch("agent-tools-add-grant-local");
    // What Gimbal leaves out.
    if !plan.leaves_out.is_empty() {
        let h = gtk::Label::builder()
            .label("What Gimbal leaves out")
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        content.append(&h);
        for l in &plan.leaves_out {
            let label = gtk::Label::builder()
                .label(format!("Leaves out: {l}"))
                .xalign(0.0)
                .wrap(true)
                .build();
            content.append(&label);
        }
    }
    if !plan.other_ways.is_empty() {
        let h = gtk::Label::builder()
            .label("Other ways to run it")
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        content.append(&h);
        for w in &plan.other_ways {
            let text = match &w.reason {
                Some(r) => format!("{}: {r}", w.label),
                None => w.label.clone(),
            };
            let label = gtk::Label::builder()
                .label(&text)
                .xalign(0.0)
                .wrap(true)
                .build();
            content.append(&label);
        }
    }
    let always = gtk::Label::builder()
        .label("The sandbox keeps this tool away from your files and keys. It can't stop the tool from sending text that tries to steer the model.")
        .xalign(0.0)
        .wrap(true)
        .css_classes(["dim-label", "caption"])
        .build();
    always.set_widget_name("agent-tools-plan-sandbox-line");
    content.append(&always);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&content)
        .min_content_height(380)
        .max_content_height(620)
        .build();
    d.set_extra_child(Some(&scroll));
    d.add_response("cancel", "Cancel");
    let response = if updating { "update" } else { "add" };
    d.add_response(response, if updating { "Update" } else { "Add" });
    d.set_response_appearance(response, adw::ResponseAppearance::Suggested);
    d.set_response_enabled(response, plan.blocked.is_none());

    let _ = (&desktop_switch, &local_switch, &labels);
    let form = Rc::new(PlanForm {
        plan: plan.clone(),
        entries,
        keep,
        grants: grants.clone(),
        existing_secrets: BTreeSet::new(),
    });
    let p = page.clone();
    let form2 = form.clone();
    let d2 = d.clone();
    d.connect_response(None, move |_, got| {
        if got == response {
            submit_plan(&p, &form2, updating);
        }
    });
    let _ = d2;
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

type CollectedForm = (BTreeMap<String, String>, Grants, Vec<(String, String)>);

fn collect_form(form: &PlanForm) -> Result<CollectedForm, String> {
    let mut values = BTreeMap::new();
    let mut secrets: Vec<(String, String)> = Vec::new();
    let mut grants = form.grants.borrow().clone();
    for s in &form.plan.settings {
        let Some(w) = form.entries.get(&s.name) else {
            continue;
        };
        let text = w.text().trim().to_string();
        let keep = s.secret && form.keep.get(&s.name).is_some_and(|c| c.is_active());
        if s.file_path && !text.is_empty() && !grants.folders.iter().any(|f| f.path == text) {
            grants.folders.push(GrantedFolder {
                path: text.clone(),
                write: false,
            });
        }
        if keep {
            if s.required && text.is_empty() && !form.existing_secrets.contains(&s.name) {
                return Err(format!(
                    "{} is required.",
                    if s.description.is_empty() {
                        &s.name
                    } else {
                        &s.description
                    }
                ));
            }
            if !text.is_empty() {
                secrets.push((s.name.clone(), text));
            }
        } else {
            if s.required && text.is_empty() {
                return Err(format!(
                    "{} is required.",
                    if s.description.is_empty() {
                        &s.name
                    } else {
                        &s.description
                    }
                ));
            }
            values.insert(s.name.clone(), text);
        }
    }
    Ok((values, grants, secrets))
}

fn submit_plan(page: &Rc<AiTools>, form: &PlanForm, updating: bool) {
    let (values, grants, secrets) = match collect_form(form) {
        Ok(v) => v,
        Err(e) => {
            note(page, &e);
            return;
        }
    };
    let id = form.plan.id.clone();
    let title = form.plan.title.clone();
    let backend = page.backend.clone();
    for (name, value) in secrets {
        if let Err(e) = store_key(
            &backend,
            &id,
            &name,
            &format!("Gimbal AI tool: {title}"),
            &value,
        ) {
            note(page, &e);
            return;
        }
    }
    if let Some(d) = page.dialog.borrow().clone() {
        d.force_close();
    }
    let progress = open_progress(page, if updating { "Updating" } else { "Adding" }, &title);
    let progress_label = progress.0.clone();
    let lines = progress.1.clone();
    let lines_show = progress.1.clone();
    let id_for_events = id.clone();
    let prefix: &'static str = if updating {
        "tools.update"
    } else {
        "tools.add"
    };
    let p2 = page.clone();
    let lines_event = lines_show.clone();
    let progress_event_label = progress_label.clone();
    watch_tool_events(backend.clone(), prefix, id_for_events.clone(), move |v| {
        let ev = v.get("event").and_then(|e| e.as_str()).unwrap_or("");
        if ev.ends_with(".progress") {
            let line = v.get("line").and_then(|l| l.as_str()).unwrap_or("");
            let mut t = lines_event.borrow_mut();
            *t = format!("{}\n{line}", t.trim_end());
            progress_event_label.set_text(t.trim_start());
        } else if ev.ends_with(".done") {
            let count = v.get("tool_count").and_then(|c| c.as_u64()).unwrap_or(0);
            let removed = v
                .get("removed_keys")
                .and_then(|k| k.as_array())
                .cloned()
                .unwrap_or_default();
            for k in removed {
                if let Some(name) = k.as_str() {
                    let _ = clear_key(&p2.backend, &id_for_events, name);
                }
            }
            let p3 = p2.clone();
            let id2 = id_for_events.clone();
            let lines_done = lines.clone();
            let prog_label = progress_event_label.clone();
            background_call(
                p2.backend.clone(),
                "tools.test".into(),
                serde_json::json!({"id": id2}),
                move |r| {
                    let test_line = match r {
                        Ok(v) => v
                            .get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or("Test finished.")
                            .to_string(),
                        Err(e) => e.message,
                    };
                    let mut t = lines_done.borrow_mut();
                    t.push_str(&format!("\nDone: {count} tools. {test_line}"));
                    prog_label.set_text(t.trim_start());
                    drop(t);
                    note(&p3, &test_line);
                    refresh(&p3);
                },
            );
        } else if ev.ends_with(".failed") {
            let message = v
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("It failed.")
                .to_string();
            let mut t = lines_event.borrow_mut();
            t.push_str(&format!("\n{message}"));
            progress_event_label.set_text(t.trim_start());
            note(&p2, &message);
        }
    });
    let params = serde_json::json!({
        "id": id,
        "plan": &form.plan,
        "values": values,
        "grants": grants,
    });
    let method = if updating {
        "tools.update"
    } else {
        "tools.add"
    };
    let p_fail = page.clone();
    let progress2 = progress_label.clone();
    background_call(backend, method.into(), params, move |r| match r {
        Ok(v) => {
            let _ = v;
        }
        Err(e) => {
            progress2.set_text(&e.message);
            note(&p_fail, &e.message);
        }
    });
}

fn open_progress(page: &Rc<AiTools>, verb: &str, title: &str) -> (gtk::Label, Rc<RefCell<String>>) {
    let d = adw::AlertDialog::builder()
        .heading(format!("{verb} {title}…"))
        .build();
    d.set_widget_name("agent-tools-add-progress-dialog");
    let label = gtk::Label::builder()
        .label("Starting…")
        .selectable(true)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["monospace", "caption"])
        .build();
    label.set_widget_name("agent-tools-add-progress");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&label)
        .min_content_height(180)
        .max_content_height(400)
        .build();
    d.set_extra_child(Some(&scroll));
    d.add_response("close", "Close");
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
    (label, Rc::new(RefCell::new(String::new())))
}

fn check_update(page: &Rc<AiTools>, added: &Added) {
    let backend = page.backend.clone();
    let p = page.clone();
    let id = added.id.clone();
    note(&p, "Checking for a newer version…");
    background_call(
        backend,
        "tools.update.check".into(),
        serde_json::json!({"id": id}),
        move |r| match r {
            Ok(v) => {
                let newest = v.get("newest").and_then(|b| b.as_bool()).unwrap_or(true);
                if newest {
                    let msg = v
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("This is the newest version.");
                    note(&p, msg);
                } else if let Some(plan) = v
                    .get("plan")
                    .cloned()
                    .and_then(|pl| serde_json::from_value::<ToolPlan>(pl).ok())
                {
                    let changes: Vec<String> = v
                        .get("changes")
                        .and_then(|c| c.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    show_plan(&p, plan, true, changes);
                }
            }
            Err(e) => note(&p, &e.message),
        },
    );
}

fn ask_remove_added(page: &Rc<AiTools>, added: &Added) {
    let d = adw::AlertDialog::builder()
        .heading(format!("Remove {}?", added.title))
        .body(format!(
            "Deletes {}, its folder and its saved keys. Its own files in that folder go too.",
            added.title
        ))
        .build();
    d.set_widget_name("agent-tools-remove-added-dialog");
    d.add_response("cancel", "Cancel");
    d.add_response("remove", "Remove");
    d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let p = page.clone();
    let id = added.id.clone();
    d.connect_response(None, move |_, got| {
        if got == "remove" {
            remove_added(&p, &id);
        }
    });
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

fn remove_added(page: &Rc<AiTools>, id: &str) {
    let backend = page.backend.clone();
    let p = page.clone();
    let id = id.to_string();
    background_call(
        backend,
        "tools.remove".into(),
        serde_json::json!({"id": id}),
        move |r| {
            let p2 = p.clone();
            let id2 = id.clone();
            let backend2 = p.backend.clone();
            match r {
                Ok(v) => {
                    let keys = v
                        .get("keys")
                        .and_then(|k| k.as_array())
                        .cloned()
                        .unwrap_or_default();
                    for k in keys {
                        if let Some(name) = k.as_str() {
                            let _ = clear_key(&backend2, &id2, name);
                        }
                    }
                    note(&p2, "Removed.");
                    refresh(&p2);
                }
                Err(e) => note(&p2, &e.message),
            }
        },
    );
}

fn read_unsandboxed(backend: &Backend) -> Vec<(String, String)> {
    let path = local_pages_file(backend);
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    v.get("unsandboxed")
        .and_then(|u| u.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    Some((
                        e.get("id")?.as_str()?.to_string(),
                        e.get("pin")?.as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn write_unsandboxed_fake(backend: &Backend, id: &str, pin: &str, on: bool) {
    let path = local_pages_file(backend);
    let local_pages = read_local_pages(backend);
    let mut list = read_unsandboxed(backend);
    list.retain(|(i, p)| !(i == id && p == pin));
    if on {
        list.push((id.to_string(), pin.to_string()));
    }
    let entries: Vec<serde_json::Value> = list
        .iter()
        .map(|(i, p)| serde_json::json!({"id": i, "pin": p}))
        .collect();
    let v = serde_json::json!({"local_pages": local_pages, "unsandboxed": entries});
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(
        &path,
        format!("{}\n", serde_json::to_string(&v).unwrap_or_default()),
    );
}

fn open_settings(page: &Rc<AiTools>, added: &Added, row_state: &serde_json::Value) {
    let plan_json = serde_json::json!({
        "id": added.id, "title": added.title, "description": "",
        "version": added.version, "kind": added.kind, "package": added.package,
        "source": added.source, "registry_name": added.registry_name,
        "command": added.command, "program": added.command,
        "args": row_state.get("args_template").cloned().unwrap_or(serde_json::json!(added.args)),
        "url": added.url, "env": {}, "headers": {},
        "settings": row_state.get("settings").cloned().unwrap_or(serde_json::json!([])),
        "access": added.grants,
        "sandbox": added.kind != "url" && added.kind != "oci",
    });
    let plan: ToolPlan = serde_json::from_value(plan_json).unwrap_or_default();
    let values_json = row_state
        .get("values")
        .cloned()
        .unwrap_or(serde_json::json!({}));
    let current_values: BTreeMap<String, String> = values_json
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let d = adw::AlertDialog::builder()
        .heading(format!("{}: settings and access", added.title))
        .build();
    d.set_widget_name("agent-tools-settings-dialog");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let grants = Rc::new(RefCell::new(added.grants.clone()));
    let mut entries = BTreeMap::new();
    let mut keep = BTreeMap::new();
    let mut labels = BTreeMap::new();
    for s in &plan.settings {
        let title = if s.description.is_empty() {
            s.name.clone()
        } else {
            format!("{} ({})", s.name, s.description)
        };
        let widget = if s.secret {
            let e = adw::PasswordEntryRow::builder().title(&title).build();
            e.set_widget_name(&format!("agent-tools-settings-setting-{}", s.name));
            content.append(&e);
            TextWidget::Secret(e)
        } else {
            let e = adw::EntryRow::builder().title(&title).build();
            e.set_widget_name(&format!("agent-tools-settings-setting-{}", s.name));
            if let Some(v) = current_values.get(&s.name) {
                e.set_text(v);
            } else if let Some(def) = &s.default {
                e.set_text(def);
            }
            content.append(&e);
            TextWidget::Entry(e)
        };
        if s.file_path {
            let choose = gtk::Button::with_label("Choose folder…");
            choose.set_widget_name(&format!("agent-tools-settings-folder-{}", s.name));
            choose.set_halign(gtk::Align::Start);
            let entry = widget.clone();
            let grants2 = grants.clone();
            let page_for_folder = page.clone();
            choose.connect_clicked(move |_| {
                let win = page_for_folder.root.root().and_downcast::<gtk::Window>();
                let fd = gtk::FileDialog::builder()
                    .title("Folder for this setting")
                    .build();
                let entry = entry.clone();
                let grants2 = grants2.clone();
                let win_refuse = win.clone();
                fd.select_folder(win.as_ref(), gio::Cancellable::NONE, move |r| {
                    if let Ok(file) = r
                        && let Some(path) = file.path()
                    {
                        let s = path.display().to_string();
                        if folder_refused(&s) {
                            show_grant_refused(win_refuse.as_ref());
                            return;
                        }
                        entry.set_text(&s);
                        let mut b = grants2.borrow_mut();
                        if !b.folders.iter().any(|f| f.path == s) {
                            b.folders.push(GrantedFolder {
                                path: s,
                                write: false,
                            });
                        }
                    }
                });
            });
            content.append(&choose);
        }
        if s.secret {
            let check = gtk::CheckButton::with_label("Keep in the keyring");
            check.set_active(true);
            check.set_widget_name(&format!("agent-tools-settings-keyring-{}", s.name));
            content.append(&check);
            keep.insert(s.name.clone(), check);
        }
        let note_l = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .css_classes(["dim-label", "caption"])
            .build();
        note_l.set_widget_name(&format!("agent-tools-settings-note-{}", s.name));
        let cur = current_values
            .get(&s.name)
            .cloned()
            .or_else(|| s.default.clone())
            .unwrap_or_default();
        let local_note_text = "This points at your home network. The tool can't reach it unless you turn on Can reach programs on this computer and your home network.";
        if !s.secret
            && (s.local_note
                || gimbal_ai::tools::is_local_address_for_setting(
                    &cur,
                    &s.name,
                    &s.description,
                    &s.format,
                    false,
                ))
        {
            note_l.set_text(local_note_text);
        }
        if !s.secret {
            let note_live = note_l.clone();
            let name = s.name.clone();
            let description = s.description.clone();
            let format = s.format.clone();
            connect_text_changed(&widget, move |t| {
                if gimbal_ai::tools::is_local_address_for_setting(
                    &t,
                    &name,
                    &description,
                    &format,
                    false,
                ) {
                    note_live.set_text(local_note_text);
                } else if note_live.text() == local_note_text {
                    note_live.set_text("");
                }
            });
        }
        content.append(&note_l);
        labels.insert(s.name.clone(), note_l);
        entries.insert(s.name.clone(), widget);
    }
    let h = gtk::Label::builder()
        .label("What it can use")
        .xalign(0.0)
        .css_classes(["heading"])
        .build();
    content.append(&h);
    let gw = build_grants_section(
        &content,
        grants.clone(),
        page.root.root().and_downcast::<gtk::Window>(),
    );
    let _ = &gw;
    let find_switch = |name: &str| -> gtk::Switch {
        fn walk(w: &gtk::Widget, name: &str) -> Option<gtk::Switch> {
            if w.widget_name() == name {
                return w.clone().downcast::<gtk::Switch>().ok();
            }
            let mut c = w.first_child();
            while let Some(x) = c {
                if let Some(s) = walk(&x, name) {
                    return Some(s);
                }
                c = x.next_sibling();
            }
            None
        }
        walk(content.upcast_ref(), name).expect("the grant switch")
    };
    let desktop = find_switch("agent-tools-add-grant-desktop");
    let local = find_switch("agent-tools-add-grant-local");
    // Run without the sandbox (not for online or Docker tools).
    if added.kind != "url" && added.kind != "oci" {
        let pin = row_state
            .get("pin")
            .and_then(|p| p.as_str())
            .unwrap_or("")
            .to_string();
        let sandboxed = row_state
            .get("sandboxed")
            .and_then(|b| b.as_bool())
            .unwrap_or(true);
        let h = gtk::Label::builder()
            .label("Sandbox")
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        content.append(&h);
        let warning = gtk::Label::builder()
            .label("Without the sandbox, this tool can read and change everything your account can, including your files and saved passwords. Only do this for a tool you trust.")
            .xalign(0.0)
            .wrap(true)
            .css_classes(["error", "caption"])
            .build();
        content.append(&warning);
        let sw = gtk::Switch::builder()
            .active(!sandboxed)
            .valign(gtk::Align::Center)
            .build();
        sw.set_widget_name("agent-tools-settings-unsandboxed");
        let row = action_row(
            "Run without the sandbox",
            "agent-tools-settings-unsandboxed-row",
        );
        row.set_subtitle("This asks for the administrator's password every time.");
        row.add_suffix(&sw);
        let p = page.clone();
        let id = added.id.clone();
        let backend = page.backend.clone();
        sw.connect_active_notify(move |s| {
            if p.drawing.get() {
                return;
            }
            let on = s.is_active();
            let sw2 = s.clone();
            let p2 = p.clone();
            let id2 = id.clone();
            let pin2 = pin.clone();
            if backend.fake.is_some() {
                write_unsandboxed_fake(&backend, &id2, &pin2, on);
                draw(&p2);
            } else {
                let p3 = p2.clone();
                let id3 = id2.clone();
                glib::spawn_future_local(async move {
                    let r = match Client::system().await {
                        Ok(c) => c.set_ai_unsandboxed(&id3, &pin2, on, |_| {}).await,
                        Err(e) => Err(e),
                    };
                    match r {
                        Ok(done) if done.ok => {
                            note(&p3, &done.message);
                            refresh(&p3);
                        }
                        Ok(done) => {
                            note(&p3, &done.message);
                            sw2.set_active(!on);
                        }
                        Err(e) => {
                            note(&p3, &e);
                            sw2.set_active(!on);
                        }
                    }
                });
            }
        });
        content.append(&row);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&content)
        .min_content_height(360)
        .max_content_height(600)
        .build();
    d.set_extra_child(Some(&scroll));
    d.add_response("cancel", "Cancel");
    d.add_response("save", "Save");
    d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    let _ = (&desktop, &local, &labels);
    let existing_secrets: BTreeSet<String> = added
        .env_keys
        .iter()
        .chain(added.header_keys.iter())
        .cloned()
        .collect();
    let form = Rc::new(PlanForm {
        plan,
        entries,
        keep,
        grants,
        existing_secrets,
    });
    let p = page.clone();
    let id = added.id.clone();
    d.connect_response(None, move |_, got| {
        if got != "save" {
            return;
        }
        let (values, grants, secrets) = match collect_form(&form) {
            Ok(v) => v,
            Err(e) => {
                note(&p, &e);
                return;
            }
        };
        let backend = p.backend.clone();
        for s in &form.plan.settings {
            if s.secret {
                let keep = form.keep.get(&s.name).is_some_and(|c| c.is_active());
                let text_empty = form
                    .entries
                    .get(&s.name)
                    .is_none_or(|w| w.text().trim().is_empty());
                if !keep && text_empty {
                    let _ = clear_key(&backend, &id, &s.name);
                }
            }
        }
        for (name, value) in secrets {
            if let Err(e) = store_key(
                &backend,
                &id,
                &name,
                &format!("Gimbal AI tool: {}", form.plan.title),
                &value,
            ) {
                note(&p, &e);
                return;
            }
        }
        let id2 = id.clone();
        let p2 = p.clone();
        background_call(
            backend,
            "tools.change".into(),
            serde_json::json!({"id": id2, "values": values, "grants": grants}),
            move |r| match r {
                Ok(_) => {
                    note(&p2, "Saved.");
                    refresh(&p2);
                }
                Err(e) => note(&p2, &e.message),
            },
        );
    });
    page.dialog.replace(Some(d.clone()));
    present(page, &d);
}

trait SocketPort {
    fn dirs_socket_port(&self) -> u16;
}

impl SocketPort for Backend {
    fn dirs_socket_port(&self) -> u16 {
        gimbal_ai::protocol::PORT
    }
}
