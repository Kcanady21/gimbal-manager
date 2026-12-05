// SPDX-License-Identifier: GPL-3.0-or-later
//! Flathub's app catalog (gimbal-manager-prompts/P5b-flatpaks-and-search.md,
//! F8 and F10): the AppStream XML that Flatpak keeps beside the remote
//! (`/var/lib/flatpak/appstream/flathub/x86_64/active/appstream.xml`, about
//! 50 MB), read in one streaming pass into a short list of desktop apps.
//! No I/O beyond the reader it's handed.

use std::io::BufRead;

use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

/// One desktop app in Flathub's catalog.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CatalogApp {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    /// The developer's name, or empty when the catalog has none.
    #[serde(default)]
    pub developer: String,
    /// Flathub checked that the app comes from its developer.
    #[serde(default)]
    pub verified: bool,
    /// The SPDX licence, or `LicenseRef-proprietary…`.
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    /// The cached icon's file name (under `icons/128x128` or `icons/64x64`).
    #[serde(default)]
    pub icon: String,
    /// The newest release in the catalog.
    #[serde(default)]
    pub version: String,
    /// The branch of its `app/` ref, usually `stable`.
    #[serde(default)]
    pub branch: String,
}

impl CatalogApp {
    /// Open source, not, or unknown (no licence in the catalog).
    pub fn open_source(&self) -> Option<bool> {
        if self.license.trim().is_empty() {
            None
        } else {
            Some(!self.license.to_ascii_lowercase().contains("proprietary"))
        }
    }

    /// "from DEVELOPER" in plain words (F4).
    pub fn from_developer(&self) -> String {
        if self.developer.is_empty() {
            "from an unknown developer".into()
        } else {
            format!("from {}", self.developer)
        }
    }
}

/// An element being read inside a component.
#[derive(Default)]
struct Frame {
    name: String,
    /// Has `xml:lang`: a translation, never the text we show.
    translated: bool,
    kind: String,
    key: String,
    width: u32,
    scaled: bool,
    text: String,
}

fn attr(e: &quick_xml::events::BytesStart<'_>, name: &str) -> String {
    e.try_get_attribute(name)
        .ok()
        .flatten()
        .and_then(|a| {
            a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned())
        })
        .unwrap_or_default()
}

fn frame(e: &quick_xml::events::BytesStart<'_>) -> Frame {
    Frame {
        name: e.name().as_ref().to_string(),
        translated: e.try_get_attribute("xml:lang").ok().flatten().is_some(),
        kind: attr(e, "type"),
        key: attr(e, "key"),
        width: attr(e, "width").parse().unwrap_or(0),
        scaled: !attr(e, "scale").is_empty() && attr(e, "scale") != "1",
        text: String::new(),
    }
}

/// The component being read.
#[derive(Default)]
struct Building {
    app: CatalogApp,
    desktop: bool,
    is_app_bundle: bool,
    icon_width: u32,
    seen_release: bool,
}

impl Building {
    /// `stack` is the path below the component, `f` the element just closed.
    fn closed(&mut self, stack: &[Frame], f: &Frame) {
        let parent = stack.last().map(|p| p.name.as_str()).unwrap_or("");
        let text = f.text.trim();
        let a = &mut self.app;
        match (stack.len(), parent, f.name.as_str()) {
            (0, _, "id") if a.id.is_empty() => a.id = text.to_string(),
            (0, _, "name") if !f.translated => a.name = text.to_string(),
            (0, _, "summary") if !f.translated => a.summary = text.to_string(),
            (0, _, "project_license") => a.license = text.to_string(),
            (0, _, "developer_name") if !f.translated && a.developer.is_empty() => {
                a.developer = text.to_string()
            }
            (1, "developer", "name") if !f.translated => a.developer = text.to_string(),
            (0, _, "url") if f.kind == "homepage" => a.homepage = text.to_string(),
            (1, "keywords", "keyword") if !f.translated && !text.is_empty() => {
                a.keywords.push(text.to_string())
            }
            (0, _, "icon") if f.kind == "cached" && !f.scaled && !text.is_empty() => {
                // The biggest cached icon up to 128 pixels.
                let better = f.width <= 128 && f.width >= self.icon_width;
                if a.icon.is_empty() || better {
                    a.icon = text.to_string();
                    self.icon_width = f.width;
                }
            }
            (0, _, "bundle") if f.kind == "flatpak" => {
                if let Some(r) = crate::flatpak::Ref::parse(text)
                    && !r.runtime
                {
                    // The ref's id, not <id>: older entries' <id> ends in
                    // ".desktop" (org.kde.kdenlive.desktop for the app
                    // org.kde.kdenlive).
                    self.is_app_bundle = true;
                    a.id = r.id;
                    a.branch = r.branch;
                }
            }
            (1, "custom", "value") if f.key == "flathub::verification::verified" => {
                a.verified = text == "true"
            }
            _ => {}
        }
    }

    /// A `<release>` (often empty): the first one is the newest.
    fn release(&mut self, stack: &[Frame], version: String) {
        if !self.seen_release && stack.last().is_some_and(|p| p.name == "releases") {
            self.seen_release = true;
            self.app.version = version;
        }
    }
}

/// Reads Flathub's catalog: desktop apps with an `app/` bundle, in the
/// catalog's order. Translations, descriptions and screenshots are skipped.
/// A malformed file ends the read with what was found so far.
pub fn parse(reader: impl BufRead) -> Vec<CatalogApp> {
    let mut xml = quick_xml::Reader::from_reader(reader);
    // Not trimmed: "Spotify &amp; Friends" arrives as text, a reference and
    // text, and trimming each would lose the spaces. Texts are trimmed whole.
    xml.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut apps = Vec::new();
    let mut depth = 0usize;
    // Inside a component: the open elements below it.
    let mut current: Option<Building> = None;
    let mut stack: Vec<Frame> = Vec::new();
    while let Ok(event) = xml.read_event_into(&mut buf) {
        match event {
            Event::Start(e) => {
                depth += 1;
                if depth == 2 && e.name().as_ref() == "component" {
                    let kind = attr(&e, "type");
                    current = Some(Building {
                        desktop: kind == "desktop-application" || kind == "desktop",
                        ..Building::default()
                    });
                    stack.clear();
                } else if let Some(b) = current.as_mut() {
                    if e.name().as_ref() == "release" {
                        b.release(&stack, attr(&e, "version"));
                    }
                    stack.push(frame(&e));
                }
            }
            Event::Empty(e) => {
                if let Some(b) = current.as_mut()
                    && e.name().as_ref() == "release"
                {
                    b.release(&stack, attr(&e, "version"));
                }
            }
            Event::Text(t) => {
                if let Some(f) = stack.last_mut() {
                    f.text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(f) = stack.last_mut() {
                    f.text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if let Some(f) = stack.last_mut() {
                    if let Ok(Some(c)) = r.resolve_char_ref() {
                        f.text.push(c);
                    } else if let Some(s) =
                        quick_xml::escape::resolve_predefined_entity(&r.xml10_content())
                    {
                        f.text.push_str(s);
                    }
                }
            }
            Event::End(_) => {
                if depth == 2 {
                    if let Some(b) = current.take()
                        && b.desktop
                        && b.is_app_bundle
                        && crate::flatpak::valid_id(&b.app.id)
                        && !b.app.name.is_empty()
                    {
                        apps.push(b.app);
                    }
                    stack.clear();
                } else if let Some(f) = stack.pop()
                    && let Some(b) = current.as_mut()
                {
                    b.closed(&stack, &f);
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A trimmed real component (Flathub's catalog on Kyle's laptop, Dec 3,
    /// 2026), plus made-up ones for the edge cases.
    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<components version="0.8" origin="flatpak">
  <component type="desktop-application">
    <id>com.moonlight_stream.Moonlight</id>
    <name>Moonlight</name>
    <name xml:lang="de">Mondlicht</name>
    <summary>Stream games and other applications from another PC running Sunshine or GeForce Experience</summary>
    <summary xml:lang="pl">Strumieniuj gry</summary>
    <project_license>GPL-3.0+</project_license>
    <description><p>Moonlight &amp; more</p><ul><li>One</li></ul></description>
    <developer id="org.moonlight-stream">
      <name>Moonlight Game Streaming Team</name>
      <name xml:lang="de">Das Team</name>
    </developer>
    <launchable type="desktop-id">com.moonlight_stream.Moonlight.desktop</launchable>
    <icon height="48" type="cached" width="48">com.moonlight_stream.Moonlight.png</icon>
    <icon height="64" type="cached" width="64">com.moonlight_stream.Moonlight.png</icon>
    <icon height="64" scale="2" type="cached" width="64">big.png</icon>
    <icon height="128" type="remote" width="128">https://dl.flathub.org/media/x.png</icon>
    <icon height="128" type="cached" width="128">com.moonlight_stream.Moonlight.png</icon>
    <icon type="stock">com.moonlight_stream.Moonlight</icon>
    <url type="homepage">https://moonlight-stream.org</url>
    <url type="bugtracker">https://github.com/moonlight-stream/moonlight-qt/issues</url>
    <keywords>
      <keyword>nvidia</keyword>
      <keyword>gamestream</keyword>
      <keyword xml:lang="de">spiel</keyword>
    </keywords>
    <releases>
      <release timestamp="1790985600" type="stable" version="6.2.0">
        <description><p>New features</p></description>
      </release>
      <release timestamp="1780000000" version="6.1.0"/>
    </releases>
    <custom>
      <value key="flathub::verification::verified">true</value>
      <value key="flathub::verification::method">website</value>
    </custom>
    <bundle type="flatpak" runtime="org.kde.Platform/x86_64/6.11" sdk="org.kde.Sdk/x86_64/6.11">app/com.moonlight_stream.Moonlight/x86_64/stable</bundle>
  </component>
  <component type="desktop-application">
    <id>com.spotify.Client</id>
    <name>Spotify &amp; Friends</name>
    <summary>Online music streaming service</summary>
    <project_license>LicenseRef-proprietary=https://www.spotify.com/legal/</project_license>
    <developer_name>Spotify AB</developer_name>
    <releases><release version="1.2.74" timestamp="1"/></releases>
    <bundle type="flatpak">app/com.spotify.Client/x86_64/stable</bundle>
  </component>
  <component type="runtime">
    <id>org.freedesktop.Platform</id>
    <name>Freedesktop Platform</name>
    <bundle type="flatpak">runtime/org.freedesktop.Platform/x86_64/26.08</bundle>
  </component>
  <component type="addon">
    <id>org.x.Y.Plugin</id>
    <name>A plugin</name>
    <bundle type="flatpak">runtime/org.x.Y.Plugin/x86_64/stable</bundle>
  </component>
  <component type="desktop">
    <id>org.example.Old.desktop</id>
    <name>Old Style</name>
    <bundle type="flatpak">app/org.example.Old/x86_64/beta</bundle>
  </component>
  <component type="desktop-application">
    <id>org.example.NoBundle</id>
    <name>No bundle</name>
  </component>
</components>
"#;

    #[test]
    fn desktop_apps_are_read_and_the_rest_left_out() {
        let apps = parse(XML.as_bytes());
        let ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "com.moonlight_stream.Moonlight",
                "com.spotify.Client",
                "org.example.Old"
            ]
        );
        let m = &apps[0];
        assert_eq!(m.name, "Moonlight");
        assert!(m.summary.starts_with("Stream games"));
        assert_eq!(m.developer, "Moonlight Game Streaming Team");
        assert!(m.verified);
        assert_eq!(m.license, "GPL-3.0+");
        assert_eq!(m.open_source(), Some(true));
        assert_eq!(m.homepage, "https://moonlight-stream.org");
        assert_eq!(m.keywords, ["nvidia", "gamestream"]);
        assert_eq!(m.icon, "com.moonlight_stream.Moonlight.png");
        assert_eq!(m.version, "6.2.0");
        assert_eq!(m.branch, "stable");
        assert_eq!(m.from_developer(), "from Moonlight Game Streaming Team");

        let s = &apps[1];
        assert_eq!(s.name, "Spotify & Friends");
        assert_eq!(s.developer, "Spotify AB");
        assert!(!s.verified);
        assert_eq!(s.open_source(), Some(false));
        assert_eq!(s.version, "1.2.74");

        let o = &apps[2];
        assert_eq!(o.branch, "beta");
        assert_eq!(o.open_source(), None);
        assert_eq!(o.from_developer(), "from an unknown developer");
    }

    #[test]
    fn a_broken_file_keeps_what_was_read() {
        let cut = &XML[..XML.find("<component type=\"runtime\">").unwrap()];
        let broken = format!("{cut}<component type=\"desktop-application\"><id>x</");
        assert_eq!(parse(broken.as_bytes()).len(), 2);
    }
}
