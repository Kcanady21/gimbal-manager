// SPDX-License-Identifier: GPL-3.0-or-later
//! The welcome (gimbal-manager-prompts/M29-welcome.md): its file, which
//! says whether it opens at login (WL1, CachyOS-style: at every login while
//! its switch is on), whether the walk-through was done, and which release's
//! notes were last seen (WL7); and Gimbal OS's changelog, read for What's
//! new. No I/O.

use serde::{Deserialize, Serialize};

/// `~/.config/gimbal/welcome.json`, relative to the config folder.
pub const FILE_NAME: &str = "gimbal/welcome.json";

/// Where gimbal-nix ships the changelog (`environment.etc`).
pub const CHANGELOG: &str = "/etc/gimbal/CHANGELOG.md";

/// The welcome's file. A missing or unreadable file means: open at login,
/// the walk-through not done, nothing seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WelcomeFile {
    #[serde(default = "yes")]
    pub show_at_login: bool,
    #[serde(default)]
    pub walked: bool,
    /// The newest release heading the person has opened What's new on.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub seen_release: String,
}

fn yes() -> bool {
    true
}

impl Default for WelcomeFile {
    fn default() -> Self {
        WelcomeFile {
            show_at_login: true,
            walked: false,
            seen_release: String::new(),
        }
    }
}

impl WelcomeFile {
    pub fn parse(text: Option<&str>) -> WelcomeFile {
        text.and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// The home page (after the walk-through) or the walk-through.
    pub fn opens_home(&self) -> bool {
        self.walked
    }
}

/// One line of a release's notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A `### heading` inside a release.
    Heading(String),
    /// A bullet, with its depth (0 for `- `, 1 for `  - `).
    Bullet(usize, String),
    Text(String),
}

/// One release (a `## ` section), newest first in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// The heading as written: "Dec 8, 2026 · Gimbal Manager 0.37.2".
    pub title: String,
    pub lines: Vec<Line>,
}

/// The changelog's releases, in the file's order (newest first). The text
/// before the first `## ` is the file's own introduction and is left out.
pub fn parse_changelog(text: &str) -> Vec<Release> {
    let mut out: Vec<Release> = Vec::new();
    let mut para = String::new();
    let flush = |para: &mut String, out: &mut Vec<Release>| {
        if !para.is_empty() {
            if let Some(r) = out.last_mut() {
                r.lines.push(Line::Text(std::mem::take(para)));
            }
            para.clear();
        }
    };
    for raw in text.lines() {
        let line = raw.trim_end();
        if let Some(title) = line.strip_prefix("## ") {
            flush(&mut para, &mut out);
            out.push(Release {
                title: title.trim().to_string(),
                lines: Vec::new(),
            });
            continue;
        }
        if out.is_empty() {
            continue;
        }
        if let Some(h) = line.strip_prefix("### ") {
            flush(&mut para, &mut out);
            out.last_mut()
                .unwrap()
                .lines
                .push(Line::Heading(h.trim().to_string()));
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let body = line.trim_start();
        if let Some(item) = body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
            flush(&mut para, &mut out);
            out.last_mut()
                .unwrap()
                .lines
                .push(Line::Bullet(indent / 2, item.trim().to_string()));
            continue;
        }
        if body.is_empty() {
            flush(&mut para, &mut out);
            continue;
        }
        // A wrapped bullet continues the last bullet; otherwise a paragraph.
        if para.is_empty()
            && indent > 0
            && let Some(Line::Bullet(_, last)) = out.last_mut().unwrap().lines.last_mut()
        {
            last.push(' ');
            last.push_str(body);
            continue;
        }
        if !para.is_empty() {
            para.push(' ');
        }
        para.push_str(body);
    }
    flush(&mut para, &mut out);
    out
}

/// Pango markup for one line's text: `**bold**` and `` `code` ``, the rest
/// escaped.
pub fn markup(text: &str) -> String {
    let mut out = String::new();
    let mut bold = false;
    let mut code = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' if !code && chars.peek() == Some(&'*') => {
                chars.next();
                out.push_str(if bold { "</b>" } else { "<b>" });
                bold = !bold;
            }
            '`' => {
                out.push_str(if code { "</tt>" } else { "<tt>" });
                code = !code;
            }
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    if code {
        out.push_str("</tt>");
    }
    if bold {
        out.push_str("</b>");
    }
    out
}

/// Whether What's new has something the person hasn't opened: the newest
/// release isn't the one they last saw.
pub fn has_new(file: &WelcomeFile, releases: &[Release]) -> bool {
    releases
        .first()
        .is_some_and(|r| r.title != file.seen_release)
}

/// The person's own keys for an action, for the tour's words (WL6): the
/// first keyboard shortcut whose action contains `needle`, one with Super
/// first; `None` when it has no shortcut.
pub fn keys_for(
    defaults: &str,
    changes: &crate::shortcuts::Changes,
    needle: &str,
) -> Option<String> {
    let rows = crate::shortcuts::rows(defaults, changes);
    let mut found: Vec<&crate::shortcuts::Combo> = rows
        .iter()
        .filter(|r| r.kind == "bind" && r.action.contains(needle))
        .filter_map(|r| r.keys.as_ref())
        .collect();
    found.sort_by_key(|c| !c.mods.contains(&crate::shortcuts::Mod::Super));
    found.first().map(|c| c.words())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_means_show_at_login() {
        let f = WelcomeFile::parse(None);
        assert!(f.show_at_login && !f.walked && f.seen_release.is_empty());
        assert_eq!(WelcomeFile::parse(Some("not json")), WelcomeFile::default());
        let off = WelcomeFile::parse(Some(r#"{"show_at_login":false,"walked":true}"#));
        assert!(!off.show_at_login && off.opens_home());
        let back = WelcomeFile::parse(Some(&off.to_json()));
        assert_eq!(back, off);
        // An older file without the switch: on.
        assert!(WelcomeFile::parse(Some(r#"{"walked":true}"#)).show_at_login);
    }

    const LOG: &str = concat!(
        "# Gimbal OS changes\n\nIntro text.\n\n",
        "## Dec 8, 2026 · Gimbal Manager 0.37.2\n\n",
        "- **Gimbal Layouts** on the bar: switch\n",
        "  this workspace's layout.\n",
        "  - Right click opens `--windows`.\n\n",
        "### Fixed\n- Fewer <extra> apps.\n\n",
        "## Dec 7, 2026 · 0.31.0\n\nWindows settings.\nAnd more.\n",
    );

    #[test]
    fn the_changelog_reads_releases_newest_first() {
        let r = parse_changelog(LOG);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].title, "Dec 8, 2026 · Gimbal Manager 0.37.2");
        assert_eq!(
            r[0].lines,
            vec![
                Line::Bullet(
                    0,
                    "**Gimbal Layouts** on the bar: switch this workspace's layout.".into()
                ),
                Line::Bullet(1, "Right click opens `--windows`.".into()),
                Line::Heading("Fixed".into()),
                Line::Bullet(0, "Fewer <extra> apps.".into()),
            ]
        );
        assert_eq!(
            r[1].lines,
            vec![Line::Text("Windows settings. And more.".into())]
        );
        assert!(parse_changelog("no releases here").is_empty());
    }

    #[test]
    fn the_tour_names_the_persons_own_keys() {
        let defaults = "bind=Alt,space,spawn,noctalia msg panel-toggle launcher\n\
bind=SUPER,space,spawn,noctalia msg panel-toggle launcher\n\
bind=SUPER,slash,spawn,gimbal-manager --shortcuts\n";
        let none = crate::shortcuts::Changes::parse(None);
        let launcher = keys_for(defaults, &none, "panel-toggle launcher").unwrap();
        assert!(launcher.contains("Super"), "{launcher}");
        assert!(keys_for(defaults, &none, "--shortcuts").is_some());
        assert_eq!(keys_for(defaults, &none, "killclient"), None);
    }

    #[test]
    fn markup_escapes_and_bolds() {
        assert_eq!(
            markup("**Gimbal** <b> & `x<y`"),
            "<b>Gimbal</b> &lt;b&gt; &amp; <tt>x&lt;y</tt>"
        );
        assert_eq!(markup("**open"), "<b>open</b>");
    }

    #[test]
    fn whats_new_is_new_until_the_newest_release_is_seen() {
        let r = parse_changelog(LOG);
        let mut f = WelcomeFile::default();
        assert!(has_new(&f, &r));
        f.seen_release = r[0].title.clone();
        assert!(!has_new(&f, &r));
        assert!(!has_new(&f, &[]));
    }
}
