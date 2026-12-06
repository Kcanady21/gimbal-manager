// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Sound (gimbal-manager-prompts/M4-sound.md): the sound
//! system's state in plain words, and its rules. No commands here: gm-system
//! reads it from PipeWire's PulseAudio server (libpulse, Kyle's choice, Dec
//! 6) and keeps no sound state of its own (D17: PipeWire and WirePlumber hold
//! it, and Noctalia shows the same).
//!
//! Volumes are percentages per channel, as PulseAudio and `wpctl` show them
//! (100 % is the device's normal level).

use serde::{Deserialize, Serialize};

/// A sound output or input.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Endpoint {
    /// PulseAudio's index for it.
    pub id: u32,
    /// Its name: what the default names it by.
    pub name: String,
    /// The plain name on the page (SD6).
    pub title: String,
    /// Percent, one per channel.
    pub volumes: Vec<f64>,
    /// Channel names: FL, FR, FC, LFE, RL, RR, SL, SR, MONO.
    pub channels: Vec<String>,
    pub mute: bool,
    /// Something is connected to it (its jack; always true where there's
    /// no jack to tell, as Bluetooth and virtual devices).
    pub plugged: bool,
    /// The sound card it belongs to.
    pub card: Option<u32>,
    pub bluetooth: bool,
    /// Its ports: a sound card's output often has two, the speakers and
    /// the headphone jack.
    pub ports: Vec<Port>,
    /// The active port's name.
    pub port: Option<String>,
}

/// One way out of (or into) a device: "Speakers", "Headphones".
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Port {
    pub name: String,
    /// Its plain name.
    pub title: String,
    /// Something is connected to it (or its jack can't tell).
    pub plugged: bool,
}

/// A row to choose on the page (SD3): a device, or one port of a device
/// with several, so a laptop's Speakers and Headphones are each a row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choice {
    /// The device.
    pub id: u32,
    /// The port to switch to; `None` for a device with one way out.
    pub port: Option<String>,
    pub title: String,
    pub plugged: bool,
}

/// An app playing sound.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stream {
    pub id: u32,
    pub app: String,
    pub icon: String,
    /// What it's playing, when it says.
    pub media: String,
    pub volumes: Vec<f64>,
    pub channels: Vec<String>,
    pub mute: bool,
    /// The output it plays on.
    pub output: Option<u32>,
    /// WirePlumber's notification or event sounds.
    pub system: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Profile {
    pub name: String,
    pub description: String,
    pub available: bool,
}

/// A sound card and its modes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Card {
    pub id: u32,
    pub title: String,
    pub bluetooth: bool,
    pub profiles: Vec<Profile>,
    /// The active profile's name.
    pub active: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub outputs: Vec<Endpoint>,
    pub inputs: Vec<Endpoint>,
    pub streams: Vec<Stream>,
    pub cards: Vec<Card>,
    /// The default output's and input's names.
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

    /// The rows to choose from: one per device, or one per port of a
    /// device with several (not Bluetooth: its ports are its modes).
    pub fn choices(&self, output: bool) -> Vec<Choice> {
        let list = if output { &self.outputs } else { &self.inputs };
        let mut out: Vec<(Choice, Option<u32>)> = Vec::new();
        for e in list {
            if e.ports.len() > 1 && !e.bluetooth {
                for p in &e.ports {
                    let choice = Choice {
                        id: e.id,
                        port: Some(p.name.clone()),
                        title: p.title.clone(),
                        plugged: p.plugged,
                    };
                    out.push((choice, e.card));
                }
            } else {
                let choice = Choice {
                    id: e.id,
                    port: None,
                    title: e.title.clone(),
                    plugged: e.plugged,
                };
                out.push((choice, e.card));
            }
        }
        // Two ports with the same name on two cards: add the card's.
        let titles: Vec<String> = out.iter().map(|(c, _)| c.title.clone()).collect();
        for (c, card) in out.iter_mut() {
            if c.port.is_none() || titles.iter().filter(|t| **t == c.title).count() < 2 {
                continue;
            }
            if let Some(name) = card
                .and_then(|id| self.cards.iter().find(|k| k.id == id))
                .map(|k| k.title.clone())
                .filter(|n| !n.is_empty() && *n != c.title)
            {
                c.title = format!("{} ({name})", c.title);
            }
        }
        out.into_iter().map(|(c, _)| c).collect()
    }

    /// The choice in use: its device is the default and, for a port, the
    /// device's active one.
    pub fn chosen(&self, c: &Choice, output: bool) -> bool {
        let def = if output {
            self.default_output()
        } else {
            self.default_input()
        };
        def.is_some_and(|e| e.id == c.id && (c.port.is_none() || c.port == e.port))
    }

    /// Two endpoints with the same plain name get their card's name added
    /// ("Microphone (USB 2.0 Camera)").
    pub fn disambiguate(&mut self) {
        let cards: Vec<(u32, String)> =
            self.cards.iter().map(|c| (c.id, c.title.clone())).collect();
        for list in [&mut self.outputs, &mut self.inputs] {
            let titles: Vec<String> = list.iter().map(|e| e.title.clone()).collect();
            for e in list.iter_mut() {
                if titles.iter().filter(|t| **t == e.title).count() < 2 {
                    continue;
                }
                if let Some(card) = e
                    .card
                    .and_then(|c| cards.iter().find(|(id, _)| *id == c))
                    .map(|(_, n)| n.clone())
                    .filter(|n| !n.is_empty() && *n != e.title)
                {
                    e.title = format!("{} ({card})", e.title);
                }
            }
        }
    }
}

/// What a device's plain name is made from.
#[derive(Debug, Clone, Default)]
pub struct Naming<'a> {
    /// Its name (`alsa_output.….hdmi-stereo`, `bluez_output.…`).
    pub name: &'a str,
    /// Its description ("Built-in Audio Analog Stereo").
    pub description: &'a str,
    /// `node.nick`: for HDMI, the monitor's name from its EDID.
    pub nick: &'a str,
    /// `device.api`: `alsa`, `bluez5`.
    pub api: &'a str,
    /// The active port's description ("Speakers", "Headphones").
    pub port: Option<&'a str>,
    /// The card's own nick, to tell a monitor's name from the card's.
    pub card_nick: &'a str,
}

/// Removes technical suffixes from a description.
pub fn clean(desc: &str) -> String {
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

/// SD6: a device's plain name.
pub fn title(n: &Naming) -> String {
    if n.api == "bluez5" || n.name.starts_with("bluez_") {
        return clean(n.description);
    }
    if n.name.contains("hdmi") || n.description.contains("HDMI") {
        return if !n.nick.is_empty() && n.nick != n.card_nick {
            format!("HDMI: {}", n.nick)
        } else {
            "HDMI / DisplayPort".into()
        };
    }
    if let Some(p) = n.port.filter(|p| !p.is_empty()) {
        return p.to_string();
    }
    let c = clean(n.description);
    if c.is_empty() { n.name.to_string() } else { c }
}

/// An endpoint's or stream's volume: its loudest channel, rounded.
pub fn volume_percent(volumes: &[f64]) -> f64 {
    volumes.iter().copied().fold(0.0, f64::max).round()
}

/// Every channel set to `percent`, keeping their balance.
pub fn scaled(volumes: &[f64], percent: f64) -> Vec<f64> {
    let top = volumes.iter().copied().fold(0.0, f64::max);
    if top <= 0.0 {
        return vec![percent; volumes.len().max(1)];
    }
    volumes.iter().map(|v| v * percent / top).collect()
}

/// SD4: the slider's top. With "Allow louder than 100 %" on, 150 %; off,
/// 100 %, or the value already set if it's louder (never lowered by the
/// page itself).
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
    let (l, r) = (volumes[0].round(), volumes[1].round());
    if l == 0.0 && r == 0.0 {
        return Some(0.0);
    }
    Some(if l >= r { r / l - 1.0 } else { 1.0 - l / r })
}

/// Left and right percentages for `top` percent at `balance`.
pub fn balanced(top: f64, balance: f64) -> Vec<f64> {
    let b = balance.clamp(-1.0, 1.0);
    let l = if b > 0.0 { top * (1.0 - b) } else { top };
    let r = if b < 0.0 { top * (1.0 + b) } else { top };
    vec![l, r]
}

/// A card's modes as the page offers them (SD3), as (profile name, words):
/// a Bluetooth headset's many codec profiles become "Music" and "Calls"
/// (the plain profile of each, or the active one), plus "Off".
pub fn modes(card: &Card) -> Vec<(String, String)> {
    if card.bluetooth {
        let active = card
            .active
            .as_ref()
            .and_then(|a| card.profiles.iter().find(|p| &p.name == a));
        let mut out = Vec::new();
        for (prefix, words) in [
            ("a2dp-sink", "Music: high quality, no microphone"),
            ("headset-head-unit", "Calls: with microphone"),
        ] {
            let p = active
                .filter(|a| a.name.starts_with(prefix))
                .or_else(|| {
                    card.profiles
                        .iter()
                        .find(|p| p.available && p.name == prefix)
                })
                .or_else(|| {
                    card.profiles
                        .iter()
                        .find(|p| p.available && p.name.starts_with(prefix))
                });
            if let Some(p) = p {
                out.push((p.name.clone(), words.to_string()));
            }
        }
        if card.profiles.iter().any(|p| p.name == "off") {
            out.push(("off".into(), "Off".into()));
        }
        return out;
    }
    card.profiles
        .iter()
        .filter(|p| p.available || Some(&p.name) == card.active.as_ref())
        .map(|p| (p.name.clone(), mode_words(p)))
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

/// A stand-in state for the tests of gm-core, gm-system and the page: a
/// laptop card (speakers, headphones not plugged in; HDMI available), a
/// Bluetooth headset (muted), a
/// virtual output at 126 %, a microphone, Spotify playing on the speakers.
#[doc(hidden)]
pub mod testing {
    use super::*;

    fn ch() -> Vec<String> {
        vec!["FL".into(), "FR".into()]
    }

    fn profile(name: &str, description: &str, available: bool) -> Profile {
        Profile {
            name: name.into(),
            description: description.into(),
            available,
        }
    }

    pub fn state() -> State {
        let mut st = State {
            outputs: vec![
                Endpoint {
                    id: 41,
                    name: "alsa_output.pci-0000_00_1f.3.analog-stereo".into(),
                    title: "Speakers".into(),
                    volumes: vec![50.0, 40.0],
                    channels: ch(),
                    plugged: true,
                    card: Some(40),
                    ports: vec![
                        Port {
                            name: "analog-output-speaker".into(),
                            title: "Speakers".into(),
                            plugged: true,
                        },
                        Port {
                            name: "analog-output-headphones".into(),
                            title: "Headphones".into(),
                            plugged: false,
                        },
                    ],
                    port: Some("analog-output-speaker".into()),
                    ..Endpoint::default()
                },
                Endpoint {
                    id: 51,
                    name: "bluez_output.AA_BB.1".into(),
                    title: "Bose QC45".into(),
                    volumes: vec![100.0, 100.0],
                    channels: ch(),
                    mute: true,
                    plugged: true,
                    card: Some(50),
                    bluetooth: true,
                    ..Endpoint::default()
                },
                Endpoint {
                    id: 60,
                    name: "null-sink".into(),
                    title: "Recording".into(),
                    volumes: vec![126.0, 126.0],
                    channels: ch(),
                    plugged: true,
                    ..Endpoint::default()
                },
            ],
            inputs: vec![Endpoint {
                id: 42,
                name: "alsa_input.pci-0000_00_1f.3.analog-stereo".into(),
                title: "Internal Microphone".into(),
                volumes: vec![70.0, 70.0],
                channels: ch(),
                plugged: true,
                card: Some(40),
                ..Endpoint::default()
            }],
            streams: vec![Stream {
                id: 70,
                app: "Spotify".into(),
                icon: "spotify-client".into(),
                media: "Song".into(),
                volumes: vec![80.0, 80.0],
                channels: ch(),
                output: Some(41),
                ..Stream::default()
            }],
            cards: vec![
                Card {
                    id: 40,
                    title: "Built-in Audio".into(),
                    profiles: vec![
                        profile("off", "Off", true),
                        profile(
                            "output:analog-stereo+input:analog-stereo",
                            "Analog Stereo Duplex",
                            true,
                        ),
                        profile("output:hdmi-stereo", "Digital Stereo (HDMI) Output", true),
                        profile(
                            "output:hdmi-stereo-extra1",
                            "Digital Stereo (HDMI 2) Output",
                            false,
                        ),
                    ],
                    active: Some("output:analog-stereo+input:analog-stereo".into()),
                    ..Card::default()
                },
                Card {
                    id: 50,
                    title: "Bose QC45".into(),
                    bluetooth: true,
                    profiles: vec![
                        profile("off", "Off", true),
                        profile(
                            "a2dp-sink-sbc",
                            "High Fidelity Playback (A2DP Sink, codec SBC)",
                            true,
                        ),
                        profile(
                            "a2dp-sink",
                            "High Fidelity Playback (A2DP Sink, codec AAC)",
                            true,
                        ),
                        profile(
                            "headset-head-unit",
                            "Headset Head Unit (HSP/HFP, codec mSBC)",
                            true,
                        ),
                    ],
                    active: Some("a2dp-sink".into()),
                },
            ],
            default_output: Some("alsa_output.pci-0000_00_1f.3.analog-stereo".into()),
            default_input: Some("alsa_input.pci-0000_00_1f.3.analog-stereo".into()),
        };
        st.disambiguate();
        st
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(
        name: &str,
        description: &str,
        nick: &str,
        api: &str,
        port: Option<&str>,
        card_nick: &str,
    ) -> String {
        title(&Naming {
            name,
            description,
            nick,
            api,
            port,
            card_nick,
        })
    }

    #[test]
    fn plain_names() {
        assert_eq!(
            n(
                "alsa_output.x.analog-stereo",
                "Built-in Audio Analog Stereo",
                "",
                "alsa",
                Some("Speakers"),
                "HDA"
            ),
            "Speakers"
        );
        assert_eq!(
            n(
                "alsa_output.x.hdmi-stereo",
                "Navi HDMI/DP Audio Digital Stereo (HDMI)",
                "LG ULTRAGEAR",
                "alsa",
                Some("HDMI / DisplayPort"),
                "HDA ATI HDMI"
            ),
            "HDMI: LG ULTRAGEAR"
        );
        assert_eq!(
            n(
                "alsa_output.x.hdmi-stereo",
                "x Digital Stereo (HDMI)",
                "HDA ATI HDMI",
                "alsa",
                None,
                "HDA ATI HDMI"
            ),
            "HDMI / DisplayPort"
        );
        assert_eq!(
            n(
                "bluez_output.AA",
                "WH-1000XM4",
                "",
                "bluez5",
                Some("Headset"),
                ""
            ),
            "WH-1000XM4"
        );
        assert_eq!(n("null-sink", "Recording", "", "", None, ""), "Recording");
        assert_eq!(
            n("x", "USB Mic Analog Stereo", "", "alsa", None, ""),
            "USB Mic"
        );
    }

    #[test]
    fn twins_are_told_apart() {
        let mut st = testing::state();
        st.cards.push(Card {
            id: 44,
            title: "USB Camera".into(),
            ..Card::default()
        });
        st.inputs.push(Endpoint {
            id: 45,
            title: "Internal Microphone".into(),
            card: Some(44),
            ..Endpoint::default()
        });
        st.disambiguate();
        let t: Vec<&str> = st.inputs.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(
            t,
            vec![
                "Internal Microphone (Built-in Audio)",
                "Internal Microphone (USB Camera)"
            ]
        );
        assert_eq!(st.default_output().map(|e| e.id), Some(41));
        assert_eq!(st.default_input().map(|e| e.id), Some(42));
    }

    #[test]
    fn each_port_of_a_device_is_a_choice() {
        let mut st = testing::state();
        let titles = |st: &State| -> Vec<(String, bool)> {
            st.choices(true)
                .into_iter()
                .map(|c| (c.title, c.plugged))
                .collect()
        };
        assert_eq!(
            titles(&st),
            vec![
                ("Speakers".to_string(), true),
                ("Headphones".to_string(), false),
                ("Bose QC45".to_string(), true),
                ("Recording".to_string(), true),
            ]
        );
        let chosen: Vec<bool> = st
            .choices(true)
            .iter()
            .map(|c| st.chosen(c, true))
            .collect();
        assert_eq!(chosen, vec![true, false, false, false]);
        // Headphones plugged in: the server makes them the active port.
        st.outputs[0].port = Some("analog-output-headphones".into());
        let chosen: Vec<bool> = st
            .choices(true)
            .iter()
            .map(|c| st.chosen(c, true))
            .collect();
        assert_eq!(chosen, vec![false, true, false, false]);
        // One way in: one choice, no port.
        let ins = st.choices(false);
        assert_eq!(ins.len(), 1);
        assert_eq!(ins[0].port, None);
        assert!(st.chosen(&ins[0], false));
        // The same port name on two cards gets the card's name.
        st.cards.push(Card {
            id: 44,
            title: "USB Dock".into(),
            ..Card::default()
        });
        let mut dock = st.outputs[0].clone();
        dock.id = 45;
        dock.name = "dock".into();
        dock.card = Some(44);
        st.outputs.push(dock);
        let t: Vec<String> = st.choices(true).into_iter().map(|c| c.title).collect();
        assert_eq!(
            t,
            vec![
                "Speakers (Built-in Audio)",
                "Headphones (Built-in Audio)",
                "Bose QC45",
                "Recording",
                "Speakers (USB Dock)",
                "Headphones (USB Dock)",
            ]
        );
    }

    #[test]
    fn volumes_balance_and_the_slider() {
        assert_eq!(volume_percent(&[50.0, 40.0]), 50.0);
        assert_eq!(scaled(&[50.0, 40.0], 80.0), vec![80.0, 64.0]);
        assert_eq!(scaled(&[0.0, 0.0], 30.0), vec![30.0, 30.0]);
        let fl = vec!["FL".to_string(), "FR".to_string()];
        let b = balance(&[50.0, 40.0], &fl).unwrap();
        assert!((b + 0.2).abs() < 1e-9, "{b}");
        assert_eq!(balanced(50.0, b), vec![50.0, 40.0]);
        assert_eq!(balance(&[100.0], &["MONO".to_string()]), None);
        assert_eq!(slider_max(40.0, false), 100.0);
        assert_eq!(slider_max(126.0, false), 126.0, "never lowered");
        assert_eq!(slider_max(40.0, true), 150.0);
    }

    #[test]
    fn modes_in_plain_words() {
        let st = testing::state();
        let wired: Vec<String> = modes(&st.cards[0]).into_iter().map(|(_, w)| w).collect();
        assert_eq!(
            wired,
            vec!["Off", "Speakers and headphones and microphone", "HDMI"]
        );
        assert_eq!(
            modes(&st.cards[1]),
            vec![
                (
                    "a2dp-sink".to_string(),
                    "Music: high quality, no microphone".to_string()
                ),
                (
                    "headset-head-unit".to_string(),
                    "Calls: with microphone".to_string()
                ),
                ("off".to_string(), "Off".to_string())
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
