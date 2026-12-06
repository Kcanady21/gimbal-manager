// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Sound's link to PipeWire (gimbal-manager-prompts/M4-sound.md),
//! as the user, through PipeWire's own tools:
//! - `pw-dump --monitor` streams every object and each change (live updates:
//!   a change in Noctalia, a plugged headset, a new app shows at once);
//! - `wpctl` sets the default device, volume, mute and a card's mode;
//! - `pw-cli set-param` sets per-channel volumes (balance);
//! - `pw-metadata` sends an app to a device (`target.object`), which
//!   WirePlumber remembers;
//! - `pw-play` plays the test sound on one speaker, `pw-record` feeds the
//!   input's level meter.
//!
//! Nothing is stored here: PipeWire and WirePlumber keep it all (D17), so
//! Noctalia and this page show the same. `Sound::fake` stands in for tests.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use gio::prelude::*;
use gm_core::sound::{self as snd, State};
use serde_json::Value;

/// The tools, by name (the session's PATH has them on Gimbal OS).
#[derive(Debug, Clone)]
struct Tools {
    pw_dump: String,
    wpctl: String,
    pw_cli: String,
    pw_metadata: String,
    pw_play: String,
    pw_record: String,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools {
            pw_dump: "pw-dump".into(),
            wpctl: "wpctl".into(),
            pw_cli: "pw-cli".into(),
            pw_metadata: "pw-metadata".into(),
            pw_play: "pw-play".into(),
            pw_record: "pw-record".into(),
        }
    }
}

type Listener = Box<dyn Fn()>;

struct Inner {
    objects: RefCell<BTreeMap<u32, Value>>,
    state: RefCell<State>,
    listeners: RefCell<Vec<Listener>>,
    /// `None` for the stand-in.
    tools: Option<Tools>,
    monitor: RefCell<Option<gio::Subprocess>>,
    /// The stand-in's record of what it was asked.
    calls: RefCell<Vec<String>>,
    /// Whether `pw-dump` is running and has sent its first answer.
    live: Cell<bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(p) = self.monitor.take() {
            p.force_exit();
        }
    }
}

/// The sound system, as PipeWire reports it.
#[derive(Clone)]
pub struct Sound(Rc<Inner>);

/// The input level meter while it's wanted; it stops when dropped.
pub struct Meter(Option<gio::Subprocess>);

impl Drop for Meter {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            p.force_exit();
        }
    }
}

async fn run(argv: &[&str]) -> Result<(), String> {
    let args: Vec<&std::ffi::OsStr> = argv.iter().map(std::ffi::OsStr::new).collect();
    // pw-cli prints what it sent; that's not wanted in the app's output.
    let p = gio::Subprocess::newv(
        &args,
        gio::SubprocessFlags::STDERR_PIPE | gio::SubprocessFlags::STDOUT_SILENCE,
    )
    .map_err(|e| format!("couldn't start {}: {e}", argv[0]))?;
    let (_, err) = p
        .communicate_utf8_future(None)
        .await
        .map_err(|e| e.to_string())?;
    if p.is_successful() {
        Ok(())
    } else {
        Err(format!(
            "{} failed: {}",
            argv[0],
            err.map(|e| e.trim().to_string()).unwrap_or_default()
        ))
    }
}

/// A volume for `wpctl`: the percentage as a fraction.
fn fraction(percent: f64) -> String {
    format!("{:.2}", (percent / 100.0).max(0.0))
}

/// The freedesktop sound theme's file for a channel ("FL" → front-left).
pub fn channel_sound(channel: &str) -> Option<std::path::PathBuf> {
    let name = match channel {
        "FL" => "front-left",
        "FR" => "front-right",
        "FC" => "front-center",
        "RL" => "rear-left",
        "RR" => "rear-right",
        "RC" => "rear-center",
        "SL" => "side-left",
        "SR" => "side-right",
        "MONO" => "front-center",
        _ => return None,
    };
    let dirs = std::env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/run/current-system/sw/share:/usr/local/share:/usr/share".into());
    dirs.split(':').find_map(|d| {
        let p = std::path::Path::new(d)
            .join("sounds/freedesktop/stereo")
            .join(format!("audio-channel-{name}.oga"));
        p.exists().then_some(p)
    })
}

/// The channel's name in words ("Front left").
pub fn channel_words(channel: &str) -> String {
    match channel {
        "FL" => "Front left",
        "FR" => "Front right",
        "FC" => "Front center",
        "LFE" => "Subwoofer",
        "RL" => "Rear left",
        "RR" => "Rear right",
        "RC" => "Rear center",
        "SL" => "Side left",
        "SR" => "Side right",
        "MONO" => "Speaker",
        other => other,
    }
    .to_string()
}

impl Sound {
    fn new(objects: BTreeMap<u32, Value>, tools: Option<Tools>) -> Sound {
        let state = snd::parse(&objects);
        Sound(Rc::new(Inner {
            objects: RefCell::new(objects),
            state: RefCell::new(state),
            listeners: RefCell::default(),
            tools,
            monitor: RefCell::default(),
            calls: RefCell::default(),
            live: Cell::new(false),
        }))
    }

    /// Follows the user's PipeWire through `pw-dump --monitor`. `None` when
    /// it can't be started (no PipeWire tools).
    pub fn connect() -> Option<Sound> {
        let tools = Tools::default();
        let p = gio::Subprocess::newv(
            &[
                std::ffi::OsStr::new(&tools.pw_dump),
                std::ffi::OsStr::new("--monitor"),
                std::ffi::OsStr::new("--no-colors"),
            ],
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        )
        .ok()?;
        let stdout = p.stdout_pipe()?;
        let sound = Sound::new(BTreeMap::new(), Some(tools));
        sound.0.monitor.replace(Some(p));
        let weak = Rc::downgrade(&sound.0);
        glib::spawn_future_local(async move {
            read_monitor(weak, stdout).await;
        });
        Some(sound)
    }

    /// A stand-in with these objects (pw-dump's JSON).
    pub fn fake(objects: Vec<Value>) -> Sound {
        let mut m = BTreeMap::new();
        snd::merge(&mut m, &Value::Array(objects));
        let s = Sound::new(m, None);
        s.0.live.set(true);
        s
    }

    pub fn is_fake(&self) -> bool {
        self.0.tools.is_none()
    }

    /// Whether PipeWire has answered (the page waits, then says it isn't
    /// running if it never does).
    pub fn is_live(&self) -> bool {
        self.0.live.get()
    }

    pub fn state(&self) -> State {
        self.0.state.borrow().clone()
    }

    pub fn on_change(&self, f: impl Fn() + 'static) {
        self.0.listeners.borrow_mut().push(Box::new(f));
    }

    /// The stand-in's calls, as the real commands' words.
    pub fn calls(&self) -> Vec<String> {
        self.0.calls.borrow().clone()
    }

    /// Applies an update as `pw-dump --monitor` would send it (the
    /// stand-in, and the monitor's reader).
    pub fn apply_update(&self, update: &Value) {
        apply(&self.0, update);
    }

    fn fake_call(&self, words: String, change: impl FnOnce(&mut BTreeMap<u32, Value>)) {
        self.0.calls.borrow_mut().push(words);
        let mut objects = self.0.objects.borrow().clone();
        change(&mut objects);
        let all: Vec<Value> = objects.values().cloned().collect();
        self.0.objects.replace(BTreeMap::new());
        apply(&self.0, &Value::Array(all));
    }

    /// The default output or input.
    pub async fn set_default(&self, id: u32) -> Result<(), String> {
        match &self.0.tools {
            Some(t) => run(&[&t.wpctl, "set-default", &id.to_string()]).await,
            None => {
                self.fake_call(format!("set-default {id}"), |o| {
                    let Some(node) = o.get(&id) else { return };
                    let name = node["info"]["props"]["node.name"].clone();
                    let sink = node["info"]["props"]["media.class"] == "Audio/Sink";
                    let key = if sink {
                        "default.configured.audio.sink"
                    } else {
                        "default.configured.audio.source"
                    };
                    for m in o.values_mut() {
                        if m["props"]["metadata.name"] == "default"
                            && let Some(list) = m["metadata"].as_array_mut()
                        {
                            list.retain(|e| e["key"] != key);
                            list.push(serde_json::json!({"subject": 0, "key": key, "value": {"name": name}}));
                        }
                    }
                });
                Ok(())
            }
        }
    }

    /// A device's or app's volume, every channel (keeping the balance).
    pub async fn set_volume(&self, id: u32, percent: f64) -> Result<(), String> {
        match &self.0.tools {
            Some(t) => run(&[&t.wpctl, "set-volume", &id.to_string(), &fraction(percent)]).await,
            None => {
                self.fake_call(format!("set-volume {id} {}", fraction(percent)), |o| {
                    if let Some(v) = o
                        .get_mut(&id)
                        .and_then(|n| n["info"]["params"]["Props"].get_mut(0))
                    {
                        let vols: Vec<f64> = v["channelVolumes"]
                            .as_array()
                            .map(|a| a.iter().filter_map(Value::as_f64).collect())
                            .unwrap_or_default();
                        let top = vols.iter().copied().fold(0.0, f64::max);
                        let new: Vec<f64> = vols
                            .iter()
                            .map(|x| {
                                if top > 0.0 {
                                    snd::linear(
                                        percent * snd::percent(*x) / snd::percent(top).max(1.0),
                                    )
                                } else {
                                    snd::linear(percent)
                                }
                            })
                            .collect();
                        v["channelVolumes"] = serde_json::json!(new);
                    }
                });
                Ok(())
            }
        }
    }

    pub async fn set_mute(&self, id: u32, mute: bool) -> Result<(), String> {
        let m = if mute { "1" } else { "0" };
        match &self.0.tools {
            Some(t) => run(&[&t.wpctl, "set-mute", &id.to_string(), m]).await,
            None => {
                self.fake_call(format!("set-mute {id} {m}"), |o| {
                    if let Some(v) = o
                        .get_mut(&id)
                        .and_then(|n| n["info"]["params"]["Props"].get_mut(0))
                    {
                        v["mute"] = mute.into();
                    }
                });
                Ok(())
            }
        }
    }

    /// Per-channel volumes (linear), for the balance. A sound card's output
    /// keeps them on its active port (route), saved by WirePlumber as
    /// `wpctl` does; others on the node (found in the build VM: setting the
    /// node of a card's output wasn't what the card used).
    pub async fn set_channels(&self, id: u32, volumes: &[f64]) -> Result<(), String> {
        let list = volumes
            .iter()
            .map(|v| format!("{v:.6}"))
            .collect::<Vec<_>>()
            .join(", ");
        let pod = format!("{{ channelVolumes: [ {list} ] }}");
        let endpoint = {
            let st = self.0.state.borrow();
            st.output(id).or_else(|| st.input(id)).cloned()
        };
        let route = endpoint.as_ref().and_then(|e| e.route.zip(e.device));
        match &self.0.tools {
            Some(t) => match route {
                Some(((index, pd), device)) => {
                    let pod = format!(
                        "{{ index: {index}, device: {pd}, props: {{ channelVolumes: [ {list} ] }}, save: true }}"
                    );
                    run(&[&t.pw_cli, "set-param", &device.to_string(), "Route", &pod]).await
                }
                None => run(&[&t.pw_cli, "set-param", &id.to_string(), "Props", &pod]).await,
            },
            None => {
                let vols = volumes.to_vec();
                self.fake_call(format!("set-param {id} Props {pod}"), |o| {
                    if let Some(v) = o
                        .get_mut(&id)
                        .and_then(|n| n["info"]["params"]["Props"].get_mut(0))
                    {
                        v["channelVolumes"] = serde_json::json!(vols);
                    }
                });
                Ok(())
            }
        }
    }

    /// A card's mode (a profile index).
    pub async fn set_profile(&self, card: u32, index: u32) -> Result<(), String> {
        match &self.0.tools {
            Some(t) => {
                run(&[
                    &t.wpctl,
                    "set-profile",
                    &card.to_string(),
                    &index.to_string(),
                ])
                .await
            }
            None => {
                self.fake_call(format!("set-profile {card} {index}"), |o| {
                    if let Some(d) = o.get_mut(&card) {
                        d["info"]["params"]["Profile"] = serde_json::json!([{"index": index}]);
                    }
                });
                Ok(())
            }
        }
    }

    /// Sends an app to a device (`None`: back to the default). WirePlumber
    /// remembers it for that app. `target.object` holds the output's serial,
    /// as PipeWire's PulseAudio server sets it: by name, WirePlumber moved
    /// the app but didn't remember (found in the build VM).
    pub async fn move_stream(&self, stream: u32, output: Option<&str>) -> Result<(), String> {
        let id = stream.to_string();
        let serial = output.and_then(|name| {
            self.0
                .state
                .borrow()
                .outputs
                .iter()
                .find(|e| e.name == name)
                .and_then(|e| e.serial)
        });
        match (&self.0.tools, output) {
            (Some(t), Some(name)) => {
                let value = serial.map_or_else(|| name.to_string(), |s| s.to_string());
                run(&[&t.pw_metadata, &id, "target.object", &value, "Spa:Id"]).await
            }
            (Some(t), None) => run(&[&t.pw_metadata, "-d", &id, "target.object"]).await,
            (None, _) => {
                let target = output.map(String::from);
                self.fake_call(
                    format!("target.object {id} {}", output.unwrap_or("(default)")),
                    |o| {
                        let sink_id = target.as_ref().and_then(|t| {
                            o.iter()
                                .find(|(_, v)| v["info"]["props"]["node.name"] == t.as_str())
                                .map(|(k, _)| *k)
                        });
                        for m in o.values_mut() {
                            if m["props"]["metadata.name"] == "default"
                                && let Some(list) = m["metadata"].as_array_mut()
                            {
                                list.retain(|e| !(e["key"] == "target.object" && e["subject"] == stream));
                                if let Some(t) = &target {
                                    list.push(serde_json::json!({"subject": stream, "key": "target.object", "value": t}));
                                }
                            }
                            if m["type"] == "PipeWire:Interface:Link"
                                && m["info"]["output-node-id"] == stream
                                && let Some(s) = sink_id
                            {
                                m["info"]["input-node-id"] = s.into();
                            }
                        }
                    },
                );
                Ok(())
            }
        }
    }

    /// Plays the channel's test sound on that speaker of the output.
    pub async fn test(&self, output: &str, channel: &str) -> Result<(), String> {
        let Some(t) = &self.0.tools else {
            self.0
                .calls
                .borrow_mut()
                .push(format!("test {output} {channel}"));
            return Ok(());
        };
        let file = channel_sound(channel)
            .ok_or("The test sounds aren't installed (sound-theme-freedesktop).")?;
        let file = file.display().to_string();
        let map = if channel == "MONO" { "MONO" } else { channel };
        run(&[&t.pw_play, "--target", output, "--channel-map", map, &file]).await
    }

    /// The input's level, 0–1, about ten times a second, while the Meter
    /// is kept.
    pub fn meter(&self, input: &str, level: impl Fn(f64) + 'static) -> Meter {
        let Some(t) = &self.0.tools else {
            level(0.5);
            return Meter(None);
        };
        let args = [
            t.pw_record.as_str(),
            "--target",
            input,
            "--rate",
            "8000",
            "--channels",
            "1",
            "--format",
            "f32",
            "-",
        ];
        let os: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
        let Ok(p) = gio::Subprocess::newv(
            &os,
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        ) else {
            return Meter(None);
        };
        if let Some(out) = p.stdout_pipe() {
            glib::spawn_future_local(async move {
                // 800 samples of f32 = a tenth of a second at 8 kHz.
                loop {
                    let Ok(bytes) = out.read_bytes_future(3200, glib::Priority::DEFAULT).await
                    else {
                        break;
                    };
                    if bytes.is_empty() {
                        break;
                    }
                    let peak = bytes
                        .chunks_exact(4)
                        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]).abs())
                        .fold(0.0f32, f32::max);
                    level(f64::from(peak.min(1.0)));
                }
            });
        }
        Meter(Some(p))
    }
}

fn apply(inner: &Inner, update: &Value) {
    snd::merge(&mut inner.objects.borrow_mut(), update);
    let state = snd::parse(&inner.objects.borrow());
    let changed = *inner.state.borrow() != state;
    inner.state.replace(state);
    inner.live.set(true);
    if changed {
        for l in inner.listeners.borrow().iter() {
            l();
        }
    }
}

/// Reads `pw-dump --monitor`'s stream of JSON arrays.
async fn read_monitor(weak: Weak<Inner>, stdout: gio::InputStream) {
    let mut buffer: Vec<u8> = Vec::new();
    loop {
        let Ok(bytes) = stdout
            .read_bytes_future(65536, glib::Priority::DEFAULT)
            .await
        else {
            break;
        };
        if bytes.is_empty() {
            break;
        }
        buffer.extend_from_slice(&bytes);
        let mut consumed = 0;
        let mut updates = Vec::new();
        {
            let mut stream = serde_json::Deserializer::from_slice(&buffer).into_iter::<Value>();
            while let Some(Ok(v)) = stream.next() {
                consumed = stream.byte_offset();
                updates.push(v);
            }
        }
        buffer.drain(..consumed);
        let Some(inner) = weak.upgrade() else {
            return;
        };
        for u in updates {
            apply(&inner, &u);
        }
    }
    if let Some(inner) = weak.upgrade() {
        inner.live.set(false);
        for l in inner.listeners.borrow().iter() {
            l();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stand_in_records_calls_and_changes_its_state() {
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            ctx.block_on(async {
                let s = Sound::fake(gm_core::sound::testing::graph());
                let changes = Rc::new(Cell::new(0));
                let c = changes.clone();
                s.on_change(move || c.set(c.get() + 1));
                assert_eq!(s.state().default_output().map(|e| e.id), Some(41));
                s.set_default(51).await.unwrap();
                assert_eq!(s.state().default_output().map(|e| e.id), Some(51));
                s.set_volume(41, 80.0).await.unwrap();
                let v = s.state().output(41).unwrap().volumes.clone();
                assert_eq!(snd::volume_percent(&v), 80.0);
                s.set_mute(41, true).await.unwrap();
                assert!(s.state().output(41).unwrap().mute);
                s.set_profile(40, 2).await.unwrap();
                assert_eq!(s.state().cards[0].active, Some(2));
                s.move_stream(70, Some("null-sink")).await.unwrap();
                let st = s.state();
                assert_eq!(st.streams[0].target.as_deref(), Some("null-sink"));
                assert_eq!(st.streams[0].output, Some(60));
                assert_eq!(
                    s.calls(),
                    vec![
                        "set-default 51",
                        "set-volume 41 0.80",
                        "set-mute 41 1",
                        "set-profile 40 2",
                        "target.object 70 null-sink"
                    ]
                );
                assert_eq!(changes.get(), 5);
            })
        })
        .unwrap();
    }

    #[test]
    fn channel_words_and_fractions() {
        assert_eq!(channel_words("FL"), "Front left");
        assert_eq!(fraction(45.0), "0.45");
    }
}
