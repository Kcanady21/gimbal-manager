// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Sound (gimbal-manager-prompts/M4-sound.md): the sound
//! system as PipeWire describes it (`pw-dump`'s JSON), in plain words. No
//! commands here: gm-system runs `pw-dump --monitor`, `wpctl`, `pw-cli` and
//! `pw-metadata`, and keeps no sound state of its own (D17: PipeWire and
//! WirePlumber hold it, and Noctalia shows the same).
//!
//! Volumes: PipeWire stores linear amplitudes; people (and `wpctl`) see
//! the cube root as a percentage, so 0.064 is 40 %.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A sound output or input (a PipeWire node).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Endpoint {
    pub id: u32,
    /// `node.name`: what defaults name it by.
    pub name: String,
    /// `object.serial`: what an app's `target.object` names it by, as
    /// PipeWire's PulseAudio server sets it (WirePlumber remembers the
    /// output for the app only then; found in the build VM).
    pub serial: Option<u32>,
    /// The plain name on the page (SD6).
    pub title: String,
    /// Linear, one per channel.
    pub volumes: Vec<f64>,
    pub channels: Vec<String>,
    pub mute: bool,
    /// Something is connected to it (a jack's state; always true for
    /// Bluetooth and virtual devices).
    pub plugged: bool,
    /// The sound card it belongs to.
    pub device: Option<u32>,
    pub bluetooth: bool,
    /// The card's active port for it (route index, card-profile device):
    /// where a sound card keeps this output's volume, and where WirePlumber
    /// saves it. Per-channel volumes (balance) go there.
    pub route: Option<(u32, u32)>,
}

/// An app playing sound.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stream {
    pub id: u32,
    pub app: String,
    pub icon: String,
    /// What it's playing, when it says (`media.name`).
    pub media: String,
    pub volumes: Vec<f64>,
    pub channels: Vec<String>,
    pub mute: bool,
    /// The output it's linked to now.
    pub output: Option<u32>,
    /// The output it was sent to (`target.object`), if one was chosen.
    pub target: Option<String>,
    /// WirePlumber's notification or event sounds.
    pub system: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Profile {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub available: bool,
}

/// A sound card (a PipeWire device) and its modes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Card {
    pub id: u32,
    pub title: String,
    pub bluetooth: bool,
    pub profiles: Vec<Profile>,
    pub active: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub outputs: Vec<Endpoint>,
    pub inputs: Vec<Endpoint>,
    pub streams: Vec<Stream>,
    pub cards: Vec<Card>,
    /// `node.name` of the default output and input: the one chosen
    /// (`default.configured.*`) when it's there, else the one in use.
    pub default_output: Option<String>,
    pub default_input: Option<String>,
}

impl State {
    pub fn output(&self, id: u32) -> Option<&Endpoint> {
        self.outputs.iter().find(|e| e.id == id)
    }

    pub fn input(&self, id: u32) -> Option<&Endpoint> {
        self.inputs.iter().find(|e| e.id == id)
    }

    pub fn default_output(&self) -> Option<&Endpoint> {
        let name = self.default_output.as_ref()?;
        self.outputs.iter().find(|e| &e.name == name)
    }

    pub fn default_input(&self) -> Option<&Endpoint> {
        let name = self.default_input.as_ref()?;
        self.inputs.iter().find(|e| &e.name == name)
    }
}

/// Applies one `pw-dump --monitor` update (an array of objects; an object
/// with `"info": null` was removed) to the objects by id.
pub fn merge(objects: &mut BTreeMap<u32, Value>, update: &Value) {
    let Some(list) = update.as_array() else {
        return;
    };
    for o in list {
        let Some(id) = o.get("id").and_then(Value::as_u64).map(|i| i as u32) else {
            continue;
        };
        let removed = o.get("info").is_some_and(Value::is_null)
            && o.get("metadata").is_none_or(Value::is_null)
            && o.get("type").is_none();
        if removed {
            objects.remove(&id);
        } else {
            objects.insert(id, o.clone());
        }
    }
}

fn props(o: &Value) -> Option<&serde_json::Map<String, Value>> {
    o.get("info")?.get("props")?.as_object()
}

fn s<'a>(p: &'a serde_json::Map<String, Value>, k: &str) -> &'a str {
    p.get(k).and_then(Value::as_str).unwrap_or("")
}

fn n(p: &serde_json::Map<String, Value>, k: &str) -> Option<u32> {
    p.get(k).and_then(|v| {
        v.as_u64()
            .map(|x| x as u32)
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    })
}

fn params<'a>(o: &'a Value, name: &str) -> Vec<&'a Value> {
    o.get("info")
        .and_then(|i| i.get("params"))
        .and_then(|p| p.get(name))
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

fn floats(v: Option<&Value>) -> Vec<f64> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// The volumes, channel names and mute of a node's `Props`.
fn levels(o: &Value) -> (Vec<f64>, Vec<String>, bool) {
    let p = params(o, "Props");
    let Some(p) = p.first() else {
        return (Vec::new(), Vec::new(), false);
    };
    (
        floats(p.get("channelVolumes")),
        strings(p.get("channelMap")),
        p.get("mute").and_then(Value::as_bool).unwrap_or(false),
    )
}

fn class(o: &Value) -> &str {
    props(o).map(|p| s(p, "media.class")).unwrap_or("")
}

/// A metadata object's value for `key`, read as a name (`{"name": …}`).
fn meta_name(o: &Value, key: &str) -> Option<String> {
    o.get("metadata")?
        .as_array()?
        .iter()
        .find(|m| m.get("key").and_then(Value::as_str) == Some(key))?
        .get("value")
        .and_then(|v| {
            v.get("name")
                .and_then(Value::as_str)
                .or_else(|| v.as_str())
                .map(String::from)
        })
}

/// Stream targets: `target.object` keyed by the stream's id (subject).
fn meta_targets(o: &Value) -> BTreeMap<u32, String> {
    o.get("metadata")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|m| m.get("key").and_then(Value::as_str) == Some("target.object"))
                .filter_map(|m| {
                    let subject = m.get("subject")?.as_u64()? as u32;
                    let v = m.get("value")?;
                    let name = v
                        .as_str()
                        .map(String::from)
                        .or_else(|| v.get("name").and_then(Value::as_str).map(String::from))?;
                    Some((subject, name))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Whether the route serving `(device, card-profile device)` is plugged.
fn plugged(
    objects: &BTreeMap<u32, Value>,
    device: Option<u32>,
    profile_device: Option<u32>,
    output: bool,
) -> bool {
    let (Some(device), Some(pd)) = (device, profile_device) else {
        return true;
    };
    let Some(dev) = objects.get(&device) else {
        return true;
    };
    let dir = if output { "Output" } else { "Input" };
    let routes: Vec<&Value> = params(dev, "EnumRoute")
        .into_iter()
        .filter(|r| r.get("direction").and_then(Value::as_str) == Some(dir))
        .filter(|r| {
            r.get("devices")
                .and_then(Value::as_array)
                .is_some_and(|d| d.iter().any(|x| x.as_u64() == Some(u64::from(pd))))
        })
        .collect();
    routes.is_empty()
        || routes
            .iter()
            .any(|r| r.get("available").and_then(Value::as_str) != Some("no"))
}

/// The description of the device's active route for a node (`Speakers`,
/// `Headphones`).
fn active_route(
    objects: &BTreeMap<u32, Value>,
    device: Option<u32>,
    profile_device: Option<u32>,
) -> Option<String> {
    let dev = objects.get(&device?)?;
    let pd = u64::from(profile_device?);
    params(dev, "Route")
        .into_iter()
        .find(|r| r.get("device").and_then(Value::as_u64) == Some(pd))
        .and_then(|r| r.get("description").and_then(Value::as_str))
        .map(String::from)
}

/// The active route's index for a node, with its card-profile device.
fn route_of(
    objects: &BTreeMap<u32, Value>,
    device: Option<u32>,
    profile_device: Option<u32>,
) -> Option<(u32, u32)> {
    let dev = objects.get(&device?)?;
    let pd = profile_device?;
    params(dev, "Route")
        .into_iter()
        .find(|r| r.get("device").and_then(Value::as_u64) == Some(u64::from(pd)))
        .and_then(|r| r.get("index").and_then(Value::as_u64))
        .map(|i| (i as u32, pd))
}

/// Removes PipeWire's technical suffixes from a description.
fn clean(desc: &str) -> String {
    let mut d = desc.to_string();
    for noise in [
        " Analog Stereo",
        " Analog Surround 5.1",
        " Analog Surround 7.1",
        " Digital Stereo (HDMI)",
        " Digital Stereo (IEC958)",
        " Mono",
    ] {
        if let Some(stripped) = d.strip_suffix(noise) {
            d = stripped.to_string();
        }
    }
    d.trim().to_string()
}

/// SD6: a node's plain name.
fn title(
    objects: &BTreeMap<u32, Value>,
    p: &serde_json::Map<String, Value>,
    output: bool,
) -> String {
    let name = s(p, "node.name");
    let desc = s(p, "node.description");
    let nick = s(p, "node.nick");
    let device = n(p, "device.id");
    let pd = n(p, "card.profile.device");
    if s(p, "device.api") == "bluez5" || name.starts_with("bluez_") {
        return clean(desc);
    }
    if name.contains("hdmi") || desc.contains("HDMI") {
        let card_nick = device
            .and_then(|d| objects.get(&d))
            .and_then(props)
            .map(|dp| s(dp, "device.nick").to_string())
            .unwrap_or_default();
        return if !nick.is_empty() && nick != card_nick {
            format!("HDMI: {nick}")
        } else {
            "HDMI / DisplayPort".into()
        };
    }
    if let Some(route) = active_route(objects, device, pd) {
        let same_card = objects
            .values()
            .filter(|o| {
                let c = class(o);
                if output {
                    c == "Audio/Sink"
                } else {
                    c == "Audio/Source"
                }
            })
            .filter(|o| props(o).and_then(|q| n(q, "device.id")) == device)
            .count();
        if same_card <= 1 {
            return route;
        }
        return format!("{route} ({})", clean(desc));
    }
    let c = clean(desc);
    if c.is_empty() { name.to_string() } else { c }
}

/// Reads the whole state from the objects.
pub fn parse(objects: &BTreeMap<u32, Value>) -> State {
    let mut st = State::default();
    let mut targets = BTreeMap::new();
    let mut defaults: (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = (None, None, None, None);
    let mut links: Vec<(u32, u32)> = Vec::new();
    for o in objects.values() {
        match o.get("type").and_then(Value::as_str).unwrap_or("") {
            "PipeWire:Interface:Metadata" => {
                let mname = o
                    .get("props")
                    .and_then(|p| p.get("metadata.name"))
                    .and_then(Value::as_str);
                if mname == Some("default") {
                    defaults = (
                        meta_name(o, "default.configured.audio.sink"),
                        meta_name(o, "default.audio.sink"),
                        meta_name(o, "default.configured.audio.source"),
                        meta_name(o, "default.audio.source"),
                    );
                    targets = meta_targets(o);
                }
            }
            "PipeWire:Interface:Link" => {
                let info = o.get("info");
                let from = info
                    .and_then(|i| i.get("output-node-id"))
                    .and_then(Value::as_u64);
                let to = info
                    .and_then(|i| i.get("input-node-id"))
                    .and_then(Value::as_u64);
                if let (Some(f), Some(t)) = (from, to) {
                    links.push((f as u32, t as u32));
                }
            }
            _ => {}
        }
    }
    for (id, o) in objects {
        let Some(p) = props(o) else { continue };
        let c = class(o);
        let (volumes, channels, mute) = levels(o);
        match c {
            "Audio/Sink" | "Audio/Source" => {
                let output = c == "Audio/Sink";
                let device = n(p, "device.id");
                let e = Endpoint {
                    id: *id,
                    name: s(p, "node.name").to_string(),
                    serial: n(p, "object.serial"),
                    title: title(objects, p, output),
                    volumes,
                    channels,
                    mute,
                    plugged: plugged(objects, device, n(p, "card.profile.device"), output),
                    device,
                    bluetooth: s(p, "device.api") == "bluez5"
                        || s(p, "node.name").starts_with("bluez_"),
                    route: route_of(objects, device, n(p, "card.profile.device")),
                };
                if output {
                    st.outputs.push(e);
                } else {
                    st.inputs.push(e);
                }
            }
            "Stream/Output/Audio" => {
                let app = [
                    s(p, "application.name"),
                    s(p, "node.description"),
                    s(p, "node.name"),
                ]
                .into_iter()
                .find(|x| !x.is_empty())
                .unwrap_or("")
                .to_string();
                let role = s(p, "media.role");
                st.streams.push(Stream {
                    id: *id,
                    app,
                    icon: s(p, "application.icon-name").to_string(),
                    media: s(p, "media.name").to_string(),
                    volumes,
                    channels,
                    mute,
                    output: links.iter().find(|(f, _)| f == id).map(|(_, t)| *t),
                    target: targets.get(id).cloned().or_else(|| {
                        let t = s(p, "target.object");
                        (!t.is_empty()).then(|| t.to_string())
                    }),
                    system: matches!(role, "Notification" | "Event"),
                });
            }
            "Audio/Device" => {
                let bluetooth = s(p, "device.api") == "bluez5";
                let profiles = params(o, "EnumProfile")
                    .into_iter()
                    .filter_map(|pr| {
                        Some(Profile {
                            index: pr.get("index")?.as_u64()? as u32,
                            name: pr.get("name")?.as_str()?.to_string(),
                            description: pr
                                .get("description")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            available: pr.get("available").and_then(Value::as_str) != Some("no"),
                        })
                    })
                    .collect();
                let active = params(o, "Profile")
                    .first()
                    .and_then(|x| x.get("index"))
                    .and_then(Value::as_u64)
                    .map(|i| i as u32);
                let t = [
                    s(p, "device.description"),
                    s(p, "device.nick"),
                    s(p, "device.name"),
                ]
                .into_iter()
                .find(|x| !x.is_empty())
                .unwrap_or("")
                .to_string();
                st.cards.push(Card {
                    id: *id,
                    title: t,
                    bluetooth,
                    profiles,
                    active,
                });
            }
            _ => {}
        }
    }
    // The chosen default when it's connected, else the one in use (the
    // chosen headset may be off).
    let pick = |chosen: &Option<String>, in_use: &Option<String>, list: &[Endpoint]| {
        chosen
            .clone()
            .filter(|c| list.iter().any(|e| &e.name == c))
            .or_else(|| in_use.clone())
    };
    // An app's target by serial is its output's name.
    for stream in &mut st.streams {
        if let Some(t) = stream.target.clone()
            && let Ok(serial) = t.parse::<u32>()
            && let Some(e) = st.outputs.iter().find(|e| e.serial == Some(serial))
        {
            stream.target = Some(e.name.clone());
        }
    }
    st.default_output = pick(&defaults.0, &defaults.1, &st.outputs);
    st.default_input = pick(&defaults.2, &defaults.3, &st.inputs);
    let names: Vec<(u32, String)> = objects
        .iter()
        .filter_map(|(id, o)| props(o).map(|p| (*id, clean(s(p, "device.description")))))
        .collect();
    disambiguate(&mut st.outputs, &names);
    disambiguate(&mut st.inputs, &names);
    st
}

/// Two endpoints with the same name get their card's name added.
fn disambiguate(list: &mut [Endpoint], devices: &[(u32, String)]) {
    let titles: Vec<String> = list.iter().map(|e| e.title.clone()).collect();
    for e in list.iter_mut() {
        if titles.iter().filter(|t| **t == e.title).count() < 2 {
            continue;
        }
        let card = e
            .device
            .and_then(|d| devices.iter().find(|(id, _)| *id == d))
            .map(|(_, n)| n.clone())
            .filter(|n| !n.is_empty());
        if let Some(card) = card {
            e.title = format!("{} ({card})", e.title);
        }
    }
}

/// Linear → the percentage people see (cube root).
pub fn percent(linear: f64) -> f64 {
    (linear.max(0.0).cbrt() * 100.0).round()
}

/// The percentage → linear.
pub fn linear(percent: f64) -> f64 {
    (percent.max(0.0) / 100.0).powi(3)
}

/// An endpoint's or stream's volume: its loudest channel.
pub fn volume_percent(volumes: &[f64]) -> f64 {
    percent(volumes.iter().copied().fold(0.0, f64::max))
}

/// SD4: the slider's top. With "Allow louder than 100 %" on, 150 %; off,
/// 100 %, or the value already set if it's louder (it's never lowered by
/// the page itself).
pub fn slider_max(current: f64, allow_louder: bool) -> f64 {
    let top: f64 = if allow_louder { 150.0 } else { 100.0 };
    top.max(current)
}

/// The balance of a left/right pair, from -1 (left only) to 1 (right
/// only); `None` unless it's two channels FL and FR.
pub fn balance(volumes: &[f64], channels: &[String]) -> Option<f64> {
    if channels != ["FL", "FR"] || volumes.len() != 2 {
        return None;
    }
    let (l, r) = (percent(volumes[0]), percent(volumes[1]));
    if l == 0.0 && r == 0.0 {
        return Some(0.0);
    }
    Some(if l >= r { r / l - 1.0 } else { 1.0 - l / r })
}

/// Left and right volumes (linear) for `top` percent at `balance`.
pub fn balanced(top: f64, balance: f64) -> Vec<f64> {
    let b = balance.clamp(-1.0, 1.0);
    let l = if b > 0.0 { top * (1.0 - b) } else { top };
    let r = if b < 0.0 { top * (1.0 + b) } else { top };
    vec![linear(l), linear(r)]
}

/// A card's modes as the page offers them (SD3): a Bluetooth headset's
/// many codec profiles become "Music" and "Calls" (the plain profile of
/// each), plus "Off".
pub fn modes(card: &Card) -> Vec<(u32, String)> {
    if card.bluetooth {
        let pick = |prefix: &str| {
            card.profiles
                .iter()
                .filter(|p| p.available && p.name.starts_with(prefix))
                .find(|p| p.name == prefix)
                .or_else(|| {
                    card.profiles
                        .iter()
                        .find(|p| p.available && p.name.starts_with(prefix))
                })
        };
        let mut out = Vec::new();
        // The active one stands for its kind, so the page shows it chosen.
        let active = card
            .active
            .and_then(|a| card.profiles.iter().find(|p| p.index == a));
        for (prefix, words) in [
            ("a2dp-sink", "Music: high quality, no microphone"),
            ("headset-head-unit", "Calls: with microphone"),
        ] {
            let p = active
                .filter(|a| a.name.starts_with(prefix))
                .or_else(|| pick(prefix));
            if let Some(p) = p {
                out.push((p.index, words.to_string()));
            }
        }
        if let Some(off) = card.profiles.iter().find(|p| p.name == "off") {
            out.push((off.index, "Off".into()));
        }
        return out;
    }
    card.profiles
        .iter()
        .filter(|p| p.available || Some(p.index) == card.active)
        .map(|p| (p.index, mode_words(p)))
        .collect()
}

/// A wired card's profile in plain words.
pub fn mode_words(p: &Profile) -> String {
    if p.name == "off" {
        return "Off".into();
    }
    if p.name == "pro-audio" {
        return "Pro audio".into();
    }
    let parts: Vec<String> = p
        .name
        .split('+')
        .map(|part| {
            let (dir, kind) = part.split_once(':').unwrap_or(("output", part));
            let base = kind.split('-').next().unwrap_or(kind);
            let number = kind
                .rsplit_once("-extra")
                .and_then(|(_, n)| n.parse::<u32>().ok())
                .map(|n| n + 1);
            match (dir, base) {
                ("output", "analog") => "Speakers and headphones".to_string(),
                ("input", "analog") => "microphone".to_string(),
                (_, "hdmi") => match number {
                    Some(n) => format!("HDMI {n}"),
                    None => "HDMI".to_string(),
                },
                (_, "iec958") => "Digital (S/PDIF)".to_string(),
                _ => p.description.clone(),
            }
        })
        .collect();
    let mut words = parts.join(" and ");
    if words.is_empty() {
        words = p.description.clone();
    }
    let mut chars = words.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => words,
    }
}

/// Gimbal Manager's own sound setting (Kyle, Dec 6): "Allow louder than
/// 100 %". In `~/.config/gimbal/sound.json`; Noctalia's overdrive option is
/// its own and isn't read (D17).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundSettings {
    #[serde(default)]
    pub allow_louder: bool,
}

impl SoundSettings {
    pub const FILE_NAME: &str = "sound.json";

    pub fn parse(text: Option<&str>) -> SoundSettings {
        text.and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }
}

/// A stand-in graph for the tests of gm-core, gm-system and the page: a
/// laptop card (speakers active, headphones unplugged; HDMI to a monitor),
/// a Bluetooth headset, a virtual output, a microphone, an app playing on
/// the speakers.
#[doc(hidden)]
pub mod testing {
    use serde_json::{Value, json};

    pub fn graph() -> Vec<Value> {
        vec![
            json!({"id": 40, "type": "PipeWire:Interface:Device", "info": {
            "props": {"media.class": "Audio/Device", "device.api": "alsa", "device.description": "Built-in Audio", "device.nick": "HDA Intel PCH", "device.name": "alsa_card.pci-0000_00_1f.3"},
            "params": {
                "EnumProfile": [
                    {"index": 0, "name": "off", "description": "Off", "available": "yes"},
                    {"index": 1, "name": "output:analog-stereo+input:analog-stereo", "description": "Analog Stereo Duplex", "available": "yes"},
                    {"index": 2, "name": "output:hdmi-stereo", "description": "Digital Stereo (HDMI) Output", "available": "yes"},
                    {"index": 3, "name": "output:hdmi-stereo-extra1", "description": "Digital Stereo (HDMI 2) Output", "available": "no"}
                ],
                "Profile": [{"index": 1, "name": "output:analog-stereo+input:analog-stereo"}],
                "EnumRoute": [
                    {"index": 0, "direction": "Output", "name": "analog-output-speaker", "description": "Speakers", "available": "yes", "devices": [4]},
                    {"index": 1, "direction": "Output", "name": "analog-output-headphones", "description": "Headphones", "available": "no", "devices": [4]},
                    {"index": 2, "direction": "Input", "name": "analog-input-internal-mic", "description": "Internal Microphone", "available": "yes", "devices": [0]}
                ],
                "Route": [
                    {"index": 0, "direction": "Output", "name": "analog-output-speaker", "description": "Speakers", "device": 4},
                    {"index": 2, "direction": "Input", "name": "analog-input-internal-mic", "description": "Internal Microphone", "device": 0}
                ]
            }}}),
            json!({"id": 41, "type": "PipeWire:Interface:Node", "info": {
                "props": {"media.class": "Audio/Sink", "node.name": "alsa_output.pci-0000_00_1f.3.analog-stereo", "node.description": "Built-in Audio Analog Stereo", "device.id": 40, "card.profile.device": 4, "device.api": "alsa"},
                "params": {"Props": [{"volume": 1.0, "mute": false, "channelVolumes": [0.125, 0.064], "channelMap": ["FL", "FR"]}]}}}),
            json!({"id": 42, "type": "PipeWire:Interface:Node", "info": {
                "props": {"media.class": "Audio/Source", "node.name": "alsa_input.pci-0000_00_1f.3.analog-stereo", "node.description": "Built-in Audio Analog Stereo", "device.id": 40, "card.profile.device": 0, "device.api": "alsa"},
                "params": {"Props": [{"mute": false, "channelVolumes": [0.343, 0.343], "channelMap": ["FL", "FR"]}]}}}),
            json!({"id": 50, "type": "PipeWire:Interface:Device", "info": {
            "props": {"media.class": "Audio/Device", "device.api": "bluez5", "device.description": "Bose QC45", "device.name": "bluez_card.AA_BB"},
            "params": {
                "EnumProfile": [
                    {"index": 0, "name": "off", "description": "Off", "available": "yes"},
                    {"index": 131073, "name": "a2dp-sink-sbc", "description": "High Fidelity Playback (A2DP Sink, codec SBC)", "available": "yes"},
                    {"index": 131080, "name": "a2dp-sink", "description": "High Fidelity Playback (A2DP Sink, codec AAC)", "available": "yes"},
                    {"index": 196865, "name": "headset-head-unit", "description": "Headset Head Unit (HSP/HFP, codec mSBC)", "available": "yes"}
                ],
                "Profile": [{"index": 131080, "name": "a2dp-sink"}]
            }}}),
            json!({"id": 51, "type": "PipeWire:Interface:Node", "info": {
                "props": {"media.class": "Audio/Sink", "node.name": "bluez_output.AA_BB.1", "node.description": "Bose QC45", "device.id": 50, "device.api": "bluez5"},
                "params": {"Props": [{"mute": true, "channelVolumes": [1.0, 1.0], "channelMap": ["FL", "FR"]}]}}}),
            json!({"id": 60, "type": "PipeWire:Interface:Node", "info": {
                "props": {"media.class": "Audio/Sink", "node.name": "null-sink", "node.description": "Recording"},
                "params": {"Props": [{"mute": false, "channelVolumes": [2.0, 2.0], "channelMap": ["FL", "FR"]}]}}}),
            json!({"id": 70, "type": "PipeWire:Interface:Node", "info": {
                "props": {"media.class": "Stream/Output/Audio", "application.name": "Spotify", "application.icon-name": "spotify-client", "media.name": "Song", "node.name": "spotify"},
                "params": {"Props": [{"mute": false, "channelVolumes": [0.512, 0.512], "channelMap": ["FL", "FR"]}]}}}),
            json!({"id": 71, "type": "PipeWire:Interface:Node", "info": {
                "props": {"media.class": "Stream/Output/Audio/Internal", "node.name": "internal"}}}),
            json!({"id": 80, "type": "PipeWire:Interface:Link", "info": {"output-node-id": 70, "input-node-id": 41}}),
            json!({"id": 90, "type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "default"}, "metadata": [
                {"subject": 0, "key": "default.audio.sink", "type": "Spa:String:JSON", "value": {"name": "alsa_output.pci-0000_00_1f.3.analog-stereo"}},
                {"subject": 0, "key": "default.configured.audio.source", "type": "Spa:String:JSON", "value": {"name": "alsa_input.pci-0000_00_1f.3.analog-stereo"}},
                {"subject": 70, "key": "target.object", "type": "Spa:Id", "value": "alsa_output.pci-0000_00_1f.3.analog-stereo"}
            ]}),
        ]
    }

    pub fn objects() -> std::collections::BTreeMap<u32, Value> {
        let mut m = std::collections::BTreeMap::new();
        super::merge(&mut m, &Value::Array(graph()));
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_graph_is_read_in_plain_words() {
        let st = parse(&testing::objects());
        let titles: Vec<&str> = st.outputs.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, vec!["Speakers", "Bose QC45", "Recording"]);
        assert_eq!(st.inputs[0].title, "Internal Microphone");
        assert_eq!(st.default_output().map(|e| e.id), Some(41));
        assert_eq!(st.default_input().map(|e| e.id), Some(42));
        assert!(st.outputs[1].bluetooth && st.outputs[1].mute);
        assert!(st.outputs[0].plugged, "speakers are");
        assert_eq!(st.streams.len(), 1, "internal streams are left out");
        let sp = &st.streams[0];
        assert_eq!((sp.app.as_str(), sp.output), ("Spotify", Some(41)));
        assert_eq!(
            sp.target.as_deref(),
            Some("alsa_output.pci-0000_00_1f.3.analog-stereo")
        );
        assert_eq!(st.cards.len(), 2);
        assert_eq!(st.outputs[0].route, Some((0, 4)), "the speakers' port");
        assert_eq!(st.outputs[2].route, None, "a virtual output has none");
    }

    #[test]
    fn hdmi_and_unplugged_outputs() {
        let mut m = testing::objects();
        // The headphones' route is the active one, and unplugged.
        let dev = m.get_mut(&40).unwrap();
        dev["info"]["params"]["EnumRoute"][0]["available"] = "no".into();
        let st = parse(&m);
        assert!(!st.outputs[0].plugged);
        // HDMI with the monitor's name.
        merge(
            &mut m,
            &serde_json::json!([{"id": 43, "type": "PipeWire:Interface:Node", "info": {
                "props": {"media.class": "Audio/Sink", "node.name": "alsa_output.x.hdmi-stereo", "node.description": "Built-in Audio Digital Stereo (HDMI)", "node.nick": "LG ULTRAGEAR", "device.id": 40}}}]),
        );
        let st = parse(&m);
        assert!(st.outputs.iter().any(|e| e.title == "HDMI: LG ULTRAGEAR"));
        // Removed by a monitor update.
        merge(&mut m, &serde_json::json!([{"id": 43, "info": null}]));
        assert!(!parse(&m).outputs.iter().any(|e| e.id == 43));
    }

    #[test]
    fn the_default_falls_back_and_twins_are_told_apart() {
        let mut m = testing::objects();
        // The chosen output (a headset that's off) isn't there.
        if let Some(list) = m.get_mut(&90).unwrap()["metadata"].as_array_mut() {
            list.push(serde_json::json!({"subject": 0, "key": "default.configured.audio.sink", "value": {"name": "bluez_output.GONE"}}));
        }
        // A second card whose input is also called "Internal Microphone".
        merge(
            &mut m,
            &serde_json::json!([
                {"id": 44, "type": "PipeWire:Interface:Device", "info": {"props": {"media.class": "Audio/Device", "device.description": "USB Camera"},
                    "params": {"Route": [{"index": 0, "direction": "Input", "description": "Internal Microphone", "device": 0}]}}},
                {"id": 45, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Audio/Source", "node.name": "cam", "node.description": "USB Camera Mono", "device.id": 44, "card.profile.device": 0}}}
            ]),
        );
        let st = parse(&m);
        assert_eq!(
            st.default_output().map(|e| e.id),
            Some(41),
            "the one in use"
        );
        let t: Vec<&str> = st.inputs.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(
            t,
            vec![
                "Internal Microphone (Built-in Audio)",
                "Internal Microphone (USB Camera)"
            ]
        );
    }

    #[test]
    fn volumes_balance_and_the_slider() {
        assert_eq!(percent(0.064), 40.0);
        assert!((linear(40.0) - 0.064).abs() < 1e-9);
        assert_eq!(volume_percent(&[0.125, 0.064]), 50.0);
        let fl = vec!["FL".to_string(), "FR".to_string()];
        let b = balance(&[0.125, 0.064], &fl).unwrap();
        assert!((b + 0.2).abs() < 1e-9, "{b}");
        let back = balanced(50.0, b);
        assert_eq!(percent(back[0]), 50.0);
        assert_eq!(percent(back[1]), 40.0);
        assert_eq!(balance(&[1.0], &["MONO".to_string()]), None);
        assert_eq!(slider_max(40.0, false), 100.0);
        assert_eq!(slider_max(126.0, false), 126.0, "never lowered");
        assert_eq!(slider_max(40.0, true), 150.0);
        assert_eq!(volume_percent(&[2.0, 2.0]), 126.0);
    }

    #[test]
    fn modes_in_plain_words() {
        let st = parse(&testing::objects());
        let wired = st.cards.iter().find(|c| !c.bluetooth).unwrap();
        let m: Vec<String> = modes(wired).into_iter().map(|(_, w)| w).collect();
        assert_eq!(
            m,
            vec!["Off", "Speakers and headphones and microphone", "HDMI"]
        );
        let bt = st.cards.iter().find(|c| c.bluetooth).unwrap();
        assert_eq!(
            modes(bt),
            vec![
                (131080, "Music: high quality, no microphone".to_string()),
                (196865, "Calls: with microphone".to_string()),
                (0, "Off".to_string())
            ]
        );
        let extra = Profile {
            name: "output:hdmi-stereo-extra1".into(),
            ..Profile::default()
        };
        assert_eq!(mode_words(&extra), "HDMI 2");
    }

    #[test]
    fn the_louder_setting_round_trips() {
        let s = SoundSettings { allow_louder: true };
        assert_eq!(SoundSettings::parse(Some(&s.to_json())), s);
        assert_eq!(SoundSettings::parse(None), SoundSettings::default());
        assert_eq!(SoundSettings::parse(Some("junk")), SoundSettings::default());
    }
}
