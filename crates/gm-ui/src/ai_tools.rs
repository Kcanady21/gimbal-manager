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
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use adw::prelude::*;
use gimbal_ai::client::Client as DirectorClient;
use gimbal_ai::tools::{self, Shared, Tools};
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
    pub online_group: adw::PreferencesGroup,
    pub online: Vec<OnlineRow>,
    pub defaults_group: adw::PreferencesGroup,
    pub search_row: adw::ComboRow,
    pub read_row: adw::ComboRow,
    pub advanced: adw::ExpanderRow,
    pub local_pages: adw::SwitchRow,
    pub found_group: adw::PreferencesGroup,
    pub found_list: gtk::ListBox,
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
        let how = button("How to add it", &format!("agent-tools-how-{app}"));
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
        online_group,
        online,
        defaults_group,
        search_row,
        read_row,
        advanced,
        local_pages,
        found_group,
        found_list,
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
    let local_firecrawl = cfg
        .ready
        .get("firecrawl")
        .is_some_and(|r| r.on && r.url.is_some());
    if local_firecrawl {
        out.push(("firecrawl-local".into(), "Firecrawl (this computer)".into()));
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
    page.drawing.set(false);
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
                        let _ = Tools::update(&p.backend.dirs().tools(), |t| {
                            t.ready.entry(id.to_string()).or_default().on = true;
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
                        let _ = Tools::update(&p.backend.dirs().tools(), |t| {
                            t.ready.entry(id.to_string()).or_default().on = true;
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
        let _ = Tools::update(&backend.dirs().tools(), |t| {
            t.ready.entry(id.to_string()).or_default().on = true;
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
                        let _ = Tools::update(&p.backend.dirs().tools(), |t| {
                            t.ready.entry(id.to_string()).or_default().on = false;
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
                        let _ = Tools::update(&p.backend.dirs().tools(), |t| {
                            t.ready.entry(id.to_string()).or_default().on = false;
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
        let _ = Tools::update(&backend.dirs().tools(), |t| {
            t.ready.entry(id.to_string()).or_default().on = false;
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
        .heading(format!("{title}: add the tools address"))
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
            let _ = Tools::update(&dirs.tools(), |cfg| {
                let a = cfg.apps.entry(app.clone()).or_default();
                if on {
                    a.off.retain(|n| n != &name);
                } else if !a.off.contains(&name) {
                    a.off.push(name);
                }
            });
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
            b.connect_clicked(move |_| show_how(&p, app, title));
        }
        if let Some(b) = find(&format!("agent-tools-choose-{app}")) {
            let p = p.clone();
            b.connect_clicked(move |_| show_choices(&p, app, title));
        }
    }
}

trait SocketPort {
    fn dirs_socket_port(&self) -> u16;
}

impl SocketPort for Backend {
    fn dirs_socket_port(&self) -> u16 {
        gimbal_ai::protocol::PORT
    }
}
