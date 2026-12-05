// SPDX-License-Identifier: GPL-3.0-or-later
//! Flathub's app catalog (gimbal-manager-prompts/P5b-flatpaks-and-search.md,
//! F8 and F10): the AppStream XML that Flatpak keeps beside the remote
//! (`/var/lib/flatpak/appstream/flathub/x86_64/active/appstream.xml`, about
//! 50 MB), read in one streaming pass into a short list of desktop apps.
//! P5c (gimbal-manager-prompts/P5c-one-page-per-app.md, G14) adds what an
//! app's page shows: the description, screenshots, categories, the bug
//! tracker and the newest release's date. No I/O beyond the reader it's
//! handed.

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
    /// The description, as paragraphs and lists (G11).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub description: Vec<Block>,
    /// Screenshots, the one marked default first (G10).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screenshots: Vec<Screenshot>,
    /// Freedesktop categories (`Utility`, `Game`, …), for browsing (G13).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bugtracker: String,
    /// The newest release's date, `YYYY-MM-DD`, or empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub released: String,
}

/// A piece of text in a description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Span {
    Text(String),
    Em(String),
    Code(String),
}

impl Span {
    pub fn text(&self) -> &str {
        match self {
            Span::Text(t) | Span::Em(t) | Span::Code(t) => t,
        }
    }
}

/// A paragraph or a list in a description. Nested lists are flattened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Block {
    Paragraph(Vec<Span>),
    List {
        ordered: bool,
        items: Vec<Vec<Span>>,
    },
}

/// One screenshot: the thumbnail closest to 752 pixels wide, and the full
/// image for the large view.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screenshot {
    pub thumbnail: String,
    pub source: String,
    pub width: u32,
    pub height: u32,
}

/// The thumbnail width the page shows (G10).
pub const SCREENSHOT_WIDTH: u32 = 752;

impl CatalogApp {
    /// Open source, not, or unknown (no licence in the catalog).
    pub fn open_source(&self) -> Option<bool> {
        if self.license.trim().is_empty() {
            None
        } else {
            Some(!self.license.to_ascii_lowercase().contains("proprietary"))
        }
    }

    /// "Last updated Nov 28, 2026" (G11), or empty.
    pub fn last_updated(&self) -> String {
        long_date(&self.released)
            .map(|d| format!("Last updated {d}"))
            .unwrap_or_default()
    }

    /// The licence in plain words (G11): "Open source (GPL-3.0+)", "Not open
    /// source", or empty when the catalog doesn't say.
    pub fn licence_line(&self) -> String {
        match self.open_source() {
            None => String::new(),
            Some(false) => "Not open source".into(),
            Some(true) => format!("Open source ({})", self.license.trim()),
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

/// "2026-11-28" -> "Nov 28, 2026".
pub fn long_date(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = date.splitn(3, '-');
    let year: u32 = parts.next()?.parse().ok()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.get(..2)?.parse().ok()?;
    let name = MONTHS.get(month.checked_sub(1)?)?;
    Some(format!("{name} {day}, {year}"))
}

/// Unix seconds -> "YYYY-MM-DD" (UTC), by days from the civil calendar.
pub fn iso_date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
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
    height: u32,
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
        height: attr(e, "height").parse().unwrap_or(0),
        scaled: !attr(e, "scale").is_empty() && attr(e, "scale") != "1",
        text: String::new(),
    }
}

/// A description being read: the first untranslated one.
#[derive(Default)]
struct Describing {
    blocks: Vec<Block>,
    /// The paragraph or list item being read.
    spans: Vec<Span>,
    /// The list being read (nested lists add to it).
    list: Option<(bool, Vec<Vec<Span>>)>,
    lists: usize,
    em: bool,
    code: bool,
    /// Inside a translated element (`<p xml:lang="de">`): skipped.
    skipping: usize,
}

impl Describing {
    fn text(&mut self, text: &str) {
        if self.skipping > 0 || text.is_empty() {
            return;
        }
        let (code, em) = (self.code, self.em);
        match self.spans.last_mut() {
            Some(Span::Code(t)) if code => t.push_str(text),
            Some(Span::Em(t)) if em && !code => t.push_str(text),
            Some(Span::Text(t)) if !em && !code => t.push_str(text),
            _ => self.spans.push(if code {
                Span::Code(text.to_string())
            } else if em {
                Span::Em(text.to_string())
            } else {
                Span::Text(text.to_string())
            }),
        }
    }

    /// The spans read since the last paragraph or item, with whitespace
    /// collapsed and the ends trimmed; empty spans dropped.
    fn take(&mut self) -> Vec<Span> {
        let mut out: Vec<Span> = Vec::new();
        for span in self.spans.drain(..) {
            let collapsed = span.text().split_whitespace().collect::<Vec<_>>().join(" ");
            let lead = span.text().starts_with(char::is_whitespace) && !out.is_empty();
            let trail = span.text().ends_with(char::is_whitespace);
            let mut t = String::new();
            if lead {
                t.push(' ');
            }
            t.push_str(&collapsed);
            if trail && !collapsed.is_empty() {
                t.push(' ');
            }
            if t.trim().is_empty() && !t.is_empty() {
                // Only whitespace: one space between neighbours.
                if let Some(last) = out.last_mut()
                    && !last.text().ends_with(' ')
                {
                    push_text(last, " ");
                }
                continue;
            }
            if t.is_empty() {
                continue;
            }
            out.push(match span {
                Span::Text(_) => Span::Text(t),
                Span::Em(_) => Span::Em(t),
                Span::Code(_) => Span::Code(t),
            });
        }
        if let Some(first) = out.first_mut() {
            let t = first.text().trim_start().to_string();
            set_text(first, t);
        }
        if let Some(last) = out.last_mut() {
            let t = last.text().trim_end().to_string();
            set_text(last, t);
        }
        out.retain(|s| !s.text().is_empty());
        out
    }

    fn start(&mut self, name: &str, translated: bool) {
        if self.skipping > 0 || translated {
            self.skipping += 1;
            return;
        }
        match name {
            "p" => {
                self.spans.clear();
            }
            "ul" | "ol" => {
                self.lists += 1;
                if self.lists == 1 {
                    self.list = Some((name == "ol", Vec::new()));
                }
            }
            "li" => {
                // A nested list's items follow the open item's text.
                let open = self.take();
                if !open.is_empty()
                    && let Some((_, items)) = self.list.as_mut()
                {
                    items.push(open);
                }
            }
            "em" => self.em = true,
            "code" => self.code = true,
            _ => {}
        }
    }

    fn end(&mut self, name: &str) {
        if self.skipping > 0 {
            self.skipping -= 1;
            return;
        }
        match name {
            "p" => {
                let spans = self.take();
                if spans.is_empty() {
                    return;
                }
                match self.list.as_mut() {
                    // A paragraph inside a list item: part of the item.
                    Some((_, items)) => items.push(spans),
                    None => self.blocks.push(Block::Paragraph(spans)),
                }
            }
            "li" => {
                let spans = self.take();
                if !spans.is_empty()
                    && let Some((_, items)) = self.list.as_mut()
                {
                    items.push(spans);
                }
            }
            "ul" | "ol" => {
                self.lists = self.lists.saturating_sub(1);
                if self.lists == 0
                    && let Some((ordered, items)) = self.list.take()
                    && !items.is_empty()
                {
                    self.blocks.push(Block::List { ordered, items });
                }
            }
            "em" => self.em = false,
            "code" => self.code = false,
            _ => {}
        }
    }
}

fn set_text(span: &mut Span, text: String) {
    match span {
        Span::Text(t) | Span::Em(t) | Span::Code(t) => *t = text,
    }
}

fn push_text(span: &mut Span, text: &str) {
    match span {
        Span::Text(t) | Span::Em(t) | Span::Code(t) => t.push_str(text),
    }
}

/// An `<image>` of the screenshot being read.
struct Image {
    thumbnail: bool,
    width: u32,
    height: u32,
    url: String,
}

/// The component being read.
#[derive(Default)]
struct Building {
    app: CatalogApp,
    desktop: bool,
    is_app_bundle: bool,
    icon_width: u32,
    seen_release: bool,
    /// The description being read, and whether one was read already.
    describing: Option<Describing>,
    described: bool,
    images: Vec<Image>,
    /// The default screenshot, kept to go first.
    default_shot: Option<Screenshot>,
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
            (0, _, "url") if f.kind == "bugtracker" => a.bugtracker = text.to_string(),
            (1, "categories", "category") if !text.is_empty() => {
                a.categories.push(text.to_string())
            }
            (2, "screenshot", "image") if !f.translated && !f.scaled && !text.is_empty() => {
                self.images.push(Image {
                    thumbnail: f.kind == "thumbnail",
                    width: f.width,
                    height: f.height,
                    url: text.to_string(),
                })
            }
            (1, "screenshots", "screenshot") => {
                let images = std::mem::take(&mut self.images);
                if let Some(shot) = screenshot(&images) {
                    if f.kind == "default" && self.default_shot.is_none() {
                        self.default_shot = Some(shot);
                    } else {
                        a.screenshots.push(shot);
                    }
                }
            }
            _ => {}
        }
    }

    /// A `<release>` (often empty): the first one is the newest.
    fn release(&mut self, stack: &[Frame], e: &quick_xml::events::BytesStart<'_>) {
        if !self.seen_release && stack.last().is_some_and(|p| p.name == "releases") {
            self.seen_release = true;
            self.app.version = attr(e, "version");
            self.app.released = match attr(e, "timestamp").parse::<i64>() {
                Ok(t) if t > 0 => iso_date(t),
                _ => {
                    let date = attr(e, "date");
                    if long_date(&date).is_some() {
                        date.get(..10).unwrap_or(&date).to_string()
                    } else {
                        String::new()
                    }
                }
            };
        }
    }

    /// The app, finished: the default screenshot first.
    fn finish(mut self) -> CatalogApp {
        if let Some(shot) = self.default_shot.take() {
            self.app.screenshots.insert(0, shot);
        }
        self.app
    }
}

/// A screenshot from its images: the thumbnail closest to 752 pixels wide
/// (the full image when there are no thumbnails), and the full image.
fn screenshot(images: &[Image]) -> Option<Screenshot> {
    let source = images.iter().find(|i| !i.thumbnail);
    let thumb = images
        .iter()
        .filter(|i| i.thumbnail)
        .min_by_key(|i| i.width.abs_diff(SCREENSHOT_WIDTH))
        .or(source)?;
    Some(Screenshot {
        thumbnail: thumb.url.clone(),
        source: source.unwrap_or(thumb).url.clone(),
        width: thumb.width,
        height: thumb.height,
    })
}

/// Reads Flathub's catalog: desktop apps with an `app/` bundle, in the
/// catalog's order. Translations are skipped.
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
                    let f = frame(&e);
                    if f.name == "release" {
                        b.release(&stack, &e);
                    }
                    if let Some(d) = b.describing.as_mut() {
                        d.start(&f.name, f.translated);
                    } else if stack.is_empty()
                        && f.name == "description"
                        && !f.translated
                        && !b.described
                    {
                        b.describing = Some(Describing::default());
                    }
                    stack.push(f);
                }
            }
            Event::Empty(e) => {
                if let Some(b) = current.as_mut()
                    && e.name().as_ref() == "release"
                {
                    b.release(&stack, &e);
                }
            }
            Event::Text(t) => text(&mut stack, &mut current, &t.xml10_content()),
            Event::CData(t) => text(&mut stack, &mut current, &t.xml10_content()),
            Event::GeneralRef(r) => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    text(&mut stack, &mut current, c.encode_utf8(&mut [0; 4]));
                } else if let Some(s) =
                    quick_xml::escape::resolve_predefined_entity(&r.xml10_content())
                {
                    text(&mut stack, &mut current, s);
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
                        apps.push(b.finish());
                    }
                    stack.clear();
                } else if let Some(f) = stack.pop()
                    && let Some(b) = current.as_mut()
                {
                    if stack.is_empty() && f.name == "description" && b.describing.is_some() {
                        if let Some(mut d) = b.describing.take() {
                            // Text straight inside <description>, no <p>.
                            let loose = d.take();
                            if !loose.is_empty() {
                                d.blocks.push(Block::Paragraph(loose));
                            }
                            b.app.description = d.blocks;
                        }
                        b.described = true;
                    } else if let Some(d) = b.describing.as_mut() {
                        d.end(&f.name);
                    }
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

/// Text for the open element, and for the description being read.
fn text(stack: &mut [Frame], current: &mut Option<Building>, t: &str) {
    if let Some(f) = stack.last_mut() {
        f.text.push_str(t);
    }
    if let Some(d) = current.as_mut().and_then(|b| b.describing.as_mut()) {
        d.text(t);
    }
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

    /// 30 real desktop apps from Flathub's catalog (Kyle's desktop, Dec 5,
    /// 2026; translations kept), for the page's fields (P5c, G14).
    const SAMPLE: &str = include_str!("../testdata/flathub-sample.xml");

    fn sample(id: &str) -> CatalogApp {
        parse(SAMPLE.as_bytes())
            .into_iter()
            .find(|a| a.id == id)
            .unwrap_or_else(|| panic!("no {id}"))
    }

    #[test]
    fn the_real_sample_gives_every_page_field() {
        let apps = parse(SAMPLE.as_bytes());
        assert_eq!(apps.len(), 30);
        assert!(apps.iter().all(|a| !a.description.is_empty()));
        assert!(apps.iter().all(|a| !a.screenshots.is_empty()));

        // A list, and the screenshot marked default (the catalog's second)
        // first.
        let jan = sample("ai.jan.Jan");
        assert_eq!(
            jan.categories,
            ["Utility", "Education", "Chat", "Dictionary"]
        );
        assert_eq!(jan.bugtracker, "https://github.com/janhq/jan/issues");
        assert_eq!(jan.released, "2026-10-28");
        assert_eq!(jan.last_updated(), "Last updated Oct 28, 2026");
        assert_eq!(jan.licence_line(), "Open source (Apache-2.0)");
        let first = &jan.screenshots[0];
        assert!(
            first.thumbnail.ends_with("image-2_752x577@1.png"),
            "{first:?}"
        );
        assert!(first.source.ends_with("image-2_orig.png"));
        assert_eq!((first.width, first.height), (752, 577));
        assert!(jan.screenshots[1].thumbnail.contains("image-1_"));
        match &jan.description[2] {
            Block::List { ordered, items } => {
                assert!(!ordered);
                assert_eq!(items.len(), 6);
                assert_eq!(
                    items[0],
                    [Span::Text(
                        "Local AI models: Run LLMs such as Llama, Gemma, Qwen and others on your device".into()
                    )]
                );
            }
            other => panic!("{other:?}"),
        }

        // Emphasis and code, with the spaces between them kept.
        let comic = sample("app.opencomic.OpenComic");
        assert_eq!(
            comic.description[1],
            Block::Paragraph(vec![Span::Em("Features".into())])
        );
        let Block::List { items, .. } = &comic.description[2] else {
            panic!("{:?}", comic.description[2])
        };
        assert_eq!(
            &items[0][..4],
            [
                Span::Text("🌄 Support these image formats: ".into()),
                Span::Code("JPG".into()),
                Span::Text(", ".into()),
                Span::Code("JP2".into()),
            ]
        );

        // Numbered lists.
        let simplex = sample("chat.simplex.simplex");
        assert!(
            simplex
                .description
                .iter()
                .any(|b| matches!(b, Block::List { ordered: true, .. }))
        );

        // No bug tracker; translated paragraphs never mixed in.
        assert_eq!(sample("app.crankboy.crankboy-manager").bugtracker, "");
        let krita = sample("org.kde.krita");
        assert_eq!(krita.description.len(), 5);
        assert_eq!(
            krita.description[1],
            Block::Paragraph(vec![Span::Text(
                "Krita is the full-featured digital art studio.".into()
            )])
        );
        assert_eq!(
            sample("com.spotify.Client").licence_line(),
            "Not open source"
        );
    }

    #[test]
    fn dates_nested_lists_and_screenshots_without_thumbnails() {
        let xml = r#"<components><component type="desktop-application">
  <id>org.example.Edge</id><name>Edge</name>
  <description>
    <p>One   <em>two</em>
      three</p>
    <ul><li>Top<ul><li>Inner</li></ul></li><li><p>In a paragraph</p></li></ul>
    <p xml:lang="de">Nicht das</p>
  </description>
  <description xml:lang="fr"><p>Pas ça</p></description>
  <screenshots>
    <screenshot><image type="source" width="800" height="600">https://dl.flathub.org/a.png</image>
      <image type="source" xml:lang="de" width="800" height="600">https://dl.flathub.org/de.png</image></screenshot>
    <screenshot type="default"><video>https://dl.flathub.org/v.webm</video></screenshot>
  </screenshots>
  <releases><release version="2.0" date="2026-02-03"/></releases>
  <bundle type="flatpak">app/org.example.Edge/x86_64/stable</bundle>
</component></components>"#;
        let app = parse(xml.as_bytes()).remove(0);
        assert_eq!(
            app.description,
            [
                Block::Paragraph(vec![
                    Span::Text("One ".into()),
                    Span::Em("two".into()),
                    Span::Text(" three".into()),
                ]),
                Block::List {
                    ordered: false,
                    items: vec![
                        vec![Span::Text("Top".into())],
                        vec![Span::Text("Inner".into())],
                        vec![Span::Text("In a paragraph".into())],
                    ],
                },
            ]
        );
        assert_eq!(app.released, "2026-02-03");
        assert_eq!(app.last_updated(), "Last updated Feb 3, 2026");
        assert_eq!(
            app.screenshots,
            [Screenshot {
                thumbnail: "https://dl.flathub.org/a.png".into(),
                source: "https://dl.flathub.org/a.png".into(),
                width: 800,
                height: 600,
            }],
            "the source stands in for a thumbnail; a video isn't a screenshot"
        );
        assert_eq!(iso_date(0), "1970-01-01");
        assert_eq!(iso_date(1_796_438_429), "2026-12-05");
        assert_eq!(long_date("2026-13-01"), None);
        assert_eq!(long_date(""), None);
    }
}
