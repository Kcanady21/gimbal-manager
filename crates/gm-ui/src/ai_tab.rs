// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI tab (gimbal-manager-prompts/SCOPE-AI.md, AI1 + AI2): Gimbal
//! Manager's fourth top-bar tab, after Settings, Store and Library (AI-D1).
//! A sidebar of sections, like Settings':
//! - **Ask** (AI8d): questions to Gimbal's assistant (`ask_page`), shown
//!   only while D16's `ask` function may run;
//! - **Assistant**: the AI & Agents page (`agents_page`, D16), with the "Use
//!   AI and agents" switch at its top;
//! - **Local AI**: every model and engine on the computer (`local_ai_page`,
//!   AI2 + AI3).
//!
//! With AI off (AI-D2) the sidebar is hidden and the tab shows the Assistant
//! page, which then shows only the switch and its line; the tab stays,
//! because it is how AI is turned on. Turning AI on shows the sidebar. (An
//! overlay split view, unlike Settings' navigation one, because its sidebar
//! can be hidden whole.)

use std::rc::Rc;

use adw::prelude::*;

use crate::agents_page::{self, AgentsPage};
use crate::ai_tools::{self, AiTools};
use crate::apps_page::Source;
use crate::ask_page::{self, AskPage};
use crate::local_ai_page::{self, LocalAi};

/// The tab's name in the window's `ViewStack`.
pub const NAME: &str = "ai";
/// The tab's title in the header's switcher.
pub const TITLE: &str = "AI";
/// Adwaita's star (adwaita-icon-theme 51, which Gimbal ships).
pub const ICON: &str = "star-new-symbolic";

pub struct AiTab {
    /// What the `ViewStack` shows for the tab.
    pub root: gtk::Widget,
    pub split: adw::OverlaySplitView,
    /// The sections, and what each shows.
    pub sidebar: gtk::ListBox,
    /// The Ask page (AI8d), first, only while `ask` may run.
    pub ask_row: gtk::ListBoxRow,
    pub assistant_row: gtk::ListBoxRow,
    pub local_row: gtk::ListBoxRow,
    pub tools_row: gtk::ListBoxRow,
    pub content: gtk::Stack,
    /// The Assistant section: the AI & Agents page.
    pub agents: Rc<AgentsPage>,
    /// The Local AI section.
    pub local: Rc<LocalAi>,
    /// The Tools section (AI8).
    pub tools: Rc<AiTools>,
    /// The Ask page (AI8d).
    pub ask: Rc<AskPage>,
}

fn sidebar_row(icon: &str, title: &str, name: &str) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.set_margin_top(10);
    line.set_margin_bottom(10);
    line.set_margin_start(6);
    line.append(&gtk::Image::from_icon_name(icon));
    line.append(&gtk::Label::new(Some(title)));
    let row = gtk::ListBoxRow::builder().child(&line).build();
    row.set_widget_name(name);
    row
}

pub fn build(source: Source) -> Rc<AiTab> {
    let agents = agents_page::build(source.clone());
    let local = local_ai_page::build(source.clone());
    let ask = ask_page::build(source.clone(), local.backend.clone());
    let tools = ai_tools::build(source);
    tools.local.replace(Some(local.clone()));
    let content = gtk::Stack::new();
    content.add_named(&ask.root, Some("ask"));
    content.add_named(&agents.root, Some("assistant"));
    content.add_named(&local.root, Some("local"));
    content.add_named(&tools.root, Some("tools"));
    // The tab opens on Assistant (Ask is first in the sidebar, not the
    // first page shown).
    content.set_visible_child_name("assistant");
    let sidebar = gtk::ListBox::new();
    sidebar.add_css_class("navigation-sidebar");
    sidebar.set_widget_name("agent-ai-sidebar");
    let ask_row = sidebar_row("dialog-question-symbolic", "Ask", "agent-ask-row");
    let assistant_row = sidebar_row(
        "dialog-information-symbolic",
        "Assistant",
        "agent-ai-assistant",
    );
    let local_row = sidebar_row("computer-symbolic", "Local AI", "agent-local-row");
    let tools_row = sidebar_row(
        "applications-utilities-symbolic",
        "Tools",
        "agent-tools-row",
    );
    sidebar.append(&ask_row);
    sidebar.append(&assistant_row);
    sidebar.append(&local_row);
    sidebar.append(&tools_row);
    sidebar.select_row(Some(&assistant_row));
    let side = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&sidebar)
        .build();
    let split = adw::OverlaySplitView::builder()
        .sidebar(&side)
        .content(&content)
        .min_sidebar_width(180.0)
        .max_sidebar_width(240.0)
        .build();
    let tab = Rc::new(AiTab {
        root: split.clone().upcast(),
        split,
        sidebar,
        ask_row,
        assistant_row,
        local_row,
        tools_row,
        content,
        agents,
        local,
        tools,
        ask,
    });
    {
        let t = Rc::downgrade(&tab);
        tab.sidebar.connect_row_selected(move |_, row| {
            let Some(t) = t.upgrade() else { return };
            if row == Some(&t.ask_row) && ask_allowed(&t) {
                t.content.set_visible_child_name("ask");
                ask_page::refresh(&t.ask);
            } else if row == Some(&t.local_row) && on(&t) {
                t.content.set_visible_child_name("local");
                local_ai_page::shown(&t.local);
            } else if row == Some(&t.tools_row) && on(&t) {
                t.content.set_visible_child_name("tools");
                ai_tools::refresh(&t.tools);
                // Connect… for OpenCode gives its model list; look for
                // models if Local AI hasn't looked yet.
                let need_scan = t.local.found.borrow().as_ref().is_none_or(|f| !f.done);
                if need_scan {
                    local_ai_page::scan(&t.local);
                }
            } else {
                t.content.set_visible_child_name("assistant");
            }
        });
    }
    // Any saved change (a function switched off, another provider, the
    // Local AI model picked once the director answered): the Ask row
    // follows (AI8e F1).
    {
        let t = Rc::downgrade(&tab);
        tab.agents.on_saved(move || {
            if let Some(t) = t.upgrade() {
                refresh(&t);
                ask_page::refresh(&t.ask);
            }
        });
    }
    {
        let t = Rc::downgrade(&tab);
        tab.agents.on_open_local(move || {
            if let Some(t) = t.upgrade() {
                show_local(&t);
            }
        });
    }
    {
        let t = Rc::downgrade(&tab);
        tab.agents.enabled.connect_active_notify(move |_| {
            if let Some(t) = t.upgrade() {
                refresh(&t);
                // AI4 (D16): the director stops with AI off.
                local_ai_page::ai_switched(&t.local);
                ai_tools::ai_switched(&t.tools);
            }
        });
    }
    refresh(&tab);
    tab
}

fn on(tab: &AiTab) -> bool {
    tab.agents.enabled.is_active()
}

/// D16: Ask shows only while its function may run.
fn ask_allowed(tab: &AiTab) -> bool {
    on(tab)
        && tab
            .agents
            .source
            .agent_allowed(gm_core::agents::ASK)
            .is_some()
}

/// AI off: no sidebar, the Assistant page (only its switch). AI on: the
/// sidebar.
pub fn refresh(tab: &AiTab) {
    let on = on(tab);
    tab.split.set_show_sidebar(on);
    tab.split.set_enable_show_gesture(on);
    tab.split.set_enable_hide_gesture(on);
    let ask = ask_allowed(tab);
    tab.ask_row.set_visible(ask);
    if !ask && tab.sidebar.selected_row().as_ref() == Some(&tab.ask_row) {
        tab.sidebar.select_row(Some(&tab.assistant_row));
    }
    if !on {
        tab.sidebar.select_row(Some(&tab.assistant_row));
        tab.content.set_visible_child_name("assistant");
    }
}

/// The Ask page (AI8d), for tests and links into it.
#[cfg_attr(not(test), allow(dead_code))]
pub fn show_ask(tab: &AiTab) {
    if ask_allowed(tab) {
        tab.sidebar.select_row(Some(&tab.ask_row));
    }
}

/// The Local AI section (search's result, `--ai` doesn't open it).
pub fn show_local(tab: &AiTab) {
    if on(tab) {
        tab.sidebar.select_row(Some(&tab.local_row));
    }
}

/// The Tools section (AI8), for tests and links into it.
#[cfg_attr(not(test), allow(dead_code))]
pub fn show_tools(tab: &AiTab) {
    if on(tab) {
        tab.sidebar.select_row(Some(&tab.tools_row));
    }
}
