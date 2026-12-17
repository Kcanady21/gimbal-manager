// SPDX-License-Identifier: GPL-3.0-or-later
//! AI & Agents, the AI tab's Assistant section (gimbal-manager-prompts/
//! D16-agent-settings.md; a Settings page until AI1):
//! every agentic function of Gimbal in one place. One main switch, "Use AI
//! and agents" (off on a new system); a switch per function from
//! `gm_core::agents::FUNCTIONS`; web search Never / Ask each time /
//! Always; and the assistant that answers (provider, model, server address,
//! thinking, API key; P6c3).
//!
//! Saved in `~/.config/gimbal/agents.json` (Gimbal-wide, AG6); the API key
//! goes in the desktop keyring and the field is cleared once it's saved.
//! Claude Code and OpenCode (P6c3b) keep their own sign-in, so they have no
//! key or address rows. With the main switch off only the switch and one
//! line show (AG1), and nothing agentic exists anywhere else (AG5).
//!
//! AI8d adds: Local AI as a provider (a model picked from the director's
//! list), the assistant's **Tools** (a switch per tool, the `gimbal` app's
//! switches in `tools.json`), and **Files** (AI-D23: the read-all switch,
//! folders allowed ahead of time or answered Always / Never, the person's
//! never-read list, and the log of what it read and changed, with Undo).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gimbal_ai::assistant::{Access, Files};
use gimbal_ai::client::Client as DirectorClient;
use gm_core::agents::{self, AgentSettings, Web};
use gm_core::assistant::{Provider, Settings, Thinking};
use gm_system::assistant::{self as asst, Keyring};

use crate::apps_page::Source;
use crate::local_ai_page::Backend;

impl Source {
    /// `agents.json` (D16), and the older `assistant.json` it's moved from.
    pub fn agent_settings(&self) -> (PathBuf, PathBuf) {
        match self {
            Source::System => (asst::settings_path(), asst::old_settings_path()),
            Source::Fake(dir) => (dir.join("agents.json"), dir.join("assistant.json")),
        }
    }

    /// The agent settings now (moving an older file over once).
    pub fn agents(&self) -> AgentSettings {
        let (path, old) = self.agent_settings();
        asst::load_agents(&path, &old)
    }

    /// Whether agentic function `id` may show and run (D16, AG5): the
    /// settings say so, and an agent program chosen as the assistant is
    /// installed. Every agentic button, question and line asks this.
    pub fn agent_allowed(&self, id: &str) -> Option<AgentSettings> {
        let s = self.agents();
        let p = s.assistant.provider;
        (s.allowed(id) && (!p.is_agent() || self.agent_found(p))).then_some(s)
    }

    /// Whether the agent program for `provider` is installed. The tests'
    /// fake system has them all.
    pub fn agent_found(&self, provider: Provider) -> bool {
        match self {
            Source::System => asst::find_program(provider).is_some(),
            Source::Fake(_) => true,
        }
    }

    pub fn keyring(&self) -> Keyring {
        match self {
            Source::System => Keyring::SecretService,
            Source::Fake(dir) => Keyring::File(dir.join("keys")),
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub struct AgentsPage {
    pub root: adw::PreferencesPage,
    /// "Use AI and agents".
    pub enabled: adw::SwitchRow,
    /// Shown with the main switch off.
    pub off_line: gtk::Label,
    /// One switch per function, by id.
    pub functions: Vec<(&'static str, adw::SwitchRow)>,
    pub functions_group: adw::PreferencesGroup,
    pub web: adw::ComboRow,
    pub web_group: adw::PreferencesGroup,
    pub assistant_group: adw::PreferencesGroup,
    pub provider: adw::ComboRow,
    pub model: adw::EntryRow,
    pub endpoint: adw::EntryRow,
    pub thinking: adw::ComboRow,
    pub key: adw::PasswordEntryRow,
    pub key_state: adw::ActionRow,
    pub forget: gtk::Button,
    pub privacy: gtk::Label,
    /// Local AI's models (AI8d), in place of the model field.
    pub local_model: adw::ComboRow,
    /// AI8e F2: Connect on the server address, the models the provider
    /// lists (with Other… last, `None`), and what the last try said.
    pub connect: gtk::Button,
    pub model_list: adw::ComboRow,
    model_ids: RefCell<Vec<Option<String>>>,
    pub connect_line: gtk::Label,
    /// The provider the list was asked of (asked once per provider, and
    /// again on Connect or a new key), and its models.
    listed_for: Cell<Option<Provider>>,
    listing: RefCell<Option<Vec<String>>>,
    /// Other… chosen: the typed model row shows under the list.
    other: Cell<bool>,
    local_models: RefCell<Vec<String>>,
    /// The assistant's tools (AI8d decision 4).
    pub tools_group: adw::PreferencesGroup,
    pub tools_rows: RefCell<Vec<(String, adw::SwitchRow)>>,
    pub tools_line: gtk::Label,
    /// Files (AI8d decision 9).
    pub files_group: adw::PreferencesGroup,
    pub read_all: adw::SwitchRow,
    pub folders_box: gtk::ListBox,
    pub log_group: adw::PreferencesGroup,
    pub log_box: gtk::ListBox,
    pub backend: Backend,
    pub source: Source,
    /// While the page sets its own rows (turning the main switch on turns
    /// every function on), their change handlers don't save.
    quiet: std::cell::Cell<bool>,
    saved: RefCell<AgentSettings>,
    /// Run after every save (AI8e F1): the AI tab redraws its Ask row.
    on_saved: RefCell<Vec<Box<dyn Fn()>>>,
    /// Open Local AI (AI8e F1), on the Local AI model row while it has
    /// nothing to offer; the AI tab says what it does.
    pub open_local: gtk::Button,
    on_open_local: RefCell<Option<Box<dyn Fn()>>>,
}

impl AgentsPage {
    fn provider(&self) -> Provider {
        Provider::ALL
            .get(self.provider.selected() as usize)
            .copied()
            .unwrap_or_default()
    }

    /// The settings as the page shows them.
    pub fn settings(&self) -> AgentSettings {
        let provider = self.provider();
        let model = self.model.text().trim().to_string();
        let mut s = self.saved.borrow().clone();
        // The provider being left keeps its model (a 0.62.0 file has only
        // the current one).
        s.keep_model();
        s.enabled = self.enabled.is_active();
        for (id, row) in &self.functions {
            s.set_function(id, row.is_active());
        }
        s.web = Web::ALL
            .get(self.web.selected() as usize)
            .copied()
            .unwrap_or_default();
        s.assistant = Settings {
            provider,
            model: if model == provider.default_model() {
                String::new()
            } else {
                model
            },
            endpoint: self.endpoint.text().trim().to_string(),
            thinking: Thinking::ALL
                .get(self.thinking.selected() as usize)
                .copied()
                .unwrap_or_default(),
        };
        s.keep_model();
        s
    }

    /// `f` runs after every save (AI8e F1).
    pub fn on_saved(&self, f: impl Fn() + 'static) {
        self.on_saved.borrow_mut().push(Box::new(f));
    }

    /// What Open Local AI does.
    pub fn on_open_local(&self, f: impl Fn() + 'static) {
        self.on_open_local.replace(Some(Box::new(f)));
    }
}

fn web_index(web: Web) -> u32 {
    Web::ALL.iter().position(|w| *w == web).unwrap_or(1) as u32
}

pub fn build(source: Source) -> Rc<AgentsPage> {
    let saved = source.agents();
    let enabled = adw::SwitchRow::builder()
        .title("Use AI and agents")
        .subtitle("AI models help where Gimbal can't decide alone. Gimbal checks every suggestion, and you choose what to use.")
        .active(saved.enabled)
        .build();
    let off_line = gtk::Label::builder()
        .label("Gimbal works the same without AI. Nothing is sent anywhere.")
        .wrap(true)
        .xalign(0.0)
        .margin_top(6)
        .build();
    off_line.add_css_class("dim-label");
    let main_group = adw::PreferencesGroup::builder()
        // The group title is markup.
        .title("AI &amp; Agents")
        .description(
            "Everything in Gimbal that uses AI is here, and nothing uses it until you turn it on.",
        )
        .build();
    main_group.add(&enabled);
    main_group.add(&off_line);

    let functions_group = adw::PreferencesGroup::builder()
        .title("What they may do")
        .build();
    let functions: Vec<(&'static str, adw::SwitchRow)> = agents::FUNCTIONS
        .iter()
        .map(|f| {
            let row = adw::SwitchRow::builder()
                .title(f.title)
                .subtitle(f.line)
                .active(saved.function_on(f.id))
                .build();
            row.set_widget_name(&format!("function-{}", f.id));
            functions_group.add(&row);
            (f.id, row)
        })
        .collect();

    let web_labels: Vec<&str> = Web::ALL.iter().map(|w| w.label()).collect();
    let web = adw::ComboRow::builder()
        .title("Search the web")
        .model(&gtk::StringList::new(&web_labels))
        .selected(web_index(saved.web))
        .build();
    let web_group = adw::PreferencesGroup::new();
    web_group.add(&web);

    let labels: Vec<&str> = Provider::ALL.iter().map(|p| p.label()).collect();
    let provider = adw::ComboRow::builder()
        .title("Provider")
        .model(&gtk::StringList::new(&labels))
        .selected(
            Provider::ALL
                .iter()
                .position(|p| *p == saved.assistant.provider)
                .unwrap_or(0) as u32,
        )
        .build();
    let model = adw::EntryRow::builder()
        .title("Model")
        .text(saved.assistant.model())
        .build();
    let endpoint = adw::EntryRow::builder()
        .title("Server address, such as http://127.0.0.1:11434/v1")
        .text(&saved.assistant.endpoint)
        .show_apply_button(true)
        .build();
    let connect = gtk::Button::builder()
        .label("Connect")
        .valign(gtk::Align::Center)
        .build();
    connect.set_widget_name("agent-assistant-connect");
    endpoint.add_suffix(&connect);
    let model_list = adw::ComboRow::builder()
        .title("Model")
        .model(&gtk::StringList::new(&[]))
        .visible(false)
        .build();
    model_list.set_widget_name("agent-assistant-model-list");
    let connect_line = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .margin_top(6)
        .visible(false)
        .build();
    connect_line.set_widget_name("agent-assistant-connect-line");
    connect_line.add_css_class("dim-label");
    connect_line.add_css_class("caption");
    let thinking_labels: Vec<&str> = Thinking::ALL.iter().map(|t| t.label()).collect();
    let thinking = adw::ComboRow::builder()
        .title("Thinking before it answers")
        .subtitle("Matching packages needs little thought. More thinking can take minutes on a local model.")
        .model(&gtk::StringList::new(&thinking_labels))
        .selected(
            Thinking::ALL
                .iter()
                .position(|t| *t == saved.assistant.thinking)
                .unwrap_or(0) as u32,
        )
        .build();
    let key = adw::PasswordEntryRow::builder()
        .title("API key")
        .show_apply_button(true)
        .build();
    let forget = gtk::Button::builder()
        .label("Forget")
        .valign(gtk::Align::Center)
        .build();
    let key_state = adw::ActionRow::builder().title("No key saved").build();
    key_state.add_suffix(&forget);
    let privacy = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .margin_top(6)
        .build();
    privacy.add_css_class("dim-label");
    privacy.add_css_class("caption");
    let assistant_group = adw::PreferencesGroup::builder()
        .title("The assistant")
        .description("The model that answers. It never runs programs. For install scripts and update sources it only fills in a list Gimbal checks; on the Ask page it reads and changes files only as Files below allows, and asks before every change.")
        .build();
    assistant_group.add(&provider);
    assistant_group.add(&endpoint);
    assistant_group.add(&model_list);
    assistant_group.add(&model);
    assistant_group.add(&connect_line);
    assistant_group.add(&thinking);
    assistant_group.add(&key);
    assistant_group.add(&key_state);
    assistant_group.add(&privacy);

    let local_model = adw::ComboRow::builder()
        .title("Local AI model")
        .model(&gtk::StringList::new(&[]))
        .build();
    local_model.set_widget_name("agent-assistant-local-model");
    local_model.set_subtitle_lines(0);
    let open_local = gtk::Button::with_label("Open Local AI");
    open_local.set_widget_name("agent-assistant-open-local");
    open_local.set_valign(gtk::Align::Center);
    open_local.set_visible(false);
    local_model.add_suffix(&open_local);
    assistant_group.add(&local_model);

    let tools_group = adw::PreferencesGroup::builder()
        .title("Tools it may use")
        .description("The tools set up in Tools. Web search, reading pages and the browser follow Search the web above; tools from other apps and ones you added are off until you switch them on.")
        .build();
    tools_group.set_widget_name("agent-assistant-tools");
    let tools_line = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    tools_line.add_css_class("dim-label");
    tools_group.add(&tools_line);

    let files_group = adw::PreferencesGroup::builder()
        .title("Files")
        .description("What the assistant may read and change when you ask it something. It asks before every change, shows you the exact change, and keeps a copy of the old file.")
        .build();
    files_group.set_widget_name("agent-assistant-files");
    let read_all = adw::SwitchRow::builder()
        .title("Let the assistant read all my files")
        .subtitle_lines(0)
        .build();
    read_all.set_widget_name("agent-assistant-read-all");
    files_group.add(&read_all);
    let folders_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_top(12)
        .build();
    folders_box.set_widget_name("agent-assistant-folders");
    files_group.add(&folders_box);
    let file_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    file_buttons.set_margin_top(12);
    let add_folder = gtk::Button::with_label("Add a folder…");
    add_folder.set_widget_name("agent-assistant-add-folder");
    let never = gtk::Button::with_label("Never let it read…");
    never.set_widget_name("agent-assistant-never-read");
    file_buttons.append(&add_folder);
    file_buttons.append(&never);
    files_group.add(&file_buttons);
    let log_group = adw::PreferencesGroup::builder()
        .title("What it read and changed")
        .description("The newest first. Only which file and when: never what's in it.")
        .build();
    log_group.set_widget_name("agent-assistant-log");
    let log_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    log_group.add(&log_box);

    let root = adw::PreferencesPage::new();
    root.add(&main_group);
    root.add(&functions_group);
    root.add(&web_group);
    root.add(&assistant_group);
    root.add(&tools_group);
    root.add(&files_group);
    root.add(&log_group);
    let backend = Backend {
        fake: match &source {
            Source::System => None,
            Source::Fake(d) => Some(d.clone()),
        },
    };

    let page = Rc::new(AgentsPage {
        root,
        enabled,
        off_line,
        functions,
        functions_group,
        web,
        web_group,
        assistant_group,
        provider,
        model,
        endpoint,
        thinking,
        key,
        key_state,
        forget,
        privacy,
        local_model,
        local_models: RefCell::new(Vec::new()),
        tools_group,
        tools_rows: RefCell::new(Vec::new()),
        tools_line,
        files_group,
        read_all,
        folders_box,
        log_group,
        log_box,
        backend,
        source,
        quiet: std::cell::Cell::new(false),
        saved: RefCell::new(saved),
        on_saved: RefCell::new(Vec::new()),
        open_local,
        on_open_local: RefCell::new(None),
        connect,
        model_list,
        model_ids: RefCell::new(Vec::new()),
        connect_line,
        listed_for: Cell::new(None),
        listing: RefCell::new(None),
        other: Cell::new(false),
    });
    let p = page.clone();
    page.connect.connect_clicked(move |_| list_models(&p, true));
    let p = page.clone();
    page.endpoint.connect_apply(move |_| list_models(&p, true));
    let p = page.clone();
    page.model_list.connect_selected_notify(move |row| {
        if p.quiet.get() {
            return;
        }
        let pick = p.model_ids.borrow().get(row.selected() as usize).cloned();
        // After the drop-down's own signal: the save redraws it.
        let p = p.clone();
        glib::idle_add_local_once(move || match pick {
            Some(Some(id)) => {
                p.other.set(false);
                if p.model.text() != id {
                    p.model.set_text(&id);
                } else {
                    draw_model_choice(&p);
                }
            }
            Some(None) => {
                p.other.set(true);
                draw_model_choice(&p);
            }
            None => {}
        });
    });
    let p = page.clone();
    page.open_local.connect_clicked(move |_| {
        if let Some(f) = p.on_open_local.borrow().as_ref() {
            f();
        }
    });
    // A provider comes back with its own model (AI8e F1), else its
    // default: never the model another provider used.
    let p = page.clone();
    page.provider.connect_selected_notify(move |_| {
        let provider = p.provider();
        p.other.set(false);
        let own = p.saved.borrow().model_for(provider);
        p.quiet.set(true);
        p.model.set_text(if own.is_empty() {
            provider.default_model()
        } else {
            &own
        });
        p.quiet.set(false);
        let t = p.provider().default_thinking();
        p.thinking
            .set_selected(Thinking::ALL.iter().position(|x| *x == t).unwrap_or(0) as u32);
        changed(&p);
    });
    // On turns every function on (AG2); off keeps everything as it is.
    let p = page.clone();
    page.enabled.connect_active_notify(move |row| {
        if row.is_active() && !p.saved.borrow().enabled {
            p.quiet.set(true);
            for (_, f) in &p.functions {
                f.set_active(true);
            }
            p.quiet.set(false);
        }
        changed(&p);
    });
    for (_, row) in &page.functions {
        let p = page.clone();
        row.connect_active_notify(move |_| changed(&p));
    }
    let p = page.clone();
    page.web.connect_selected_notify(move |_| changed(&p));
    let p = page.clone();
    page.thinking.connect_selected_notify(move |_| changed(&p));
    let p = page.clone();
    page.model.connect_changed(move |_| changed(&p));
    let p = page.clone();
    page.endpoint.connect_changed(move |_| changed(&p));
    let p = page.clone();
    page.key.connect_apply(move |row| {
        let key = row.text().trim().to_string();
        // Never left in the field.
        row.set_text("");
        if key.is_empty() {
            return;
        }
        let p = p.clone();
        glib::spawn_future_local(async move {
            let result = p.source.keyring().store(p.provider(), &key).await;
            drop(key);
            if let Err(e) = result {
                p.key_state.set_title(&e);
            }
            show_key_state(&p).await;
            // A new key: the provider's list again (AI8e F2).
            list_models(&p, false);
        });
    });
    let p = page.clone();
    page.local_model.connect_selected_notify(move |row| {
        if p.quiet.get() {
            return;
        }
        if let Some(m) = p.local_models.borrow().get(row.selected() as usize) {
            p.model.set_text(m);
        }
    });
    let p = page.clone();
    page.read_all.connect_active_notify(move |row| {
        if p.quiet.get() {
            return;
        }
        let on = row.is_active();
        let _ = Files::update(&p.backend.dirs().assistant_files(), |f| f.read_all = on);
        draw_files(&p);
    });
    let p = page.clone();
    add_folder.connect_clicked(move |_| choose_folder(&p, false));
    let p = page.clone();
    never.connect_clicked(move |_| choose_folder(&p, true));
    let p = page.clone();
    page.forget.connect_clicked(move |_| {
        let p = p.clone();
        glib::spawn_future_local(async move {
            let _ = p.source.keyring().forget(p.provider()).await;
            show_key_state(&p).await;
        });
    });
    refresh(&page);
    page
}

/// Saves and redraws after any change.
fn changed(page: &Rc<AgentsPage>) {
    if page.quiet.get() {
        return;
    }
    let s = page.settings();
    let (path, _) = page.source.agent_settings();
    let _ = asst::save_agents(&path, &s);
    page.saved.replace(s);
    refresh(page);
    for f in page.on_saved.borrow().iter() {
        f();
    }
}

/// "Off is a first-class choice" (D16, AG1): with the main switch off only
/// it and one line show; everything else is hidden, not greyed out.
fn refresh(page: &Rc<AgentsPage>) {
    let s = page.settings();
    let on = s.enabled;
    page.off_line.set_visible(!on);
    page.functions_group.set_visible(on);
    page.web_group.set_visible(on);
    page.assistant_group.set_visible(on);
    let provider = s.assistant.provider;
    let can_search = gm_core::assistant::can_search_web_with(
        provider,
        crate::ask_page::gimbal_search(&page.backend),
    );
    page.web.set_sensitive(can_search);
    page.web.set_subtitle(if can_search {
        "Only searching and reading web pages: no files, no programs. Without it, the assistant answers from what it learned in training, which may be out of date."
    } else {
        "This provider can't search the web through Gimbal yet: it answers from what it learned in training."
    });
    page.endpoint.set_visible(provider == Provider::Compatible);
    draw_model_choice(page);
    page.local_model.set_visible(provider == Provider::LocalAi);
    page.tools_group.set_visible(on);
    page.files_group.set_visible(on);
    page.log_group.set_visible(on);
    page.key.set_visible(provider.takes_key());
    page.key_state.set_visible(provider.takes_key());
    page.thinking.set_visible(provider.has_thinking());
    page.model.set_title(match provider {
        Provider::ClaudeCode => "Model, such as sonnet (blank: Claude Code's own choice)",
        Provider::Opencode => "Model as provider/model (blank: OpenCode's own choice)",
        _ => "Model",
    });
    page.key.set_title(if provider.needs_key() {
        "API key"
    } else {
        "API key, if the server needs one"
    });
    let a = &s.assistant;
    let missing = provider.is_agent() && !page.source.agent_found(provider);
    page.privacy.set_label(&match a.problem() {
        Some(problem) => problem,
        None if missing => format!(
            "{} isn't installed, or Gimbal can't find it. Install it and sign in to it first.",
            a.who()
        ),
        None => a.privacy_line(),
    });
    // Nothing is read while off (AG8): not even whether a key is saved.
    if on {
        let p = page.clone();
        glib::spawn_future_local(async move { show_key_state(&p).await });
        if provider == Provider::LocalAi {
            load_local_models(page);
        }
        if lists_models(provider) && page.listed_for.get() != Some(provider) {
            list_models(page, false);
        }
        load_tools(page);
        draw_files(page);
        load_log(page);
    }
}

// ------------------------------------------------------------------ AI8d

/// The tests' way to change what the page thinks is saved.
#[cfg(test)]
impl AgentsPage {
    pub fn saved_for_tests(&self, s: AgentSettings) {
        self.saved.replace(s);
    }
}

/// The tests' way to redraw the page after changing its fake director.
#[cfg(test)]
pub fn refresh_for_tests(page: &Rc<AgentsPage>) {
    refresh(page);
}

fn director<F>(page: &Rc<AgentsPage>, method: &'static str, params: serde_json::Value, then: F)
where
    F: FnOnce(&Rc<AgentsPage>, Result<serde_json::Value, String>) + 'static,
{
    let socket = page.backend.socket();
    let p = page.clone();
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || {
            DirectorClient::connect(&socket, Some(Duration::from_secs(20)))
                .and_then(|mut c| c.call_value(method, params))
                .map_err(|e| e.message)
        })
        .await
        .unwrap_or_else(|_| Err("It stopped unexpectedly.".into()));
        then(&p, r);
    });
}

/// Providers whose models are read from them (AI8e F2).
fn lists_models(p: Provider) -> bool {
    matches!(
        p,
        Provider::Compatible | Provider::Openai | Provider::Anthropic
    )
}

/// Asks the provider for its models through the director (AI8e F2).
/// `asked`: Connect, or the address applied (a missing key is said then;
/// otherwise the key row already says it).
pub fn list_models(page: &Rc<AgentsPage>, asked: bool) {
    let provider = page.provider();
    if !lists_models(provider) {
        return;
    }
    page.listed_for.set(Some(provider));
    let endpoint = page.endpoint.text().trim().to_string();
    if provider == Provider::Compatible && endpoint.is_empty() {
        page.listing.replace(None);
        page.connect_line.set_visible(false);
        draw_model_choice(page);
        return;
    }
    if provider == Provider::Compatible {
        page.connect_line.set_label("Connecting…");
        page.connect_line.set_visible(true);
    }
    page.connect.set_sensitive(false);
    let params = serde_json::json!({ "provider": provider.id(), "endpoint": endpoint });
    director(page, "assistant.models", params, move |p, r| {
        p.connect.set_sensitive(true);
        if p.provider() != provider {
            return;
        }
        match r {
            Ok(v) => {
                let models: Vec<String> = v["models"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|m| m.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let listed = v["listed"].as_bool().unwrap_or(false);
                let line = if !listed {
                    "The server answered, but didn't list its models. Type the model's name below."
                        .to_string()
                } else if models.is_empty() {
                    "The server has no models yet.".to_string()
                } else if provider == Provider::Compatible {
                    format!(
                        "Connected: {} model{}.",
                        models.len(),
                        if models.len() == 1 { "" } else { "s" }
                    )
                } else {
                    String::new()
                };
                p.connect_line.set_label(&line);
                p.connect_line.set_visible(!line.is_empty());
                // The address as it answered (with /v1 added if needed).
                if let Some(used) = v["endpoint"].as_str().filter(|e| !e.is_empty())
                    && provider == Provider::Compatible
                    && p.endpoint.text().trim() != used
                {
                    p.endpoint.set_text(used);
                }
                p.listing.replace((!models.is_empty()).then_some(models));
            }
            Err(e) => {
                p.listing.replace(None);
                let quiet = !asked && provider != Provider::Compatible;
                p.connect_line.set_label(&e);
                p.connect_line.set_visible(!quiet);
            }
        }
        draw_model_choice(p);
    });
}

/// The model rows (AI8e F2): the list when the provider gave one (the
/// default first, a saved model it no longer has marked, Other… last);
/// the typed row without a list, or after Other….
fn draw_model_choice(page: &Rc<AgentsPage>) {
    let provider = page.provider();
    let on = page.enabled.is_active();
    let list = if lists_models(provider) && page.listed_for.get() == Some(provider) {
        page.listing.borrow().clone()
    } else {
        None
    };
    let Some(mut ids) = list else {
        page.model_list.set_visible(false);
        page.model.set_visible(provider != Provider::LocalAi);
        if !lists_models(provider) {
            page.connect_line.set_visible(false);
        }
        return;
    };
    let default = provider.default_model();
    if let Some(i) = ids.iter().position(|m| m == default) {
        let d = ids.remove(i);
        ids.insert(0, d);
    }
    let typed = page.model.text().trim().to_string();
    let current = if typed.is_empty() {
        default.to_string()
    } else {
        typed
    };
    let mut shown: Vec<String> = ids.clone();
    let mut entries: Vec<Option<String>> = ids.iter().cloned().map(Some).collect();
    if !current.is_empty() && !ids.contains(&current) && !page.other.get() {
        shown.insert(0, format!("{current} (not on the server)"));
        entries.insert(0, Some(current.clone()));
    }
    shown.push("Other…".into());
    entries.push(None);
    let at = if page.other.get() {
        entries.len() - 1
    } else {
        entries
            .iter()
            .position(|e| e.as_deref() == Some(current.as_str()))
            .unwrap_or(entries.len() - 1)
    };
    // The list is rebuilt only when it changed: a pick saves, and the
    // save redraws while the drop-down is still answering its own pick.
    page.quiet.set(true);
    if *page.model_ids.borrow() != entries {
        let refs: Vec<&str> = shown.iter().map(String::as_str).collect();
        page.model_list
            .set_model(Some(&gtk::StringList::new(&refs)));
    }
    if page.model_list.selected() != at as u32 {
        page.model_list.set_selected(at as u32);
    }
    page.quiet.set(false);
    page.model_ids.replace(entries);
    page.model_list.set_visible(on);
    page.model.set_visible(on && page.other.get());
    // No model chosen yet: the first one, as Local AI does, so the
    // assistant is ready (after this redraw, not inside it).
    if current.is_empty()
        && !page.other.get()
        && let Some(first) = ids.first().cloned()
    {
        let p = page.clone();
        glib::idle_add_local_once(move || {
            if p.model.text().trim().is_empty() {
                p.model.set_text(&first);
            }
        });
    }
}

/// Local AI's models from the director (AI8e F1): the online ones; the
/// saved one stays only if Local AI has it (offline: "(not connected)"),
/// or the director isn't answering. Another provider's model name is
/// never taken over. With nothing to offer, the row says why and shows
/// Open Local AI.
fn load_local_models(page: &Rc<AgentsPage>) {
    director(page, "models", serde_json::json!({}), |p, r| {
        let saved = p.saved.borrow().model_for(Provider::LocalAi);
        let saved = saved.trim().to_string();
        let answered = r.is_ok();
        let list = r
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let named = |offline: bool| -> Vec<String> {
            list.iter()
                .filter(|m| m["offline"].as_bool().unwrap_or(false) == offline)
                .filter_map(|m| m["name"].as_str().map(str::to_string))
                .collect()
        };
        let mut names = named(false);
        let mut shown = names.clone();
        if !saved.is_empty() && !names.contains(&saved) {
            if named(true).contains(&saved) {
                names.insert(0, saved.clone());
                shown.insert(0, format!("{saved} (not connected)"));
            } else if !answered {
                names.insert(0, saved.clone());
                shown.insert(0, saved.clone());
            }
        }
        let refs: Vec<&str> = shown.iter().map(String::as_str).collect();
        p.quiet.set(true);
        p.local_model.set_model(Some(&gtk::StringList::new(&refs)));
        let at = names.iter().position(|n| *n == saved);
        p.local_model
            .set_selected(at.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
        p.local_model.set_subtitle(if !answered {
            "Local AI isn't running. Open Local AI to start it."
        } else if names.is_empty() {
            "No model yet: install one in Local AI."
        } else {
            ""
        });
        p.open_local.set_visible(!answered || names.is_empty());
        p.local_models.replace(names.clone());
        p.quiet.set(false);
        if at.is_none() {
            match names.first() {
                // A first pick: the first model, so the assistant is ready.
                Some(first) => {
                    p.local_model.set_selected(0);
                    p.model.set_text(first);
                }
                // A name Local AI doesn't have isn't kept.
                None if answered && !p.model.text().is_empty() => p.model.set_text(""),
                None => {}
            }
        }
    });
}

/// The tools the assistant may use: every tool on the tools address, with
/// the `gimbal` app's switch.
fn load_tools(page: &Rc<AgentsPage>) {
    director(
        page,
        "tools.list",
        serde_json::json!({ "app": gimbal_ai::tools::ASSISTANT_APP, "all": true }),
        |p, r| {
            for (_, row) in p.tools_rows.take() {
                p.tools_group.remove(&row);
            }
            let tools = match r {
                Ok(v) => v["tools"].as_array().cloned().unwrap_or_default(),
                Err(_) => {
                    p.tools_line.set_label(
                        "Gimbal's AI service isn't running yet: the tools show once it is.",
                    );
                    p.tools_line.set_visible(true);
                    return;
                }
            };
            p.tools_line
                .set_label("Set up web search and other tools in Tools.");
            p.tools_line.set_visible(tools.is_empty());
            let mut rows = Vec::new();
            for t in tools {
                let name = t["name"].as_str().unwrap_or("").to_string();
                let row = adw::SwitchRow::builder()
                    .title(t["title"].as_str().unwrap_or(&name))
                    .subtitle(&name)
                    .active(t["enabled"].as_bool().unwrap_or(false))
                    .build();
                row.set_widget_name(&format!("agent-assistant-tool-{name}"));
                let (dirs, n) = (p.backend.dirs(), name.clone());
                row.connect_active_notify(move |r| {
                    let on = r.is_active();
                    let _ = gimbal_ai::tools::Tools::update(&dirs.tools(), |cfg| {
                        cfg.set_tool(gimbal_ai::tools::ASSISTANT_APP, &n, on)
                    });
                });
                p.tools_group.add(&row);
                rows.push((name, row));
            }
            p.tools_rows.replace(rows);
        },
    );
}

fn access_words(a: Access) -> &'static str {
    match a {
        Access::Read => "Read only",
        Access::Write => "Read and change",
        Access::Never => "Never change",
    }
}

/// The read-all switch's words, the folders and the never-read list.
pub fn draw_files(page: &Rc<AgentsPage>) {
    let files = Files::load(&page.backend.dirs().assistant_files());
    let a = page.saved.borrow().assistant.clone();
    let goes = if a.provider == Provider::LocalAi || a.is_local() {
        "What it reads stays on this computer.".to_string()
    } else {
        format!("What it reads is sent to {}.", a.who())
    };
    page.read_all.set_subtitle(&format!(
        "Read-only. It never reads your keys, passwords, browser data or the other secrets Gimbal keeps from it, but a secret saved in an ordinary file can still be read. {goes}"
    ));
    page.quiet.set(true);
    page.read_all.set_active(files.read_all);
    page.quiet.set(false);
    while let Some(c) = page.folders_box.first_child() {
        page.folders_box.remove(&c);
    }
    let mut any = false;
    for f in &files.folders {
        any = true;
        let row = adw::ActionRow::builder()
            .title(f.path.display().to_string())
            .subtitle(access_words(f.access))
            .build();
        row.set_widget_name(&format!("agent-assistant-folder-{}", f.path.display()));
        let remove = gtk::Button::builder()
            .label("Remove")
            .valign(gtk::Align::Center)
            .build();
        let (p, path) = (page.clone(), f.path.clone());
        remove.connect_clicked(move |_| {
            let _ = Files::update(&p.backend.dirs().assistant_files(), |x| {
                x.remove_folder(&path)
            });
            draw_files(&p);
        });
        row.add_suffix(&remove);
        page.folders_box.append(&row);
    }
    for n in &files.never_read {
        any = true;
        let row = adw::ActionRow::builder()
            .title(n.display().to_string())
            .subtitle("Never read")
            .build();
        let remove = gtk::Button::builder()
            .label("Remove")
            .valign(gtk::Align::Center)
            .build();
        let (p, path) = (page.clone(), n.clone());
        remove.connect_clicked(move |_| {
            let _ = Files::update(&p.backend.dirs().assistant_files(), |x| {
                x.never_read.retain(|q| *q != path)
            });
            draw_files(&p);
        });
        row.add_suffix(&remove);
        page.folders_box.append(&row);
    }
    page.folders_box.set_visible(any);
}

/// "Add a folder…" (then Read only or Read and change) and "Never let it
/// read…".
fn choose_folder(page: &Rc<AgentsPage>, never: bool) {
    let dialog = gtk::FileDialog::builder()
        .title(if never {
            "Never let the assistant read"
        } else {
            "Give the assistant a folder"
        })
        .build();
    let window = page.root.root().and_downcast::<gtk::Window>();
    let p = page.clone();
    dialog.select_folder(window.as_ref(), None::<&gio::Cancellable>, move |r| {
        let Some(path) = r.ok().and_then(|f| f.path()) else {
            return;
        };
        if never {
            add_never_read(&p, &path);
        } else {
            ask_folder_access(&p, &path);
        }
    });
}

pub fn add_never_read(page: &Rc<AgentsPage>, path: &Path) {
    let path = path.to_path_buf();
    let _ = Files::update(&page.backend.dirs().assistant_files(), |f| {
        if !f.never_read.contains(&path) {
            f.never_read.push(path.clone());
        }
    });
    draw_files(page);
}

fn ask_folder_access(page: &Rc<AgentsPage>, path: &Path) {
    let d = adw::AlertDialog::builder()
        .heading(format!("What may the assistant do in {}?", path.display()))
        .body("Read and change: it still shows you every change first.")
        .build();
    d.set_widget_name("agent-assistant-folder-dialog");
    d.add_response("cancel", "Cancel");
    d.add_response("read", "Read only");
    d.add_response("write", "Read and change");
    d.set_response_appearance("read", adw::ResponseAppearance::Suggested);
    let (p, path) = (page.clone(), path.to_path_buf());
    d.connect_response(None, move |_, r| match r {
        "read" => add_folder(&p, &path, Access::Read),
        "write" => add_folder(&p, &path, Access::Write),
        _ => {}
    });
    d.present(Some(&page.root));
}

pub fn add_folder(page: &Rc<AgentsPage>, path: &Path, access: Access) {
    let _ = Files::update(&page.backend.dirs().assistant_files(), |f| {
        f.set_folder(path, access)
    });
    draw_files(page);
}

fn log_words(l: &serde_json::Value) -> String {
    let path = l["path"].as_str().unwrap_or("");
    match l["kind"].as_str().unwrap_or("") {
        "file-read" => format!("Read {path}"),
        "file-list" => format!("Looked in {path}"),
        "file-search" => format!("Searched {path}"),
        "file-write" => format!("Changed {path}"),
        "file-undo" => format!("Undid a change to {path}"),
        "file-refused" => format!("Not allowed: {path}"),
        _ => path.to_string(),
    }
}

/// The last 200 file lines, newest first; a change has Undo.
pub fn load_log(page: &Rc<AgentsPage>) {
    director(page, "assistant.log", serde_json::json!({}), |p, r| {
        while let Some(c) = p.log_box.first_child() {
            p.log_box.remove(&c);
        }
        let lines = r
            .ok()
            .and_then(|v| v["lines"].as_array().cloned())
            .unwrap_or_default();
        p.log_group.set_description(Some(if lines.is_empty() {
            "Nothing yet. Only which file and when: never what's in it."
        } else {
            "The newest first. Only which file and when: never what's in it."
        }));
        for l in lines {
            let row = adw::ActionRow::builder()
                .title(log_words(&l))
                .subtitle(l["time"].as_str().unwrap_or(""))
                .title_lines(0)
                .build();
            if l["kind"] == "file-write" && l["can_undo"].as_bool().unwrap_or(false) {
                let undo = l["undo"].as_str().unwrap_or("").to_string();
                let b = gtk::Button::builder()
                    .label("Undo")
                    .valign(gtk::Align::Center)
                    .build();
                b.set_widget_name(&format!("agent-assistant-undo-{undo}"));
                let p2 = p.clone();
                b.connect_clicked(move |_| undo_change(&p2, &undo, false));
                row.add_suffix(&b);
            }
            p.log_box.append(&row);
        }
        p.log_box.set_visible(p.log_box.first_child().is_some());
    });
}

/// Undo: puts the old file back. A file changed since asks first.
pub fn undo_change(page: &Rc<AgentsPage>, undo: &str, force: bool) {
    let u = undo.to_string();
    director(
        page,
        "assistant.undo",
        serde_json::json!({ "undo": undo, "force": force }),
        move |p, r| match r {
            Ok(v) if v["changed_since"].as_bool().unwrap_or(false) => {
                let d = adw::AlertDialog::builder()
                    .heading("The file changed since")
                    .body(format!(
                        "{} was changed after the assistant changed it. Undo puts back the file as it was before the assistant's change, losing the later changes.",
                        v["path"].as_str().unwrap_or("")
                    ))
                    .build();
                d.set_widget_name("agent-assistant-undo-dialog");
                d.add_response("cancel", "Cancel");
                d.add_response("undo", "Undo anyway");
                d.set_response_appearance("undo", adw::ResponseAppearance::Destructive);
                let p2 = p.clone();
                d.connect_response(Some("undo"), move |_, _| undo_change(&p2, &u, true));
                d.present(Some(&p.root));
            }
            Ok(_) => load_log(p),
            Err(e) => p.log_group.set_description(Some(e.as_str())),
        },
    );
}

async fn show_key_state(page: &Rc<AgentsPage>) {
    let has = page.source.keyring().load(page.provider()).await.is_some();
    page.key_state.set_title(if has {
        "A key is saved in the keyring"
    } else {
        "No key saved"
    });
    page.forget.set_visible(has);
}
