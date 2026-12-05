// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Assistant (gimbal-manager-prompts/SCOPE-APPS.md, P6c3): the
//! opt-in AI model for install commands. The provider, model and server
//! address go in `~/.config/gimbal-manager/assistant.json`; the API key goes
//! in the desktop keyring and the field is cleared once it's saved. Claude
//! Code and OpenCode (P6c3b) keep their own sign-in, so they have no key or
//! address rows.

use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::assistant::{Provider, Settings, Thinking};
use gm_system::assistant::{self as asst, Keyring};

use crate::apps_page::Source;

impl Source {
    pub fn assistant_settings(&self) -> PathBuf {
        match self {
            Source::System => asst::settings_path(),
            Source::Fake(dir) => dir.join("assistant.json"),
        }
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
pub struct AssistantPage {
    pub root: adw::PreferencesPage,
    pub enabled: adw::SwitchRow,
    pub provider: adw::ComboRow,
    pub model: adw::EntryRow,
    pub endpoint: adw::EntryRow,
    pub thinking: adw::ComboRow,
    pub key: adw::PasswordEntryRow,
    pub key_state: adw::ActionRow,
    pub forget: gtk::Button,
    pub privacy: gtk::Label,
    /// "Let the assistant search the web" (P5d, U10): the saved "Always
    /// allow". Shown for providers that can.
    pub web: adw::SwitchRow,
    pub source: Source,
}

impl AssistantPage {
    fn provider(&self) -> Provider {
        Provider::ALL
            .get(self.provider.selected() as usize)
            .copied()
            .unwrap_or_default()
    }

    /// The settings as the page shows them.
    pub fn settings(&self) -> Settings {
        let provider = self.provider();
        let model = self.model.text().trim().to_string();
        Settings {
            enabled: self.enabled.is_active(),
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
            web: self.web.is_active(),
        }
    }
}

pub fn build(source: Source) -> Rc<AssistantPage> {
    let saved = asst::load_settings(&source.assistant_settings());
    let enabled = adw::SwitchRow::builder()
        .title("Use an assistant")
        .subtitle("An AI model suggests what to do with install-script lines Gimbal can't translate, and where an imported app publishes its updates. Gimbal checks every suggestion, and you choose which to use.")
        .active(saved.enabled)
        .build();
    let labels: Vec<&str> = Provider::ALL.iter().map(|p| p.label()).collect();
    let provider = adw::ComboRow::builder()
        .title("Provider")
        .model(&gtk::StringList::new(&labels))
        .selected(
            Provider::ALL
                .iter()
                .position(|p| *p == saved.provider)
                .unwrap_or(0) as u32,
        )
        .build();
    let model = adw::EntryRow::builder()
        .title("Model")
        .text(saved.model())
        .build();
    let endpoint = adw::EntryRow::builder()
        .title("Server address, such as http://127.0.0.1:11434/v1")
        .text(&saved.endpoint)
        .build();
    let thinking_labels: Vec<&str> = Thinking::ALL.iter().map(|t| t.label()).collect();
    let thinking = adw::ComboRow::builder()
        .title("Thinking before it answers")
        .subtitle("Matching packages needs little thought. More thinking can take minutes on a local model.")
        .model(&gtk::StringList::new(&thinking_labels))
        .selected(
            Thinking::ALL
                .iter()
                .position(|t| *t == saved.thinking)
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

    let group = adw::PreferencesGroup::builder()
        .title("Assistant")
        .description("Off until you turn it on. Gimbal never runs what the assistant writes: it only fills in a list of packages and settings, and Gimbal checks each one against Gimbal OS's own software.")
        .build();
    group.add(&enabled);
    group.add(&provider);
    group.add(&model);
    group.add(&endpoint);
    group.add(&thinking);
    group.add(&key);
    group.add(&key_state);
    group.add(&privacy);
    let web = adw::SwitchRow::builder()
        .title("Let the assistant search the web")
        .subtitle("Without asking each time. It can search and read web pages, nothing else: no files, no programs. Off, it asks first, or answers from what it learned in training.")
        .active(saved.web)
        .build();
    group.add(&web);
    let root = adw::PreferencesPage::new();
    root.add(&group);

    let page = Rc::new(AssistantPage {
        root,
        enabled,
        provider,
        model,
        endpoint,
        thinking,
        key,
        key_state,
        forget,
        privacy,
        web,
        source,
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
    let p = page.clone();
    page.enabled.connect_active_notify(move |_| changed(&p));
    let p = page.clone();
    page.web.connect_active_notify(move |_| changed(&p));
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
fn changed(page: &Rc<AssistantPage>) {
    let _ = asst::save_settings(&page.source.assistant_settings(), &page.settings());
    refresh(page);
}

fn refresh(page: &Rc<AssistantPage>) {
    let s = page.settings();
    let provider = s.provider;
    page.endpoint.set_visible(provider == Provider::Compatible);
    page.key.set_visible(provider.takes_key());
    page.key_state.set_visible(provider.takes_key());
    page.thinking.set_visible(provider.has_thinking());
    page.web
        .set_visible(gm_core::assistant::can_search_web(provider));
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
    let missing = provider.is_agent() && !page.source.agent_found(provider);
    page.privacy.set_label(&match s.problem() {
        Some(problem) => problem,
        None if missing => format!(
            "{} isn't installed, or Gimbal can't find it. Install it and sign in to it first.",
            s.who()
        ),
        None => s.privacy_line(),
    });
    for w in [
        page.provider.upcast_ref::<gtk::Widget>(),
        page.model.upcast_ref(),
        page.endpoint.upcast_ref(),
        page.thinking.upcast_ref(),
        page.key.upcast_ref(),
        page.key_state.upcast_ref(),
    ] {
        w.set_sensitive(s.enabled);
    }
    let p = page.clone();
    glib::spawn_future_local(async move { show_key_state(&p).await });
}

async fn show_key_state(page: &Rc<AssistantPage>) {
    let has = page.source.keyring().load(page.provider()).await.is_some();
    page.key_state.set_title(if has {
        "A key is saved in the keyring"
    } else {
        "No key saved"
    });
    page.forget.set_visible(has);
}
