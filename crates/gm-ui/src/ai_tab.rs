// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI tab (gimbal-manager-prompts/SCOPE-AI.md, AI1): Gimbal Manager's
//! fourth top-bar tab, after Settings, Store and Library (AI-D1). Its first
//! section, Assistant, is the AI & Agents page (`agents_page`, D16), moved
//! here from the Settings sidebar as it was. With AI off the page shows only
//! the "Use AI and agents" switch and its line (AI-D2): the tab stays,
//! because it is how AI is turned on.

use std::rc::Rc;

use crate::agents_page::{self, AgentsPage};
use crate::apps_page::Source;

/// The tab's name in the window's `ViewStack`.
pub const NAME: &str = "ai";
/// The tab's title in the header's switcher.
pub const TITLE: &str = "AI";
/// Adwaita's star (adwaita-icon-theme 51, which Gimbal ships).
pub const ICON: &str = "star-new-symbolic";

pub struct AiTab {
    /// What the `ViewStack` shows for the tab.
    pub root: gtk::Widget,
    /// The Assistant section: the AI & Agents page.
    pub agents: Rc<AgentsPage>,
}

pub fn build(source: Source) -> Rc<AiTab> {
    let agents = agents_page::build(source);
    Rc::new(AiTab {
        root: agents.root.clone().into(),
        agents,
    })
}
