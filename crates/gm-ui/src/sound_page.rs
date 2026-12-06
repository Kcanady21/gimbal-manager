// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Sound (gimbal-manager-prompts/M4-sound.md): Output (device,
//! volume, mute, balance, Test…, "Allow louder than 100 %"), Input (device,
//! volume, mute, a level meter), the apps playing sound (volume, mute, their
//! output), and each sound card's mode. Everything acts on PipeWire's
//! PulseAudio server through gm-system's `Sound` (D17: nothing of Noctalia's
//! is read or changed, and both show the same state). On the real system the
//! page connects only while it's shown, and lets go when it's hidden. The page updates its widgets in place when
//! PipeWire reports a change, and only rebuilds when devices or apps come
//! and go, so a slider being dragged isn't pulled away.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gm_core::sound::{self as snd, SoundSettings, State};
use gm_system::sound::{Meter, Sound};

/// Where the page's own setting is kept.
pub fn settings_path(source: &crate::apps_page::Source) -> PathBuf {
    match source {
        crate::apps_page::Source::System => glib::user_config_dir()
            .join("gimbal")
            .join(SoundSettings::FILE_NAME),
        crate::apps_page::Source::Fake(dir) => dir.join(SoundSettings::FILE_NAME),
    }
}

/// Sends at most one change at a time while a slider is dragged; the last
/// value always gets sent.
#[derive(Clone, Default)]
struct Throttle {
    pending: Rc<Cell<Option<f64>>>,
    busy: Rc<Cell<bool>>,
}

impl Throttle {
    fn send<F, Fut>(&self, value: f64, send: F)
    where
        F: Fn(f64) -> Fut + 'static,
        Fut: std::future::Future<Output = ()> + 'static,
    {
        self.pending.set(Some(value));
        if self.busy.replace(true) {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            while let Some(v) = me.pending.take() {
                send(v).await;
            }
            me.busy.set(false);
        });
    }
}

/// One app's controls.
pub struct AppRow {
    pub row: adw::ActionRow,
    pub volume: gtk::Scale,
    pub mute: gtk::ToggleButton,
    pub output: gtk::DropDown,
    /// The output names behind the drop-down's items (`None`: default).
    /// The outputs behind the drop-down's items (`None`: the default).
    pub targets: RefCell<Vec<Option<u32>>>,
    throttle: Throttle,
}

pub struct SoundPage {
    pub root: gtk::Widget,
    /// The connection while the page is shown (the stand-in: always).
    pub sound: RefCell<Option<Sound>>,
    /// Connect when shown and let go when hidden (the real system).
    connects: bool,
    /// Gave the server a few seconds: "isn't running" may show.
    waited: Cell<bool>,
    pub settings_file: PathBuf,
    pub status: adw::PreferencesGroup,
    pub output_group: adw::PreferencesGroup,
    pub output_rows: RefCell<Vec<(snd::Choice, adw::ActionRow, gtk::CheckButton)>>,
    pub volume: gtk::Scale,
    pub mute: gtk::ToggleButton,
    pub balance_row: adw::ActionRow,
    pub balance: gtk::Scale,
    pub test: gtk::Button,
    pub louder: adw::SwitchRow,
    pub input_group: adw::PreferencesGroup,
    pub input_rows: RefCell<Vec<(snd::Choice, adw::ActionRow, gtk::CheckButton)>>,
    pub input_volume: gtk::Scale,
    pub input_mute: gtk::ToggleButton,
    pub meter: gtk::LevelBar,
    pub apps_group: adw::PreferencesGroup,
    pub apps: RefCell<Vec<(u32, Rc<AppRow>)>>,
    pub cards_group: adw::PreferencesGroup,
    pub cards: RefCell<Vec<(u32, adw::ComboRow, Vec<String>)>>,
    /// The test dialog, for the tests.
    pub test_dialog: RefCell<Option<adw::Dialog>>,
    /// The radio groups' hidden leaders.
    leaders: RefCell<Vec<gtk::CheckButton>>,
    filling: Cell<bool>,
    /// What the rows were built for: rebuilt only when it changes.
    shape: RefCell<String>,
    out_throttle: Throttle,
    in_throttle: Throttle,
    bal_throttle: Throttle,
    level: RefCell<Option<Meter>>,
}

fn scale(name: &str, max: f64) -> gtk::Scale {
    let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, max, 1.0);
    s.set_hexpand(true);
    s.set_width_request(220);
    s.set_draw_value(true);
    s.set_value_pos(gtk::PositionType::Right);
    s.set_digits(0);
    s.set_valign(gtk::Align::Center);
    s.set_widget_name(name);
    s.set_format_value_func(|_, v| format!("{v:.0} %"));
    s
}

/// The mute button shows what it does: a speaker, or a crossed-out one
/// when muted (seen in the build VM: one icon for both read as "muted").
fn show_mute(b: &gtk::ToggleButton) {
    let muted = b.is_active();
    b.set_icon_name(if muted {
        "audio-volume-muted-symbolic"
    } else {
        "audio-volume-high-symbolic"
    });
    b.set_tooltip_text(Some(if muted { "Unmute" } else { "Mute" }));
}

fn mute_button(name: &str) -> gtk::ToggleButton {
    let b = gtk::ToggleButton::builder()
        .icon_name("audio-volume-muted-symbolic")
        .tooltip_text("Mute")
        .valign(gtk::Align::Center)
        .build();
    b.add_css_class("flat");
    b.set_widget_name(name);
    b.connect_toggled(show_mute);
    show_mute(&b);
    b
}

fn row(title: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .build()
}

/// `sound`: the stand-in, kept; `None` with `connects` connects to the real
/// sound system whenever the page is shown.
pub fn build(sound: Option<Sound>, connects: bool, settings_file: PathBuf) -> Rc<SoundPage> {
    let prefs = adw::PreferencesPage::new();
    let status = adw::PreferencesGroup::builder()
        .description("This computer's sound system isn't running.")
        .build();
    status.set_visible(false);

    let output_group = adw::PreferencesGroup::builder().title("Output").build();
    let volume = scale("sound-volume", 100.0);
    let mute = mute_button("sound-mute");
    let volume_row = row("Volume");
    volume_row.add_suffix(&volume);
    volume_row.add_suffix(&mute);
    let balance = gtk::Scale::with_range(gtk::Orientation::Horizontal, -100.0, 100.0, 1.0);
    balance.set_hexpand(true);
    balance.set_width_request(220);
    balance.set_valign(gtk::Align::Center);
    balance.add_mark(-100.0, gtk::PositionType::Bottom, Some("Left"));
    balance.add_mark(0.0, gtk::PositionType::Bottom, None);
    balance.add_mark(100.0, gtk::PositionType::Bottom, Some("Right"));
    balance.set_widget_name("sound-balance");
    let balance_row = row("Balance");
    balance_row.add_suffix(&balance);
    let test = gtk::Button::builder()
        .label("Test…")
        .valign(gtk::Align::Center)
        .build();
    test.set_widget_name("sound-test");
    let test_row = row("Test the speakers");
    test_row.add_suffix(&test);
    let louder = adw::SwitchRow::builder()
        .title("Allow louder than 100 %")
        .subtitle("Up to 150 %. Sound can distort, and loud sound can damage speakers and hearing.")
        .build();
    louder.set_widget_name("sound-louder");
    output_group.add(&volume_row);
    output_group.add(&balance_row);
    output_group.add(&test_row);
    output_group.add(&louder);

    let input_group = adw::PreferencesGroup::builder().title("Input").build();
    let input_volume = scale("sound-input-volume", 100.0);
    let input_mute = mute_button("sound-input-mute");
    let input_volume_row = row("Volume");
    input_volume_row.add_suffix(&input_volume);
    input_volume_row.add_suffix(&input_mute);
    let meter = gtk::LevelBar::builder()
        .min_value(0.0)
        .max_value(1.0)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    meter.set_width_request(220);
    meter.set_widget_name("sound-meter");
    let meter_row = row("Level");
    meter_row.add_suffix(&meter);
    input_group.add(&input_volume_row);
    input_group.add(&meter_row);

    let apps_group = adw::PreferencesGroup::builder()
        .title("Apps playing sound")
        .build();
    let cards_group = adw::PreferencesGroup::builder()
        .title("Devices")
        .description("What each sound card is used for.")
        .build();
    prefs.add(&status);
    prefs.add(&output_group);
    prefs.add(&input_group);
    prefs.add(&apps_group);
    prefs.add(&cards_group);

    let page = Rc::new(SoundPage {
        root: prefs.clone().upcast(),
        sound: RefCell::new(None),
        connects,
        waited: Cell::new(false),
        settings_file,
        status,
        output_group,
        output_rows: RefCell::default(),
        volume,
        mute,
        balance_row,
        balance,
        test,
        louder,
        input_group,
        input_rows: RefCell::default(),
        input_volume,
        input_mute,
        meter,
        apps_group,
        apps: RefCell::default(),
        cards_group,
        cards: RefCell::default(),
        test_dialog: RefCell::default(),
        leaders: RefCell::default(),
        filling: Cell::new(false),
        shape: RefCell::default(),
        out_throttle: Throttle::default(),
        in_throttle: Throttle::default(),
        bal_throttle: Throttle::default(),
        level: RefCell::default(),
    });
    let settings =
        SoundSettings::parse(std::fs::read_to_string(&page.settings_file).ok().as_deref());
    page.louder.set_active(settings.allow_louder);
    connect(&page);
    if let Some(s) = sound {
        attach(&page, s);
    }
    refresh(&page);
    page
}

/// Takes a connection: its changes refresh the page.
fn attach(page: &Rc<SoundPage>, sound: Sound) {
    let weak = Rc::downgrade(page);
    sound.on_change(move || {
        if let Some(p) = weak.upgrade() {
            refresh(&p);
        }
    });
    page.sound.replace(Some(sound));
}

/// Shown: connect (the real system), and give the server a few seconds
/// before saying it isn't running.
fn shown(page: &Rc<SoundPage>) {
    if page.connects && page.sound.borrow().is_none() {
        page.waited.set(false);
        match Sound::connect() {
            Some(s) => attach(page, s),
            None => page.waited.set(true),
        }
        let weak = Rc::downgrade(page);
        glib::timeout_add_seconds_local_once(3, move || {
            if let Some(p) = weak.upgrade() {
                p.waited.set(true);
                refresh(&p);
            }
        });
    }
    refresh(page);
    start_meter(page);
}

/// Hidden: let go of the connection (the real system) and the meter.
fn hidden(page: &Rc<SoundPage>) {
    page.level.replace(None);
    if page.connects {
        page.sound.replace(None);
    }
}

impl SoundPage {
    /// The connection, if there is one now.
    pub fn handle(&self) -> Option<Sound> {
        self.sound.borrow().clone()
    }
}

fn state(page: &SoundPage) -> Option<State> {
    page.handle().map(|s| s.state())
}

fn connect(page: &Rc<SoundPage>) {
    let p = page.clone();
    page.volume.connect_value_changed(move |s| {
        if p.filling.get() {
            return;
        }
        let Some(id) = state(&p).and_then(|st| st.default_output().map(|e| e.id)) else {
            return;
        };
        let Some(sound) = p.handle() else { return };
        p.out_throttle.send(s.value(), move |v| {
            let sound = sound.clone();
            async move {
                let _ = sound.set_volume(id, v).await;
            }
        });
    });
    let p = page.clone();
    page.mute.connect_toggled(move |b| {
        if p.filling.get() {
            return;
        }
        let Some(id) = state(&p).and_then(|st| st.default_output().map(|e| e.id)) else {
            return;
        };
        let Some(sound) = p.handle() else { return };
        let on = b.is_active();
        glib::spawn_future_local(async move {
            let _ = sound.set_mute(id, on).await;
        });
    });
    let p = page.clone();
    page.balance.connect_value_changed(move |s| {
        if p.filling.get() {
            return;
        }
        let Some(e) = state(&p).and_then(|st| st.default_output().cloned()) else {
            return;
        };
        let top = snd::volume_percent(&e.volumes);
        let Some(sound) = p.handle() else { return };
        p.bal_throttle.send(s.value(), move |v| {
            let sound = sound.clone();
            async move {
                let _ = sound
                    .set_channels(e.id, &snd::balanced(top, v / 100.0))
                    .await;
            }
        });
    });
    let p = page.clone();
    page.input_volume.connect_value_changed(move |s| {
        if p.filling.get() {
            return;
        }
        let Some(id) = state(&p).and_then(|st| st.default_input().map(|e| e.id)) else {
            return;
        };
        let Some(sound) = p.handle() else { return };
        p.in_throttle.send(s.value(), move |v| {
            let sound = sound.clone();
            async move {
                let _ = sound.set_volume(id, v).await;
            }
        });
    });
    let p = page.clone();
    page.input_mute.connect_toggled(move |b| {
        if p.filling.get() {
            return;
        }
        let Some(id) = state(&p).and_then(|st| st.default_input().map(|e| e.id)) else {
            return;
        };
        let Some(sound) = p.handle() else { return };
        let on = b.is_active();
        glib::spawn_future_local(async move {
            let _ = sound.set_mute(id, on).await;
        });
    });
    let p = page.clone();
    page.louder.connect_active_notify(move |s| {
        if p.filling.get() {
            return;
        }
        let settings = SoundSettings {
            allow_louder: s.is_active(),
        };
        if let Some(dir) = p.settings_file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&p.settings_file, settings.to_json());
        refresh(&p);
    });
    let p = page.clone();
    page.test.connect_clicked(move |_| show_test(&p));
    let p = page.clone();
    page.root.connect_map(move |_| shown(&p));
    let p = page.clone();
    page.root.connect_unmap(move |_| hidden(&p));
}

fn start_meter(page: &Rc<SoundPage>) {
    let (Some(sound), Some(input)) = (
        page.handle(),
        state(page).and_then(|st| st.default_input().map(|e| e.name.clone())),
    ) else {
        page.level.replace(None);
        return;
    };
    let weak = Rc::downgrade(page);
    let meter = sound.meter(&input, move |level| {
        if let Some(p) = weak.upgrade() {
            p.meter.set_value(level);
        }
    });
    page.level.replace(Some(meter));
}

/// A key for the rows' shape: devices, apps and cards (and the cards'
/// modes). The rows are rebuilt only when it changes.
fn shape(st: &State) -> String {
    let mut k = String::new();
    for (output, tag) in [(true, "o"), (false, "i")] {
        for c in st.choices(output) {
            k.push_str(&format!(
                "{tag}{}:{:?}:{}:{};",
                c.id, c.port, c.title, c.plugged
            ));
        }
    }
    for s in &st.streams {
        k.push_str(&format!("s{}:{}:{};", s.id, s.app, s.media));
    }
    for c in &st.cards {
        let m: Vec<String> = snd::modes(c)
            .into_iter()
            .map(|(i, w)| format!("{i}{w}"))
            .collect();
        k.push_str(&format!("c{}:{};", c.id, m.join(",")));
    }
    k
}

/// Reads the state again: rebuilds rows if the shape changed, then sets
/// every value.
pub fn refresh(page: &Rc<SoundPage>) {
    let handle = page.handle();
    let live = handle.as_ref().is_some_and(Sound::is_live);
    let failed = handle.as_ref().is_none_or(Sound::has_failed);
    page.status
        .set_visible(!live && (failed || page.waited.get() || !page.connects));
    for g in [
        &page.output_group,
        &page.input_group,
        &page.apps_group,
        &page.cards_group,
    ] {
        g.set_visible(live);
    }
    let Some(st) = state(page) else { return };
    if !live {
        return;
    }
    let key = shape(&st);
    if *page.shape.borrow() != key {
        rebuild(page, &st);
        page.shape.replace(key);
    }
    fill(page, &st);
}

fn rebuild(page: &Rc<SoundPage>, st: &State) {
    page.leaders.borrow_mut().clear();
    for (_, r, _) in page.output_rows.take() {
        page.output_group.remove(&r);
    }
    for (_, r, _) in page.input_rows.take() {
        page.input_group.remove(&r);
    }
    for (_, a) in page.apps.take() {
        page.apps_group.remove(&a.row);
    }
    for (_, r, _) in page.cards.take() {
        page.cards_group.remove(&r);
    }
    // Device choices go above the volume rows.
    let mut outs = Vec::new();
    // A hidden leader makes every choice a round radio button, even when
    // there's only one (alone, GTK draws a square check box; seen in the
    // build VM).
    let mut group: Option<gtk::CheckButton> = Some(radio_leader(page));
    for choice in st.choices(true) {
        let (r, c) = device_row(page, &choice, &mut group, true);
        outs.push((choice, r, c));
    }
    insert_first(&page.output_group, outs.iter().map(|(_, r, _)| r));
    page.output_rows.replace(outs);
    let mut ins = Vec::new();
    // A hidden leader makes every choice a round radio button, even when
    // there's only one (alone, GTK draws a square check box; seen in the
    // build VM).
    let mut group: Option<gtk::CheckButton> = Some(radio_leader(page));
    for choice in st.choices(false) {
        let (r, c) = device_row(page, &choice, &mut group, false);
        ins.push((choice, r, c));
    }
    insert_first(&page.input_group, ins.iter().map(|(_, r, _)| r));
    page.input_rows.replace(ins);

    let mut apps = Vec::new();
    for s in &st.streams {
        let a = app_row(page, s);
        page.apps_group.add(&a.row);
        apps.push((s.id, a));
    }
    page.apps_group.set_description(if st.streams.is_empty() {
        Some("No app is playing sound.")
    } else {
        None
    });
    page.apps.replace(apps);

    let mut cards = Vec::new();
    for c in &st.cards {
        let modes = snd::modes(c);
        if modes.len() < 2 {
            continue;
        }
        let words: Vec<&str> = modes.iter().map(|(_, w)| w.as_str()).collect();
        let combo = adw::ComboRow::builder()
            .title(c.title.as_str())
            .use_markup(false)
            .model(&gtk::StringList::new(&words))
            .build();
        combo.set_widget_name(&format!("sound-card-{}", c.id));
        let names: Vec<String> = modes.iter().map(|(n, _)| n.clone()).collect();
        let (p, card, idx) = (page.clone(), c.id, names.clone());
        combo.connect_selected_notify(move |r| {
            if p.filling.get() {
                return;
            }
            let Some(name) = idx.get(r.selected() as usize).cloned() else {
                return;
            };
            let Some(sound) = p.handle() else { return };
            glib::spawn_future_local(async move {
                let _ = sound.set_profile(card, &name).await;
            });
        });
        page.cards_group.add(&combo);
        cards.push((c.id, combo, names));
    }
    page.cards.replace(cards);
}

/// Puts rows above everything else in a group (the device choices above
/// the volume rows).
fn insert_first<'a>(group: &adw::PreferencesGroup, rows: impl Iterator<Item = &'a adw::ActionRow>) {
    let rows: Vec<&adw::ActionRow> = rows.collect();
    // AdwPreferencesGroup has no insert; take the rest out and add again.
    let mut rest = Vec::new();
    let mut child = rows_box(group).and_then(|b| b.first_child());
    while let Some(c) = child {
        child = c.next_sibling();
        if !rows.iter().any(|r| r.upcast_ref::<gtk::Widget>() == &c) {
            rest.push(c);
        }
    }
    for r in &rest {
        group.remove(r);
    }
    for r in rows {
        group.add(r);
    }
    for r in &rest {
        group.add(r);
    }
}

/// The group's list box, where its rows live.
fn rows_box(group: &adw::PreferencesGroup) -> Option<gtk::Widget> {
    let mut stack = vec![group.clone().upcast::<gtk::Widget>()];
    while let Some(w) = stack.pop() {
        if w.is::<gtk::ListBox>() {
            return Some(w);
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            stack.push(x);
        }
    }
    None
}

fn radio_leader(page: &SoundPage) -> gtk::CheckButton {
    let leader = gtk::CheckButton::new();
    page.leaders.borrow_mut().push(leader.clone());
    leader
}

/// A device to choose, or one of its ports ("Speakers", "Headphones").
fn device_row(
    page: &Rc<SoundPage>,
    e: &snd::Choice,
    group: &mut Option<gtk::CheckButton>,
    output: bool,
) -> (adw::ActionRow, gtk::CheckButton) {
    let r = row(&e.title);
    let check = gtk::CheckButton::new();
    if let Some(g) = group.as_ref() {
        check.set_group(Some(g));
    } else {
        *group = Some(check.clone());
    }
    let kind = if output { "output" } else { "input" };
    check.set_widget_name(&match &e.port {
        Some(port) => format!("sound-{kind}-{}-{port}", e.id),
        None => format!("sound-{kind}-{}", e.id),
    });
    r.add_prefix(&check);
    r.set_activatable_widget(Some(&check));
    if !e.plugged {
        r.set_subtitle("Not plugged in");
        r.add_css_class("dim-label");
    }
    let (p, id, port) = (page.clone(), e.id, e.port.clone());
    check.connect_toggled(move |c| {
        if p.filling.get() || !c.is_active() {
            return;
        }
        let Some(sound) = p.handle() else { return };
        let p2 = p.clone();
        let port = port.clone();
        glib::spawn_future_local(async move {
            // The port first, then the device as the default.
            let active = {
                let st = sound.state();
                let list = if output { st.outputs } else { st.inputs };
                list.into_iter().find(|e| e.id == id).and_then(|e| e.port)
            };
            if let Some(port) = port.filter(|q| Some(q) != active.as_ref()) {
                let _ = sound.set_port(id, &port).await;
            }
            let _ = sound.set_default(id).await;
            if !output {
                start_meter(&p2);
            }
        });
    });
    (r, check)
}

fn app_row(page: &Rc<SoundPage>, s: &snd::Stream) -> Rc<AppRow> {
    let title = if s.system {
        "System sounds"
    } else {
        s.app.as_str()
    };
    let r = row(title);
    if !s.media.is_empty() && !s.system {
        r.set_subtitle(&s.media);
    }
    let icon = gtk::Image::from_icon_name(if s.icon.is_empty() {
        "audio-x-generic-symbolic"
    } else {
        &s.icon
    });
    icon.set_pixel_size(32);
    r.add_prefix(&icon);
    let volume = scale(&format!("sound-app-{}-volume", s.id), 100.0);
    volume.set_width_request(160);
    let mute = mute_button(&format!("sound-app-{}-mute", s.id));
    let output = gtk::DropDown::from_strings(&[]);
    output.set_valign(gtk::Align::Center);
    output.set_widget_name(&format!("sound-app-{}-output", s.id));
    r.add_suffix(&volume);
    r.add_suffix(&mute);
    r.add_suffix(&output);
    let a = Rc::new(AppRow {
        row: r,
        volume,
        mute,
        output,
        targets: RefCell::default(),
        throttle: Throttle::default(),
    });
    let (p, id, ar) = (page.clone(), s.id, a.clone());
    a.volume.connect_value_changed(move |sc| {
        if p.filling.get() {
            return;
        }
        let Some(sound) = p.handle() else { return };
        ar.throttle.send(sc.value(), move |v| {
            let sound = sound.clone();
            async move {
                let _ = sound.set_volume(id, v).await;
            }
        });
    });
    let (p, id) = (page.clone(), s.id);
    a.mute.connect_toggled(move |b| {
        if p.filling.get() {
            return;
        }
        let Some(sound) = p.handle() else { return };
        let on = b.is_active();
        glib::spawn_future_local(async move {
            let _ = sound.set_mute(id, on).await;
        });
    });
    let (p, id, ar) = (page.clone(), s.id, a.clone());
    a.output.connect_selected_notify(move |d| {
        if p.filling.get() {
            return;
        }
        let Some(target) = ar.targets.borrow().get(d.selected() as usize).cloned() else {
            return;
        };
        let Some(sound) = p.handle() else { return };
        glib::spawn_future_local(async move {
            let _ = sound.move_stream(id, target).await;
        });
    });
    a
}

fn fill(page: &Rc<SoundPage>, st: &State) {
    page.filling.set(true);
    let louder = page.louder.is_active();
    let def_out = st.default_output();
    for (choice, _, c) in page.output_rows.borrow().iter() {
        c.set_active(st.chosen(choice, true));
    }
    let has_out = def_out.is_some();
    for w in [
        page.volume.upcast_ref::<gtk::Widget>(),
        page.mute.upcast_ref(),
        page.test.upcast_ref(),
    ] {
        w.set_sensitive(has_out);
    }
    if let Some(e) = def_out {
        let v = snd::volume_percent(&e.volumes);
        let top = snd::slider_max(v, louder);
        page.volume.set_range(0.0, top);
        page.volume.clear_marks();
        if top > 100.0 {
            page.volume
                .add_mark(100.0, gtk::PositionType::Bottom, Some("100 %"));
        }
        page.volume.set_value(v);
        page.mute.set_active(e.mute);
        match snd::balance(&e.volumes, &e.channels) {
            Some(b) => {
                page.balance_row.set_visible(true);
                page.balance.set_value((b * 100.0).round());
            }
            None => page.balance_row.set_visible(false),
        }
    }
    let def_in = st.default_input();
    for (choice, _, c) in page.input_rows.borrow().iter() {
        c.set_active(st.chosen(choice, false));
    }
    page.input_volume.set_sensitive(def_in.is_some());
    page.input_mute.set_sensitive(def_in.is_some());
    if let Some(e) = def_in {
        let v = snd::volume_percent(&e.volumes);
        page.input_volume.set_range(0.0, snd::slider_max(v, louder));
        page.input_volume.set_value(v);
        page.input_mute.set_active(e.mute);
    }
    page.input_group.set_description(if st.inputs.is_empty() {
        Some("No microphone or other input is connected.")
    } else {
        None
    });
    page.output_group.set_description(if st.outputs.is_empty() {
        Some("No speakers, headphones or other output is connected.")
    } else {
        None
    });
    let default_title = def_out.map(|e| e.title.clone()).unwrap_or_default();
    for (sid, a) in page.apps.borrow().iter() {
        let Some(s) = st.streams.iter().find(|s| s.id == *sid) else {
            continue;
        };
        let v = snd::volume_percent(&s.volumes);
        a.volume.set_range(0.0, snd::slider_max(v, louder));
        a.volume.set_value(v);
        a.mute.set_active(s.mute);
        let mut words = vec![format!("Default ({default_title})")];
        let mut targets = vec![None];
        for e in &st.outputs {
            words.push(e.title.clone());
            targets.push(Some(e.id));
        }
        // On the default output: "Default"; elsewhere: that output.
        let def_id = def_out.map(|e| e.id);
        let selected = s
            .output
            .filter(|o| Some(*o) != def_id)
            .and_then(|o| targets.iter().position(|x| *x == Some(o)))
            .unwrap_or(0);
        let refs: Vec<&str> = words.iter().map(String::as_str).collect();
        a.output.set_model(Some(&gtk::StringList::new(&refs)));
        a.output.set_selected(selected as u32);
        a.targets.replace(targets);
    }
    for (cid, combo, indexes) in page.cards.borrow().iter() {
        let active = st
            .cards
            .iter()
            .find(|c| c.id == *cid)
            .and_then(|c| c.active.clone());
        if let Some(i) = active.and_then(|a| indexes.iter().position(|x| *x == a)) {
            combo.set_selected(i as u32);
        }
    }
    page.filling.set(false);
}

/// Test…: one button per speaker of the default output.
fn show_test(page: &Rc<SoundPage>) {
    let Some(e) = state(page).and_then(|st| st.default_output().cloned()) else {
        return;
    };
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_top(12);
    body.set_margin_bottom(24);
    body.set_margin_start(24);
    body.set_margin_end(24);
    let note = gtk::Label::builder()
        .label(format!(
            "Each button plays a voice on that speaker of {}.",
            e.title
        ))
        .wrap(true)
        .xalign(0.0)
        .build();
    body.append(&note);
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .max_children_per_line(3)
        .build();
    let channels = if e.channels.is_empty() {
        vec!["FL".to_string(), "FR".to_string()]
    } else {
        e.channels.clone()
    };
    for ch in channels {
        let b = gtk::Button::with_label(&gm_system::sound::channel_words(&ch));
        b.set_widget_name(&format!("sound-test-{ch}"));
        let (p, name, chan) = (page.clone(), e.name.clone(), ch.clone());
        b.connect_clicked(move |_| {
            let Some(sound) = p.handle() else { return };
            let (name, chan) = (name.clone(), chan.clone());
            glib::spawn_future_local(async move {
                let _ = sound.test(&name, &chan).await;
            });
        });
        grid.insert(&b, -1);
    }
    body.append(&grid);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&body));
    let dialog = adw::Dialog::builder()
        .title("Test the speakers")
        .child(&view)
        .content_width(420)
        .build();
    let p = page.clone();
    dialog.connect_closed(move |_| {
        p.test_dialog.replace(None);
    });
    page.test_dialog.replace(Some(dialog.clone()));
    dialog.present(Some(&page.root));
}
