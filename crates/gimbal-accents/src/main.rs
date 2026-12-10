// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-accents`: hold a key for accents (gimbal-manager-prompts/
//! M7-hold-for-accents.md). A small Wayland input method: the compositor
//! gives it the keyboard only while a text field has focus, and it takes the
//! keyboard only when the field may have it (not a password, PIN or
//! terminal field, not a terminal app, not an app on the user's list: HA4).
//! Keys go on to the app through a virtual keyboard with the same keymap, as
//! Fcitx and IBus do; a held key with alternatives opens a popup at the text
//! cursor instead of repeating (gm-core's `accents::Machine` decides). Every
//! key types on the press; a pick replaces the letter already typed through
//! the field's surrounding text (M31-accents-type-on-press.md).
//!
//! The popup is drawn with cairo and Pango and written to shared memory
//! with plain writes (no mmap, so no unsafe code here). The settings
//! (`~/.config/gimbal/accents.json`) are read again when they change;
//! switched off, it exits. `$XDG_RUNTIME_DIR/gimbal-accents.status` says
//! whether it's working, for Settings → Keyboard (HA6, HA8).

#![forbid(unsafe_code)]

use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use gm_core::accents::{AccentsSettings, Input, Machine, Output, Purpose, Sym};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::ContentPurpose;
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2 as grab_v2, zwp_input_method_manager_v2 as im_manager,
    zwp_input_method_v2 as im_v2, zwp_input_popup_surface_v2 as popup_v2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1 as vk_manager, zwp_virtual_keyboard_v1 as vk_v1,
};
use xkbcommon::xkb;

mod draw;

/// The text field's state, as the last `done` set it.
#[derive(Default, Clone, Copy, PartialEq)]
struct Field {
    active: bool,
    purpose: Purpose,
}

/// The text around the cursor, as the field last sent it (byte offsets).
#[derive(Debug, Clone, PartialEq)]
struct Surrounding {
    text: String,
    cursor: u32,
    anchor: u32,
}

/// How many bytes before the cursor to delete when a pick replaces `plain`
/// (M31 TP3): its length if the field sends no surrounding text, or if the
/// text just before the cursor is `plain` with nothing selected; `None`
/// (delete nothing, keep the plain letter) when the cursor moved or the
/// text changed.
fn delete_length(s: Option<&Surrounding>, plain: &str) -> Option<u32> {
    let len = u32::try_from(plain.len()).ok()?;
    let Some(s) = s else { return Some(len) };
    if s.cursor != s.anchor {
        return None;
    }
    let before = s.text.get(..usize::try_from(s.cursor).ok()?)?;
    before.ends_with(plain).then_some(len)
}

struct App {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    seat: Option<wl_seat::WlSeat>,
    im_manager: Option<im_manager::ZwpInputMethodManagerV2>,
    vk_manager: Option<vk_manager::ZwpVirtualKeyboardManagerV1>,
    im: Option<im_v2::ZwpInputMethodV2>,
    vk: Option<vk_v1::ZwpVirtualKeyboardV1>,
    grab: Option<grab_v2::ZwpInputMethodKeyboardGrabV2>,
    /// What the next `done` applies.
    pending: Field,
    field: Field,
    /// The surrounding text: what the next `done` applies, and the field's.
    pending_surrounding: Option<Surrounding>,
    surrounding: Option<Surrounding>,
    /// `done` events so far: `commit` names the state it answers.
    serial: u32,
    unavailable: bool,
    xkb_context: xkb::Context,
    xkb_state: Option<xkb::State>,
    /// The hold delay: the keyboard's repeat delay.
    delay: Duration,
    last_time: u32,
    machine: Machine,
    timer: Option<Instant>,
    settings: AccentsSettings,
    app_id: Option<String>,
    surface: Option<wl_surface::WlSurface>,
    popup: Option<popup_v2::ZwpInputPopupSurfaceV2>,
    scale: i32,
}

fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config")
        });
    base.join("gimbal").join(AccentsSettings::FILE_NAME)
}

fn status_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("gimbal-accents.status"))
}

/// Tells Settings → Keyboard how it's going (HA6).
fn status(text: &str) {
    if let Some(p) = status_path() {
        let _ = std::fs::write(p, format!("{text}\n"));
    }
}

fn read_settings() -> (AccentsSettings, Option<SystemTime>) {
    let p = config_path();
    let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
    (
        AccentsSettings::parse(std::fs::read_to_string(&p).ok().as_deref()),
        modified,
    )
}

/// Mango's IPC socket: the session's variable, or else the newest one in
/// the runtime folder (systemd's user services don't get the variable; seen
/// in the build VM).
fn mango_socket() -> Option<String> {
    if let Ok(s) = std::env::var("MANGO_INSTANCE_SIGNATURE") {
        return Some(s);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let mut socks: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with("mango-") && n.ends_with(".sock")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    socks.sort();
    socks.pop().map(|(_, p)| p.display().to_string())
}

/// What it's doing, in the journal: never the keys typed.
fn log(text: &str) {
    eprintln!("gimbal-accents: {text}");
}

/// The focused app's ID, from Mango (HA4). Elsewhere: unknown, and only
/// the field's purpose counts.
fn focused_app() -> Option<String> {
    let mut cmd = std::process::Command::new("mmsg");
    if let Some(sock) = mango_socket() {
        cmd.env("MANGO_INSTANCE_SIGNATURE", sock);
    }
    let out = cmd
        .args(["get", "focusing-client"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("appid")?
        .as_str()
        .map(str::to_string)
        .filter(|s| !s.is_empty())
}

impl App {
    /// The keyboard is taken only while the field may have it (HA4).
    fn update_grab(&mut self, qh: &QueueHandle<App>) {
        let want = self.field.active
            && self
                .settings
                .active(self.field.purpose, self.app_id.as_deref());
        let app = self
            .app_id
            .as_deref()
            .unwrap_or("an unknown app")
            .to_string();
        if want && self.grab.is_none() {
            if let Some(im) = &self.im {
                log(&format!("a text field in {app}: taking the keyboard"));
                self.grab = Some(im.grab_keyboard(qh, ()));
            }
        } else if !want && self.field.active && self.grab.is_none() {
            log(&format!(
                "a text field in {app} ({:?}): off there",
                self.field.purpose
            ));
        } else if !want && self.grab.is_some() {
            log("letting go of the keyboard");
            let outs = self.machine.reset();
            self.run(outs, qh);
            if let Some(g) = self.grab.take() {
                g.release();
            }
            self.xkb_state = None;
        }
    }

    fn run(&mut self, outs: Vec<Output>, qh: &QueueHandle<App>) {
        for o in outs {
            match o {
                Output::Forward { key, pressed } => {
                    if let Some(vk) = &self.vk {
                        let state = if pressed {
                            wl_keyboard::KeyState::Pressed
                        } else {
                            wl_keyboard::KeyState::Released
                        };
                        vk.key(self.last_time, key, state.into());
                    }
                }
                Output::Replace { delete, text } => {
                    let Some(im) = &self.im else { continue };
                    match delete_length(self.surrounding.as_ref(), &delete) {
                        Some(n) => {
                            // One commit: the field deletes, then types
                            // (text-input-v3's order), as one change.
                            im.delete_surrounding_text(n, 0);
                            im.commit_string(text);
                            im.commit(self.serial);
                            log("replaced the letter typed");
                        }
                        None => log("kept the plain letter (the cursor moved)"),
                    }
                }
                Output::Show { choices, chosen } => {
                    log("showing the alternatives");
                    self.show(&choices, chosen, qh)
                }
                Output::Hide => self.hide(),
                Output::StartTimer => self.timer = Some(Instant::now() + self.delay),
                Output::StopTimer => self.timer = None,
            }
        }
    }

    fn show(&mut self, choices: &[String], chosen: usize, qh: &QueueHandle<App>) {
        let (Some(compositor), Some(shm), Some(im)) = (&self.compositor, &self.shm, &self.im)
        else {
            return;
        };
        if self.surface.is_none() {
            let s = compositor.create_surface(qh, ());
            self.popup = Some(im.get_input_popup_surface(&s, qh, ()));
            self.surface = Some(s);
        }
        let Some(picture) = draw::popup(choices, chosen, self.scale) else {
            return;
        };
        let Ok(fd) = rustix::fs::memfd_create("gimbal-accents", rustix::fs::MemfdFlags::CLOEXEC)
        else {
            return;
        };
        let mut file = std::fs::File::from(fd);
        if file.write_all(&picture.pixels).is_err() {
            return;
        }
        let size = picture.pixels.len() as i32;
        let pool = shm.create_pool(file.as_fd(), size, qh, ());
        let buffer = pool.create_buffer(
            0,
            picture.width,
            picture.height,
            picture.stride,
            wl_shm::Format::Argb8888,
            qh,
            (),
        );
        pool.destroy();
        if let Some(s) = &self.surface {
            s.set_buffer_scale(self.scale);
            s.attach(Some(&buffer), 0, 0);
            s.damage_buffer(0, 0, picture.width, picture.height);
            s.commit();
        }
    }

    fn hide(&mut self) {
        if let Some(s) = &self.surface {
            s.attach(None, 0, 0);
            s.commit();
        }
    }

    fn key(&mut self, time: u32, key: u32, pressed: bool, qh: &QueueHandle<App>) {
        self.last_time = time;
        // Nothing to pass keys on with: let go, so typing never stops.
        if self.vk.is_none() {
            log("no virtual keyboard yet: letting go of the keyboard");
            if let Some(g) = self.grab.take() {
                g.release();
            }
            return;
        }
        let input = if pressed {
            let (sym, plain) = self.sym(key);
            Input::Press { key, sym, plain }
        } else {
            Input::Release { key }
        };
        let outs = self.machine.handle(input);
        self.run(outs, qh);
    }

    /// What the key types now, and whether no Ctrl, Alt or Super is held.
    fn sym(&self, key: u32) -> (Sym, bool) {
        let Some(st) = &self.xkb_state else {
            return (Sym::Other, false);
        };
        let code = xkb::Keycode::new(key + 8);
        let ks = st.key_get_one_sym(code);
        let held = |m: &str| st.mod_name_is_active(m, xkb::STATE_MODS_EFFECTIVE);
        let plain =
            !held(xkb::MOD_NAME_CTRL) && !held(xkb::MOD_NAME_ALT) && !held(xkb::MOD_NAME_LOGO);
        let shift = held(xkb::MOD_NAME_SHIFT);
        let sym = match ks {
            xkb::Keysym::ISO_Left_Tab => Sym::BackTab,
            xkb::Keysym::Tab if shift => Sym::BackTab,
            xkb::Keysym::Tab => Sym::Tab,
            xkb::Keysym::Left => Sym::Left,
            xkb::Keysym::Right => Sym::Right,
            xkb::Keysym::space => Sym::Space,
            xkb::Keysym::Return | xkb::Keysym::KP_Enter => Sym::Enter,
            xkb::Keysym::Escape => Sym::Escape,
            k if k.is_modifier_key() => Sym::Modifier,
            _ => {
                let text = st.key_get_utf8(code);
                let mut chars = text.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if !c.is_control() => Sym::Char(c),
                    _ => Sym::Other,
                }
            }
        };
        (sym, plain)
    }

    fn timer_fired(&mut self, qh: &QueueHandle<App>) {
        self.timer = None;
        let outs = self.machine.handle(Input::Timer);
        self.run(outs, qh);
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for App {
    fn event(
        app: &mut App,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<App>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    app.compositor = Some(registry.bind(name, version.min(6), qh, ()));
                }
                "wl_shm" => app.shm = Some(registry.bind(name, 1, qh, ())),
                "wl_seat" if app.seat.is_none() => {
                    app.seat = Some(registry.bind(name, version.min(5), qh, ()));
                }
                "zwp_input_method_manager_v2" => {
                    app.im_manager = Some(registry.bind(name, 1, qh, ()));
                }
                "zwp_virtual_keyboard_manager_v1" => {
                    app.vk_manager = Some(registry.bind(name, 1, qh, ()));
                }
                _ => {}
            }
        }
    }
}

delegate_noop!(App: ignore wl_compositor::WlCompositor);
delegate_noop!(App: ignore wl_shm::WlShm);
delegate_noop!(App: ignore wl_shm_pool::WlShmPool);
delegate_noop!(App: ignore wl_seat::WlSeat);
delegate_noop!(App: ignore im_manager::ZwpInputMethodManagerV2);
delegate_noop!(App: ignore vk_manager::ZwpVirtualKeyboardManagerV1);
delegate_noop!(App: ignore vk_v1::ZwpVirtualKeyboardV1);
delegate_noop!(App: ignore popup_v2::ZwpInputPopupSurfaceV2);

impl Dispatch<wl_buffer::WlBuffer, ()> for App {
    fn event(
        _: &mut App,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for App {
    fn event(
        app: &mut App,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let wl_surface::Event::PreferredBufferScale { factor } = event {
            app.scale = factor.clamp(1, 4);
        }
    }
}

impl Dispatch<im_v2::ZwpInputMethodV2, ()> for App {
    fn event(
        app: &mut App,
        _: &im_v2::ZwpInputMethodV2,
        event: im_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<App>,
    ) {
        match event {
            im_v2::Event::Activate => {
                app.pending = Field {
                    active: true,
                    purpose: Purpose::Normal,
                };
                app.pending_surrounding = None;
            }
            im_v2::Event::Deactivate => app.pending.active = false,
            im_v2::Event::SurroundingText {
                text,
                cursor,
                anchor,
            } => {
                app.pending_surrounding = Some(Surrounding {
                    text,
                    cursor,
                    anchor,
                });
            }
            im_v2::Event::ContentType { purpose, .. } => {
                app.pending.purpose = match purpose {
                    WEnum::Value(ContentPurpose::Password) => Purpose::Password,
                    WEnum::Value(ContentPurpose::Pin) => Purpose::Pin,
                    WEnum::Value(ContentPurpose::Terminal) => Purpose::Terminal,
                    _ => Purpose::Normal,
                };
            }
            im_v2::Event::Done => {
                app.serial = app.serial.wrapping_add(1);
                let was = app.field;
                app.field = app.pending;
                app.surrounding = app.pending_surrounding.clone();
                if app.field.active && !was.active {
                    app.app_id = focused_app();
                }
                app.update_grab(qh);
            }
            im_v2::Event::Unavailable => {
                // Another input method (Fcitx, IBus) has it (HA6).
                app.unavailable = true;
                status("unavailable");
            }
            _ => {}
        }
    }
}

impl Dispatch<grab_v2::ZwpInputMethodKeyboardGrabV2, ()> for App {
    fn event(
        app: &mut App,
        _: &grab_v2::ZwpInputMethodKeyboardGrabV2,
        event: grab_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<App>,
    ) {
        match event {
            grab_v2::Event::Keymap { format, fd, size } => {
                if format != WEnum::Value(wl_keyboard::KeymapFormat::XkbV1) {
                    return;
                }
                keymap(app, fd, size, qh);
            }
            grab_v2::Event::Key {
                time, key, state, ..
            } => {
                let pressed = state == WEnum::Value(wl_keyboard::KeyState::Pressed);
                app.key(time, key, pressed, qh);
            }
            grab_v2::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(st) = &mut app.xkb_state {
                    st.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
                if let Some(vk) = &app.vk {
                    vk.modifiers(mods_depressed, mods_latched, mods_locked, group);
                }
            }
            grab_v2::Event::RepeatInfo { delay, .. } => {
                app.delay = Duration::from_millis(delay.clamp(150, 2000) as u64);
            }
            _ => {}
        }
    }
}

/// The grab's keymap: read for xkbcommon, and given to the virtual keyboard
/// in a new memfd (both without mmap).
fn keymap(app: &mut App, fd: OwnedFd, size: u32, qh: &QueueHandle<App>) {
    // Read from the start: Mango hands each grab a duplicate of the same
    // file, and duplicates share the read position (seen in the build VM:
    // the second grab read nothing).
    let file = std::fs::File::from(fd);
    let mut buf = vec![0u8; size as usize];
    if file.read_exact_at(&mut buf, 0).is_err() {
        log("couldn't read the keyboard's keymap");
        return;
    }
    let text = String::from_utf8_lossy(&buf)
        .trim_end_matches('\0')
        .to_string();
    log("got the keyboard's keymap");
    // The virtual keyboard gets the keymap whatever happens below: without
    // it, keys passed on would go nowhere.
    let (Some(manager), Some(seat)) = (&app.vk_manager, &app.seat) else {
        return;
    };
    if app.vk.is_none() {
        app.vk = Some(manager.create_virtual_keyboard(seat, qh, ()));
    }
    let Ok(mem) =
        rustix::fs::memfd_create("gimbal-accents-keymap", rustix::fs::MemfdFlags::CLOEXEC)
    else {
        return;
    };
    let mut f = std::fs::File::from(mem);
    let mut bytes = text.clone().into_bytes();
    bytes.push(0);
    if f.write_all(&bytes).is_err() {
        return;
    }
    if let Some(vk) = &app.vk {
        vk.keymap(
            wl_keyboard::KeymapFormat::XkbV1.into(),
            f.as_fd(),
            bytes.len() as u32,
        );
    }
    match xkb::Keymap::new_from_string(
        &app.xkb_context,
        text,
        xkb::KEYMAP_FORMAT_TEXT_V1,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    ) {
        Some(map) => app.xkb_state = Some(xkb::State::new(&map)),
        // Keys still go on as they are; only the alternatives are off.
        None => log("couldn't understand the keyboard's keymap"),
    }
}

fn main() -> std::process::ExitCode {
    let (settings, mut modified) = read_settings();
    if !settings.on {
        status("off");
        return std::process::ExitCode::SUCCESS;
    }
    let Ok(conn) = Connection::connect_to_env() else {
        eprintln!("gimbal-accents: no Wayland session");
        return std::process::ExitCode::FAILURE;
    };
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut app = App {
        compositor: None,
        shm: None,
        seat: None,
        im_manager: None,
        vk_manager: None,
        im: None,
        vk: None,
        grab: None,
        pending: Field::default(),
        field: Field::default(),
        pending_surrounding: None,
        surrounding: None,
        serial: 0,
        unavailable: false,
        xkb_context: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
        xkb_state: None,
        delay: Duration::from_millis(600),
        last_time: 0,
        machine: Machine::new(),
        timer: None,
        settings,
        app_id: None,
        surface: None,
        popup: None,
        scale: 1,
    };
    if queue.roundtrip(&mut app).is_err() {
        return std::process::ExitCode::FAILURE;
    }
    let (Some(manager), Some(seat)) = (&app.im_manager, &app.seat) else {
        status("unsupported");
        eprintln!("gimbal-accents: this compositor has no input-method-v2");
        return std::process::ExitCode::FAILURE;
    };
    app.im = Some(manager.get_input_method(seat, &qh, ()));
    log("started");
    if queue.roundtrip(&mut app).is_err() {
        return std::process::ExitCode::FAILURE;
    }
    if !app.unavailable {
        status("running");
    }
    loop {
        if queue.flush().is_err() {
            break;
        }
        // Wait for events, the hold timer, or a second (to notice a change
        // in the settings).
        let wait = app
            .timer
            .map(|t| t.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::from_secs(1))
            .min(Duration::from_secs(1));
        if let Some(guard) = queue.prepare_read() {
            let ts = rustix::event::Timespec {
                tv_sec: wait.as_secs() as i64,
                tv_nsec: wait.subsec_nanos() as i64,
            };
            let fd = guard.connection_fd();
            let mut fds = [rustix::event::PollFd::new(
                &fd,
                rustix::event::PollFlags::IN,
            )];
            let ready = rustix::event::poll(&mut fds, Some(&ts)).unwrap_or(0);
            if ready > 0 {
                if guard.read().is_err() {
                    break;
                }
            } else {
                drop(guard);
            }
        }
        if queue.dispatch_pending(&mut app).is_err() {
            break;
        }
        if app.timer.is_some_and(|t| Instant::now() >= t) {
            app.timer_fired(&qh);
        }
        // The settings changed: read again; off ends it.
        let now = std::fs::metadata(config_path())
            .and_then(|m| m.modified())
            .ok();
        if now != modified {
            modified = now;
            let (s, _) = read_settings();
            if !s.on {
                let outs = app.machine.reset();
                app.run(outs, &qh);
                if let Some(g) = app.grab.take() {
                    g.release();
                }
                let _ = queue.flush();
                status("off");
                return std::process::ExitCode::SUCCESS;
            }
            app.settings = s;
            app.update_grab(&qh);
        }
    }
    status("stopped");
    std::process::ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, cursor: usize, anchor: usize) -> Surrounding {
        Surrounding {
            text: text.into(),
            cursor: cursor as u32,
            anchor: anchor as u32,
        }
    }

    #[test]
    fn the_letter_is_deleted_only_where_it_was_typed() {
        // The cursor just after the e typed: one byte goes.
        assert_eq!(delete_length(Some(&at("café e", 7, 7)), "e"), Some(1));
        // The cursor moved (or the app changed the text): nothing goes.
        assert_eq!(delete_length(Some(&at("café e", 2, 2)), "e"), None);
        assert_eq!(delete_length(Some(&at("cafx", 4, 4)), "e"), None);
        // Something is selected: nothing goes.
        assert_eq!(delete_length(Some(&at("ee", 2, 0)), "e"), None);
        // No surrounding text from the app: the letter's length.
        assert_eq!(delete_length(None, "e"), Some(1));
        // A capital, and the field's text with multi-byte letters before it.
        assert_eq!(delete_length(Some(&at("ßS", 3, 3)), "S"), Some(1));
        // A cursor that isn't on a letter's edge, or past the end: nothing.
        assert_eq!(delete_length(Some(&at("é", 1, 1)), "e"), None);
        assert_eq!(delete_length(Some(&at("e", 9, 9)), "e"), None);
    }
}
