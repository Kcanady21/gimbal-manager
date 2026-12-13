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

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::agents::{self, AgentSettings, Web};
use gm_core::assistant::{Provider, Settings, Thinking};
use gm_system::assistant::{self as asst, Keyring};

use crate::apps_page::Source;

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
    pub source: Source,
    /// While the page sets its own rows (turning the main switch on turns
    /// every function on), their change handlers don't save.
    quiet: std::cell::Cell<bool>,
    saved: RefCell<AgentSettings>,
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
        s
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
        .build();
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
        .description("The model that answers. Gimbal never runs what it writes: it only fills in a list of packages and settings, and Gimbal checks each one against Gimbal OS's own software.")
        .build();
    assistant_group.add(&provider);
    assistant_group.add(&model);
    assistant_group.add(&endpoint);
    assistant_group.add(&thinking);
    assistant_group.add(&key);
    assistant_group.add(&key_state);
    assistant_group.add(&privacy);

    let root = adw::PreferencesPage::new();
    root.add(&main_group);
    root.add(&functions_group);
    root.add(&web_group);
    root.add(&assistant_group);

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
        source,
        quiet: std::cell::Cell::new(false),
        saved: RefCell::new(saved),
    });
    // A new provider starts from its own default model.
    let p = page.clone();
    page.provider.connect_selected_notify(move |_| {
        p.model.set_text(p.provider().default_model());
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
        });
    });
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
    let can_search = gm_core::assistant::can_search_web(provider);
    page.web.set_sensitive(can_search);
    page.web.set_subtitle(if can_search {
        "Only searching and reading web pages: no files, no programs. Without it, the assistant answers from what it learned in training, which may be out of date."
    } else {
        "This provider can't search the web through Gimbal yet: it answers from what it learned in training."
    });
    page.endpoint.set_visible(provider == Provider::Compatible);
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
    }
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
