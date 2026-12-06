// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Sound's link to the sound system (gimbal-manager-prompts/
//! M4-sound.md), as the user: the PulseAudio API on PipeWire's PulseAudio
//! server, through libpulse on glib's main loop (Kyle's choice, Dec 6). It's
//! the interface pavucontrol and most settings apps use, with defined calls
//! for everything the page does:
//! - the lists of outputs, inputs, apps playing sound and cards, and the
//!   defaults, read again whenever the server reports a change (live
//!   updates: a change in Noctalia, a plugged headset, a new app);
//! - the default output and input, volumes per channel (balance), mute, a
//!   card's profile, and moving an app to an output (WirePlumber remembers
//!   it for the app).
//!
//! `pw-play` plays the test sound on one speaker and `pw-record` feeds the
//! input's level meter.
//!
//! Nothing is stored here: PipeWire and WirePlumber keep it all (D17), so
//! Noctalia and this page show the same. The page connects only while it's
//! shown. `Sound::fake` stands in for tests.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gio::prelude::*;
use gm_core::sound::{self as snd, Card, Endpoint, Profile, State, Stream};
use libpulse_binding as pa;
use libpulse_glib_binding::Mainloop as GlibMainloop;
use pa::callbacks::ListResult;
use pa::context::subscribe::InterestMaskSet;
use pa::context::{Context, FlagSet, State as ContextState};
use pa::def::PortAvailable;
use pa::volume::{ChannelVolumes, Volume};

type Listener = Box<dyn Fn()>;

/// The connection: the context and the main-loop glue it runs on (the glue
/// must outlive the context).
struct Conn {
    context: Rc<RefCell<Context>>,
    _mainloop: GlibMainloop,
}

struct Inner {
    state: RefCell<State>,
    listeners: RefCell<Vec<Listener>>,
    /// `None` for the stand-in.
    conn: RefCell<Option<Conn>>,
    /// The stand-in's record of what it was asked.
    calls: RefCell<Vec<String>>,
    /// The server has answered with a first full list.
    live: Cell<bool>,
    /// The connection failed or ended.
    failed: Cell<bool>,
    /// A refresh is running; `again` asks for one more after it.
    refreshing: Cell<bool>,
    again: Cell<bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            conn.context.borrow_mut().disconnect();
        }
    }
}

/// The sound system, as PipeWire's PulseAudio server reports it.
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

/// The freedesktop sound theme's file for a channel ("FL" → front-left).
pub fn channel_sound(channel: &str) -> Option<std::path::PathBuf> {
    let name = match channel {
        "FL" => "front-left",
        "FR" => "front-right",
        "FC" | "MONO" => "front-center",
        "RL" => "rear-left",
        "RR" => "rear-right",
        "RC" => "rear-center",
        "SL" => "side-left",
        "SR" => "side-right",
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

/// PulseAudio's channel position as a short name.
fn short(p: pa::channelmap::Position) -> String {
    use pa::channelmap::Position as P;
    match p {
        P::Mono => "MONO",
        P::FrontLeft => "FL",
        P::FrontRight => "FR",
        P::FrontCenter => "FC",
        P::Lfe => "LFE",
        P::RearLeft => "RL",
        P::RearRight => "RR",
        P::RearCenter => "RC",
        P::SideLeft => "SL",
        P::SideRight => "SR",
        _ => "AUX",
    }
    .to_string()
}

fn percents(v: &ChannelVolumes) -> Vec<f64> {
    v.get()
        .iter()
        .map(|x| f64::from(x.0) / f64::from(Volume::NORMAL.0) * 100.0)
        .collect()
}

fn channel_volumes(percents: &[f64]) -> ChannelVolumes {
    let mut cv = ChannelVolumes::default();
    cv.set_len(percents.len().clamp(1, 32) as u8);
    for (slot, p) in cv.get_mut().iter_mut().zip(percents) {
        *slot = Volume((p.max(0.0) / 100.0 * f64::from(Volume::NORMAL.0)).round() as u32);
    }
    cv
}

/// An output or input as read, before its plain name.
struct Device {
    endpoint: Endpoint,
    description: String,
    nick: String,
    api: String,
    port: Option<String>,
}

/// What one refresh gathers, until all five answers are in.
#[derive(Default)]
struct Gather {
    defaults: Option<(Option<String>, Option<String>)>,
    sinks: Option<Vec<Device>>,
    sources: Option<Vec<Device>>,
    streams: Option<Vec<Stream>>,
    cards: Option<Vec<(Card, String)>>,
    acc_sinks: Vec<Device>,
    acc_sources: Vec<Device>,
    acc_streams: Vec<Stream>,
    acc_cards: Vec<(Card, String)>,
}

impl Gather {
    fn done(&self) -> bool {
        self.defaults.is_some()
            && self.sinks.is_some()
            && self.sources.is_some()
            && self.streams.is_some()
            && self.cards.is_some()
    }

    fn state(self) -> State {
        let cards = self.cards.unwrap_or_default();
        let card_nick = |c: Option<u32>| {
            c.and_then(|c| cards.iter().find(|(card, _)| card.id == c))
                .map(|(_, nick)| nick.clone())
                .unwrap_or_default()
        };
        let named = |list: Vec<Device>| -> Vec<Endpoint> {
            list.into_iter()
                .map(|d| {
                    let nick = card_nick(d.endpoint.card);
                    let mut e = d.endpoint;
                    e.title = snd::title(&snd::Naming {
                        name: &e.name,
                        description: &d.description,
                        nick: &d.nick,
                        api: &d.api,
                        port: d.port.as_deref(),
                        card_nick: &nick,
                    });
                    e
                })
                .collect()
        };
        let (default_output, default_input) = self.defaults.unwrap_or_default();
        let outputs = named(self.sinks.unwrap_or_default());
        let inputs = named(self.sources.unwrap_or_default());
        let mut st = State {
            outputs,
            inputs,
            streams: self.streams.unwrap_or_default(),
            cards: cards.into_iter().map(|(c, _)| c).collect(),
            default_output,
            default_input,
        };
        st.disambiguate();
        st
    }
}

/// What a sink or source gives, for `device`.
struct Read<'a> {
    index: u32,
    name: Option<&'a str>,
    description: Option<&'a str>,
    proplist: &'a pa::proplist::Proplist,
    volume: &'a ChannelVolumes,
    map: &'a pa::channelmap::Map,
    mute: bool,
    card: Option<u32>,
    port: Option<(Option<&'a str>, PortAvailable)>,
    /// The active port's name.
    active: Option<&'a str>,
    /// Every port: name, description, availability.
    ports: Vec<(Option<&'a str>, Option<&'a str>, PortAvailable)>,
}

fn device(r: Read) -> Device {
    let name = r.name.unwrap_or("").to_string();
    let api = r.proplist.get_str("device.api").unwrap_or_default();
    Device {
        endpoint: Endpoint {
            id: r.index,
            bluetooth: api == "bluez5" || name.starts_with("bluez_"),
            name,
            title: String::new(),
            volumes: percents(r.volume),
            channels: r.map.get().iter().map(|p| short(*p)).collect(),
            mute: r.mute,
            plugged: r.port.is_none_or(|(_, a)| a != PortAvailable::No),
            card: r.card,
            ports: r
                .ports
                .iter()
                .filter_map(|(n, d, a)| {
                    let name = (*n)?.to_string();
                    let title = d.filter(|d| !d.is_empty()).unwrap_or(&name).to_string();
                    Some(snd::Port {
                        name,
                        title,
                        plugged: *a != PortAvailable::No,
                    })
                })
                .collect(),
            port: r.active.map(String::from),
        },
        description: r.description.unwrap_or("").to_string(),
        nick: r.proplist.get_str("node.nick").unwrap_or_default(),
        api,
        port: r.port.and_then(|(d, _)| d.map(String::from)),
    }
}

/// What kind of thing an id is, for the calls that differ by kind.
#[derive(Clone, Copy)]
enum Kind {
    Output,
    Input,
    App,
}

impl Sound {
    fn new(state: State, conn: Option<Conn>) -> Sound {
        Sound(Rc::new(Inner {
            state: RefCell::new(state),
            listeners: RefCell::default(),
            conn: RefCell::new(conn),
            calls: RefCell::default(),
            live: Cell::new(false),
            failed: Cell::new(false),
            refreshing: Cell::new(false),
            again: Cell::new(false),
        }))
    }

    /// Connects to PipeWire's PulseAudio server on glib's default main
    /// context. `None` when the library can't make a context.
    pub fn connect() -> Option<Sound> {
        let mainloop = GlibMainloop::new(None)?;
        let mut props = pa::proplist::Proplist::new()?;
        let _ = props.set_str(pa::proplist::properties::APPLICATION_NAME, "Gimbal Manager");
        let _ = props.set_str(
            pa::proplist::properties::APPLICATION_ICON_NAME,
            "io.github.kcanady21.GimbalManager",
        );
        let context = Context::new_with_proplist(&mainloop, "Gimbal Manager", &props)?;
        let context = Rc::new(RefCell::new(context));
        let sound = Sound::new(
            State::default(),
            Some(Conn {
                context: context.clone(),
                _mainloop: mainloop,
            }),
        );
        let weak = Rc::downgrade(&sound.0);
        // Callbacks only queue work: libpulse may call them while the
        // context is in use.
        context
            .borrow_mut()
            .set_state_callback(Some(Box::new(move || {
                let w = weak.clone();
                glib::idle_add_local_once(move || {
                    if let Some(inner) = w.upgrade() {
                        on_state(&inner);
                    }
                });
            })));
        if context
            .borrow_mut()
            .connect(None, FlagSet::NOAUTOSPAWN, None)
            .is_err()
        {
            sound.0.failed.set(true);
        }
        Some(sound)
    }

    /// A stand-in with this state.
    pub fn fake(state: State) -> Sound {
        let s = Sound::new(state, None);
        s.0.live.set(true);
        s
    }

    pub fn is_fake(&self) -> bool {
        self.0.conn.borrow().is_none()
    }

    /// The server has answered (the page shows its controls).
    pub fn is_live(&self) -> bool {
        self.0.live.get()
    }

    /// The connection failed or ended (the page says the sound system isn't
    /// running).
    pub fn has_failed(&self) -> bool {
        self.0.failed.get()
    }

    pub fn state(&self) -> State {
        self.0.state.borrow().clone()
    }

    pub fn on_change(&self, f: impl Fn() + 'static) {
        self.0.listeners.borrow_mut().push(Box::new(f));
    }

    /// The stand-in's calls.
    pub fn calls(&self) -> Vec<String> {
        self.0.calls.borrow().clone()
    }

    /// Replaces the state as if the server had reported it (the stand-in).
    pub fn set_state(&self, state: State) {
        apply(&self.0, state);
    }

    fn fake_call(&self, words: String, change: impl FnOnce(&mut State)) {
        self.0.calls.borrow_mut().push(words);
        let mut st = self.state();
        change(&mut st);
        apply(&self.0, st);
    }

    fn context(&self) -> Option<Rc<RefCell<Context>>> {
        self.0.conn.borrow().as_ref().map(|c| c.context.clone())
    }

    fn kind(&self, id: u32) -> Option<Kind> {
        let st = self.0.state.borrow();
        if st.output(id).is_some() {
            Some(Kind::Output)
        } else if st.input(id).is_some() {
            Some(Kind::Input)
        } else if st.streams.iter().any(|s| s.id == id) {
            Some(Kind::App)
        } else {
            None
        }
    }

    /// Runs one operation and waits for its answer.
    async fn op(
        &self,
        start: impl FnOnce(&mut Context, Box<dyn FnMut(bool) + 'static>),
    ) -> Result<(), String> {
        let ctx = self.context().ok_or("not connected")?;
        let (tx, rx) = async_channel::bounded::<bool>(1);
        start(
            &mut ctx.borrow_mut(),
            Box::new(move |ok| {
                let _ = tx.try_send(ok);
            }),
        );
        match rx.recv().await {
            Ok(true) => Ok(()),
            _ => Err("The sound system didn't take the change.".into()),
        }
    }

    /// The default output or input.
    pub async fn set_default(&self, id: u32) -> Result<(), String> {
        let (name, output) = {
            let st = self.0.state.borrow();
            match (st.output(id), st.input(id)) {
                (Some(e), _) => (e.name.clone(), true),
                (None, Some(e)) => (e.name.clone(), false),
                _ => return Err("That device isn't there any more.".into()),
            }
        };
        if self.is_fake() {
            self.fake_call(format!("set-default {id}"), |s| {
                if output {
                    s.default_output = Some(name);
                } else {
                    s.default_input = Some(name);
                }
            });
            return Ok(());
        }
        self.op(move |c, done| {
            if output {
                c.set_default_sink(&name, done);
            } else {
                c.set_default_source(&name, done);
            }
        })
        .await
    }

    /// A device's or app's volume, every channel (keeping the balance).
    pub async fn set_volume(&self, id: u32, percent: f64) -> Result<(), String> {
        let current = {
            let st = self.0.state.borrow();
            st.output(id)
                .or_else(|| st.input(id))
                .map(|e| e.volumes.clone())
                .or_else(|| {
                    st.streams
                        .iter()
                        .find(|s| s.id == id)
                        .map(|s| s.volumes.clone())
                })
        };
        let Some(current) = current else {
            return Err("That isn't there any more.".into());
        };
        let volumes = snd::scaled(&current, percent);
        if self.is_fake() {
            self.fake_call(format!("set-volume {id} {percent:.0}"), |s| {
                set_fake_volumes(s, id, volumes)
            });
            return Ok(());
        }
        self.write_volumes(id, volumes).await
    }

    /// Per-channel volumes in percent (the balance).
    pub async fn set_channels(&self, id: u32, volumes: &[f64]) -> Result<(), String> {
        if self.is_fake() {
            let list: Vec<String> = volumes.iter().map(|v| format!("{v:.0}")).collect();
            let v = volumes.to_vec();
            self.fake_call(format!("set-channels {id} {}", list.join(",")), |s| {
                set_fake_volumes(s, id, v)
            });
            return Ok(());
        }
        self.write_volumes(id, volumes.to_vec()).await
    }

    async fn write_volumes(&self, id: u32, volumes: Vec<f64>) -> Result<(), String> {
        let kind = self.kind(id).ok_or("That isn't there any more.")?;
        let cv = channel_volumes(&volumes);
        self.op(move |c, done| {
            let mut i = c.introspect();
            match kind {
                Kind::Output => {
                    i.set_sink_volume_by_index(id, &cv, Some(done));
                }
                Kind::Input => {
                    i.set_source_volume_by_index(id, &cv, Some(done));
                }
                Kind::App => {
                    i.set_sink_input_volume(id, &cv, Some(done));
                }
            }
        })
        .await
    }

    pub async fn set_mute(&self, id: u32, mute: bool) -> Result<(), String> {
        if self.is_fake() {
            self.fake_call(format!("set-mute {id} {}", u8::from(mute)), |s| {
                for e in s.outputs.iter_mut().chain(s.inputs.iter_mut()) {
                    if e.id == id {
                        e.mute = mute;
                    }
                }
                for t in s.streams.iter_mut() {
                    if t.id == id {
                        t.mute = mute;
                    }
                }
            });
            return Ok(());
        }
        let kind = self.kind(id).ok_or("That isn't there any more.")?;
        self.op(move |c, done| {
            let mut i = c.introspect();
            match kind {
                Kind::Output => {
                    i.set_sink_mute_by_index(id, mute, Some(done));
                }
                Kind::Input => {
                    i.set_source_mute_by_index(id, mute, Some(done));
                }
                Kind::App => {
                    i.set_sink_input_mute(id, mute, Some(done));
                }
            }
        })
        .await
    }

    /// A device's port: the speakers or the headphone jack of one output.
    pub async fn set_port(&self, id: u32, port: &str) -> Result<(), String> {
        let p = port.to_string();
        let output = match self.kind(id) {
            Some(Kind::Output) => true,
            Some(Kind::Input) => false,
            _ => return Err("That device isn't there any more.".into()),
        };
        if self.is_fake() {
            self.fake_call(format!("set-port {id} {port}"), |s| {
                for e in s.outputs.iter_mut().chain(s.inputs.iter_mut()) {
                    if e.id != id {
                        continue;
                    }
                    if let Some(q) = e.ports.iter().find(|q| q.name == p) {
                        e.title = q.title.clone();
                        e.plugged = q.plugged;
                    }
                    e.port = Some(p.clone());
                }
            });
            return Ok(());
        }
        self.op(move |c, done| {
            let mut i = c.introspect();
            if output {
                i.set_sink_port_by_index(id, &p, Some(done));
            } else {
                i.set_source_port_by_index(id, &p, Some(done));
            }
        })
        .await
    }

    /// A card's mode (a profile's name).
    pub async fn set_profile(&self, card: u32, profile: &str) -> Result<(), String> {
        let p = profile.to_string();
        if self.is_fake() {
            self.fake_call(format!("set-profile {card} {profile}"), |s| {
                if let Some(c) = s.cards.iter_mut().find(|c| c.id == card) {
                    c.active = Some(p);
                }
            });
            return Ok(());
        }
        self.op(move |c, done| {
            c.introspect()
                .set_card_profile_by_index(card, &p, Some(done));
        })
        .await
    }

    /// Sends an app to an output (`None`: the default output). WirePlumber
    /// remembers it for the app.
    pub async fn move_stream(&self, stream: u32, output: Option<u32>) -> Result<(), String> {
        let target = output.or_else(|| self.0.state.borrow().default_output().map(|e| e.id));
        let Some(target) = target else {
            return Err("There's no output to send it to.".into());
        };
        if self.is_fake() {
            let words = match output {
                Some(o) => format!("move {stream} {o}"),
                None => format!("move {stream} default"),
            };
            self.fake_call(words, |s| {
                if let Some(t) = s.streams.iter_mut().find(|t| t.id == stream) {
                    t.output = Some(target);
                }
            });
            return Ok(());
        }
        self.op(move |c, done| {
            c.introspect()
                .move_sink_input_by_index(stream, target, Some(done));
        })
        .await
    }

    /// Plays the channel's test sound on that speaker of the output.
    pub async fn test(&self, output: &str, channel: &str) -> Result<(), String> {
        if self.is_fake() {
            self.0
                .calls
                .borrow_mut()
                .push(format!("test {output} {channel}"));
            return Ok(());
        }
        let file = channel_sound(channel)
            .ok_or("The test sounds aren't installed (sound-theme-freedesktop).")?;
        let file = file.display().to_string();
        run(&[
            "pw-play",
            "--target",
            output,
            "--channel-map",
            channel,
            &file,
        ])
        .await
    }

    /// The input's level, 0–1, about ten times a second, while the Meter
    /// is kept.
    pub fn meter(&self, input: &str, level: impl Fn(f64) + 'static) -> Meter {
        if self.is_fake() {
            level(0.5);
            return Meter(None);
        }
        let args = [
            "pw-record",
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
                // 800 samples of f32: a tenth of a second at 8 kHz.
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

fn set_fake_volumes(s: &mut State, id: u32, v: Vec<f64>) {
    for e in s.outputs.iter_mut().chain(s.inputs.iter_mut()) {
        if e.id == id {
            e.volumes = v.clone();
        }
    }
    for t in s.streams.iter_mut() {
        if t.id == id {
            t.volumes = v.clone();
        }
    }
}

fn apply(inner: &Inner, state: State) {
    let changed = *inner.state.borrow() != state || !inner.live.get();
    inner.state.replace(state);
    inner.live.set(true);
    if changed {
        notify(inner);
    }
}

fn notify(inner: &Inner) {
    for l in inner.listeners.borrow().iter() {
        l();
    }
}

fn on_state(inner: &Rc<Inner>) {
    let Some(ctx) = inner.conn.borrow().as_ref().map(|c| c.context.clone()) else {
        return;
    };
    let state = ctx.borrow().get_state();
    match state {
        ContextState::Ready => {
            let weak = Rc::downgrade(inner);
            ctx.borrow_mut()
                .set_subscribe_callback(Some(Box::new(move |_, _, _| {
                    let w = weak.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(i) = w.upgrade() {
                            refresh(&i);
                        }
                    });
                })));
            ctx.borrow_mut().subscribe(
                InterestMaskSet::SINK
                    | InterestMaskSet::SOURCE
                    | InterestMaskSet::SINK_INPUT
                    | InterestMaskSet::CARD
                    | InterestMaskSet::SERVER,
                |_| {},
            );
            refresh(inner);
        }
        ContextState::Failed | ContextState::Terminated => {
            inner.failed.set(true);
            inner.live.set(false);
            notify(inner);
        }
        _ => {}
    }
}

/// Marks one list read; once all five are, the state is applied.
fn finish(gather: &Rc<RefCell<Gather>>, weak: &Weak<Inner>) {
    if !gather.borrow().done() {
        return;
    }
    let g = std::mem::take(&mut *gather.borrow_mut());
    let w = weak.clone();
    glib::idle_add_local_once(move || {
        let Some(inner) = w.upgrade() else { return };
        apply(&inner, g.state());
        inner.refreshing.set(false);
        if inner.again.replace(false) {
            refresh(&inner);
        }
    });
}

/// Reads everything again; a change that arrives meanwhile asks for one
/// more read after it.
fn refresh(inner: &Rc<Inner>) {
    if inner.refreshing.replace(true) {
        inner.again.set(true);
        return;
    }
    let Some(ctx) = inner.conn.borrow().as_ref().map(|c| c.context.clone()) else {
        inner.refreshing.set(false);
        return;
    };
    let gather = Rc::new(RefCell::new(Gather::default()));
    let weak = Rc::downgrade(inner);
    let intro = ctx.borrow().introspect();
    {
        let (g, w) = (gather.clone(), weak.clone());
        intro.get_server_info(move |info| {
            g.borrow_mut().defaults = Some((
                info.default_sink_name.as_ref().map(|s| s.to_string()),
                info.default_source_name.as_ref().map(|s| s.to_string()),
            ));
            finish(&g, &w);
        });
    }
    {
        let (g, w) = (gather.clone(), weak.clone());
        intro.get_sink_info_list(move |r| match r {
            ListResult::Item(i) => {
                let d = device(Read {
                    index: i.index,
                    name: i.name.as_deref(),
                    description: i.description.as_deref(),
                    proplist: &i.proplist,
                    volume: &i.volume,
                    map: &i.channel_map,
                    mute: i.mute,
                    card: i.card,
                    port: i
                        .active_port
                        .as_ref()
                        .map(|p| (p.description.as_deref(), p.available)),
                    active: i.active_port.as_ref().and_then(|p| p.name.as_deref()),
                    ports: i
                        .ports
                        .iter()
                        .map(|p| (p.name.as_deref(), p.description.as_deref(), p.available))
                        .collect(),
                });
                g.borrow_mut().acc_sinks.push(d);
            }
            _ => {
                {
                    let mut gb = g.borrow_mut();
                    let list = std::mem::take(&mut gb.acc_sinks);
                    gb.sinks = Some(list);
                }
                finish(&g, &w);
            }
        });
    }
    {
        let (g, w) = (gather.clone(), weak.clone());
        intro.get_source_info_list(move |r| match r {
            ListResult::Item(i) => {
                // A monitor of an output isn't an input people choose.
                if i.monitor_of_sink.is_some() {
                    return;
                }
                let d = device(Read {
                    index: i.index,
                    name: i.name.as_deref(),
                    description: i.description.as_deref(),
                    proplist: &i.proplist,
                    volume: &i.volume,
                    map: &i.channel_map,
                    mute: i.mute,
                    card: i.card,
                    port: i
                        .active_port
                        .as_ref()
                        .map(|p| (p.description.as_deref(), p.available)),
                    active: i.active_port.as_ref().and_then(|p| p.name.as_deref()),
                    ports: i
                        .ports
                        .iter()
                        .map(|p| (p.name.as_deref(), p.description.as_deref(), p.available))
                        .collect(),
                });
                g.borrow_mut().acc_sources.push(d);
            }
            _ => {
                {
                    let mut gb = g.borrow_mut();
                    let list = std::mem::take(&mut gb.acc_sources);
                    gb.sources = Some(list);
                }
                finish(&g, &w);
            }
        });
    }
    {
        let (g, w) = (gather.clone(), weak.clone());
        intro.get_sink_input_info_list(move |r| match r {
            ListResult::Item(i) => {
                let p = &i.proplist;
                let app = [
                    p.get_str(pa::proplist::properties::APPLICATION_NAME),
                    i.name.as_ref().map(|n| n.to_string()),
                ]
                .into_iter()
                .flatten()
                .find(|x| !x.is_empty())
                .unwrap_or_default();
                let role = p
                    .get_str(pa::proplist::properties::MEDIA_ROLE)
                    .unwrap_or_default();
                g.borrow_mut().acc_streams.push(Stream {
                    id: i.index,
                    app,
                    icon: p
                        .get_str(pa::proplist::properties::APPLICATION_ICON_NAME)
                        .unwrap_or_default(),
                    media: p
                        .get_str(pa::proplist::properties::MEDIA_NAME)
                        .unwrap_or_default(),
                    volumes: percents(&i.volume),
                    channels: i.channel_map.get().iter().map(|x| short(*x)).collect(),
                    mute: i.mute,
                    output: Some(i.sink),
                    system: matches!(role.as_str(), "event" | "Notification" | "Event"),
                });
            }
            _ => {
                {
                    let mut gb = g.borrow_mut();
                    let list = std::mem::take(&mut gb.acc_streams);
                    gb.streams = Some(list);
                }
                finish(&g, &w);
            }
        });
    }
    {
        let (g, w) = (gather.clone(), weak.clone());
        intro.get_card_info_list(move |r| match r {
            ListResult::Item(i) => {
                let p = &i.proplist;
                let api = p.get_str("device.api").unwrap_or_default();
                let title = [
                    p.get_str(pa::proplist::properties::DEVICE_DESCRIPTION),
                    p.get_str("device.nick"),
                    i.name.as_ref().map(|n| n.to_string()),
                ]
                .into_iter()
                .flatten()
                .find(|x| !x.is_empty())
                .unwrap_or_default();
                let nick = p.get_str("device.nick").unwrap_or_default();
                let card = Card {
                    id: i.index,
                    title,
                    bluetooth: api == "bluez5",
                    profiles: i
                        .profiles
                        .iter()
                        .map(|pr| Profile {
                            name: pr.name.as_deref().unwrap_or("").to_string(),
                            description: pr.description.as_deref().unwrap_or("").to_string(),
                            available: pr.available,
                        })
                        .collect(),
                    active: i
                        .active_profile
                        .as_ref()
                        .and_then(|a| a.name.as_ref().map(|n| n.to_string())),
                };
                g.borrow_mut().acc_cards.push((card, nick));
            }
            _ => {
                {
                    let mut gb = g.borrow_mut();
                    let list = std::mem::take(&mut gb.acc_cards);
                    gb.cards = Some(list);
                }
                finish(&g, &w);
            }
        });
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
                let s = Sound::fake(snd::testing::state());
                let changes = Rc::new(Cell::new(0));
                let c = changes.clone();
                s.on_change(move || c.set(c.get() + 1));
                assert_eq!(s.state().default_output().map(|e| e.id), Some(41));
                s.set_default(51).await.unwrap();
                assert_eq!(s.state().default_output().map(|e| e.id), Some(51));
                s.set_volume(41, 80.0).await.unwrap();
                assert_eq!(s.state().output(41).unwrap().volumes, vec![80.0, 64.0]);
                s.set_mute(41, true).await.unwrap();
                assert!(s.state().output(41).unwrap().mute);
                s.set_profile(40, "output:hdmi-stereo").await.unwrap();
                assert_eq!(
                    s.state().cards[0].active.as_deref(),
                    Some("output:hdmi-stereo")
                );
                s.move_stream(70, Some(60)).await.unwrap();
                assert_eq!(s.state().streams[0].output, Some(60));
                assert_eq!(
                    s.calls(),
                    vec![
                        "set-default 51",
                        "set-volume 41 80",
                        "set-mute 41 1",
                        "set-profile 40 output:hdmi-stereo",
                        "move 70 60"
                    ]
                );
                assert_eq!(changes.get(), 5);
            })
        })
        .unwrap();
    }

    #[test]
    fn volumes_go_to_and_from_pulseaudio() {
        let cv = channel_volumes(&[100.0, 50.0]);
        assert_eq!(cv.get()[0], Volume::NORMAL);
        assert_eq!(percents(&cv), vec![100.0, 50.0]);
        assert_eq!(channel_words("FL"), "Front left");
        assert_eq!(short(pa::channelmap::Position::SideRight), "SR");
    }
}
